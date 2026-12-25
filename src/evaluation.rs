//! Tapered static evaluation (midgame/endgame interpolation, pawn structure,
//! passed pawns, bishop pair, mobility, king safety, center control, piece activity).

use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use crate::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, rook_attacks, Bitboard, FILES,
    FILE_C, FILE_D, FILE_E, FILE_F, LIGHT_SQUARES, RANKS, RANK_4, RANK_5,
};
use crate::board::Board;
use crate::constants::{squares, Color, PieceType, Square};

/// Midgame and endgame packed evaluation pair (`Copy` value type passed by register).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
pub(crate) struct Score {
    pub(crate) mg: i32,
    pub(crate) eg: i32,
}

impl Score {
    pub(crate) const ZERO: Score = Score { mg: 0, eg: 0 };
    #[inline]
    pub(crate) const fn new(mg: i32, eg: i32) -> Self {
        Self { mg, eg }
    }
}

impl Add for Score {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.mg + rhs.mg, self.eg + rhs.eg)
    }
}
impl AddAssign for Score {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.mg += rhs.mg;
        self.eg += rhs.eg;
    }
}
impl Sub for Score {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.mg - rhs.mg, self.eg - rhs.eg)
    }
}
impl SubAssign for Score {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.mg -= rhs.mg;
        self.eg -= rhs.eg;
    }
}
impl Neg for Score {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.mg, -self.eg)
    }
}

/// Evaluation feature toggles for incremental Stage 5 ablation testing.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct EvalConfig {
    pub use_connected_pawns: bool,
    pub use_eg_king_activity: bool,
    pub use_endgame_scaling: bool,
    pub use_conversion_terms: bool,
    pub use_eval_scale_v2: bool,
    pub use_eval_v2: bool,
}

impl Default for EvalConfig {
    fn default() -> Self {
        Self {
            use_connected_pawns: true,
            use_eg_king_activity: true,
            use_endgame_scaling: true,
            use_conversion_terms: true,
            use_eval_scale_v2: true,
            use_eval_v2: true,
        }
    }
}

/// Abstract static evaluation boundary allowing future NNUE evaluators to plug into search cleanly.
pub trait Evaluator {
    /// Evaluates `board` in centipawns from the side-to-move's perspective.
    fn evaluate(&self, board: &Board) -> i32;
}

/// Classical tapered midgame/endgame hand-crafted evaluation.
#[derive(Copy, Clone, Debug, Default)]
pub struct ClassicalEvaluator {
    pub config: EvalConfig,
}

impl Evaluator for ClassicalEvaluator {
    fn evaluate(&self, board: &Board) -> i32 {
        evaluate_with_config(board, &self.config)
    }
}

const PAWN_TABLE_ENTRIES: usize = 8192; // 8,192 * 32B = 256 KB

#[derive(Copy, Clone, Debug, Default)]
struct PawnEntry {
    key: u64,
    passed: [u64; 2],
    mg: i16,
    eg: i16,
    flags: u8,
    _pad: [u8; 3],
}

/// Fixed-size hash cache storing pure pawn-structure scores and passed-pawn bitboards.
#[derive(Clone, Debug)]
pub struct PawnTable {
    entries: Vec<PawnEntry>,
}

impl Default for PawnTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PawnTable {
    /// Creates an empty 256 KB pawn hash table.
    pub fn new() -> Self {
        Self {
            entries: vec![PawnEntry::default(); PAWN_TABLE_ENTRIES],
        }
    }

    /// Clears all cached pawn entries.
    pub fn clear(&mut self) {
        self.entries.fill(PawnEntry::default());
    }

    #[inline]
    fn probe_or_compute(
        &mut self,
        board: &Board,
        use_connected: bool,
        use_eval_v2: bool,
    ) -> (Score, [Bitboard; 2]) {
        let white_pawns = board.pieces(Color::White, PieceType::Pawn);
        let black_pawns = board.pieces(Color::Black, PieceType::Pawn);
        if white_pawns.is_empty() && black_pawns.is_empty() {
            return (Score::ZERO, [Bitboard::EMPTY; 2]);
        }

        let key = board.pawn_key();
        let req_flag = 1u8 | (u8::from(use_connected) << 1) | (u8::from(use_eval_v2) << 2);
        let idx = (key as usize) & (PAWN_TABLE_ENTRIES - 1);
        let slot = &self.entries[idx];
        if slot.flags == req_flag && slot.key == key {
            return (
                Score::new(slot.mg as i32, slot.eg as i32),
                [Bitboard(slot.passed[0]), Bitboard(slot.passed[1])],
            );
        }

        let (score, passed) = if use_eval_v2 {
            crate::eval_v2::evaluate_v2_pawn_structure(white_pawns, black_pawns, use_connected)
        } else {
            evaluate_pawn_structure_both(white_pawns, black_pawns, use_connected)
        };
        if let (Ok(mg), Ok(eg)) = (i16::try_from(score.mg), i16::try_from(score.eg)) {
            self.entries[idx] = PawnEntry {
                key,
                passed: [passed[0].0, passed[1].0],
                mg,
                eg,
                flags: req_flag,
                _pad: [0; 3],
            };
        }
        (score, passed)
    }
}

pub(crate) const TOTAL_PHASE: i32 = 24;
pub(crate) const PHASE_WEIGHTS: [i32; 6] = [0, 1, 1, 2, 4, 0];

const MG_VALUES: [i32; 6] = [100, 320, 330, 500, 900, 0];
const EG_VALUES: [i32; 6] = [120, 310, 330, 520, 950, 0];

pub(crate) const CORE_CENTER: Bitboard = Bitboard((FILE_D.0 | FILE_E.0) & (RANK_4.0 | RANK_5.0));
pub(crate) const CENTRAL_FILES: Bitboard = Bitboard(FILE_C.0 | FILE_D.0 | FILE_E.0 | FILE_F.0);
const QUEENSIDE_FILES: Bitboard = Bitboard(FILES[0].0 | FILES[1].0 | FILES[2].0 | FILES[3].0);
const KINGSIDE_FILES: Bitboard = Bitboard(FILES[4].0 | FILES[5].0 | FILES[6].0 | FILES[7].0);

pub(crate) const ADJACENT_FILES: [Bitboard; 8] = [
    FILES[1],
    Bitboard(FILES[0].0 | FILES[2].0),
    Bitboard(FILES[1].0 | FILES[3].0),
    Bitboard(FILES[2].0 | FILES[4].0),
    Bitboard(FILES[3].0 | FILES[5].0),
    Bitboard(FILES[4].0 | FILES[6].0),
    Bitboard(FILES[5].0 | FILES[7].0),
    FILES[6],
];

pub(crate) const PASSED_BONUS_MG: [i32; 8] = [0, 5, 10, 20, 35, 60, 100, 0];
pub(crate) const PASSED_BONUS_EG: [i32; 8] = [0, 10, 20, 40, 70, 115, 175, 0];
pub(crate) const CONNECTED_BONUS_MG: [i32; 8] = [0, 4, 6, 8, 14, 24, 36, 0];
pub(crate) const CONNECTED_BONUS_EG: [i32; 8] = [0, 4, 6, 10, 18, 30, 45, 0];

#[rustfmt::skip]
pub(crate) const PAWN_MG_PST: [i32; 64] = [
     0,   0,   0,   0,   0,   0,   0,   0,
    50,  50,  50,  50,  50,  50,  50,  50,
    10,  10,  20,  30,  30,  20,  10,  10,
     5,   5,  10,  25,  25,  10,   5,   5,
     0,   0,   0,  20,  20,   0,   0,   0,
     5,  -5, -10,   0,   0, -10,  -5,   5,
     5,  10,  10, -20, -20,  10,  10,   5,
     0,   0,   0,   0,   0,   0,   0,   0,
];

#[rustfmt::skip]
pub(crate) const PAWN_EG_PST: [i32; 64] = [
     0,   0,   0,   0,   0,   0,   0,   0,
    80,  80,  80,  80,  80,  80,  80,  80,
    50,  50,  50,  50,  50,  50,  50,  50,
    30,  30,  30,  30,  30,  30,  30,  30,
    15,  15,  15,  15,  15,  15,  15,  15,
     5,   5,   5,   5,   5,   5,   5,   5,
     0,   0,   0,   0,   0,   0,   0,   0,
     0,   0,   0,   0,   0,   0,   0,   0,
];

#[rustfmt::skip]
pub(crate) const KNIGHT_PST: [i32; 64] = [
    -50, -40, -30, -30, -30, -30, -40, -50,
    -40, -20,   0,   0,   0,   0, -20, -40,
    -30,   0,  10,  15,  15,  10,   0, -30,
    -30,   5,  15,  20,  20,  15,   5, -30,
    -30,   0,  15,  20,  20,  15,   0, -30,
    -30,   5,  10,  15,  15,  10,   5, -30,
    -40, -20,   0,   5,   5,   0, -20, -40,
    -50, -40, -30, -30, -30, -30, -40, -50,
];

#[rustfmt::skip]
pub(crate) const BISHOP_PST: [i32; 64] = [
    -20, -10, -10, -10, -10, -10, -10, -20,
    -10,   0,   0,   0,   0,   0,   0, -10,
    -10,   0,   5,  10,  10,   5,   0, -10,
    -10,   5,   5,  10,  10,   5,   5, -10,
    -10,   0,  10,  10,  10,  10,   0, -10,
    -10,  10,  10,  10,  10,  10,  10, -10,
    -10,   5,   0,   0,   0,   0,   5, -10,
    -20, -10, -10, -10, -10, -10, -10, -20,
];

#[rustfmt::skip]
pub(crate) const ROOK_PST: [i32; 64] = [
     0,   0,   0,   0,   0,   0,   0,   0,
     5,  10,  10,  10,  10,  10,  10,   5,
    -5,   0,   0,   0,   0,   0,   0,  -5,
    -5,   0,   0,   0,   0,   0,   0,  -5,
    -5,   0,   0,   0,   0,   0,   0,  -5,
    -5,   0,   0,   0,   0,   0,   0,  -5,
    -5,   0,   0,   0,   0,   0,   0,  -5,
     0,   0,   0,   5,   5,   0,   0,   0,
];

#[rustfmt::skip]
pub(crate) const QUEEN_PST: [i32; 64] = [
    -20, -10, -10,  -5,  -5, -10, -10, -20,
    -10,   0,   0,   0,   0,   0,   0, -10,
    -10,   0,   5,   5,   5,   5,   0, -10,
     -5,   0,   5,   5,   5,   5,   0,  -5,
      0,   0,   5,   5,   5,   5,   0,  -5,
    -10,   5,   5,   5,   5,   5,   0, -10,
    -10,   0,   5,   0,   0,   0,   0, -10,
    -20, -10, -10,  -5,  -5, -10, -10, -20,
];

#[rustfmt::skip]
pub(crate) const KING_MG_PST: [i32; 64] = [
    -30, -40, -40, -50, -50, -40, -40, -30,
    -30, -40, -40, -50, -50, -40, -40, -30,
    -30, -40, -40, -50, -50, -40, -40, -30,
    -30, -40, -40, -50, -50, -40, -40, -30,
    -20, -30, -30, -40, -40, -30, -30, -20,
    -10, -20, -20, -20, -20, -20, -20, -10,
     20,  20,   0,   0,   0,   0,  20,  20,
     20,  30,  10,   0,   0,  10,  30,  20,
];

#[rustfmt::skip]
pub(crate) const KING_EG_PST: [i32; 64] = [
    -50, -40, -30, -20, -20, -30, -40, -50,
    -30, -20, -10,   0,   0, -10, -20, -30,
    -30, -10,  20,  30,  30,  20, -10, -30,
    -30, -10,  30,  40,  40,  30, -10, -30,
    -30, -10,  30,  40,  40,  30, -10, -30,
    -30, -10,  20,  30,  30,  20, -10, -30,
    -30, -30,   0,   0,   0,   0, -30, -30,
    -50, -30, -30, -30, -30, -30, -30, -50,
];

const RANKS_AHEAD: [[Bitboard; 8]; 2] = {
    let mut table = [[Bitboard::EMPTY; 8]; 2];
    let mut r = 0usize;
    while r < 8 {
        let mut w_mask = 0u64;
        let mut up = r + 1;
        while up < 8 {
            w_mask |= RANKS[up].0;
            up += 1;
        }
        table[0][r] = Bitboard(w_mask);

        let mut b_mask = 0u64;
        let mut dn = 0usize;
        while dn < r {
            b_mask |= RANKS[dn].0;
            dn += 1;
        }
        table[1][r] = Bitboard(b_mask);
        r += 1;
    }
    table
};

const RANKS_BEHIND_EQ: [[Bitboard; 8]; 2] = {
    let mut table = [[Bitboard::EMPTY; 8]; 2];
    let mut r = 0usize;
    while r < 8 {
        let mut w_mask = 0u64;
        let mut dn = 0usize;
        while dn <= r {
            w_mask |= RANKS[dn].0;
            dn += 1;
        }
        table[0][r] = Bitboard(w_mask);

        let mut b_mask = 0u64;
        let mut up = r;
        while up < 8 {
            b_mask |= RANKS[up].0;
            up += 1;
        }
        table[1][r] = Bitboard(b_mask);
        r += 1;
    }
    table
};

/// Precomputed Stage 3A legacy PSQT table kept for exact EvalV2=false ablation comparisons.
const LEGACY_PSQT: [[[Score; 64]; 6]; 2] = {
    let mut table = [[[Score::ZERO; 64]; 6]; 2];
    let mut c = 0usize;
    while c < 2 {
        let mut pt = 0usize;
        while pt < 6 {
            let mat_mg = MG_VALUES[pt];
            let mat_eg = EG_VALUES[pt];
            let mut sq = 0usize;
            while sq < 64 {
                let idx = if c == 0 { sq ^ 56 } else { sq };
                let (pst_mg, pst_eg) = match pt {
                    0 => (PAWN_MG_PST[idx], PAWN_EG_PST[idx]),
                    1 => (KNIGHT_PST[idx], KNIGHT_PST[idx]),
                    2 => (BISHOP_PST[idx], BISHOP_PST[idx]),
                    3 => (ROOK_PST[idx], ROOK_PST[idx]),
                    4 => (QUEEN_PST[idx], QUEEN_PST[idx]),
                    _ => (KING_MG_PST[idx], KING_EG_PST[idx]),
                };
                table[c][pt][sq] = Score::new(mat_mg + pst_mg, mat_eg + pst_eg);
                sq += 1;
            }
            pt += 1;
        }
        c += 1;
    }
    table
};

/// Precomputed combined Texel-tuned material + PST table indexed by `[color][piece_type][square]`.
pub(crate) const PSQT: [[[Score; 64]; 6]; 2] = {
    use crate::eval_v2::{TUNED_EG, TUNED_MG};
    let mut table = [[[Score::ZERO; 64]; 6]; 2];
    let mut c = 0usize;
    while c < 2 {
        let mut pt = 0usize;
        while pt < 6 {
            let mat_mg = if pt < 5 { TUNED_MG[pt] } else { 0 };
            let mat_eg = if pt < 5 { TUNED_EG[pt] } else { 0 };
            let mut sq = 0usize;
            while sq < 64 {
                let rank = sq / 8;
                let file = sq % 8;
                let rel_r = if c == 0 { rank } else { 7 - rank };
                let hf = if file < 4 { file } else { 7 - file };
                let (pst_mg, pst_eg) = match pt {
                    0 => {
                        if rel_r >= 1 && rel_r <= 6 {
                            let idx = 5 + (rel_r - 1) * 4 + hf;
                            (TUNED_MG[idx], TUNED_EG[idx])
                        } else {
                            (0, 0)
                        }
                    }
                    1 => {
                        let idx = 29 + rel_r * 4 + hf;
                        (TUNED_MG[idx], TUNED_EG[idx])
                    }
                    2 => {
                        let idx = 61 + rel_r * 4 + hf;
                        (TUNED_MG[idx], TUNED_EG[idx])
                    }
                    3 => {
                        let idx = 93 + rel_r * 4 + hf;
                        (TUNED_MG[idx], TUNED_EG[idx])
                    }
                    4 => {
                        let idx = 125 + rel_r * 4 + hf;
                        (TUNED_MG[idx], TUNED_EG[idx])
                    }
                    _ => {
                        let idx = 157 + rel_r * 4 + hf;
                        (TUNED_MG[idx], TUNED_EG[idx])
                    }
                };
                table[c][pt][sq] = Score::new(mat_mg + pst_mg, mat_eg + pst_eg);
                sq += 1;
            }
            pt += 1;
        }
        c += 1;
    }
    table
};

fn legacy_psqt_delta(board: &Board) -> Score {
    let mut delta = Score::ZERO;
    for color in Color::ALL {
        let sign = if color == Color::White { 1 } else { -1 };
        let ci = color.index();
        for pt in PieceType::ALL {
            let pti = pt.index();
            for sq in board.pieces(color, pt) {
                let leg = LEGACY_PSQT[ci][pti][sq.index()];
                let cur = PSQT[ci][pti][sq.index()];
                delta.mg += sign * (leg.mg - cur.mg);
                delta.eg += sign * (leg.eg - cur.eg);
            }
        }
    }
    delta
}

#[inline]
pub(crate) fn relative_rank(color: Color, sq: Square) -> u8 {
    match color {
        Color::White => sq.rank(),
        Color::Black => 7 - sq.rank(),
    }
}

#[inline]
pub(crate) fn ranks_ahead_mask(color: Color, rank: u8) -> Bitboard {
    RANKS_AHEAD[color.index()][rank as usize]
}

#[inline]
pub(crate) fn ranks_behind_or_equal_mask(color: Color, rank: u8) -> Bitboard {
    RANKS_BEHIND_EQ[color.index()][rank as usize]
}

pub(crate) fn pawn_attacks_all(pawns: Bitboard, color: Color) -> Bitboard {
    match color {
        Color::White => pawns.north_east() | pawns.north_west(),
        Color::Black => pawns.south_east() | pawns.south_west(),
    }
}

/// Evaluates `board` in centipawns from the side-to-move's perspective using default [`EvalConfig`].
pub fn evaluate(board: &Board) -> i32 {
    evaluate_with_config(board, &EvalConfig::default())
}

/// Evaluates `board` in centipawns from the side-to-move's perspective with explicit [`EvalConfig`].
pub fn evaluate_with_config(board: &Board, config: &EvalConfig) -> i32 {
    let white_pawns = board.pieces(Color::White, PieceType::Pawn);
    let black_pawns = board.pieces(Color::Black, PieceType::Pawn);
    let (pawn_score, passed) = if white_pawns.is_empty() && black_pawns.is_empty() {
        (Score::ZERO, [Bitboard::EMPTY; 2])
    } else if config.use_eval_v2 {
        crate::eval_v2::evaluate_v2_pawn_structure(
            white_pawns,
            black_pawns,
            config.use_connected_pawns,
        )
    } else {
        evaluate_pawn_structure_both(white_pawns, black_pawns, config.use_connected_pawns)
    };
    evaluate_with_pawn_terms(board, config, pawn_score, passed)
}

/// Evaluates `board` using `pawn_table` to cache pure pawn-structure terms.
pub fn evaluate_with_cache(board: &Board, config: &EvalConfig, pawn_table: &mut PawnTable) -> i32 {
    let (pawn_score, passed) =
        pawn_table.probe_or_compute(board, config.use_connected_pawns, config.use_eval_v2);
    evaluate_with_pawn_terms(board, config, pawn_score, passed)
}

#[inline]
fn evaluate_with_pawn_terms(
    board: &Board,
    config: &EvalConfig,
    pawn_score: Score,
    passed: [Bitboard; 2],
) -> i32 {
    if config.use_eval_v2 {
        return crate::eval_v2::evaluate_v2_with_pawn_terms(board, config, pawn_score, passed);
    }

    let mut total =
        Score::new(board.psqt_mg(), board.psqt_eg()) + legacy_psqt_delta(board) + pawn_score;

    for color in Color::ALL {
        let side_score = evaluate_side(board, color, passed[color.index()], config);
        if color == Color::White {
            total += side_score;
        } else {
            total -= side_score;
        }
    }

    let clamped_phase = board.raw_game_phase().clamp(0, TOTAL_PHASE);
    let mut white_pov =
        (total.mg * clamped_phase + total.eg * (TOTAL_PHASE - clamped_phase)) / TOTAL_PHASE;

    if config.use_endgame_scaling {
        let scale = endgame_scale_factor(board, white_pov, config.use_eval_scale_v2);
        white_pov = (white_pov * scale) / 100;
    }

    if board.side_to_move() == Color::White {
        white_pov
    } else {
        -white_pov
    }
}

/// Returns a percentage scaling factor (`10..=100`) for insufficient/drawish endgame imbalances.
pub(crate) fn endgame_scale_factor(board: &Board, white_pov: i32, use_eval_scale_v2: bool) -> i32 {
    if white_pov == 0 {
        return 100;
    }
    if board.is_insufficient_material() {
        return 10;
    }
    let strong = if white_pov > 0 {
        Color::White
    } else {
        Color::Black
    };
    let weak = !strong;

    let strong_pawns = board.pieces(strong, PieceType::Pawn).count();
    let weak_pawns = board.pieces(weak, PieceType::Pawn).count();
    let strong_n = board.pieces(strong, PieceType::Knight).count();
    let weak_n = board.pieces(weak, PieceType::Knight).count();
    let strong_b = board.pieces(strong, PieceType::Bishop).count();
    let weak_b = board.pieces(weak, PieceType::Bishop).count();
    let strong_r = board.pieces(strong, PieceType::Rook).count();
    let weak_r = board.pieces(weak, PieceType::Rook).count();
    let strong_q = board.pieces(strong, PieceType::Queen).count();
    let weak_q = board.pieces(weak, PieceType::Queen).count();

    // Bare K+N+N vs K cannot force mate with sane defense.
    let weak_bare_king =
        (board.color_occupancy(weak) ^ Bitboard::from_square(board.king_square(weak))).is_empty();
    if weak_bare_king
        && strong_pawns == 0
        && strong_q == 0
        && strong_r == 0
        && strong_b == 0
        && strong_n == 2
    {
        return 12;
    }

    // Pure opposite-colored bishops with <= 2 pawn differential is strongly drawish.
    if strong_q == 0
        && weak_q == 0
        && strong_r == 0
        && weak_r == 0
        && strong_n == 0
        && weak_n == 0
        && strong_b == 1
        && weak_b == 1
    {
        let wb_light =
            (board.pieces(Color::White, PieceType::Bishop) & LIGHT_SQUARES).is_not_empty();
        let bb_light =
            (board.pieces(Color::Black, PieceType::Bishop) & LIGHT_SQUARES).is_not_empty();
        if wb_light != bb_light && (strong_pawns as i32 - weak_pawns as i32).abs() <= 2 {
            return 50;
        }
    }

    // Without pawns, a minor-piece advantage (< 400 cp non-pawn diff) rarely wins.
    if strong_pawns == 0 {
        let strong_np = (strong_n * 320 + strong_b * 330 + strong_r * 500 + strong_q * 900) as i32;
        let weak_np = (weak_n * 320 + weak_b * 330 + weak_r * 500 + weak_q * 900) as i32;
        if strong_np - weak_np < 400 {
            return 50;
        }
    }

    if !use_eval_scale_v2 {
        return 100;
    }

    let mut scale = 100i32;
    let pawn_diff = (strong_pawns as i32 - weak_pawns as i32).abs();

    // Pure KR+pawns vs KR endgames: KRP vs KR and single-flank +1 pawn rook endgames are drawish.
    if strong_q == 0
        && weak_q == 0
        && strong_r == 1
        && weak_r == 1
        && strong_n + strong_b + weak_n + weak_b == 0
    {
        if strong_pawns == 1 && weak_pawns == 0 {
            if let Some(pawn_sq) = board.pieces(strong, PieceType::Pawn).lsb() {
                let weak_k = board.king_square(weak);
                let promo_sq =
                    Square::from_coords(pawn_sq.file(), strong.promotion_rank()).unwrap_or(pawn_sq);
                let k_ahead = relative_rank(strong, weak_k) > relative_rank(strong, pawn_sq)
                    && (weak_k.file() as i32 - pawn_sq.file() as i32).abs() <= 1;
                if k_ahead || chebyshev_distance(weak_k, promo_sq) <= 2 {
                    scale = scale.min(45);
                } else {
                    scale = scale.min(72);
                }
            }
        } else if strong_pawns <= 4 && pawn_diff <= 1 {
            let all_pawns = board.pieces(Color::White, PieceType::Pawn)
                | board.pieces(Color::Black, PieceType::Pawn);
            if all_pawns.is_not_empty()
                && ((all_pawns & QUEENSIDE_FILES).is_empty()
                    || (all_pawns & KINGSIDE_FILES).is_empty())
            {
                scale = scale.min(60);
            }
        }
    }

    // Opposite-colored bishops + 1 rook each with <= 1 pawn difference.
    if strong_q == 0
        && weak_q == 0
        && strong_n == 0
        && weak_n == 0
        && strong_r == 1
        && weak_r == 1
        && strong_b == 1
        && weak_b == 1
        && pawn_diff <= 1
    {
        let wb_light =
            (board.pieces(Color::White, PieceType::Bishop) & LIGHT_SQUARES).is_not_empty();
        let bb_light =
            (board.pieces(Color::Black, PieceType::Bishop) & LIGHT_SQUARES).is_not_empty();
        if wb_light != bb_light {
            scale = scale.min(65);
        }
    }

    // Minor + 1 pawn vs minor (no rooks/queens) is nearly always drawn.
    if strong_q == 0
        && weak_q == 0
        && strong_r == 0
        && weak_r == 0
        && strong_b + strong_n == 1
        && weak_b + weak_n == 1
        && strong_pawns == 1
        && weak_pawns == 0
    {
        scale = scale.min(50);
    }

    // Single minor + <=2 extra pawns vs rook fortress scaling.
    if strong_q == 0
        && weak_q == 0
        && strong_r == 0
        && weak_r == 1
        && strong_b + strong_n == 1
        && weak_b + weak_n == 0
        && strong_pawns >= weak_pawns
        && strong_pawns - weak_pawns <= 2
    {
        scale = scale.min(68);
    }

    // Mild 50-move halfmove-clock decay when neither side has a bare king.
    let hmc = board.halfmove_clock() as i32;
    if hmc >= 40 && !weak_bare_king {
        let hmc_scale = (240 - hmc.min(100)) / 2;
        scale = (scale * hmc_scale) / 100;
    }

    scale.clamp(10, 100)
}

/// Computes the game phase (`0` = pure endgame, `24` = full starting material).
pub fn game_phase(board: &Board) -> i32 {
    let mut phase = 0i32;
    for color in Color::ALL {
        for pt in [
            PieceType::Knight,
            PieceType::Bishop,
            PieceType::Rook,
            PieceType::Queen,
        ] {
            phase += (board.pieces(color, pt).count() as i32) * PHASE_WEIGHTS[pt.index()];
        }
    }
    phase.clamp(0, TOTAL_PHASE)
}

fn evaluate_side(
    board: &Board,
    color: Color,
    passed_pawns: Bitboard,
    config: &EvalConfig,
) -> Score {
    let mut score = Score::ZERO;

    let us_occ = board.color_occupancy(color);
    let all_occ = board.all_occupancy();
    let our_pawns = board.pieces(color, PieceType::Pawn);
    let their_pawns = board.pieces(!color, PieceType::Pawn);
    let enemy_pawn_ctrl = pawn_attacks_all(their_pawns, !color);
    let safe_mobility_area = !us_occ & !enemy_pawn_ctrl;

    // 1. Bishop pair (material, PSTs, and phase are maintained incrementally on `Board`).
    if board.pieces(color, PieceType::Bishop).count() >= 2 {
        score += Score::new(30, 50);
    }

    // 3. Passed-pawn dynamics depending on blockers and king positions.
    let our_king_sq = board.king_square(color);
    let enemy_king_sq = board.king_square(!color);
    if passed_pawns.is_not_empty() {
        score += evaluate_passer_dynamics(
            board,
            passed_pawns,
            all_occ,
            color,
            our_king_sq,
            enemy_king_sq,
            config.use_eg_king_activity,
            config.use_conversion_terms,
            config.use_eval_scale_v2,
        );
    }

    // 4. Center control (pawns occupying core center + pawn attacks on core center).
    let center_pawns = (our_pawns & CORE_CENTER).count() as i32;
    let center_pawn_ctrl = (pawn_attacks_all(our_pawns, color) & CORE_CENTER).count() as i32;
    score += Score::new(center_pawns * 15 + center_pawn_ctrl * 6, center_pawns * 5);

    // 5. Piece activity (mobility, knight outposts, rooks on open/semi-open files & 7th, king safety).
    let enemy_king_zone = king_attacks(enemy_king_sq) | Bitboard::from_square(enemy_king_sq);
    let mut king_attackers = 0i32;
    let mut king_attack_weight = 0i32;

    for sq in board.pieces(color, PieceType::Knight) {
        let attacks = knight_attacks(sq);
        let mob = (attacks & safe_mobility_area).count() as i32;
        score += Score::new((mob - 4) * 4, (mob - 4) * 4);
        score += Score::new(((attacks & CORE_CENTER).count() as i32) * 4, 0);

        if is_knight_outpost(sq, color, our_pawns, their_pawns) {
            let center_bonus = if CENTRAL_FILES.contains(sq) { 10 } else { 0 };
            score += Score::new(25 + center_bonus, 15 + center_bonus / 2);
        }

        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 2;
        }
    }

    for sq in board.pieces(color, PieceType::Bishop) {
        let attacks = bishop_attacks(sq, all_occ);
        let mob = (attacks & safe_mobility_area).count() as i32;
        score += Score::new((mob - 6) * 5, (mob - 6) * 5);
        score += Score::new(((attacks & CORE_CENTER).count() as i32) * 4, 0);

        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 2;
        }
    }

    let enemy_on_back_rank = relative_rank(!color, enemy_king_sq) == 0;
    let seventh_rank = RANKS[if color == Color::White { 6 } else { 1 }];
    let enemy_pawns_on_7th = (their_pawns & seventh_rank).is_not_empty();

    for sq in board.pieces(color, PieceType::Rook) {
        let attacks = rook_attacks(sq, all_occ);
        let mob = (attacks & safe_mobility_area).count() as i32;
        score += Score::new((mob - 7) * 3, (mob - 7) * 4);

        let file_mask = FILES[sq.file() as usize];
        if (our_pawns & file_mask).is_empty() {
            if (their_pawns & file_mask).is_empty() {
                score += Score::new(22, 12);
            } else {
                score += Score::new(12, 6);
            }
        }

        if relative_rank(color, sq) == 6 && (enemy_on_back_rank || enemy_pawns_on_7th) {
            score += Score::new(25, 35);
        }

        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 3;
        }
    }

    for sq in board.pieces(color, PieceType::Queen) {
        let attacks = bishop_attacks(sq, all_occ) | rook_attacks(sq, all_occ);
        let mob = (attacks & safe_mobility_area).count() as i32;
        score += Score::new((mob - 14) * 2, (mob - 14) * 3);

        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 5;
        }
    }

    // Apply king danger bonus to attacker when 2+ pieces target the enemy king zone.
    if king_attackers >= 2 {
        score += Score::new(king_attackers * king_attack_weight * 4, 0);
    }

    // 6. Own king safety: pawn shield and open/semi-open files near king.
    score += evaluate_king_safety(our_king_sq, color, our_pawns, their_pawns);

    // 7. Endgame king mop-up when winning against a bare king or in pawnless winning endgames.
    if config.use_eg_king_activity {
        let their_occ = board.color_occupancy(!color);
        let their_bare_king = (their_occ ^ Bitboard::from_square(enemy_king_sq)).is_empty();
        if their_bare_king && !board.is_insufficient_material() {
            let ef = (enemy_king_sq.file() as i32) * 2 - 7;
            let er = (enemy_king_sq.rank() as i32) * 2 - 7;
            let center_dist = ef.abs().max(er.abs()); // 1..=7
            let kf_dist = (our_king_sq.file() as i32 - enemy_king_sq.file() as i32).abs();
            let kr_dist = (our_king_sq.rank() as i32 - enemy_king_sq.rank() as i32).abs();
            let manhattan = kf_dist + kr_dist; // 2..=14

            // K+B+N vs bare K: drive enemy king into a corner of the bishop's square color.
            let our_b = board.pieces(color, PieceType::Bishop);
            let our_n = board.pieces(color, PieceType::Knight);
            let is_kbn = config.use_conversion_terms
                && our_pawns.is_empty()
                && board.pieces(color, PieceType::Queen).is_empty()
                && board.pieces(color, PieceType::Rook).is_empty()
                && our_b.count() == 1
                && our_n.count() == 1;
            if is_kbn {
                let bishop_is_dark = (our_b & crate::bitboard::DARK_SQUARES).is_not_empty();
                let (c1, c2) = if bishop_is_dark {
                    (squares::A1, squares::H8)
                } else {
                    (squares::A8, squares::H1)
                };
                let d1 = (enemy_king_sq.file() as i32 - c1.file() as i32).abs()
                    + (enemy_king_sq.rank() as i32 - c1.rank() as i32).abs();
                let d2 = (enemy_king_sq.file() as i32 - c2.file() as i32).abs()
                    + (enemy_king_sq.rank() as i32 - c2.rank() as i32).abs();
                let corner_dist = d1.min(d2); // 0..=7
                score += Score::new(
                    0,
                    (3 - corner_dist) * 35 + center_dist * 8 + (14 - manhattan) * 6,
                );
            } else if config.use_conversion_terms {
                score += Score::new(0, center_dist * 10 + (14 - manhattan) * 6);
            } else {
                score += Score::new(0, center_dist * 8 + (14 - manhattan) * 4);
            }
        } else if config.use_conversion_terms && their_pawns.is_empty() {
            let our_np = non_pawn_material(board, color);
            let their_np = non_pawn_material(board, !color);
            if our_np - their_np >= 380 {
                let ef = (enemy_king_sq.file() as i32) * 2 - 7;
                let er = (enemy_king_sq.rank() as i32) * 2 - 7;
                let center_dist = ef.abs().max(er.abs());
                let kf_dist = (our_king_sq.file() as i32 - enemy_king_sq.file() as i32).abs();
                let kr_dist = (our_king_sq.rank() as i32 - enemy_king_sq.rank() as i32).abs();
                let manhattan = kf_dist + kr_dist;
                score += Score::new(0, center_dist * 10 + (14 - manhattan) * 6);
            }
        }
    }

    score
}

#[inline]
pub(crate) fn non_pawn_material(board: &Board, color: Color) -> i32 {
    (board.pieces(color, PieceType::Knight).count() * 320
        + board.pieces(color, PieceType::Bishop).count() * 330
        + board.pieces(color, PieceType::Rook).count() * 500
        + board.pieces(color, PieceType::Queen).count() * 900) as i32
}

#[inline]
pub(crate) fn chebyshev_distance(a: Square, b: Square) -> i32 {
    let df = (a.file() as i32 - b.file() as i32).abs();
    let dr = (a.rank() as i32 - b.rank() as i32).abs();
    df.max(dr)
}

fn evaluate_pawn_structure_both(
    white_pawns: Bitboard,
    black_pawns: Bitboard,
    use_connected_pawns: bool,
) -> (Score, [Bitboard; 2]) {
    let (w_score, w_passed) =
        evaluate_pawn_structure_side(white_pawns, black_pawns, Color::White, use_connected_pawns);
    let (b_score, b_passed) =
        evaluate_pawn_structure_side(black_pawns, white_pawns, Color::Black, use_connected_pawns);
    (w_score - b_score, [w_passed, b_passed])
}

fn evaluate_pawn_structure_side(
    our_pawns: Bitboard,
    their_pawns: Bitboard,
    color: Color,
    use_connected_pawns: bool,
) -> (Score, Bitboard) {
    let mut score = Score::ZERO;
    let mut passed = Bitboard::EMPTY;

    for sq in our_pawns {
        let file = sq.file() as usize;
        let rank = sq.rank();
        let rel_rank = relative_rank(color, sq) as usize;
        let ahead = ranks_ahead_mask(color, rank);
        let adj_files = ADJACENT_FILES[file];

        // Doubled pawn: penalize when another friendly pawn sits ahead on the same file.
        if (our_pawns & FILES[file] & ahead).is_not_empty() {
            score -= Score::new(12, 20);
        }

        // Connected pawns (phalanx or diagonally supported from behind).
        if use_connected_pawns {
            let phalanx = our_pawns & adj_files & RANKS[rank as usize];
            let supported = pawn_attacks(!color, sq) & our_pawns;
            if phalanx.is_not_empty() || supported.is_not_empty() {
                score += Score::new(CONNECTED_BONUS_MG[rel_rank], CONNECTED_BONUS_EG[rel_rank]);
            }
        }

        // Isolated vs backward pawn.
        let adj_friendly = our_pawns & adj_files;
        if adj_friendly.is_empty() {
            score -= Score::new(15, 20);
        } else {
            let behind_or_eq = ranks_behind_or_equal_mask(color, rank);
            if (adj_friendly & behind_or_eq).is_empty() {
                if let Some(stop_sq) = sq.offset(0, color.pawn_push_delta().signum()) {
                    let stop_attacked = (pawn_attacks(color, stop_sq) & their_pawns).is_not_empty();
                    if stop_attacked || their_pawns.contains(stop_sq) {
                        score -= Score::new(15, 18);
                    }
                }
            }
        }

        // Passed pawn: no enemy pawns ahead on same or adjacent files.
        let passed_span = (FILES[file] | adj_files) & ahead;
        if (their_pawns & passed_span).is_empty() {
            passed |= Bitboard::from_square(sq);
            score += Score::new(PASSED_BONUS_MG[rel_rank], PASSED_BONUS_EG[rel_rank]);
            if (pawn_attacks(!color, sq) & our_pawns).is_not_empty() {
                score += Score::new(6, 12);
            }
        }
    }

    (score, passed)
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn evaluate_passer_dynamics(
    board: &Board,
    passed_pawns: Bitboard,
    all_occ: Bitboard,
    color: Color,
    our_king_sq: Square,
    enemy_king_sq: Square,
    use_eg_king_activity: bool,
    use_conversion_terms: bool,
    use_eval_scale_v2: bool,
) -> Score {
    let mut score = Score::ZERO;
    let push_dir = color.pawn_push_delta().signum();
    let pawn_only_eg = use_conversion_terms
        && non_pawn_material(board, Color::White) == 0
        && non_pawn_material(board, Color::Black) == 0;
    let promo_rank = if color == Color::White { 7u8 } else { 0u8 };
    let their_occ = board.color_occupancy(!color);
    let our_rooks = board.pieces(color, PieceType::Rook);
    let their_rooks = board.pieces(!color, PieceType::Rook);

    for sq in passed_pawns {
        let rel_rank = relative_rank(color, sq);
        if let Some(stop_sq) = sq.offset(0, push_dir) {
            if !all_occ.contains(stop_sq) {
                score += Score::new(0, 10);
            } else if use_eval_scale_v2 && !pawn_only_eg && their_occ.contains(stop_sq) {
                let pen_mg = PASSED_BONUS_MG[rel_rank as usize] / 3;
                let pen_eg = if stop_sq == enemy_king_sq {
                    PASSED_BONUS_EG[rel_rank as usize] / 2
                } else {
                    (PASSED_BONUS_EG[rel_rank as usize] * 2) / 5
                };
                score -= Score::new(pen_mg, pen_eg);
            }
        }
        if use_eval_scale_v2 && !pawn_only_eg && (our_rooks | their_rooks).is_not_empty() {
            let strict_behind = FILES[sq.file() as usize]
                & (ranks_behind_or_equal_mask(color, sq.rank()) ^ Bitboard::from_square(sq));
            if (our_rooks & strict_behind).is_not_empty() {
                score += Score::new(8, 22);
            }
            if (their_rooks & strict_behind).is_not_empty() {
                score -= Score::new(6, 18);
            }
        }
        if use_eg_king_activity {
            let our_dist = chebyshev_distance(our_king_sq, sq);
            let enemy_dist = chebyshev_distance(enemy_king_sq, sq);
            let weight = if pawn_only_eg && rel_rank >= 3 { 7 } else { 4 };
            score += Score::new(0, (enemy_dist - our_dist) * weight);
        }
        if pawn_only_eg {
            let our_k_rel = relative_rank(color, our_king_sq);
            let file_diff = (our_king_sq.file() as i32 - sq.file() as i32).abs();
            if our_k_rel > rel_rank && file_diff <= 1 {
                score += Score::new(0, 25);
            }
        }
        if pawn_only_eg {
            let pf = sq.file();
            let ahead_on_file = FILES[pf as usize] & ranks_ahead_mask(color, sq.rank());
            if (board.color_occupancy(color) & ahead_on_file).is_empty() {
                if let Some(promo_sq) = Square::from_coords(pf, promo_rank) {
                    let steps = if rel_rank == 1 {
                        5
                    } else {
                        7 - rel_rank as i32
                    };
                    let enemy_dist = chebyshev_distance(enemy_king_sq, promo_sq);
                    let tempo = i32::from(board.side_to_move() != color);
                    if enemy_dist > steps + tempo {
                        score += Score::new(0, 500);
                    }
                }
            }
        }
    }
    score
}

pub(crate) fn is_knight_outpost(
    sq: Square,
    color: Color,
    our_pawns: Bitboard,
    their_pawns: Bitboard,
) -> bool {
    let rel_rank = relative_rank(color, sq);
    if !(3..=5).contains(&rel_rank) {
        return false;
    }
    let supported = (pawn_attacks(!color, sq) & our_pawns).is_not_empty();
    if !supported {
        return false;
    }
    let attack_span = ADJACENT_FILES[sq.file() as usize] & ranks_ahead_mask(color, sq.rank());
    (their_pawns & attack_span).is_empty()
}

fn evaluate_king_safety(
    king_sq: Square,
    color: Color,
    our_pawns: Bitboard,
    their_pawns: Bitboard,
) -> Score {
    let mut mg = 0i32;
    let king_file = king_sq.file();
    let f_start = king_file.saturating_sub(1);
    let f_end = (king_file + 1).min(7);
    let king_rel_rank = relative_rank(color, king_sq);

    let (shield_r1, shield_r2) = match color {
        Color::White => (RANKS[1], RANKS[2]),
        Color::Black => (RANKS[6], RANKS[5]),
    };

    for f in f_start..=f_end {
        let file_mask = FILES[f as usize];
        if king_rel_rank <= 1 {
            if (our_pawns & file_mask & shield_r1).is_not_empty() {
                mg += 15;
            } else if (our_pawns & file_mask & shield_r2).is_not_empty() {
                mg += 8;
            } else {
                mg -= 15;
            }
        }

        if (our_pawns & file_mask).is_empty() {
            if (their_pawns & file_mask).is_empty() {
                mg -= 20;
            } else {
                mg -= 10;
            }
        }
    }

    Score::new(mg, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitboard::init_tables;

    fn ev(fen: &str) -> i32 {
        evaluate(&Board::from_fen(fen).unwrap())
    }

    fn mirror_fen(fen: &str) -> String {
        let f: Vec<&str> = fen.split_whitespace().collect();
        let ranks: Vec<String> = f[0]
            .split('/')
            .rev()
            .map(|r| {
                r.chars()
                    .map(|ch| match ch {
                        'A'..='Z' => ch.to_ascii_lowercase(),
                        'a'..='z' => ch.to_ascii_uppercase(),
                        _ => ch,
                    })
                    .collect()
            })
            .collect();
        let stm = if f[1] == "w" { "b" } else { "w" };
        let castling: String = if f[2] == "-" {
            "-".into()
        } else {
            [('k', 'K'), ('q', 'Q'), ('K', 'k'), ('Q', 'q')]
                .into_iter()
                .filter(|&(s, _)| f[2].contains(s))
                .map(|(_, d)| d)
                .collect()
        };
        let ep = if f[3] == "-" {
            "-".into()
        } else {
            Square::from_algebraic(f[3])
                .unwrap()
                .flip_rank()
                .to_string()
        };
        format!(
            "{} {} {} {} {} {}",
            ranks.join("/"),
            stm,
            castling,
            ep,
            f[4],
            f[5]
        )
    }

    #[test]
    fn startpos_material_and_symmetry() {
        init_tables();
        assert_eq!(evaluate(&Board::startpos()), 0);
        assert!(ev("rnb1kbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1") > 800);
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r1bqk2r/pp1pppbp/2n2np1/8/3NP3/2N1B3/PPP2PPP/R2QKB1R w KQkq - 2 7",
            "4k3/3r4/8/3N4/8/8/2P5/4K3 w - - 0 1",
            "7k/8/8/3P4/8/3K4/8/8 w - - 0 1",
            "7k/8/8/8/8/8/8/4K1R1 w - - 0 1",
            "4k3/2p5/8/2P1B3/8/8/4b3/4K3 w - - 0 1",
        ] {
            assert_eq!(ev(fen), ev(&mirror_fen(fen)), "eval asymmetry on {fen}");
        }
    }

    #[test]
    fn drawish_endgame_scaling_and_insufficient_material() {
        init_tables();
        assert!(ev("4k3/8/8/8/8/8/4N3/4K3 w - - 0 1").abs() < 60);
        assert!(ev("4k3/8/8/8/8/8/4B3/4K3 w - - 0 1").abs() < 60);
        assert!(ev("4k3/8/8/8/8/3NN3/8/4K3 w - - 0 1").abs() < 150);

        let scaled_ocb = ev("4k3/2p5/8/2P1B3/2P5/8/4b3/4K3 w - - 0 1");
        let unscaled_ocb = evaluate_with_config(
            &Board::from_fen("4k3/2p5/8/2P1B3/2P5/8/4b3/4K3 w - - 0 1").unwrap(),
            &EvalConfig {
                use_endgame_scaling: false,
                ..Default::default()
            },
        );
        assert!(scaled_ocb > 0 && scaled_ocb * 2 <= unscaled_ocb + 2);
    }

    #[test]
    fn endgame_king_activity_and_mop_up() {
        init_tables();
        let active_cfg = EvalConfig {
            use_eg_king_activity: true,
            ..Default::default()
        };
        let off_cfg = EvalConfig {
            use_eg_king_activity: false,
            ..Default::default()
        };
        // Friendly king closer to passed pawn must evaluate higher in endgame.
        let close_king = evaluate_with_config(
            &Board::from_fen("7k/8/8/3P4/3K4/8/8/8 w - - 0 1").unwrap(),
            &active_cfg,
        );
        let far_king = evaluate_with_config(
            &Board::from_fen("7k/8/8/3P4/8/8/8/K7 w - - 0 1").unwrap(),
            &active_cfg,
        );
        assert!(close_king > far_king + 10);

        // Mop-up rewards driving bare enemy king to corner and approaching it.
        let corner_mop = evaluate_with_config(
            &Board::from_fen("7k/8/5K2/8/8/8/8/6R1 w - - 0 1").unwrap(),
            &active_cfg,
        );
        let corner_no_mop = evaluate_with_config(
            &Board::from_fen("7k/8/5K2/8/8/8/8/6R1 w - - 0 1").unwrap(),
            &off_cfg,
        );
        assert!(corner_mop > corner_no_mop);
    }

    #[test]
    fn tapered_game_phase_scoring() {
        init_tables();
        assert_eq!(game_phase(&Board::startpos()), 24);
        assert_eq!(
            game_phase(&Board::from_fen("4k3/4p3/8/8/8/8/4P3/4K3 w - - 0 1").unwrap()),
            0
        );
        assert!(ev("7k/8/8/8/4K3/8/8/8 w - - 0 1") > ev("7k/8/8/8/8/8/8/6K1 w - - 0 1"));
    }

    #[test]
    fn pawn_structure_and_passed_pawns() {
        init_tables();
        assert!(
            ev("4k3/2p2p2/8/8/8/8/2PP4/4K3 w - - 0 1")
                > ev("4k3/2p2p2/8/8/8/2P5/2P5/4K3 w - - 0 1")
        );
        assert!(ev("4k3/8/8/8/8/8/2PP4/4K3 w - - 0 1") > ev("4k3/8/8/8/8/8/P2P4/4K3 w - - 0 1"));
        assert!(
            ev("4k3/2pp4/8/4p3/8/2PP4/8/4K3 w - - 0 1")
                > ev("4k3/2pp4/8/4p3/2P5/3P4/8/4K3 w - - 0 1")
        );
        assert!(ev("4k3/8/3P4/8/8/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/3P4/8/8/4K3 w - - 0 1"));

        // Connected pawns (phalanx / chain) must score strictly higher than disconnected pawns.
        let with_conn = evaluate_with_config(
            &Board::from_fen("4k3/2p2p2/8/8/8/3P4/2P5/4K3 w - - 0 1").unwrap(),
            &EvalConfig {
                use_connected_pawns: true,
                ..Default::default()
            },
        );
        let without_conn = evaluate_with_config(
            &Board::from_fen("4k3/2p2p2/8/8/8/3P4/2P5/4K3 w - - 0 1").unwrap(),
            &EvalConfig {
                use_connected_pawns: false,
                ..Default::default()
            },
        );
        assert!(with_conn > without_conn);
    }

    #[test]
    fn conversion_terms_guide_kbn_corners_kqkr_and_unstoppable_pawns() {
        init_tables();
        let on_cfg = EvalConfig::default();
        let off_cfg = EvalConfig {
            use_conversion_terms: false,
            ..Default::default()
        };

        // Light-squared bishop (c1? no, f1 is light!) drives enemy king toward a8/h1, not h8.
        let right_corner = Board::from_fen("k7/8/2K5/8/8/8/6N1/5B2 w - - 0 1").unwrap();
        let wrong_corner = Board::from_fen("7k/8/5K2/8/8/8/6N1/5B2 w - - 0 1").unwrap();
        assert!(
            evaluate_with_config(&right_corner, &on_cfg)
                > evaluate_with_config(&wrong_corner, &on_cfg) + 50
        );

        // KQ vs KR rewards pushing enemy king to edge.
        let edge_kr = Board::from_fen("6k1/5r2/8/8/8/8/6K1/7Q w - - 0 1").unwrap();
        let center_kr = Board::from_fen("8/8/4k3/4r3/8/8/6K1/7Q w - - 0 1").unwrap();
        assert!(
            evaluate_with_config(&edge_kr, &on_cfg) - evaluate_with_config(&center_kr, &on_cfg)
                > evaluate_with_config(&edge_kr, &off_cfg)
                    - evaluate_with_config(&center_kr, &off_cfg)
        );

        // Unstoppable pawn gets rule-of-the-square bonus.
        let unstop = Board::from_fen("8/1k6/8/5P2/8/4K3/8/8 w - - 0 1").unwrap();
        assert!(
            evaluate_with_config(&unstop, &on_cfg) > evaluate_with_config(&unstop, &off_cfg) + 300
        );

        // Symmetry preserved.
        for fen in [
            "7k/8/5K2/8/8/8/6N1/5B2 w - - 0 1",
            "6k1/5r2/8/8/8/8/6K1/7Q w - - 0 1",
            "8/1k6/8/5P2/8/4K3/8/8 w - - 0 1",
        ] {
            assert_eq!(ev(fen), ev(&mirror_fen(fen)));
        }
    }

    #[test]
    fn bishop_pair_mobility_and_center_control() {
        init_tables();
        assert!(
            ev("4k3/8/8/8/8/8/2BB4/4K3 w - - 0 1") > ev("4k3/8/8/8/8/8/2BN4/4K3 w - - 0 1") + 25
        );
        assert!(
            ev("4k3/8/8/8/3B4/8/PPPPPPPP/4K3 w - - 0 1")
                > ev("4k3/8/8/8/8/8/PPPPPPPP/B3K3 w - - 0 1")
        );
        assert!(ev("4k3/8/8/8/3PP3/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/P6P/8/8/4K3 w - - 0 1"));
    }

    #[test]
    fn king_safety_and_piece_activity() {
        init_tables();
        assert!(ev("4k3/8/8/8/8/8/5PPP/6K1 w - - 0 1") > ev("4k3/8/8/8/8/8/8/6K1 w - - 0 1"));
        assert!(ev("4k3/8/8/8/q6r/8/8/6K1 w - - 0 1") > ev("4k3/8/8/8/4q2r/8/8/6K1 w - - 0 1"));
        assert!(ev("4k3/p7/8/8/8/8/P7/3RK3 w - - 0 1") > ev("4k3/3p4/8/8/8/8/3P4/3RK3 w - - 0 1"));
        assert!(ev("4k3/1R6/8/8/8/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/8/1R6/8/4K3 w - - 0 1"));
        assert!(
            ev("4k3/8/8/3N4/2P5/8/8/4K3 w - - 0 1") > ev("4k3/2p5/8/3N4/2P5/8/8/4K3 w - - 0 1")
        );
    }

    #[test]
    fn pawn_table_matches_uncached_eval_exactly() {
        init_tables();
        let fens = [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            "7k/8/8/3P4/3K4/8/8/8 w - - 0 1",
            "4k3/8/8/8/8/8/8/4K2R w K - 0 1",
        ];
        let mut table = PawnTable::new();
        for use_connected in [false, true] {
            let cfg = EvalConfig {
                use_connected_pawns: use_connected,
                ..Default::default()
            };
            for fen in fens {
                let b = Board::from_fen(fen).unwrap();
                let uncached = evaluate_with_config(&b, &cfg);
                let first = evaluate_with_cache(&b, &cfg, &mut table);
                let second = evaluate_with_cache(&b, &cfg, &mut table);
                assert_eq!(first, uncached, "first probe mismatch on {fen}");
                assert_eq!(second, uncached, "cache hit mismatch on {fen}");
            }
        }
    }

    #[test]
    fn eval_scale_v2_reduces_drawn_rook_inflation_and_values_rook_behind_passer() {
        init_tables();
        let on_cfg = EvalConfig::default();
        let off_cfg = EvalConfig {
            use_eval_scale_v2: false,
            ..Default::default()
        };

        // Game 79 K+R+b2 vs K+R blockaded by Kb1 and Game 41 same-wing K+R+2P vs K+R+P.
        for fen in [
            "8/8/8/8/3k4/2R5/1p2r3/1K6 w - - 14 76",
            "5R2/8/5r2/5kp1/7p/5P2/6K1/8 w - - 12 61",
            "3k4/3Bp1r1/2P5/3P1Kp1/6P1/6P1/8/8 b - - 78 105",
        ] {
            let b = Board::from_fen(fen).unwrap();
            let ev_on = evaluate_with_config(&b, &on_cfg);
            let ev_off = evaluate_with_config(&b, &off_cfg);
            assert!(
                ev_on.abs() < ev_off.abs(),
                "expected EvalScaleV2 to shrink inflation on {fen}: on={ev_on} off={ev_off}"
            );
            assert_eq!(
                evaluate_with_config(&Board::from_fen(&mirror_fen(fen)).unwrap(), &on_cfg),
                ev_on
            );
        }

        let own_rook_behind = Board::from_fen("4k3/r7/8/3P4/8/8/2RR4/4K3 w - - 0 1").unwrap();
        let enemy_rook_behind = Board::from_fen("4k3/8/8/3P4/8/8/R1Rr4/4K3 w - - 0 1").unwrap();
        assert!(
            evaluate_with_config(&own_rook_behind, &on_cfg)
                > evaluate_with_config(&own_rook_behind, &off_cfg)
        );
        assert!(
            evaluate_with_config(&enemy_rook_behind, &on_cfg)
                < evaluate_with_config(&enemy_rook_behind, &off_cfg)
        );
    }
}
