//! Alpha-beta / Principal Variation Search with iterative deepening, quiescence,
//! move ordering (TT, MVV-LVA, killers, history), time control, and optional pruning.
//!
//! Cancellation uses a shared `Arc<AtomicBool>` stop flag polled with `Ordering::Relaxed`
//! on node checks and updated with `Ordering::SeqCst`/`Release` from the UCI thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::bitboard::RANKS;
use crate::board::Board;
use crate::chess_move::{Move, MoveList};
use crate::constants::{
    Color, Piece, PieceType, Square, DRAW_SCORE, INF_SCORE, MATE_SCORE, MATE_THRESHOLD, MAX_PLY,
    PIECE_VALUES,
};
use crate::evaluation::{evaluate_with_cache, evaluate_with_config, EvalConfig, PawnTable};
use crate::movegen::{generate_legal, generate_legal_tactical};
use crate::see::see_ge;
use crate::transposition::{Bound, TranspositionTable};

const MAX_HISTORY: i32 = 16_384;
const MAX_CONT_HISTORY: i32 = 8_192;
const CONT_SLOTS: usize = 12 * 64;
const CONT_ROW: usize = 64;

/// Precomputes a deterministic logarithmic Late Move Reduction table indexed by `[depth][move_idx]`.
fn lmr_table() -> &'static [[u8; 64]; 64] {
    static TABLE: OnceLock<[[u8; 64]; 64]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [[0u8; 64]; 64];
        for (d, row) in t.iter_mut().enumerate().skip(1) {
            for (m, cell) in row.iter_mut().enumerate().skip(1) {
                let r = 0.75 + (d as f64).ln() * (m as f64).ln() / 2.25;
                *cell = r.floor().max(0.0) as u8;
            }
        }
        t
    })
}

/// Default safety buffer (ms) reserved per move to absorb UCI I/O and OS timer jitter.
pub const DEFAULT_MOVE_OVERHEAD_MS: u64 = 30;
/// Maximum configurable `Move Overhead` spin value in milliseconds.
pub const MAX_MOVE_OVERHEAD_MS: u64 = 1_000;

/// Configurable time, depth, and node limits for a search invocation.
#[derive(Clone, Default, Debug)]
pub struct SearchLimits {
    pub max_depth: Option<u8>,
    pub max_nodes: Option<u64>,
    pub movetime_ms: Option<u64>,
    pub wtime_ms: Option<u64>,
    pub btime_ms: Option<u64>,
    pub winc_ms: Option<u64>,
    pub binc_ms: Option<u64>,
    pub movestogo: Option<u32>,
    pub move_overhead_ms: Option<u64>,
    pub infinite: bool,
}

/// Feature toggles enabling incremental benchmarking and ablation testing.
#[derive(Copy, Clone, Debug)]
pub struct SearchFeatures {
    pub use_tt: bool,
    pub use_quiescence: bool,
    pub use_ordering: bool,
    pub use_see_ordering: bool,
    pub use_qsearch_pruning: bool,
    pub use_qsearch_tt: bool,
    pub use_rfp: bool,
    pub use_lmr_table: bool,
    pub use_futility: bool,
    pub use_lmp: bool,
    pub use_iir: bool,
    pub use_countermove: bool,
    pub use_singular_ext: bool,
    pub use_adv_pawn_guard: bool,
    pub use_pvs: bool,
    pub use_null_move: bool,
    pub use_lmr: bool,
    pub use_aspiration: bool,
    pub use_check_ext: bool,
    pub use_pawn_table: bool,
    pub use_progress_search: bool,
    pub use_adaptive_time: bool,
    pub use_nmp_guard: bool,
    pub use_history_plus: bool,
    pub use_see_pruning: bool,
}

impl Default for SearchFeatures {
    fn default() -> Self {
        Self::all(true)
    }
}

impl SearchFeatures {
    const fn all(enabled: bool) -> Self {
        Self {
            use_tt: enabled,
            use_quiescence: enabled,
            use_ordering: enabled,
            use_see_ordering: enabled,
            use_qsearch_pruning: enabled,
            use_qsearch_tt: enabled,
            use_rfp: enabled,
            use_lmr_table: enabled,
            use_futility: enabled,
            use_lmp: enabled,
            use_iir: enabled,
            use_countermove: enabled,
            use_singular_ext: enabled,
            use_adv_pawn_guard: enabled,
            use_pvs: enabled,
            use_null_move: enabled,
            use_lmr: enabled,
            use_aspiration: enabled,
            use_check_ext: enabled,
            use_pawn_table: enabled,
            use_progress_search: enabled,
            use_adaptive_time: enabled,
            use_nmp_guard: enabled,
            use_history_plus: enabled,
            use_see_pruning: enabled,
        }
    }
    /// Minimal pure alpha-beta baseline (fixed-depth / iterative deepening only).
    pub fn baseline() -> Self {
        Self::all(false)
    }
}

/// Per-iteration search telemetry emitted to the UCI info callback.
#[derive(Clone, Debug)]
pub struct IterationInfo {
    pub depth: u8,
    pub seldepth: u8,
    pub score: i32,
    pub nodes: u64,
    pub time_ms: u64,
    pub nps: u64,
    pub hashfull: u32,
    pub pv: Vec<Move>,
}

/// Diagnostic search counters for move-ordering and transposition-table efficiency.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct SearchStats {
    pub beta_cutoffs: u64,
    pub first_move_cutoffs: u64,
    pub tt_probes: u64,
    pub tt_hits: u64,
    pub tt_cutoffs: u64,
}

impl SearchStats {
    /// Percentage of beta cutoffs achieved on the first ordered move (`0.0..=100.0`).
    pub fn first_move_cutoff_pct(&self) -> f64 {
        if self.beta_cutoffs == 0 {
            0.0
        } else {
            (self.first_move_cutoffs as f64 * 100.0) / self.beta_cutoffs as f64
        }
    }

    /// Percentage of TT probes that matched a stored position (`0.0..=100.0`).
    pub fn tt_hit_pct(&self) -> f64 {
        if self.tt_probes == 0 {
            0.0
        } else {
            (self.tt_hits as f64 * 100.0) / self.tt_probes as f64
        }
    }
}

/// Final outcome returned when search terminates.
#[derive(Clone, Debug)]
pub struct SearchResult {
    pub best_move: Move,
    pub score: i32,
    pub depth: u8,
    pub seldepth: u8,
    pub nodes: u64,
    pub time_ms: u64,
    pub pv: Vec<Move>,
    pub stats: SearchStats,
}

struct TimeControl {
    start: Instant,
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
    is_clock: bool,
}

impl TimeControl {
    fn build(
        limits: &SearchLimits,
        side: Color,
        use_adaptive: bool,
        fullmove: u32,
        game_phase: i32,
    ) -> Self {
        let start = Instant::now();
        if limits.infinite {
            return Self {
                start,
                soft_limit: None,
                hard_limit: None,
                is_clock: false,
            };
        }
        let overhead = limits
            .move_overhead_ms
            .unwrap_or(DEFAULT_MOVE_OVERHEAD_MS)
            .min(MAX_MOVE_OVERHEAD_MS);
        if let Some(mt) = limits.movetime_ms {
            let hard = Duration::from_millis(mt.saturating_sub(overhead).max(1));
            return Self {
                start,
                soft_limit: Some(hard),
                hard_limit: Some(hard),
                is_clock: false,
            };
        }
        let rem_opt = if side == Color::White {
            limits.wtime_ms
        } else {
            limits.btime_ms
        };
        if let Some(rem) = rem_opt {
            let safe_rem = rem.saturating_sub(overhead).max(1);
            let inc = if side == Color::White {
                limits.winc_ms
            } else {
                limits.binc_ms
            }
            .unwrap_or(0);
            let panic_threshold = overhead.saturating_mul(5).max(180);
            let (soft_ms, hard_ms) = if use_adaptive {
                if rem <= overhead {
                    (1, 1)
                } else if rem < panic_threshold {
                    let s = (safe_rem / 6).max(1);
                    let h = (safe_rem / 3).max(s);
                    (s, h)
                } else if let Some(mtg) = limits.movestogo {
                    let mtg_clamped = mtg.max(1) as u64;
                    if mtg_clamped == 1 {
                        let s = (safe_rem / 2).max(1);
                        let h = ((safe_rem * 3) / 4).max(s);
                        (s, h)
                    } else {
                        let base = safe_rem / (mtg_clamped + 2) + (inc * 3) / 4;
                        let s = base.min((safe_rem * 2) / 5).max(1);
                        let h_cap = ((safe_rem * 3) / 5).max(s);
                        let h = (s * 3).min(h_cap).max(s);
                        (s, h)
                    }
                } else {
                    let horizon = if fullmove <= 6 {
                        27
                    } else if game_phase >= 12 {
                        21
                    } else if game_phase >= 6 {
                        23
                    } else {
                        27
                    };
                    let base = safe_rem / horizon + (inc * 4) / 5;
                    let s = base.min((safe_rem * 2) / 5).max(1);
                    let h_cap = ((safe_rem * 3) / 5).max(s);
                    let h = (s * 3).min(h_cap).max(s);
                    (s, h)
                }
            } else {
                let base = if let Some(mtg) = limits.movestogo {
                    safe_rem / (mtg.max(1) as u64 + 1) + (inc * 3) / 4
                } else {
                    safe_rem / 25 + (inc * 3) / 4
                };
                let soft_ms = if rem < panic_threshold {
                    (safe_rem / 3).max(1)
                } else {
                    base.min(safe_rem).max(1)
                };
                let hard_ms = if rem < panic_threshold {
                    soft_ms
                } else {
                    (base * 3)
                        .min((safe_rem * 2) / 3)
                        .min(safe_rem)
                        .max(soft_ms)
                };
                (soft_ms, hard_ms)
            };
            return Self {
                start,
                soft_limit: Some(Duration::from_millis(soft_ms)),
                hard_limit: Some(Duration::from_millis(hard_ms)),
                is_clock: true,
            };
        }
        Self {
            start,
            soft_limit: None,
            hard_limit: None,
            is_clock: false,
        }
    }

    #[inline]
    fn hard_expired(&self) -> bool {
        self.hard_limit.is_some_and(|l| self.start.elapsed() >= l)
    }
    #[inline]
    fn soft_expired(&self) -> bool {
        self.soft_limit.is_some_and(|l| self.start.elapsed() >= l)
    }
    #[inline]
    fn should_stop_next_depth(&self, _next_depth: u8, scale_pct: u64) -> bool {
        let Some(soft) = self.soft_limit else {
            return false;
        };
        if !self.is_clock {
            return self.start.elapsed() >= soft;
        }
        let mut effective_soft_ms = (soft.as_millis() as u64 * scale_pct) / 100;
        if let Some(hard) = self.hard_limit {
            effective_soft_ms = effective_soft_ms.min(hard.as_millis() as u64);
        }
        self.elapsed_ms() >= effective_soft_ms.max(1)
    }
    #[inline]
    fn elapsed_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
}

/// Stateful search engine holding killer tables, history heuristics, and triangular PV buffer.
pub struct Searcher {
    pub features: SearchFeatures,
    pub eval_config: EvalConfig,
    stop: Arc<AtomicBool>,
    nodes: u64,
    seldepth: u8,
    max_nodes: Option<u64>,
    time: TimeControl,
    aborted: bool,
    killers: [[Move; 2]; MAX_PLY],
    history: [[[i32; 64]; 64]; 2],
    cont_history: Box<[i16]>,
    countermoves: [[[Move; 64]; 64]; 2],
    last_move: [Move; MAX_PLY],
    last_piece: [Option<Piece>; MAX_PLY],
    eval_stack: [i32; MAX_PLY],
    pv_table: [[Move; MAX_PLY]; MAX_PLY],
    pv_len: [usize; MAX_PLY],
    pawn_table: PawnTable,
    stats: SearchStats,
}

impl Searcher {
    /// Creates a new searcher wired to an `Arc<AtomicBool>` stop flag.
    pub fn new(stop: Arc<AtomicBool>) -> Self {
        Self {
            features: SearchFeatures::default(),
            eval_config: EvalConfig::default(),
            stop,
            nodes: 0,
            seldepth: 0,
            max_nodes: None,
            time: TimeControl {
                start: Instant::now(),
                soft_limit: None,
                hard_limit: None,
                is_clock: false,
            },
            aborted: false,
            killers: [[Move::NONE; 2]; MAX_PLY],
            history: [[[0i32; 64]; 64]; 2],
            cont_history: vec![0i16; CONT_SLOTS * CONT_ROW].into_boxed_slice(),
            countermoves: [[[Move::NONE; 64]; 64]; 2],
            last_move: [Move::NONE; MAX_PLY],
            last_piece: [None; MAX_PLY],
            eval_stack: [INF_SCORE; MAX_PLY],
            pv_table: [[Move::NONE; MAX_PLY]; MAX_PLY],
            pv_len: [0; MAX_PLY],
            pawn_table: PawnTable::new(),
            stats: SearchStats::default(),
        }
    }

    /// Clears killer, countermove, pawn cache, and history tables (called on `ucinewgame`).
    pub fn clear(&mut self) {
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        self.history = [[[0i32; 64]; 64]; 2];
        self.cont_history.fill(0);
        self.countermoves = [[[Move::NONE; 64]; 64]; 2];
        self.last_move = [Move::NONE; MAX_PLY];
        self.last_piece = [None; MAX_PLY];
        self.pawn_table.clear();
    }

    #[inline]
    fn static_evaluate(&mut self, board: &Board) -> i32 {
        if self.features.use_pawn_table {
            evaluate_with_cache(board, &self.eval_config, &mut self.pawn_table)
        } else {
            evaluate_with_config(board, &self.eval_config)
        }
    }

    fn prepare_search(
        &mut self,
        limits: &SearchLimits,
        board: &Board,
        tt: &mut TranspositionTable,
    ) {
        self.nodes = 0;
        self.seldepth = 0;
        self.stats = SearchStats::default();
        self.max_nodes = limits.max_nodes;
        self.time = TimeControl::build(
            limits,
            board.side_to_move(),
            self.features.use_adaptive_time,
            board.fullmove_number(),
            board.raw_game_phase(),
        );
        self.aborted = false;
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        self.last_move = [Move::NONE; MAX_PLY];
        self.last_piece = [None; MAX_PLY];
        self.eval_stack = [INF_SCORE; MAX_PLY];
        for color_tbl in &mut self.history {
            for from_tbl in color_tbl {
                for entry in from_tbl {
                    *entry >>= 1;
                }
            }
        }
        if self.features.use_tt {
            tt.new_search();
        }
    }

    /// Runs iterative deepening search on `board`, invoking `on_iter` after each completed depth.
    pub fn search<F>(
        &mut self,
        board: &mut Board,
        tt: &mut TranspositionTable,
        limits: &SearchLimits,
        mut on_iter: F,
    ) -> SearchResult
    where
        F: FnMut(&IterationInfo),
    {
        self.prepare_search(limits, board, tt);

        let mut root_moves = MoveList::new();
        generate_legal(board, &mut root_moves);
        if root_moves.is_empty() {
            let score = if board.is_in_check() {
                -MATE_SCORE
            } else {
                DRAW_SCORE
            };
            return SearchResult {
                best_move: Move::NONE,
                score,
                depth: 0,
                seldepth: 0,
                nodes: 0,
                time_ms: 0,
                pv: Vec::new(),
                stats: self.stats,
            };
        }

        let target_depth = limits
            .max_depth
            .unwrap_or((MAX_PLY - 1) as u8)
            .min((MAX_PLY - 1) as u8);
        let mut best_move = root_moves[0];
        let mut best_score: i32 = 0;
        let mut completed_depth = 0;
        let mut best_pv = vec![best_move];
        let mut stable_iters = 0u32;
        let mut scale_pct = 100u64;

        for depth in 1..=target_depth {
            if depth > 1 {
                let stop_time = if self.features.use_adaptive_time {
                    self.time.should_stop_next_depth(depth, scale_pct)
                } else {
                    self.time.soft_expired()
                };
                if stop_time || self.should_stop_now() {
                    break;
                }
            }
            self.seldepth = 0;
            let score = if self.features.use_aspiration
                && depth >= 4
                && best_score.abs() < MATE_THRESHOLD - 100
            {
                self.aspiration_search(board, tt, depth, best_score)
            } else {
                self.negamax(
                    board,
                    tt,
                    depth,
                    -INF_SCORE,
                    INF_SCORE,
                    0,
                    true,
                    true,
                    Move::NONE,
                )
            };
            if self.aborted {
                break;
            }

            let prev_best_move = best_move;
            let prev_score = best_score;
            completed_depth = depth;
            best_score = score;
            if self.pv_len[0] > 0 {
                best_pv = self.pv_table[0][..self.pv_len[0]].to_vec();
                best_move = best_pv[0];
            }
            if depth >= 5 {
                if best_move == prev_best_move {
                    stable_iters += 1;
                } else {
                    stable_iters = 0;
                }
                let mut next_scale = 100i64;
                if depth >= 8 && stable_iters >= 4 {
                    next_scale -= 10;
                } else if best_move != prev_best_move {
                    next_scale += 25;
                }
                let score_drop = prev_score - best_score;
                if depth >= 6 && prev_score.abs() < MATE_THRESHOLD - 100 {
                    if score_drop >= 60 {
                        next_scale += 45;
                    } else if score_drop >= 25 {
                        next_scale += 25;
                    }
                }
                scale_pct = next_scale.clamp(85, 165) as u64;
            }

            let time_ms = self.time.elapsed_ms();
            let nps = (self.nodes * 1000)
                .checked_div(time_ms)
                .unwrap_or(self.nodes * 1000);
            on_iter(&IterationInfo {
                depth,
                seldepth: self.seldepth.max(depth),
                score: best_score,
                nodes: self.nodes,
                time_ms,
                nps,
                hashfull: if self.features.use_tt {
                    tt.hashfull()
                } else {
                    0
                },
                pv: best_pv.clone(),
            });

            if self.features.use_adaptive_time
                && root_moves.len() == 1
                && self.time.is_clock
                && limits.max_depth.is_none()
                && limits.max_nodes.is_none()
                && !limits.infinite
            {
                break;
            }

            if limits.max_depth.is_none()
                && !limits.infinite
                && limits.movetime_ms.is_none()
                && best_score.abs() >= MATE_SCORE - depth as i32
            {
                break;
            }
        }

        SearchResult {
            best_move,
            score: best_score,
            depth: completed_depth,
            seldepth: self.seldepth.max(completed_depth),
            nodes: self.nodes,
            time_ms: self.time.elapsed_ms(),
            pv: best_pv,
            stats: self.stats,
        }
    }

    fn aspiration_search(
        &mut self,
        board: &mut Board,
        tt: &mut TranspositionTable,
        depth: u8,
        prev: i32,
    ) -> i32 {
        let mut delta = 35;
        let mut alpha = (prev - delta).max(-INF_SCORE);
        let mut beta = (prev + delta).min(INF_SCORE);
        loop {
            let score = self.negamax(board, tt, depth, alpha, beta, 0, true, true, Move::NONE);
            if self.aborted {
                return score;
            }
            if score <= alpha {
                if alpha <= -INF_SCORE {
                    return score;
                }
                alpha = (alpha - delta).max(-INF_SCORE);
            } else if score >= beta {
                if beta >= INF_SCORE {
                    return score;
                }
                beta = (beta + delta).min(INF_SCORE);
            } else {
                return score;
            }
            delta = (delta * 2).min(INF_SCORE);
        }
    }

    #[inline]
    fn should_stop_now(&mut self) -> bool {
        if self.aborted || self.stop.load(Ordering::Relaxed) {
            return true;
        }
        if self.max_nodes.is_some_and(|limit| self.nodes >= limit) {
            self.aborted = true;
            return true;
        }
        if (self.nodes & 2047) == 0 && self.time.hard_expired() {
            self.aborted = true;
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn negamax(
        &mut self,
        board: &mut Board,
        tt: &mut TranspositionTable,
        mut depth: u8,
        mut alpha: i32,
        mut beta: i32,
        ply: usize,
        allow_null: bool,
        is_pv: bool,
        excluded_move: Move,
    ) -> i32 {
        self.pv_len[ply] = ply;
        if ply > 0 && self.should_stop_now() {
            self.aborted = true;
            return 0;
        }
        self.nodes += 1;
        if ply as u8 > self.seldepth {
            self.seldepth = ply as u8;
        }

        let in_check = board.is_in_check();
        if ply > 0 {
            if let Some(draw_or_mate) = check_draw_or_mate_at_ply(board, ply, in_check) {
                return draw_or_mate;
            }
            alpha = alpha.max(-MATE_SCORE + ply as i32);
            beta = beta.min(MATE_SCORE - ply as i32 - 1);
            if alpha >= beta {
                return alpha;
            }
        }
        if ply >= MAX_PLY - 1 {
            return self.static_evaluate(board);
        }

        let mut tt_move = Move::NONE;
        let mut tt_hit = None;
        if self.features.use_tt && excluded_move.is_none() {
            self.stats.tt_probes += 1;
            if let Some(hit) = tt.probe(board.zobrist_key(), ply) {
                self.stats.tt_hits += 1;
                tt_move = hit.best_move;
                tt_hit = Some(hit);
                if ply > 0 && !is_pv && hit.depth >= depth {
                    let cutoff = match hit.bound {
                        Bound::Exact => true,
                        Bound::Lower => hit.score >= beta,
                        Bound::Upper => hit.score <= alpha,
                        Bound::None => false,
                    };
                    if cutoff {
                        self.stats.tt_cutoffs += 1;
                        return hit.score;
                    }
                }
            }
        }

        if self.features.use_iir
            && ply > 0
            && excluded_move.is_none()
            && depth >= 4
            && tt_move.is_none()
            && !in_check
        {
            depth -= 1;
        }

        if depth == 0 {
            return if self.features.use_quiescence {
                self.quiescence(board, tt, alpha, beta, ply, is_pv)
            } else {
                self.static_evaluate(board)
            };
        }

        let static_eval = if in_check {
            self.eval_stack[ply] = INF_SCORE;
            INF_SCORE
        } else if self.features.use_nmp_guard
            || (depth <= 8
                && (self.features.use_rfp
                    || self.features.use_lmr_table
                    || self.features.use_futility
                    || self.features.use_lmp))
        {
            let e = self.static_evaluate(board);
            self.eval_stack[ply] = e;
            e
        } else {
            self.eval_stack[ply] = INF_SCORE;
            INF_SCORE
        };

        let improving = if static_eval == INF_SCORE {
            false
        } else if ply >= 2 && self.eval_stack[ply - 2] != INF_SCORE {
            static_eval > self.eval_stack[ply - 2]
        } else if ply >= 4 && self.eval_stack[ply - 4] != INF_SCORE {
            static_eval > self.eval_stack[ply - 4]
        } else {
            false
        };

        if self.features.use_rfp
            && excluded_move.is_none()
            && !is_pv
            && !in_check
            && depth <= 6
            && beta.abs() < MATE_THRESHOLD
        {
            let margin = 85 * (depth as i32) - if improving { 40 } else { 0 };
            if static_eval - margin >= beta {
                return beta;
            }
        }

        let nmp_eval_ok = !self.features.use_nmp_guard
            || (static_eval != INF_SCORE
                && static_eval >= beta
                && tt_hit.is_none_or(|hit| {
                    !(hit.bound == Bound::Upper
                        && hit.score < beta
                        && hit.depth >= depth.saturating_sub(3))
                }));

        if self.features.use_null_move
            && excluded_move.is_none()
            && allow_null
            && !is_pv
            && depth >= 3
            && !in_check
            && nmp_eval_ok
            && has_non_pawn_material(board, board.side_to_move())
        {
            let base_r = if depth >= 6 { 3 } else { 2 };
            let extra_r = if self.features.use_nmp_guard && depth >= 6 {
                ((static_eval - beta) / 250).clamp(0, 2) as u8
            } else {
                0
            };
            let r = base_r + extra_r;
            self.last_move[ply] = Move::NONE;
            self.last_piece[ply] = None;
            board.make_null_move();
            let null_score = -self.negamax(
                board,
                tt,
                depth.saturating_sub(1 + r),
                -beta,
                -beta + 1,
                ply + 1,
                false,
                false,
                Move::NONE,
            );
            board.unmake_null_move();
            if self.aborted {
                return 0;
            }
            if null_score >= beta && null_score < MATE_THRESHOLD {
                let verify = self.features.use_nmp_guard
                    && (depth >= 12 || (board.raw_game_phase() <= 4 && depth >= 8));
                if !verify {
                    return beta;
                }
                let ver_score = self.negamax(
                    board,
                    tt,
                    depth.saturating_sub(1 + r),
                    beta - 1,
                    beta,
                    ply,
                    false,
                    false,
                    Move::NONE,
                );
                if self.aborted {
                    return 0;
                }
                if ver_score >= beta {
                    return beta;
                }
            }
        }

        let mut moves = MoveList::new();
        generate_legal(board, &mut moves);
        if moves.is_empty() {
            return if in_check {
                -MATE_SCORE + ply as i32
            } else {
                DRAW_SCORE
            };
        }

        let mut scores = [0i32; 256];
        self.order_setup(board, &moves, &mut scores, tt_move, ply);

        let orig_alpha = alpha;
        let mut best_move = moves[0];
        let mut best_score = -INF_SCORE;
        let base_ext = u8::from(self.features.use_check_ext && in_check && ply < MAX_PLY / 2);

        let can_futility_prune = self.features.use_futility
            && excluded_move.is_none()
            && !is_pv
            && !in_check
            && depth <= 6
            && alpha.abs() < MATE_THRESHOLD
            && static_eval != INF_SCORE;
        let futility_margin = 75 + 85 * (depth as i32) + if improving { 45 } else { 0 };

        let can_lmp =
            self.features.use_lmp && excluded_move.is_none() && !is_pv && !in_check && depth <= 4;
        let can_see_prune = self.features.use_see_pruning
            && excluded_move.is_none()
            && !is_pv
            && !in_check
            && depth <= 7;
        let lmp_base = 3 + (depth as usize) * (depth as usize);
        let lmp_limit = if improving {
            (lmp_base * 3) / 2
        } else {
            lmp_base
        };
        let mut quiets_tried = 0usize;
        let mut quiets_searched = [Move::NONE; 64];
        let mut quiets_searched_cnt = 0usize;

        for idx in 0..moves.len() {
            if self.features.use_ordering || tt_move.is_some() {
                pick_best_move(&mut moves, &mut scores, idx);
            }
            let mv = moves[idx];
            if mv == excluded_move {
                continue;
            }

            let mut move_ext = base_ext;
            if self.features.use_singular_ext
                && ply > 0
                && ply < MAX_PLY / 2
                && depth >= 7
                && mv == tt_move
                && excluded_move.is_none()
                && move_ext == 0
            {
                if let Some(hit) = tt_hit {
                    if hit.depth + 3 >= depth
                        && matches!(hit.bound, Bound::Lower | Bound::Exact)
                        && hit.score.abs() < MATE_THRESHOLD - 100
                    {
                        let s_beta = (hit.score - 2 * depth as i32).max(-MATE_THRESHOLD + 100);
                        let s_depth = (depth - 1) / 2;
                        let s_score = self.negamax(
                            board,
                            tt,
                            s_depth,
                            s_beta - 1,
                            s_beta,
                            ply,
                            false,
                            false,
                            mv,
                        );
                        if self.aborted {
                            return 0;
                        }
                        if s_score < s_beta {
                            move_ext = 1;
                        }
                    }
                }
            }
            let child_depth = depth - 1 + move_ext;

            let is_quiet = !mv.is_tactical();
            let moved_pc = board.piece_on(mv.from_sq());
            let push_rank = pawn_push_rel_rank(board, mv);
            let adv_pawn = self.features.use_adv_pawn_guard && push_rank.is_some_and(|r| r >= 5);
            let progress_push = self.features.use_progress_search
                && board.raw_game_phase() <= 10
                && push_rank.is_some_and(|r| r >= 5);
            if is_quiet {
                quiets_tried += 1;
            }
            let early_futility_or_lmp = is_quiet
                && idx > 0
                && !adv_pawn
                && mv != self.killers[ply][0]
                && mv != self.killers[ply][1]
                && best_score > -MATE_THRESHOLD
                && ((can_futility_prune && static_eval + futility_margin <= alpha)
                    || (can_lmp && quiets_tried > lmp_limit));
            let see_pruned = if can_see_prune
                && idx > 0
                && mv != tt_move
                && !adv_pawn
                && !mv.is_promotion()
                && !mv.is_castle()
                && mv != self.killers[ply][0]
                && mv != self.killers[ply][1]
                && best_score > -MATE_THRESHOLD
                && !early_futility_or_lmp
            {
                let already_see_nonneg =
                    !is_quiet && self.features.use_see_ordering && scores[idx] >= 0;
                if already_see_nonneg {
                    false
                } else {
                    let d = depth as i32;
                    let threshold = if is_quiet { -20 * d * d } else { -90 * d };
                    !see_ge(board, mv, threshold)
                }
            } else {
                false
            };
            board.make_move(mv);
            let gives_check = board.is_in_check();
            if idx > 0 && !gives_check && (early_futility_or_lmp || see_pruned) {
                board.unmake_move(mv);
                continue;
            }
            if is_quiet && quiets_searched_cnt < quiets_searched.len() {
                quiets_searched[quiets_searched_cnt] = mv;
                quiets_searched_cnt += 1;
            }
            self.last_move[ply] = mv;
            self.last_piece[ply] = moved_pc;
            let score = self.search_child(
                board,
                tt,
                mv,
                idx,
                depth,
                child_depth,
                alpha,
                beta,
                ply,
                is_pv,
                in_check,
                gives_check,
                improving,
                progress_push,
            );
            board.unmake_move(mv);
            if self.aborted {
                return 0;
            }

            if score > best_score {
                best_score = score;
                best_move = mv;
                if score > alpha {
                    alpha = score;
                    self.update_pv(ply, mv);
                    if alpha >= beta {
                        self.stats.beta_cutoffs += 1;
                        if idx == 0 {
                            self.stats.first_move_cutoffs += 1;
                        }
                        if self.features.use_ordering && !mv.is_tactical() {
                            self.record_killer(ply, mv);
                            let side = board.side_to_move();
                            self.record_quiet_cutoff(
                                side,
                                mv,
                                ply,
                                depth as i32,
                                &quiets_searched[..quiets_searched_cnt],
                            );
                            if self.features.use_countermove && ply >= 1 {
                                let prev = self.last_move[ply - 1];
                                if prev.is_some() {
                                    self.countermoves[side.index()][prev.from_sq().index()]
                                        [prev.to_sq().index()] = mv;
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }

        if self.features.use_tt && !self.aborted && excluded_move.is_none() {
            let (bound, stored_move) = if best_score <= orig_alpha {
                (Bound::Upper, Move::NONE)
            } else if best_score >= beta {
                (Bound::Lower, best_move)
            } else {
                (Bound::Exact, best_move)
            };
            tt.store(
                board.zobrist_key(),
                stored_move,
                best_score,
                depth,
                bound,
                ply,
            );
        }
        best_score
    }

    #[allow(clippy::too_many_arguments)]
    fn search_child(
        &mut self,
        board: &mut Board,
        tt: &mut TranspositionTable,
        mv: Move,
        idx: usize,
        depth: u8,
        child_depth: u8,
        alpha: i32,
        beta: i32,
        ply: usize,
        is_pv: bool,
        in_check: bool,
        gives_check: bool,
        improving: bool,
        progress_push: bool,
    ) -> i32 {
        if !self.features.use_pvs || idx == 0 {
            return -self.negamax(
                board,
                tt,
                child_depth,
                -beta,
                -alpha,
                ply + 1,
                true,
                is_pv && idx == 0,
                Move::NONE,
            );
        }
        let mut reduced = child_depth;
        if self.features.use_lmr && self.features.use_lmr_table {
            if depth >= 3 && idx >= 2 && !in_check && !mv.is_tactical() {
                let mut r = lmr_table()[(depth as usize).min(63)][idx.min(63)] as i32;
                if is_pv {
                    r -= 1;
                }
                if gives_check {
                    r -= 1;
                }
                if progress_push {
                    r -= 1;
                }
                if !improving {
                    r += 1;
                }
                if mv == self.killers[ply][0] || mv == self.killers[ply][1] {
                    r -= 1;
                }
                let mover_side = (!board.side_to_move()).index();
                let main_hist = self.history[mover_side][mv.from_sq().index()][mv.to_sq().index()];
                let hist = if self.features.use_history_plus {
                    main_hist + self.cont_history_score(mv.to_sq(), ply)
                } else {
                    main_hist
                };
                let div = if self.features.use_history_plus {
                    5_500
                } else {
                    4_500
                };
                r -= (hist / div).clamp(-1, 1);
                let max_red = child_depth.saturating_sub(1) as i32;
                let final_r = r.clamp(0, max_red) as u8;
                reduced = child_depth.saturating_sub(final_r);
            }
        } else if self.features.use_lmr
            && depth >= 3
            && idx >= 3
            && !in_check
            && !gives_check
            && !mv.is_tactical()
            && mv != self.killers[ply][0]
            && mv != self.killers[ply][1]
        {
            reduced = child_depth.saturating_sub(if idx >= 6 && depth >= 5 { 2 } else { 1 });
        }
        let mut score = -self.negamax(
            board,
            tt,
            reduced,
            -alpha - 1,
            -alpha,
            ply + 1,
            true,
            false,
            Move::NONE,
        );
        if !self.aborted && reduced < child_depth && score > alpha {
            score = -self.negamax(
                board,
                tt,
                child_depth,
                -alpha - 1,
                -alpha,
                ply + 1,
                true,
                false,
                Move::NONE,
            );
        }
        if !self.aborted && score > alpha && score < beta {
            score = -self.negamax(
                board,
                tt,
                child_depth,
                -beta,
                -alpha,
                ply + 1,
                true,
                is_pv,
                Move::NONE,
            );
        }
        score
    }

    fn quiescence(
        &mut self,
        board: &mut Board,
        tt: &mut TranspositionTable,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        is_pv: bool,
    ) -> i32 {
        if self.should_stop_now() {
            self.aborted = true;
            return 0;
        }
        self.nodes += 1;
        if ply as u8 > self.seldepth {
            self.seldepth = ply as u8;
        }

        let in_check = board.is_in_check();
        if let Some(draw_or_mate) = check_draw_or_mate_at_ply(board, ply, in_check) {
            return draw_or_mate;
        }
        if ply >= MAX_PLY - 1 {
            return self.static_evaluate(board);
        }

        let orig_alpha = alpha;
        let mut tt_move = Move::NONE;
        let use_q_tt = self.features.use_tt && self.features.use_qsearch_tt;
        if use_q_tt {
            self.stats.tt_probes += 1;
            if let Some(hit) = tt.probe(board.zobrist_key(), ply) {
                self.stats.tt_hits += 1;
                tt_move = hit.best_move;
                if !is_pv {
                    let cutoff = match hit.bound {
                        Bound::Exact => true,
                        Bound::Lower => hit.score >= beta,
                        Bound::Upper => hit.score <= alpha,
                        Bound::None => false,
                    };
                    if cutoff {
                        self.stats.tt_cutoffs += 1;
                        return hit.score;
                    }
                }
            }
        }

        let mut stand_pat = 0i32;
        let mut best_score = -INF_SCORE;
        if !in_check {
            stand_pat = self.static_evaluate(board);
            best_score = stand_pat;
            if stand_pat >= beta {
                return beta;
            }
            if stand_pat > alpha {
                alpha = stand_pat;
            }
            if self.features.use_qsearch_pruning {
                let promo_rank = if board.side_to_move() == Color::White {
                    RANKS[6]
                } else {
                    RANKS[1]
                };
                let big_delta = if (board.pieces(board.side_to_move(), PieceType::Pawn)
                    & promo_rank)
                    .is_not_empty()
                {
                    1_800
                } else {
                    1_100
                };
                if stand_pat + big_delta < alpha {
                    return alpha;
                }
            }
        }

        let mut moves = MoveList::new();
        if in_check {
            generate_legal(board, &mut moves);
            if moves.is_empty() {
                return -MATE_SCORE + ply as i32;
            }
        } else {
            generate_legal_tactical(board, &mut moves);
        }

        let mut scores = [0i32; 256];
        if self.features.use_ordering {
            self.score_moves(board, &moves, &mut scores, tt_move, ply);
        }

        let mut best_move = Move::NONE;
        for idx in 0..moves.len() {
            if self.features.use_ordering {
                pick_best_move(&mut moves, &mut scores, idx);
            }
            let mv = moves[idx];
            if self.features.use_qsearch_pruning && !in_check && !mv.is_promotion() {
                let cap_val = if mv.is_en_passant() {
                    PIECE_VALUES[PieceType::Pawn.index()]
                } else {
                    board
                        .piece_on(mv.to_sq())
                        .map_or(0, |p| PIECE_VALUES[p.piece_type().index()])
                };
                if stand_pat + cap_val + 200 <= alpha || !see_ge(board, mv, 0) {
                    continue;
                }
            }
            board.make_move(mv);
            let score = -self.quiescence(board, tt, -beta, -alpha, ply + 1, is_pv);
            board.unmake_move(mv);
            if self.aborted {
                return 0;
            }
            if score > best_score {
                best_score = score;
                best_move = mv;
            }
            if score >= beta {
                self.stats.beta_cutoffs += 1;
                if idx == 0 {
                    self.stats.first_move_cutoffs += 1;
                }
                if use_q_tt {
                    tt.store(board.zobrist_key(), mv, beta, 0, Bound::Lower, ply);
                }
                return beta;
            }
            if score > alpha {
                alpha = score;
            }
        }
        if use_q_tt && !self.aborted {
            let bound = if best_score > orig_alpha {
                Bound::Exact
            } else {
                Bound::Upper
            };
            tt.store(
                board.zobrist_key(),
                if best_score > orig_alpha {
                    best_move
                } else {
                    Move::NONE
                },
                alpha,
                0,
                bound,
                ply,
            );
        }
        alpha
    }

    fn order_setup(
        &self,
        board: &Board,
        moves: &MoveList,
        scores: &mut [i32; 256],
        tt_move: Move,
        ply: usize,
    ) {
        if self.features.use_ordering {
            self.score_moves(board, moves, scores, tt_move, ply);
        } else if tt_move.is_some() {
            for (i, &mv) in moves.iter().enumerate() {
                if mv == tt_move {
                    scores[i] = 1_000_000;
                    break;
                }
            }
        }
    }

    fn update_pv(&mut self, ply: usize, mv: Move) {
        self.pv_table[ply][ply] = mv;
        let next_len = self.pv_len[ply + 1].min(MAX_PLY);
        for i in (ply + 1)..next_len {
            self.pv_table[ply][i] = self.pv_table[ply + 1][i];
        }
        self.pv_len[ply] = next_len.max(ply + 1);
    }

    fn record_killer(&mut self, ply: usize, mv: Move) {
        if self.killers[ply][0] != mv {
            self.killers[ply][1] = self.killers[ply][0];
            self.killers[ply][0] = mv;
        }
    }

    #[inline]
    fn cont_key(piece: Piece, sq: Square) -> usize {
        piece.index() * 64 + sq.index()
    }

    #[inline]
    fn update_signed_history(entry: &mut i32, delta: i32, limit: i32) {
        let clamped = delta.clamp(-limit, limit);
        *entry += clamped - (*entry * clamped.abs()) / limit;
    }

    fn cont_history_score(&self, to: Square, ply: usize) -> i32 {
        let cur = to.index();
        let mut total = 0i32;
        for back in [1usize, 2usize] {
            if ply >= back {
                if let Some(prev_pc) = self.last_piece[ply - back] {
                    let prev_mv = self.last_move[ply - back];
                    if prev_mv.is_some() {
                        let pk = Self::cont_key(prev_pc, prev_mv.to_sq());
                        total += self.cont_history[pk * CONT_ROW + cur] as i32;
                    }
                }
            }
        }
        total
    }

    fn update_cont_history(&mut self, to: Square, ply: usize, delta: i32) {
        let cur = to.index();
        let clamped = delta.clamp(-MAX_CONT_HISTORY, MAX_CONT_HISTORY);
        for back in [1usize, 2usize] {
            if ply >= back {
                if let Some(prev_pc) = self.last_piece[ply - back] {
                    let prev_mv = self.last_move[ply - back];
                    if prev_mv.is_some() {
                        let pk = Self::cont_key(prev_pc, prev_mv.to_sq());
                        let slot = &mut self.cont_history[pk * CONT_ROW + cur];
                        let mut val = *slot as i32;
                        Self::update_signed_history(&mut val, clamped, MAX_CONT_HISTORY);
                        *slot = val as i16;
                    }
                }
            }
        }
    }

    fn record_quiet_cutoff(
        &mut self,
        side: Color,
        mv: Move,
        ply: usize,
        depth: i32,
        quiets_searched: &[Move],
    ) {
        let bonus = (depth * depth).min(400);
        Self::update_signed_history(
            &mut self.history[side.index()][mv.from_sq().index()][mv.to_sq().index()],
            bonus,
            MAX_HISTORY,
        );
        if self.features.use_history_plus {
            self.update_cont_history(mv.to_sq(), ply, bonus);
            for &qmv in quiets_searched {
                if qmv == mv {
                    continue;
                }
                Self::update_signed_history(
                    &mut self.history[side.index()][qmv.from_sq().index()][qmv.to_sq().index()],
                    -bonus,
                    MAX_HISTORY,
                );
                self.update_cont_history(qmv.to_sq(), ply, -bonus);
            }
        }
    }

    fn score_moves(
        &self,
        board: &Board,
        moves: &MoveList,
        scores: &mut [i32; 256],
        tt_move: Move,
        ply: usize,
    ) {
        let side = board.side_to_move().index();
        for (i, &mv) in moves.iter().enumerate() {
            if mv == tt_move {
                scores[i] = 1_000_000;
                continue;
            }

            if self.features.use_see_ordering && (mv.is_capture() || mv.is_promotion()) {
                let good_tactical = see_ge(board, mv, 0);
                let attacker_pt = board
                    .piece_on(mv.from_sq())
                    .map_or(PieceType::Pawn, |p| p.piece_type());
                let mut mvv_lva = 0i32;
                if mv.is_capture() {
                    let victim = if mv.is_en_passant() {
                        PieceType::Pawn
                    } else {
                        board
                            .piece_on(mv.to_sq())
                            .map_or(PieceType::Pawn, |p| p.piece_type())
                    };
                    mvv_lva +=
                        PIECE_VALUES[victim.index()] * 16 - PIECE_VALUES[attacker_pt.index()] / 100;
                }
                if let Some(promo) = mv.promotion_piece() {
                    mvv_lva += match promo {
                        PieceType::Queen => 9_000,
                        PieceType::Rook => 7_000,
                        PieceType::Bishop => 6_500,
                        PieceType::Knight => 6_200,
                        _ => 6_000,
                    };
                }
                scores[i] = if good_tactical {
                    100_000 + mvv_lva
                } else {
                    -100_000 + mvv_lva
                };
                continue;
            }

            let mut s = 0i32;
            if mv.is_capture() {
                let victim = if mv.is_en_passant() {
                    PieceType::Pawn
                } else {
                    board
                        .piece_on(mv.to_sq())
                        .map_or(PieceType::Pawn, |p| p.piece_type())
                };
                let attacker = board
                    .piece_on(mv.from_sq())
                    .map_or(PieceType::Pawn, |p| p.piece_type());
                s += 100_000 + PIECE_VALUES[victim.index()] * 16
                    - PIECE_VALUES[attacker.index()] / 100;
            }
            if let Some(promo) = mv.promotion_piece() {
                s += match promo {
                    PieceType::Queen => 90_000,
                    PieceType::Rook => 70_000,
                    PieceType::Bishop => 65_000,
                    PieceType::Knight => 62_000,
                    _ => 60_000,
                };
            } else if !mv.is_capture() {
                let counter = if self.features.use_countermove && ply >= 1 {
                    let prev = self.last_move[ply - 1];
                    if prev.is_some() {
                        self.countermoves[side][prev.from_sq().index()][prev.to_sq().index()]
                    } else {
                        Move::NONE
                    }
                } else {
                    Move::NONE
                };
                let cont_bonus = if self.features.use_history_plus {
                    self.cont_history_score(mv.to_sq(), ply)
                } else {
                    0
                };
                let progress_bonus = if self.features.use_progress_search
                    && board.raw_game_phase() <= 10
                    && pawn_push_rel_rank(board, mv).is_some_and(|r| r >= 5)
                {
                    1_500
                } else {
                    0
                };
                s = if mv == self.killers[ply][0] {
                    50_000
                } else if mv == self.killers[ply][1] {
                    40_000
                } else if counter.is_some() && mv == counter {
                    35_000
                } else {
                    self.history[side][mv.from_sq().index()][mv.to_sq().index()]
                        + cont_bonus
                        + progress_bonus
                };
            }
            scores[i] = s;
        }
    }
}

#[inline]
fn pawn_push_rel_rank(board: &Board, mv: Move) -> Option<u8> {
    let piece = board.piece_on(mv.from_sq())?;
    if piece.piece_type() != PieceType::Pawn {
        return None;
    }
    let rel_rank = match piece.color() {
        Color::White => mv.to_sq().rank(),
        Color::Black => 7 - mv.to_sq().rank(),
    };
    Some(rel_rank)
}

#[inline]
fn check_draw_or_mate_at_ply(board: &Board, ply: usize, in_check: bool) -> Option<i32> {
    if board.is_repetition_for_search(ply) || board.is_insufficient_material() {
        return Some(DRAW_SCORE);
    }
    if board.is_fifty_move_draw() {
        if in_check {
            let mut check_moves = MoveList::new();
            generate_legal(board, &mut check_moves);
            if check_moves.is_empty() {
                return Some(-MATE_SCORE + ply as i32);
            }
        }
        return Some(DRAW_SCORE);
    }
    None
}

#[inline]
fn pick_best_move(moves: &mut MoveList, scores: &mut [i32; 256], start: usize) {
    let mut best_idx = start;
    let mut best_score = scores[start];
    for (i, &s) in scores.iter().enumerate().take(moves.len()).skip(start + 1) {
        if s > best_score {
            best_score = s;
            best_idx = i;
        }
    }
    if best_idx != start {
        moves.swap(start, best_idx);
        scores.swap(start, best_idx);
    }
}

#[inline]
fn has_non_pawn_material(board: &Board, side: Color) -> bool {
    (board.pieces(side, PieceType::Knight)
        | board.pieces(side, PieceType::Bishop)
        | board.pieces(side, PieceType::Rook)
        | board.pieces(side, PieceType::Queen))
    .is_not_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_overhead_time_control_and_clamping() {
        for adaptive in [false, true] {
            let tc_default = TimeControl::build(
                &SearchLimits {
                    movetime_ms: Some(100),
                    ..Default::default()
                },
                Color::White,
                adaptive,
                1,
                24,
            );
            assert_eq!(
                tc_default.hard_limit,
                Some(Duration::from_millis(100 - DEFAULT_MOVE_OVERHEAD_MS))
            );

            let tc_zero = TimeControl::build(
                &SearchLimits {
                    movetime_ms: Some(100),
                    move_overhead_ms: Some(0),
                    ..Default::default()
                },
                Color::White,
                adaptive,
                1,
                24,
            );
            assert_eq!(tc_zero.hard_limit, Some(Duration::from_millis(100)));

            let tc_clamped = TimeControl::build(
                &SearchLimits {
                    wtime_ms: Some(2_000),
                    move_overhead_ms: Some(5_000),
                    ..Default::default()
                },
                Color::White,
                adaptive,
                1,
                24,
            );
            assert!(
                tc_clamped.hard_limit.unwrap()
                    <= Duration::from_millis(2_000 - MAX_MOVE_OVERHEAD_MS)
            );

            let tc_low = TimeControl::build(
                &SearchLimits {
                    btime_ms: Some(10),
                    move_overhead_ms: Some(30),
                    ..Default::default()
                },
                Color::Black,
                adaptive,
                1,
                24,
            );
            assert_eq!(tc_low.hard_limit, Some(Duration::from_millis(1)));
        }
    }

    #[test]
    fn adaptive_time_pacing_low_time_cap_and_only_move_exit() {
        crate::bitboard::init_tables();

        let limits_9s = SearchLimits {
            wtime_ms: Some(9_000),
            winc_ms: Some(100),
            move_overhead_ms: Some(30),
            ..Default::default()
        };
        let opening_tc = TimeControl::build(&limits_9s, Color::White, true, 1, 24);
        let mid_tc = TimeControl::build(&limits_9s, Color::White, true, 12, 16);
        let legacy_tc = TimeControl::build(&limits_9s, Color::White, false, 1, 24);
        assert!(
            opening_tc.soft_limit.unwrap() < legacy_tc.soft_limit.unwrap(),
            "opening adaptive soft budget should conserve clock vs legacy /25"
        );
        assert!(
            mid_tc.soft_limit.unwrap() > opening_tc.soft_limit.unwrap(),
            "middlegame budget should exceed opening budget at equal remaining time"
        );

        let low_limits = SearchLimits {
            wtime_ms: Some(120),
            winc_ms: Some(100),
            move_overhead_ms: Some(30),
            ..Default::default()
        };
        let low_tc = TimeControl::build(&low_limits, Color::White, true, 40, 6);
        let safe_rem = 120 - 30;
        assert!(
            low_tc.soft_limit.unwrap() <= Duration::from_millis(safe_rem / 6)
                && low_tc.hard_limit.unwrap() <= Duration::from_millis(safe_rem / 3),
            "adaptive panic limits must reserve low-time jitter buffer: soft={:?} hard={:?}",
            low_tc.soft_limit,
            low_tc.hard_limit
        );

        // Single legal move (Bf1 interposes against Re1+) exits after depth 1 on a clock TC.
        let mut only_move_board =
            Board::from_fen("6k1/5ppp/8/8/8/3B4/5PPP/4r1K1 w - - 0 1").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let mut searcher = Searcher::new(stop);
        let mut tt = TranspositionTable::new_mb(1);
        let res = searcher.search(
            &mut only_move_board,
            &mut tt,
            &SearchLimits {
                wtime_ms: Some(120_000),
                winc_ms: Some(100),
                ..Default::default()
            },
            |_| {},
        );
        assert_eq!(res.best_move.to_uci(), "d3f1");
        assert_eq!(res.depth, 1);
    }

    #[test]
    fn lmr_log_table_is_monotonic() {
        let t = lmr_table();
        assert_eq!(t[0][0], 0);
        assert!(t[6][10] >= t[3][3]);
        assert!(t[10][20] >= t[6][10]);
        assert!(t[8][12] >= 2);
    }

    #[test]
    fn excluded_move_does_not_probe_or_overwrite_tt() {
        crate::bitboard::init_tables();
        let mut board = Board::startpos();
        let mut tt = TranspositionTable::new_mb(1);
        let stop = Arc::new(AtomicBool::new(false));
        let mut searcher = Searcher::new(stop);

        let e2e4 = crate::movegen::parse_uci_move(&board, "e2e4").unwrap();
        tt.store(board.zobrist_key(), e2e4, 42, 8, Bound::Exact, 0);

        let score_excl = searcher.negamax(
            &mut board, &mut tt, 3, -INF_SCORE, INF_SCORE, 1, false, false, e2e4,
        );
        assert_ne!(score_excl, 42);
        let hit = tt
            .probe(board.zobrist_key(), 0)
            .expect("TT entry preserved");
        assert_eq!(hit.best_move, e2e4);
        assert_eq!(hit.score, 42);
        assert_eq!(hit.depth, 8);
        assert_eq!(hit.bound, Bound::Exact);
    }

    #[test]
    fn progress_search_prioritizes_advanced_pawn_pushes() {
        crate::bitboard::init_tables();
        let board = Board::from_fen("6k1/8/8/5P2/8/8/R5K1/8 w - - 0 1").unwrap();
        let mut moves = MoveList::new();
        generate_legal(&board, &mut moves);
        let push_idx = moves
            .iter()
            .position(|m| m.to_uci() == "f5f6")
            .expect("f5f6 legal");
        let rook_idx = moves
            .iter()
            .position(|m| m.to_uci() == "a2b2")
            .expect("a2b2 legal");

        let mut on_scores = [0i32; 256];
        let mut off_scores = [0i32; 256];
        let stop = Arc::new(AtomicBool::new(false));
        let on = Searcher::new(Arc::clone(&stop));
        let mut off = Searcher::new(stop);
        off.features.use_progress_search = false;

        on.score_moves(&board, &moves, &mut on_scores, Move::NONE, 0);
        off.score_moves(&board, &moves, &mut off_scores, Move::NONE, 0);
        assert!(on_scores[push_idx] > on_scores[rook_idx]);
        assert!(on_scores[push_idx] > off_scores[push_idx]);
    }

    #[test]
    fn history_plus_applies_malus_and_continuation_history() {
        crate::bitboard::init_tables();
        let board = Board::startpos();
        let prev_mv = crate::movegen::parse_uci_move(&board, "e2e4").unwrap();
        let mut after_e4 = board.clone();
        after_e4.make_move(prev_mv);
        let good_mv = crate::movegen::parse_uci_move(&after_e4, "e7e5").unwrap();
        let bad_mv = crate::movegen::parse_uci_move(&after_e4, "a7a6").unwrap();

        let stop = Arc::new(AtomicBool::new(false));
        let mut searcher = Searcher::new(stop);
        searcher.last_move[0] = prev_mv;
        searcher.last_piece[0] = Some(Piece::WhitePawn);

        searcher.record_quiet_cutoff(Color::Black, good_mv, 1, 6, &[bad_mv, good_mv]);

        let good_hist = searcher.history[Color::Black.index()][good_mv.from_sq().index()]
            [good_mv.to_sq().index()];
        let bad_hist = searcher.history[Color::Black.index()][bad_mv.from_sq().index()]
            [bad_mv.to_sq().index()];
        assert!(good_hist > 0);
        assert!(bad_hist < 0, "failed quiet must receive negative malus");
        assert!(
            searcher.cont_history_score(good_mv.to_sq(), 1) > 0,
            "cutoff move should populate positive 1-ply continuation history"
        );
        assert!(
            searcher.cont_history_score(bad_mv.to_sq(), 1) < 0,
            "failed quiet should receive negative 1-ply continuation history"
        );
    }

    #[test]
    fn see_pruning_reduces_low_depth_nodes_without_dropping_check_score() {
        crate::bitboard::init_tables();
        let mut board_on =
            Board::from_fen("rnbqkbnr/pp3ppp/2pp4/4p3/3PP3/2NQ1N2/PPP2PPP/R1B1KB1R w KQkq - 0 5")
                .expect("valid FEN");
        let mut board_off = board_on.clone();
        let mut tt_on = TranspositionTable::new_mb(1);
        let mut tt_off = TranspositionTable::new_mb(1);
        let stop = Arc::new(AtomicBool::new(false));
        let mut s_on = Searcher::new(Arc::clone(&stop));
        let mut s_off = Searcher::new(stop);
        s_off.features.use_see_pruning = false;

        let score_on = s_on.negamax(
            &mut board_on,
            &mut tt_on,
            3,
            -250,
            250,
            1,
            false,
            false,
            Move::NONE,
        );
        let score_off = s_off.negamax(
            &mut board_off,
            &mut tt_off,
            3,
            -250,
            250,
            1,
            false,
            false,
            Move::NONE,
        );
        assert!(
            s_on.nodes < s_off.nodes,
            "expected SeePruning to cut losing captures/quiets ({} vs {})",
            s_on.nodes,
            s_off.nodes
        );
        assert_eq!(score_on >= 250, score_off >= 250);
    }
}
