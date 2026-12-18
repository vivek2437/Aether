//! Alpha-beta / Principal Variation Search with iterative deepening, quiescence,
//! move ordering (TT, MVV-LVA, killers, history), time control, and optional pruning.
//!
//! Cancellation uses a shared `Arc<AtomicBool>` stop flag polled with `Ordering::Relaxed`
//! on node checks and updated with `Ordering::SeqCst`/`Release` from the UCI thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::board::Board;
use crate::chess_move::{Move, MoveList};
use crate::constants::{
    Color, PieceType, DRAW_SCORE, INF_SCORE, MATE_SCORE, MATE_THRESHOLD, MAX_PLY, PIECE_VALUES,
};
use crate::evaluation::evaluate;
use crate::movegen::{generate_legal, generate_legal_tactical};
use crate::transposition::{Bound, TranspositionTable};

const MAX_HISTORY: i32 = 16_384;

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
    pub infinite: bool,
}

/// Feature toggles enabling incremental benchmarking and ablation testing.
#[derive(Copy, Clone, Debug)]
pub struct SearchFeatures {
    pub use_tt: bool,
    pub use_quiescence: bool,
    pub use_ordering: bool,
    pub use_pvs: bool,
    pub use_null_move: bool,
    pub use_lmr: bool,
    pub use_aspiration: bool,
    pub use_check_ext: bool,
}

impl Default for SearchFeatures {
    fn default() -> Self { Self::all(true) }
}

impl SearchFeatures {
    const fn all(enabled: bool) -> Self {
        Self {
            use_tt: enabled, use_quiescence: enabled, use_ordering: enabled, use_pvs: enabled,
            use_null_move: enabled, use_lmr: enabled, use_aspiration: enabled, use_check_ext: enabled,
        }
    }
    /// Minimal pure alpha-beta baseline (fixed-depth / iterative deepening only).
    pub fn baseline() -> Self { Self::all(false) }
}

/// Per-iteration search telemetry emitted to the UCI info callback.
#[derive(Clone, Debug)]
pub struct IterationInfo {
    pub depth: u8, pub seldepth: u8, pub score: i32, pub nodes: u64,
    pub time_ms: u64, pub nps: u64, pub hashfull: u32, pub pv: Vec<Move>,
}

/// Final outcome returned when search terminates.
#[derive(Clone, Debug)]
pub struct SearchResult {
    pub best_move: Move, pub score: i32, pub depth: u8, pub seldepth: u8,
    pub nodes: u64, pub time_ms: u64, pub pv: Vec<Move>,
}

struct TimeControl {
    start: Instant,
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
}

impl TimeControl {
    fn from_limits(limits: &SearchLimits, side: Color) -> Self {
        let start = Instant::now();
        if limits.infinite {
            return Self { start, soft_limit: None, hard_limit: None };
        }
        if let Some(mt) = limits.movetime_ms {
            let hard = Duration::from_millis(mt.saturating_sub(15).max(1));
            return Self { start, soft_limit: Some(hard), hard_limit: Some(hard) };
        }
        let rem_opt = if side == Color::White { limits.wtime_ms } else { limits.btime_ms };
        if let Some(rem) = rem_opt {
            let inc = if side == Color::White { limits.winc_ms } else { limits.binc_ms }.unwrap_or(0);
            let base = if let Some(mtg) = limits.movestogo {
                rem / (mtg.max(1) as u64 + 1) + (inc * 3) / 4
            } else {
                rem / 25 + (inc * 3) / 4
            };
            let safe_cap = rem.saturating_sub(25).max(1);
            let soft_ms = if rem < 100 { (rem / 3).max(1) } else { base.min(safe_cap).max(1) };
            let hard_ms = if rem < 100 { soft_ms } else {
                (base * 3).min((rem * 2) / 3).min(safe_cap).max(soft_ms)
            };
            return Self {
                start,
                soft_limit: Some(Duration::from_millis(soft_ms)),
                hard_limit: Some(Duration::from_millis(hard_ms)),
            };
        }
        Self { start, soft_limit: None, hard_limit: None }
    }

    #[inline] fn hard_expired(&self) -> bool { self.hard_limit.is_some_and(|l| self.start.elapsed() >= l) }
    #[inline] fn soft_expired(&self) -> bool { self.soft_limit.is_some_and(|l| self.start.elapsed() >= l) }
    #[inline] fn elapsed_ms(&self) -> u64 { self.start.elapsed().as_millis() as u64 }
}

/// Stateful search engine holding killer tables, history heuristics, and triangular PV buffer.
pub struct Searcher {
    pub features: SearchFeatures,
    stop: Arc<AtomicBool>,
    nodes: u64,
    seldepth: u8,
    max_nodes: Option<u64>,
    time: TimeControl,
    aborted: bool,
    killers: [[Move; 2]; MAX_PLY],
    history: [[[i32; 64]; 64]; 2],
    pv_table: [[Move; MAX_PLY]; MAX_PLY],
    pv_len: [usize; MAX_PLY],
}

impl Searcher {
    /// Creates a new searcher wired to an `Arc<AtomicBool>` stop flag.
    pub fn new(stop: Arc<AtomicBool>) -> Self {
        Self {
            features: SearchFeatures::default(), stop, nodes: 0, seldepth: 0, max_nodes: None,
            time: TimeControl { start: Instant::now(), soft_limit: None, hard_limit: None },
            aborted: false, killers: [[Move::NONE; 2]; MAX_PLY],
            history: [[[0i32; 64]; 64]; 2], pv_table: [[Move::NONE; MAX_PLY]; MAX_PLY], pv_len: [0; MAX_PLY],
        }
    }

    /// Clears killer and history tables (called on `ucinewgame`).
    pub fn clear(&mut self) {
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        self.history = [[[0i32; 64]; 64]; 2];
    }

    fn prepare_search(&mut self, limits: &SearchLimits, side: Color, tt: &mut TranspositionTable) {
        self.nodes = 0;
        self.seldepth = 0;
        self.max_nodes = limits.max_nodes;
        self.time = TimeControl::from_limits(limits, side);
        self.aborted = false;
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        for color_tbl in &mut self.history {
            for from_tbl in color_tbl {
                for entry in from_tbl { *entry >>= 1; }
            }
        }
        if self.features.use_tt { tt.new_search(); }
    }

    /// Runs iterative deepening search on `board`, invoking `on_iter` after each completed depth.
    pub fn search<F>(&mut self, board: &mut Board, tt: &mut TranspositionTable, limits: &SearchLimits, mut on_iter: F) -> SearchResult
    where
        F: FnMut(&IterationInfo),
    {
        self.prepare_search(limits, board.side_to_move(), tt);

        let mut root_moves = MoveList::new();
        generate_legal(board, &mut root_moves);
        if root_moves.is_empty() {
            let score = if board.is_in_check() { -MATE_SCORE } else { DRAW_SCORE };
            return SearchResult {
                best_move: Move::NONE, score, depth: 0, seldepth: 0, nodes: 0, time_ms: 0, pv: Vec::new(),
            };
        }

        let target_depth = limits.max_depth.unwrap_or((MAX_PLY - 1) as u8).min((MAX_PLY - 1) as u8);
        let mut best_move = root_moves[0];
        let mut best_score: i32 = 0;
        let mut completed_depth = 0;
        let mut best_pv = vec![best_move];

        for depth in 1..=target_depth {
            if depth > 1 && (self.time.soft_expired() || self.should_stop_now()) { break; }
            self.seldepth = 0;
            let score = if self.features.use_aspiration && depth >= 4 && best_score.abs() < MATE_THRESHOLD - 100 {
                self.aspiration_search(board, tt, depth, best_score)
            } else {
                self.negamax(board, tt, depth, -INF_SCORE, INF_SCORE, 0, true, true)
            };
            if self.aborted { break; }

            completed_depth = depth;
            best_score = score;
            if self.pv_len[0] > 0 {
                best_pv = self.pv_table[0][..self.pv_len[0]].to_vec();
                best_move = best_pv[0];
            }

            let time_ms = self.time.elapsed_ms();
            let nps = (self.nodes * 1000).checked_div(time_ms).unwrap_or(self.nodes * 1000);
            on_iter(&IterationInfo {
                depth, seldepth: self.seldepth.max(depth), score: best_score, nodes: self.nodes,
                time_ms, nps, hashfull: if self.features.use_tt { tt.hashfull() } else { 0 },
                pv: best_pv.clone(),
            });

            if limits.max_depth.is_none() && !limits.infinite && limits.movetime_ms.is_none()
                && best_score.abs() >= MATE_SCORE - depth as i32
            {
                break;
            }
        }

        SearchResult {
            best_move, score: best_score, depth: completed_depth,
            seldepth: self.seldepth.max(completed_depth), nodes: self.nodes,
            time_ms: self.time.elapsed_ms(), pv: best_pv,
        }
    }

    fn aspiration_search(&mut self, board: &mut Board, tt: &mut TranspositionTable, depth: u8, prev: i32) -> i32 {
        let mut delta = 35;
        let mut alpha = (prev - delta).max(-INF_SCORE);
        let mut beta = (prev + delta).min(INF_SCORE);
        loop {
            let score = self.negamax(board, tt, depth, alpha, beta, 0, true, true);
            if self.aborted { return score; }
            if score <= alpha {
                if alpha <= -INF_SCORE { return score; }
                alpha = (alpha - delta).max(-INF_SCORE);
            } else if score >= beta {
                if beta >= INF_SCORE { return score; }
                beta = (beta + delta).min(INF_SCORE);
            } else {
                return score;
            }
            delta = (delta * 2).min(INF_SCORE);
        }
    }

    #[inline]
    fn should_stop_now(&mut self) -> bool {
        if self.stop.load(Ordering::Relaxed) { return true; }
        if self.max_nodes.is_some_and(|limit| self.nodes >= limit) { return true; }
        if (self.nodes & 2047) == 0 && self.time.hard_expired() {
            self.stop.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn negamax(
        &mut self, board: &mut Board, tt: &mut TranspositionTable,
        depth: u8, mut alpha: i32, mut beta: i32, ply: usize, allow_null: bool, is_pv: bool,
    ) -> i32 {
        self.pv_len[ply] = ply;
        if ply > 0 && self.should_stop_now() {
            self.aborted = true;
            return 0;
        }
        self.nodes += 1;
        if ply as u8 > self.seldepth { self.seldepth = ply as u8; }

        let in_check = board.is_in_check();
        if ply > 0 {
            if let Some(draw_or_mate) = check_draw_or_mate_at_ply(board, ply, in_check) {
                return draw_or_mate;
            }
            alpha = alpha.max(-MATE_SCORE + ply as i32);
            beta = beta.min(MATE_SCORE - ply as i32 - 1);
            if alpha >= beta { return alpha; }
        }
        if ply >= MAX_PLY - 1 { return evaluate(board); }

        let mut tt_move = Move::NONE;
        if self.features.use_tt {
            if let Some(hit) = tt.probe(board.zobrist_key(), ply) {
                tt_move = hit.best_move;
                if ply > 0 && !is_pv && hit.depth >= depth {
                    let cutoff = match hit.bound {
                        Bound::Exact => true,
                        Bound::Lower => hit.score >= beta,
                        Bound::Upper => hit.score <= alpha,
                        Bound::None => false,
                    };
                    if cutoff { return hit.score; }
                }
            }
        }

        if depth == 0 {
            return if self.features.use_quiescence {
                self.quiescence(board, alpha, beta, ply)
            } else {
                evaluate(board)
            };
        }

        if self.features.use_null_move && allow_null && !is_pv && depth >= 3 && !in_check
            && has_non_pawn_material(board, board.side_to_move())
        {
            let r = if depth >= 6 { 3 } else { 2 };
            board.make_null_move();
            let null_score = -self.negamax(board, tt, depth.saturating_sub(1 + r), -beta, -beta + 1, ply + 1, false, false);
            board.unmake_null_move();
            if self.aborted { return 0; }
            if null_score >= beta && null_score < MATE_THRESHOLD { return beta; }
        }

        let mut moves = MoveList::new();
        generate_legal(board, &mut moves);
        if moves.is_empty() {
            return if in_check { -MATE_SCORE + ply as i32 } else { DRAW_SCORE };
        }

        let mut scores = [0i32; 256];
        self.order_setup(board, &moves, &mut scores, tt_move, ply);

        let orig_alpha = alpha;
        let mut best_move = moves[0];
        let mut best_score = -INF_SCORE;
        let ext = u8::from(self.features.use_check_ext && in_check && ply < MAX_PLY / 2);
        let child_depth = depth - 1 + ext;

        for idx in 0..moves.len() {
            if self.features.use_ordering || tt_move.is_some() {
                pick_best_move(&mut moves, &mut scores, idx);
            }
            let mv = moves[idx];
            board.make_move(mv);
            let gives_check = board.is_in_check();
            let score = self.search_child(board, tt, mv, idx, depth, child_depth, alpha, beta, ply, is_pv, in_check, gives_check);
            board.unmake_move(mv);
            if self.aborted { return 0; }

            if score > best_score {
                best_score = score;
                best_move = mv;
                if score > alpha {
                    alpha = score;
                    self.update_pv(ply, mv);
                    if alpha >= beta {
                        if self.features.use_ordering && !mv.is_tactical() {
                            self.record_killer(ply, mv);
                            self.record_history(board.side_to_move(), mv, depth as i32);
                        }
                        break;
                    }
                }
            }
        }

        if self.features.use_tt && !self.aborted {
            let (bound, stored_move) = if best_score <= orig_alpha {
                (Bound::Upper, Move::NONE)
            } else if best_score >= beta {
                (Bound::Lower, best_move)
            } else {
                (Bound::Exact, best_move)
            };
            tt.store(board.zobrist_key(), stored_move, best_score, depth, bound, ply);
        }
        best_score
    }

    #[allow(clippy::too_many_arguments)]
    fn search_child(
        &mut self, board: &mut Board, tt: &mut TranspositionTable, mv: Move, idx: usize,
        depth: u8, child_depth: u8, alpha: i32, beta: i32, ply: usize, is_pv: bool, in_check: bool, gives_check: bool,
    ) -> i32 {
        if !self.features.use_pvs || idx == 0 {
            return -self.negamax(board, tt, child_depth, -beta, -alpha, ply + 1, true, is_pv && idx == 0);
        }
        let mut reduced = child_depth;
        if self.features.use_lmr && depth >= 3 && idx >= 3 && !in_check && !gives_check
            && !mv.is_tactical() && mv != self.killers[ply][0] && mv != self.killers[ply][1]
        {
            reduced = child_depth.saturating_sub(if idx >= 6 && depth >= 5 { 2 } else { 1 });
        }
        let mut score = -self.negamax(board, tt, reduced, -alpha - 1, -alpha, ply + 1, true, false);
        if !self.aborted && reduced < child_depth && score > alpha {
            score = -self.negamax(board, tt, child_depth, -alpha - 1, -alpha, ply + 1, true, false);
        }
        if !self.aborted && score > alpha && score < beta {
            score = -self.negamax(board, tt, child_depth, -beta, -alpha, ply + 1, true, is_pv);
        }
        score
    }

    fn quiescence(&mut self, board: &mut Board, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        if self.should_stop_now() {
            self.aborted = true;
            return 0;
        }
        self.nodes += 1;
        if ply as u8 > self.seldepth { self.seldepth = ply as u8; }

        let in_check = board.is_in_check();
        if let Some(draw_or_mate) = check_draw_or_mate_at_ply(board, ply, in_check) {
            return draw_or_mate;
        }
        if ply >= MAX_PLY - 1 { return evaluate(board); }

        if !in_check {
            let stand_pat = evaluate(board);
            if stand_pat >= beta { return beta; }
            if stand_pat > alpha { alpha = stand_pat; }
        }

        let mut moves = MoveList::new();
        if in_check {
            generate_legal(board, &mut moves);
            if moves.is_empty() { return -MATE_SCORE + ply as i32; }
        } else {
            generate_legal_tactical(board, &mut moves);
        }

        let mut scores = [0i32; 256];
        if self.features.use_ordering {
            self.score_moves(board, &moves, &mut scores, Move::NONE, ply);
        }

        for idx in 0..moves.len() {
            if self.features.use_ordering { pick_best_move(&mut moves, &mut scores, idx); }
            let mv = moves[idx];
            board.make_move(mv);
            let score = -self.quiescence(board, -beta, -alpha, ply + 1);
            board.unmake_move(mv);
            if self.aborted { return 0; }
            if score >= beta { return beta; }
            if score > alpha { alpha = score; }
        }
        alpha
    }

    fn order_setup(&self, board: &Board, moves: &MoveList, scores: &mut [i32; 256], tt_move: Move, ply: usize) {
        if self.features.use_ordering {
            self.score_moves(board, moves, scores, tt_move, ply);
        } else if tt_move.is_some() {
            for (i, &mv) in moves.iter().enumerate() {
                if mv == tt_move { scores[i] = 1_000_000; break; }
            }
        }
    }

    fn update_pv(&mut self, ply: usize, mv: Move) {
        self.pv_table[ply][ply] = mv;
        let next_len = self.pv_len[ply + 1].min(MAX_PLY);
        for i in (ply + 1)..next_len { self.pv_table[ply][i] = self.pv_table[ply + 1][i]; }
        self.pv_len[ply] = next_len.max(ply + 1);
    }

    fn record_killer(&mut self, ply: usize, mv: Move) {
        if self.killers[ply][0] != mv {
            self.killers[ply][1] = self.killers[ply][0];
            self.killers[ply][0] = mv;
        }
    }

    fn record_history(&mut self, side: Color, mv: Move, depth: i32) {
        let bonus = (depth * depth).min(400);
        let entry = &mut self.history[side.index()][mv.from_sq().index()][mv.to_sq().index()];
        *entry += bonus - (*entry * bonus) / MAX_HISTORY;
    }

    fn score_moves(&self, board: &Board, moves: &MoveList, scores: &mut [i32; 256], tt_move: Move, ply: usize) {
        let side = board.side_to_move().index();
        for (i, &mv) in moves.iter().enumerate() {
            if mv == tt_move { scores[i] = 1_000_000; continue; }
            let mut s = 0i32;
            if mv.is_capture() {
                let victim = if mv.is_en_passant() {
                    PieceType::Pawn
                } else {
                    board.piece_on(mv.to_sq()).map_or(PieceType::Pawn, |p| p.piece_type())
                };
                let attacker = board.piece_on(mv.from_sq()).map_or(PieceType::Pawn, |p| p.piece_type());
                s += 100_000 + PIECE_VALUES[victim.index()] * 16 - PIECE_VALUES[attacker.index()] / 100;
            }
            if let Some(promo) = mv.promotion_piece() {
                s += match promo {
                    PieceType::Queen => 90_000, PieceType::Rook => 70_000,
                    PieceType::Bishop => 65_000, PieceType::Knight => 62_000, _ => 60_000,
                };
            } else if !mv.is_capture() {
                s = if mv == self.killers[ply][0] { 50_000 }
                    else if mv == self.killers[ply][1] { 40_000 }
                    else { self.history[side][mv.from_sq().index()][mv.to_sq().index()] };
            }
            scores[i] = s;
        }
    }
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
            if check_moves.is_empty() { return Some(-MATE_SCORE + ply as i32); }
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
        if s > best_score { best_score = s; best_idx = i; }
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
