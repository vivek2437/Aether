//! Parameterized EvalV2 feature evaluator and sparse feature-trace extractor for Texel tuning.
//!
//! Both production evaluation (`FastAccum`) and offline Texel optimization (`TraceAccum`)
//! execute the exact same `accumulate_features` routine so runtime weights and tuner
//! features never diverge.

use crate::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, rook_attacks, Bitboard,
    DARK_SQUARES, FILES, FILE_C, FILE_D, FILE_E, FILE_F, LIGHT_SQUARES, RANKS, RANK_2, RANK_3,
    RANK_4, RANK_5, RANK_6, RANK_7,
};
use crate::board::Board;
use crate::constants::{Color, PieceType, Square};
use crate::evaluation::{
    chebyshev_distance, endgame_scale_factor, is_knight_outpost, non_pawn_material,
    pawn_attacks_all, ranks_ahead_mask, ranks_behind_or_equal_mask, relative_rank, EvalConfig,
    Score, ADJACENT_FILES, BISHOP_PST, CENTRAL_FILES, CONNECTED_BONUS_EG, CONNECTED_BONUS_MG,
    CORE_CENTER, KING_EG_PST, KING_MG_PST, KNIGHT_PST, PASSED_BONUS_EG, PASSED_BONUS_MG,
    PAWN_EG_PST, PAWN_MG_PST, QUEEN_PST, ROOK_PST, TOTAL_PHASE,
};

pub const NUM_FEATS: usize = 304;

pub const FEAT_MAT: usize = 0; // 5: P, N, B, R, Q
pub const FEAT_PAWN_PST: usize = 5; // 24: rel_rank 1..=6 * half_file 0..4
pub const FEAT_KNIGHT_PST: usize = 29; // 32
pub const FEAT_BISHOP_PST: usize = 61; // 32
pub const FEAT_ROOK_PST: usize = 93; // 32
pub const FEAT_QUEEN_PST: usize = 125; // 32
pub const FEAT_KING_PST: usize = 157; // 32
pub const FEAT_DOUBLED: usize = 189;
pub const FEAT_ISOLATED: usize = 190;
pub const FEAT_ISOLATED_OPEN: usize = 191;
pub const FEAT_BACKWARD: usize = 192;
pub const FEAT_CONNECTED: usize = 193; // 6: rel_rank 1..=6
pub const FEAT_PASSED: usize = 199; // 6: rel_rank 1..=6
pub const FEAT_PROTECTED_PASSER: usize = 205;
pub const FEAT_FREE_PASSER: usize = 206;
pub const FEAT_BLOCKED_PIECE_PASSER: usize = 207;
pub const FEAT_BLOCKED_KING_PASSER: usize = 208;
pub const FEAT_ROOK_BEHIND_OWN_PASSER: usize = 209;
pub const FEAT_ROOK_BEHIND_ENEMY_PASSER: usize = 210;
pub const FEAT_CENTER_PAWN: usize = 211;
pub const FEAT_CENTER_PAWN_CTRL: usize = 212;
pub const FEAT_PASSER_KING_DIST: usize = 213;
pub const FEAT_BISHOP_PAIR: usize = 214;
pub const FEAT_BAD_BISHOP_PAWN: usize = 215;
pub const FEAT_KNIGHT_OUTPOST: usize = 216;
pub const FEAT_KNIGHT_CENTER_OUTPOST: usize = 217;
pub const FEAT_KNIGHT_CENTER_CTRL: usize = 218;
pub const FEAT_BISHOP_CENTER_CTRL: usize = 219;
pub const FEAT_ROOK_OPEN: usize = 220;
pub const FEAT_ROOK_SEMI_OPEN: usize = 221;
pub const FEAT_ROOK_7TH: usize = 222;
pub const FEAT_PAWN_ATK_MINOR: usize = 223;
pub const FEAT_PAWN_ATK_ROOK: usize = 224;
pub const FEAT_PAWN_ATK_QUEEN: usize = 225;
pub const FEAT_MINOR_ATK_ROOK: usize = 226;
pub const FEAT_MINOR_ATK_QUEEN: usize = 227;
pub const FEAT_ROOK_ATK_QUEEN: usize = 228;
pub const FEAT_SPACE: usize = 229;
pub const FEAT_KING_SHIELD_R1: usize = 230;
pub const FEAT_KING_SHIELD_R2: usize = 231;
pub const FEAT_KING_SHIELD_MISSING: usize = 232;
pub const FEAT_KING_OPEN_FILE: usize = 233;
pub const FEAT_KING_SEMI_OPEN_FILE: usize = 234;
pub const FEAT_KING_ATK_LIN: usize = 235;
pub const FEAT_KING_ATK_QUAD: usize = 236;
pub const FEAT_KING_PAWN_STORM: usize = 237;
pub const FEAT_KNIGHT_MOB: usize = 238; // 9 (0..=8)
pub const FEAT_BISHOP_MOB: usize = 247; // 14 (0..=13)
pub const FEAT_ROOK_MOB: usize = 261; // 15 (0..=14)
pub const FEAT_QUEEN_MOB: usize = 276; // 28 (0..=27)

const SPACE_WHITE: Bitboard =
    Bitboard((FILE_C.0 | FILE_D.0 | FILE_E.0 | FILE_F.0) & (RANK_2.0 | RANK_3.0 | RANK_4.0));
const SPACE_BLACK: Bitboard =
    Bitboard((FILE_C.0 | FILE_D.0 | FILE_E.0 | FILE_F.0) & (RANK_5.0 | RANK_6.0 | RANK_7.0));

pub const TUNED_MG: [i32; NUM_FEATS] = [
    100, 336, 350, 500, 939, -12, 22, 2, -10, -5, -8, -27, -6, -14, -3, -21, 6, -4, -6, 4, 22, 21,
    19, 18, 22, 48, 51, 52, 49, -50, -15, -25, -27, -36, -23, 3, 7, -31, -5, 5, 18, -33, 12, 23,
    18, -31, -18, 28, 11, -28, -3, 17, 22, -38, -20, -4, -3, -49, -39, -30, -29, -17, -12, -7, -7,
    -10, 7, -4, 4, -9, 15, 7, 2, -9, -15, -3, 22, -3, 24, 6, 6, 9, 12, 13, 20, -16, -3, -7, 4, -20,
    -9, -9, -9, -8, -5, 12, 5, -29, 7, -4, -2, -14, 2, 11, -11, -4, -2, -4, -5, 0, 7, 3, -1, -8,
    11, 4, 7, 10, 8, 10, 8, 4, 2, 1, -1, -20, -9, -11, -1, -14, -1, -3, 1, -11, 9, 8, 6, 6, -1, 0,
    -1, -2, 6, 10, 7, -12, 1, 7, 13, -10, -5, 4, 3, -17, -8, -7, -2, 26, 39, 2, 12, 8, 24, -8, -9,
    -11, -11, -25, -19, -24, -29, -30, -44, -29, -38, -42, -54, -29, -37, -38, -51, -29, -37, -38,
    -49, -30, -39, -39, -49, -23, -5, -32, -10, 1, 15, 9, 23, 40, 36, 2, 2, 2, 34, 59, 100, 0, 0,
    -13, -30, 5, -5, 4, 12, 0, 42, -3, 20, 14, 1, 14, 35, 23, 15, 38, 38, 48, 26, 36, 32, 0, 16, 2,
    -4, -30, -3, 3, 0, 0, -16, -11, -6, -2, 2, 6, 11, 15, 19, -28, -22, -17, -12, -6, 0, 4, 8, 12,
    16, 20, 25, 30, 35, -24, -19, -15, -11, -8, -5, -2, 1, 4, 7, 9, 12, 15, 17, 20, -28, -26, -24,
    -21, -19, -17, -16, -13, -11, -9, -7, -5, -3, -1, 1, 3, 5, 7, 9, 11, 13, 15, 17, 18, 20, 22,
    24, 26,
];

pub const TUNED_EG: [i32; NUM_FEATS] = [
    103, 322, 350, 550, 993, 18, 21, 11, -5, 21, 7, 7, 6, 26, 35, 6, -5, 42, 20, 4, 13, 52, 47, 47,
    38, 66, 85, 78, 70, -53, -31, -30, -22, -39, -21, 7, 6, -27, 4, 7, 8, -21, 7, 15, 10, -29, 7,
    7, 10, -30, 3, 18, 15, -37, -20, -5, -6, -49, -39, -30, -30, -13, -14, -3, -13, -11, -8, -6, 0,
    -8, 15, 10, 9, -14, 2, 20, -4, -8, 22, 4, 9, 1, 11, 4, 15, -6, -4, -2, 7, -17, -11, -8, -11, 3,
    3, -2, -13, -28, 3, -14, -7, -7, 1, -7, -12, 3, 5, 7, -1, 6, 8, 15, 11, -4, 9, 6, 9, 9, 1, 22,
    14, 3, 5, 3, -1, -21, -12, -11, -12, -12, 2, 10, 7, -10, 2, -2, 12, 2, 5, 7, 5, -2, 6, 9, 5,
    -8, 2, 6, 14, -8, 3, 3, 5, -16, -6, -6, -2, -53, -40, -34, -29, -27, -7, -4, 1, -35, 2, 3, 5,
    -35, -6, 23, 18, -25, 2, 29, 23, -27, 5, 29, 30, -26, -7, -3, 4, -49, -36, -28, -17, -31, -5,
    -18, -15, 2, 8, 11, 6, 41, 45, 5, 5, 43, 71, 93, 154, 4, 4, -39, -67, 31, -20, 0, 0, 15, 51,
    -1, 17, 9, 0, 0, 15, 5, 17, 27, 28, 32, 21, 25, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0, -16, -12, -8,
    -4, 1, 5, 10, 14, 17, -29, -23, -18, -13, -7, -1, 4, 9, 13, 16, 20, 24, 29, 33, -31, -27, -22,
    -17, -12, -7, -1, 4, 9, 13, 17, 19, 22, 25, 28, -42, -39, -35, -32, -29, -26, -23, -20, -17,
    -13, -10, -7, -4, -1, 2, 6, 9, 12, 15, 17, 20, 23, 25, 28, 31, 33, 36, 39,
];

pub static DEFAULT_WEIGHTS: EvalWeights = EvalWeights {
    mg: TUNED_MG,
    eg: TUNED_EG,
};

/// Linear tapered weights indexed by feature (`0..NUM_FEATS`).
#[derive(Clone, Debug)]
pub struct EvalWeights {
    pub mg: [i32; NUM_FEATS],
    pub eg: [i32; NUM_FEATS],
}

impl EvalWeights {
    /// Returns the Texel-tuned EvalV2 weights.
    pub fn tuned() -> Self {
        DEFAULT_WEIGHTS.clone()
    }

    /// Constructs baseline initial weights matching Aether's classical evaluation priors.
    pub fn seeded_baseline() -> Self {
        let mut mg = [0i32; NUM_FEATS];
        let mut eg = [0i32; NUM_FEATS];

        let base_mg = [100, 320, 330, 500, 900];
        let base_eg = [120, 310, 330, 520, 950];
        mg[FEAT_MAT..(5 + FEAT_MAT)].copy_from_slice(&base_mg);
        eg[FEAT_MAT..(5 + FEAT_MAT)].copy_from_slice(&base_eg);

        let avg_sym = |tbl: &[i32; 64], rel_r: usize, hf: usize| -> i32 {
            let row = (7 - rel_r) * 8;
            (tbl[row + hf] + tbl[row + (7 - hf)]) / 2
        };

        for rel_r in 1..=6 {
            for hf in 0..4 {
                let idx = FEAT_PAWN_PST + (rel_r - 1) * 4 + hf;
                mg[idx] = avg_sym(&PAWN_MG_PST, rel_r, hf);
                eg[idx] = avg_sym(&PAWN_EG_PST, rel_r, hf);
            }
        }
        for rel_r in 0..8 {
            for hf in 0..4 {
                let off = rel_r * 4 + hf;
                mg[FEAT_KNIGHT_PST + off] = avg_sym(&KNIGHT_PST, rel_r, hf);
                eg[FEAT_KNIGHT_PST + off] = avg_sym(&KNIGHT_PST, rel_r, hf);
                mg[FEAT_BISHOP_PST + off] = avg_sym(&BISHOP_PST, rel_r, hf);
                eg[FEAT_BISHOP_PST + off] = avg_sym(&BISHOP_PST, rel_r, hf);
                mg[FEAT_ROOK_PST + off] = avg_sym(&ROOK_PST, rel_r, hf);
                eg[FEAT_ROOK_PST + off] = avg_sym(&ROOK_PST, rel_r, hf);
                mg[FEAT_QUEEN_PST + off] = avg_sym(&QUEEN_PST, rel_r, hf);
                eg[FEAT_QUEEN_PST + off] = avg_sym(&QUEEN_PST, rel_r, hf);
                mg[FEAT_KING_PST + off] = avg_sym(&KING_MG_PST, rel_r, hf);
                eg[FEAT_KING_PST + off] = avg_sym(&KING_EG_PST, rel_r, hf);
            }
        }

        mg[FEAT_DOUBLED] = -12;
        eg[FEAT_DOUBLED] = -20;
        mg[FEAT_ISOLATED] = -15;
        eg[FEAT_ISOLATED] = -20;
        mg[FEAT_ISOLATED_OPEN] = -6;
        eg[FEAT_ISOLATED_OPEN] = -4;
        mg[FEAT_BACKWARD] = -15;
        eg[FEAT_BACKWARD] = -18;

        for r in 1..=6 {
            mg[FEAT_CONNECTED + r - 1] = CONNECTED_BONUS_MG[r];
            eg[FEAT_CONNECTED + r - 1] = CONNECTED_BONUS_EG[r];
            mg[FEAT_PASSED + r - 1] = PASSED_BONUS_MG[r];
            eg[FEAT_PASSED + r - 1] = PASSED_BONUS_EG[r];
        }

        mg[FEAT_PROTECTED_PASSER] = 6;
        eg[FEAT_PROTECTED_PASSER] = 12;
        eg[FEAT_FREE_PASSER] = 10;
        mg[FEAT_BLOCKED_PIECE_PASSER] = -15;
        eg[FEAT_BLOCKED_PIECE_PASSER] = -35;
        mg[FEAT_BLOCKED_KING_PASSER] = -20;
        eg[FEAT_BLOCKED_KING_PASSER] = -45;
        mg[FEAT_ROOK_BEHIND_OWN_PASSER] = 8;
        eg[FEAT_ROOK_BEHIND_OWN_PASSER] = 22;
        mg[FEAT_ROOK_BEHIND_ENEMY_PASSER] = -6;
        eg[FEAT_ROOK_BEHIND_ENEMY_PASSER] = -18;
        mg[FEAT_CENTER_PAWN] = 15;
        eg[FEAT_CENTER_PAWN] = 5;
        mg[FEAT_CENTER_PAWN_CTRL] = 6;
        eg[FEAT_PASSER_KING_DIST] = 4;

        mg[FEAT_BISHOP_PAIR] = 30;
        eg[FEAT_BISHOP_PAIR] = 50;
        mg[FEAT_BAD_BISHOP_PAWN] = -3;
        eg[FEAT_BAD_BISHOP_PAWN] = -5;
        mg[FEAT_KNIGHT_OUTPOST] = 25;
        eg[FEAT_KNIGHT_OUTPOST] = 15;
        mg[FEAT_KNIGHT_CENTER_OUTPOST] = 10;
        eg[FEAT_KNIGHT_CENTER_OUTPOST] = 5;
        mg[FEAT_KNIGHT_CENTER_CTRL] = 4;
        mg[FEAT_BISHOP_CENTER_CTRL] = 4;
        mg[FEAT_ROOK_OPEN] = 22;
        eg[FEAT_ROOK_OPEN] = 12;
        mg[FEAT_ROOK_SEMI_OPEN] = 12;
        eg[FEAT_ROOK_SEMI_OPEN] = 6;
        mg[FEAT_ROOK_7TH] = 25;
        eg[FEAT_ROOK_7TH] = 35;

        mg[FEAT_PAWN_ATK_MINOR] = 28;
        eg[FEAT_PAWN_ATK_MINOR] = 20;
        mg[FEAT_PAWN_ATK_ROOK] = 42;
        eg[FEAT_PAWN_ATK_ROOK] = 30;
        mg[FEAT_PAWN_ATK_QUEEN] = 55;
        eg[FEAT_PAWN_ATK_QUEEN] = 35;
        mg[FEAT_MINOR_ATK_ROOK] = 22;
        eg[FEAT_MINOR_ATK_ROOK] = 18;
        mg[FEAT_MINOR_ATK_QUEEN] = 35;
        eg[FEAT_MINOR_ATK_QUEEN] = 25;
        mg[FEAT_ROOK_ATK_QUEEN] = 30;
        eg[FEAT_ROOK_ATK_QUEEN] = 20;

        mg[FEAT_SPACE] = 2;
        mg[FEAT_KING_SHIELD_R1] = 15;
        mg[FEAT_KING_SHIELD_R2] = 8;
        mg[FEAT_KING_SHIELD_MISSING] = -15;
        mg[FEAT_KING_OPEN_FILE] = -20;
        mg[FEAT_KING_SEMI_OPEN_FILE] = -10;
        mg[FEAT_KING_ATK_LIN] = 4;
        mg[FEAT_KING_ATK_QUAD] = 1;
        mg[FEAT_KING_PAWN_STORM] = -6;

        for m in 0..=8 {
            mg[FEAT_KNIGHT_MOB + m] = (m as i32 - 4) * 4;
            eg[FEAT_KNIGHT_MOB + m] = (m as i32 - 4) * 4;
        }
        for m in 0..=13 {
            mg[FEAT_BISHOP_MOB + m] = (m as i32 - 6) * 5;
            eg[FEAT_BISHOP_MOB + m] = (m as i32 - 6) * 5;
        }
        for m in 0..=14 {
            mg[FEAT_ROOK_MOB + m] = (m as i32 - 7) * 3;
            eg[FEAT_ROOK_MOB + m] = (m as i32 - 7) * 4;
        }
        for m in 0..=27 {
            mg[FEAT_QUEEN_MOB + m] = (m as i32 - 14) * 2;
            eg[FEAT_QUEEN_MOB + m] = (m as i32 - 14) * 3;
        }

        Self { mg, eg }
    }
}

pub(crate) trait EvalAccum {
    fn add_feat(&mut self, idx: usize, coeff: i32);
    fn add_fixed(&mut self, score: Score);
}

struct FastAccum<'a> {
    weights: &'a EvalWeights,
    score: Score,
}

impl EvalAccum for FastAccum<'_> {
    #[inline]
    fn add_feat(&mut self, idx: usize, coeff: i32) {
        self.score.mg += self.weights.mg[idx] * coeff;
        self.score.eg += self.weights.eg[idx] * coeff;
    }

    #[inline]
    fn add_fixed(&mut self, score: Score) {
        self.score += score;
    }
}

/// Sparse feature trace for a position from White's perspective.
#[derive(Clone, Debug)]
pub struct EvalTrace {
    pub coeffs: Vec<(u16, i16)>,
    pub fixed_mg: i32,
    pub fixed_eg: i32,
    pub phase: i32,
    pub scale_pct: i32,
    pub white_pov_seeded: i32,
}

struct TraceAccum {
    terms: [i32; NUM_FEATS],
    fixed: Score,
    sign: i32,
}

impl EvalAccum for TraceAccum {
    #[inline]
    fn add_feat(&mut self, idx: usize, coeff: i32) {
        self.terms[idx] += self.sign * coeff;
    }

    #[inline]
    fn add_fixed(&mut self, score: Score) {
        self.fixed.mg += self.sign * score.mg;
        self.fixed.eg += self.sign * score.eg;
    }
}

#[inline]
fn pst_feature_idx(color: Color, pt: PieceType, sq: Square) -> Option<usize> {
    let rel_r = relative_rank(color, sq) as usize;
    let f = sq.file() as usize;
    let hf = f.min(7 - f);
    match pt {
        PieceType::Pawn => {
            if (1..=6).contains(&rel_r) {
                Some(FEAT_PAWN_PST + (rel_r - 1) * 4 + hf)
            } else {
                None
            }
        }
        PieceType::Knight => Some(FEAT_KNIGHT_PST + rel_r * 4 + hf),
        PieceType::Bishop => Some(FEAT_BISHOP_PST + rel_r * 4 + hf),
        PieceType::Rook => Some(FEAT_ROOK_PST + rel_r * 4 + hf),
        PieceType::Queen => Some(FEAT_QUEEN_PST + rel_r * 4 + hf),
        PieceType::King => Some(FEAT_KING_PST + rel_r * 4 + hf),
    }
}

#[inline]
pub(crate) fn accumulate_pawn_structure<A: EvalAccum>(
    our_pawns: Bitboard,
    their_pawns: Bitboard,
    color: Color,
    use_connected: bool,
    acc: &mut A,
) -> Bitboard {
    let mut passed = Bitboard::EMPTY;
    for sq in our_pawns {
        let file = sq.file() as usize;
        let rank = sq.rank();
        let rel_rank = relative_rank(color, sq) as usize;
        let ahead = ranks_ahead_mask(color, rank);
        let adj_files = ADJACENT_FILES[file];

        if (our_pawns & FILES[file] & ahead).is_not_empty() {
            acc.add_feat(FEAT_DOUBLED, 1);
        }

        if use_connected {
            let phalanx = our_pawns & adj_files & RANKS[rank as usize];
            let supported = pawn_attacks(!color, sq) & our_pawns;
            if (phalanx.is_not_empty() || supported.is_not_empty()) && (1..=6).contains(&rel_rank) {
                acc.add_feat(FEAT_CONNECTED + rel_rank - 1, 1);
            }
        }

        let adj_friendly = our_pawns & adj_files;
        if adj_friendly.is_empty() {
            acc.add_feat(FEAT_ISOLATED, 1);
            if (their_pawns & FILES[file]).is_empty() {
                acc.add_feat(FEAT_ISOLATED_OPEN, 1);
            }
        } else {
            let behind_or_eq = ranks_behind_or_equal_mask(color, rank);
            if (adj_friendly & behind_or_eq).is_empty() {
                if let Some(stop_sq) = sq.offset(0, color.pawn_push_delta().signum()) {
                    let stop_attacked = (pawn_attacks(color, stop_sq) & their_pawns).is_not_empty();
                    if stop_attacked || their_pawns.contains(stop_sq) {
                        acc.add_feat(FEAT_BACKWARD, 1);
                    }
                }
            }
        }

        let passed_span = (FILES[file] | adj_files) & ahead;
        if (their_pawns & passed_span).is_empty() {
            passed |= Bitboard::from_square(sq);
            if (1..=6).contains(&rel_rank) {
                acc.add_feat(FEAT_PASSED + rel_rank - 1, 1);
            }
            if (pawn_attacks(!color, sq) & our_pawns).is_not_empty() {
                acc.add_feat(FEAT_PROTECTED_PASSER, 1);
            }
        }
    }
    passed
}

#[inline]
pub(crate) fn accumulate_side<A: EvalAccum>(
    board: &Board,
    color: Color,
    passed_pawns: Bitboard,
    config: &EvalConfig,
    include_psqt: bool,
    acc: &mut A,
) {
    if include_psqt {
        for pt in PieceType::ALL {
            let mat_idx = pt.index();
            for sq in board.pieces(color, pt) {
                if mat_idx < 5 {
                    acc.add_feat(FEAT_MAT + mat_idx, 1);
                }
                if let Some(pidx) = pst_feature_idx(color, pt, sq) {
                    acc.add_feat(pidx, 1);
                }
            }
        }
    }

    let us_occ = board.color_occupancy(color);
    let their_occ = board.color_occupancy(!color);
    let all_occ = board.all_occupancy();
    let our_pawns = board.pieces(color, PieceType::Pawn);
    let their_pawns = board.pieces(!color, PieceType::Pawn);
    let our_pawn_ctrl = pawn_attacks_all(our_pawns, color);
    let enemy_pawn_ctrl = pawn_attacks_all(their_pawns, !color);
    let safe_mobility_area = !us_occ & !enemy_pawn_ctrl;

    let our_king_sq = board.king_square(color);
    let enemy_king_sq = board.king_square(!color);
    let our_rooks = board.pieces(color, PieceType::Rook);
    let their_rooks = board.pieces(!color, PieceType::Rook);
    let their_knights = board.pieces(!color, PieceType::Knight);
    let their_bishops = board.pieces(!color, PieceType::Bishop);
    let their_queens = board.pieces(!color, PieceType::Queen);

    if board.pieces(color, PieceType::Bishop).count() >= 2 {
        acc.add_feat(FEAT_BISHOP_PAIR, 1);
    }

    let pawn_only_eg = config.use_conversion_terms
        && non_pawn_material(board, Color::White) == 0
        && non_pawn_material(board, Color::Black) == 0;
    let push_dir = color.pawn_push_delta().signum();
    let promo_rank = color.promotion_rank();

    for sq in passed_pawns {
        let rel_rank = relative_rank(color, sq);
        if let Some(stop_sq) = sq.offset(0, push_dir) {
            if !all_occ.contains(stop_sq) {
                acc.add_feat(FEAT_FREE_PASSER, 1);
            } else if config.use_eval_scale_v2 && !pawn_only_eg && their_occ.contains(stop_sq) {
                if stop_sq == enemy_king_sq {
                    acc.add_feat(FEAT_BLOCKED_KING_PASSER, 1);
                } else {
                    acc.add_feat(FEAT_BLOCKED_PIECE_PASSER, 1);
                }
            }
        }
        if config.use_eval_scale_v2 && !pawn_only_eg && (our_rooks | their_rooks).is_not_empty() {
            let strict_behind = FILES[sq.file() as usize]
                & (ranks_behind_or_equal_mask(color, sq.rank()) ^ Bitboard::from_square(sq));
            if (our_rooks & strict_behind).is_not_empty() {
                acc.add_feat(FEAT_ROOK_BEHIND_OWN_PASSER, 1);
            }
            if (their_rooks & strict_behind).is_not_empty() {
                acc.add_feat(FEAT_ROOK_BEHIND_ENEMY_PASSER, 1);
            }
        }
        if config.use_eg_king_activity {
            let our_dist = chebyshev_distance(our_king_sq, sq);
            let enemy_dist = chebyshev_distance(enemy_king_sq, sq);
            if pawn_only_eg && rel_rank >= 3 {
                acc.add_fixed(Score::new(0, (enemy_dist - our_dist) * 7));
            } else {
                acc.add_feat(FEAT_PASSER_KING_DIST, enemy_dist - our_dist);
            }
        }
        if pawn_only_eg {
            let our_k_rel = relative_rank(color, our_king_sq);
            let file_diff = (our_king_sq.file() as i32 - sq.file() as i32).abs();
            if our_k_rel > rel_rank && file_diff <= 1 {
                acc.add_fixed(Score::new(0, 25));
            }
            let pf = sq.file();
            let ahead_on_file = FILES[pf as usize] & ranks_ahead_mask(color, sq.rank());
            if (us_occ & ahead_on_file).is_empty() {
                if let Some(promo_sq) = Square::from_coords(pf, promo_rank) {
                    let steps = if rel_rank == 1 {
                        5
                    } else {
                        7 - rel_rank as i32
                    };
                    let enemy_dist = chebyshev_distance(enemy_king_sq, promo_sq);
                    let tempo = i32::from(board.side_to_move() != color);
                    if enemy_dist > steps + tempo {
                        acc.add_fixed(Score::new(0, 500));
                    }
                }
            }
        }
    }

    let center_pawns = (our_pawns & CORE_CENTER).count() as i32;
    let center_pawn_ctrl = (our_pawn_ctrl & CORE_CENTER).count() as i32;
    if center_pawns != 0 {
        acc.add_feat(FEAT_CENTER_PAWN, center_pawns);
    }
    if center_pawn_ctrl != 0 {
        acc.add_feat(FEAT_CENTER_PAWN_CTRL, center_pawn_ctrl);
    }

    // Threats from pawns.
    let p_minor = (our_pawn_ctrl & (their_knights | their_bishops)).count() as i32;
    let p_rook = (our_pawn_ctrl & their_rooks).count() as i32;
    let p_queen = (our_pawn_ctrl & their_queens).count() as i32;
    if p_minor != 0 {
        acc.add_feat(FEAT_PAWN_ATK_MINOR, p_minor);
    }
    if p_rook != 0 {
        acc.add_feat(FEAT_PAWN_ATK_ROOK, p_rook);
    }
    if p_queen != 0 {
        acc.add_feat(FEAT_PAWN_ATK_QUEEN, p_queen);
    }

    let enemy_king_zone = king_attacks(enemy_king_sq) | Bitboard::from_square(enemy_king_sq);
    let mut king_attackers = 0i32;
    let mut king_attack_weight = 0i32;
    let mut minor_atk = Bitboard::EMPTY;
    let mut rook_atk = Bitboard::EMPTY;

    for sq in board.pieces(color, PieceType::Knight) {
        let attacks = knight_attacks(sq);
        minor_atk |= attacks;
        let mob = ((attacks & safe_mobility_area).count() as usize).min(8);
        acc.add_feat(FEAT_KNIGHT_MOB + mob, 1);
        let cc = (attacks & CORE_CENTER).count() as i32;
        if cc != 0 {
            acc.add_feat(FEAT_KNIGHT_CENTER_CTRL, cc);
        }
        if is_knight_outpost(sq, color, our_pawns, their_pawns) {
            acc.add_feat(FEAT_KNIGHT_OUTPOST, 1);
            if CENTRAL_FILES.contains(sq) {
                acc.add_feat(FEAT_KNIGHT_CENTER_OUTPOST, 1);
            }
        }
        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 2;
        }
    }

    for sq in board.pieces(color, PieceType::Bishop) {
        let attacks = bishop_attacks(sq, all_occ);
        minor_atk |= attacks;
        let mob = ((attacks & safe_mobility_area).count() as usize).min(13);
        acc.add_feat(FEAT_BISHOP_MOB + mob, 1);
        let cc = (attacks & CORE_CENTER).count() as i32;
        if cc != 0 {
            acc.add_feat(FEAT_BISHOP_CENTER_CTRL, cc);
        }
        let color_mask = if sq.is_dark() {
            DARK_SQUARES
        } else {
            LIGHT_SQUARES
        };
        let same_pawns = (our_pawns & color_mask).count() as i32;
        if same_pawns != 0 {
            acc.add_feat(FEAT_BAD_BISHOP_PAWN, same_pawns);
        }
        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 2;
        }
    }

    let enemy_on_back_rank = relative_rank(!color, enemy_king_sq) == 0;
    let seventh_rank = RANKS[if color == Color::White { 6 } else { 1 }];
    let enemy_pawns_on_7th = (their_pawns & seventh_rank).is_not_empty();

    for sq in our_rooks {
        let attacks = rook_attacks(sq, all_occ);
        rook_atk |= attacks;
        let mob = ((attacks & safe_mobility_area).count() as usize).min(14);
        acc.add_feat(FEAT_ROOK_MOB + mob, 1);

        let file_mask = FILES[sq.file() as usize];
        if (our_pawns & file_mask).is_empty() {
            if (their_pawns & file_mask).is_empty() {
                acc.add_feat(FEAT_ROOK_OPEN, 1);
            } else {
                acc.add_feat(FEAT_ROOK_SEMI_OPEN, 1);
            }
        }
        if relative_rank(color, sq) == 6 && (enemy_on_back_rank || enemy_pawns_on_7th) {
            acc.add_feat(FEAT_ROOK_7TH, 1);
        }
        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 3;
        }
    }

    for sq in board.pieces(color, PieceType::Queen) {
        let attacks = bishop_attacks(sq, all_occ) | rook_attacks(sq, all_occ);
        let mob = ((attacks & safe_mobility_area).count() as usize).min(27);
        acc.add_feat(FEAT_QUEEN_MOB + mob, 1);
        if (attacks & enemy_king_zone).is_not_empty() {
            king_attackers += 1;
            king_attack_weight += 5;
        }
    }

    // Minor/rook threats.
    let m_rook = (minor_atk & their_rooks).count() as i32;
    let m_queen = (minor_atk & their_queens).count() as i32;
    let r_queen = (rook_atk & their_queens).count() as i32;
    if m_rook != 0 {
        acc.add_feat(FEAT_MINOR_ATK_ROOK, m_rook);
    }
    if m_queen != 0 {
        acc.add_feat(FEAT_MINOR_ATK_QUEEN, m_queen);
    }
    if r_queen != 0 {
        acc.add_feat(FEAT_ROOK_ATK_QUEEN, r_queen);
    }

    if king_attackers >= 2 {
        acc.add_feat(FEAT_KING_ATK_LIN, king_attackers * king_attack_weight);
        acc.add_feat(
            FEAT_KING_ATK_QUAD,
            (king_attack_weight * king_attack_weight).min(180),
        );
    }

    // Space in middlegame.
    if non_pawn_material(board, color) + non_pawn_material(board, !color) >= 2_400 {
        let zone = if color == Color::White {
            SPACE_WHITE
        } else {
            SPACE_BLACK
        };
        let safe_sq = (zone & !our_pawns & !enemy_pawn_ctrl).count() as i32;
        if safe_sq != 0 {
            acc.add_feat(FEAT_SPACE, safe_sq);
        }
    }

    // Own king shelter, open files, and enemy pawn storm.
    let king_file = our_king_sq.file();
    let f_start = king_file.saturating_sub(1);
    let f_end = (king_file + 1).min(7);
    let king_rel_rank = relative_rank(color, our_king_sq);
    let (shield_r1, shield_r2) = match color {
        Color::White => (RANKS[1], RANKS[2]),
        Color::Black => (RANKS[6], RANKS[5]),
    };

    for f in f_start..=f_end {
        let file_mask = FILES[f as usize];
        if king_rel_rank <= 1 {
            if (our_pawns & file_mask & shield_r1).is_not_empty() {
                acc.add_feat(FEAT_KING_SHIELD_R1, 1);
            } else if (our_pawns & file_mask & shield_r2).is_not_empty() {
                acc.add_feat(FEAT_KING_SHIELD_R2, 1);
            } else {
                acc.add_feat(FEAT_KING_SHIELD_MISSING, 1);
            }
            for esq in their_pawns & file_mask {
                let er = relative_rank(color, esq);
                if er == 2 {
                    acc.add_feat(FEAT_KING_PAWN_STORM, 2);
                } else if er == 3 {
                    acc.add_feat(FEAT_KING_PAWN_STORM, 1);
                }
            }
        }
        if (our_pawns & file_mask).is_empty() {
            if (their_pawns & file_mask).is_empty() {
                acc.add_feat(FEAT_KING_OPEN_FILE, 1);
            } else {
                acc.add_feat(FEAT_KING_SEMI_OPEN_FILE, 1);
            }
        }
    }

    // Endgame bare-king and KBN / KQKR rule-based conversion terms.
    if config.use_eg_king_activity {
        let their_bare_king = (their_occ ^ Bitboard::from_square(enemy_king_sq)).is_empty();
        if their_bare_king && !board.is_insufficient_material() {
            let ef = (enemy_king_sq.file() as i32) * 2 - 7;
            let er = (enemy_king_sq.rank() as i32) * 2 - 7;
            let center_dist = ef.abs().max(er.abs());
            let kf_dist = (our_king_sq.file() as i32 - enemy_king_sq.file() as i32).abs();
            let kr_dist = (our_king_sq.rank() as i32 - enemy_king_sq.rank() as i32).abs();
            let manhattan = kf_dist + kr_dist;

            let our_b = board.pieces(color, PieceType::Bishop);
            let our_n = board.pieces(color, PieceType::Knight);
            let is_kbn = config.use_conversion_terms
                && our_pawns.is_empty()
                && board.pieces(color, PieceType::Queen).is_empty()
                && our_rooks.is_empty()
                && our_b.count() == 1
                && our_n.count() == 1;
            if is_kbn {
                let bishop_is_dark = (our_b & DARK_SQUARES).is_not_empty();
                let (c1, c2) = if bishop_is_dark {
                    (crate::constants::squares::A1, crate::constants::squares::H8)
                } else {
                    (crate::constants::squares::A8, crate::constants::squares::H1)
                };
                let d1 = (enemy_king_sq.file() as i32 - c1.file() as i32).abs()
                    + (enemy_king_sq.rank() as i32 - c1.rank() as i32).abs();
                let d2 = (enemy_king_sq.file() as i32 - c2.file() as i32).abs()
                    + (enemy_king_sq.rank() as i32 - c2.rank() as i32).abs();
                let corner_dist = d1.min(d2);
                acc.add_fixed(Score::new(
                    0,
                    (3 - corner_dist) * 35 + center_dist * 8 + (14 - manhattan) * 6,
                ));
            } else if config.use_conversion_terms {
                acc.add_fixed(Score::new(0, center_dist * 10 + (14 - manhattan) * 6));
            } else {
                acc.add_fixed(Score::new(0, center_dist * 8 + (14 - manhattan) * 4));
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
                acc.add_fixed(Score::new(0, center_dist * 10 + (14 - manhattan) * 6));
            }
        }
    }
}

/// Computes cached EvalV2 pawn structure score and passed pawn bitboards.
#[inline]
pub(crate) fn evaluate_v2_pawn_structure(
    white_pawns: Bitboard,
    black_pawns: Bitboard,
    use_connected: bool,
) -> (Score, [Bitboard; 2]) {
    let mut acc = FastAccum {
        weights: &DEFAULT_WEIGHTS,
        score: Score::ZERO,
    };
    let w_passed = accumulate_pawn_structure(
        white_pawns,
        black_pawns,
        Color::White,
        use_connected,
        &mut acc,
    );
    let w_score = acc.score;

    acc.score = Score::ZERO;
    let b_passed = accumulate_pawn_structure(
        black_pawns,
        white_pawns,
        Color::Black,
        use_connected,
        &mut acc,
    );
    (w_score - acc.score, [w_passed, b_passed])
}

/// Evaluates `board` with tuned EvalV2 weights using `board.psqt_mg()/eg()` and cached `pawn_score`.
#[inline]
pub(crate) fn evaluate_v2_with_pawn_terms(
    board: &Board,
    config: &EvalConfig,
    pawn_score: Score,
    passed: [Bitboard; 2],
) -> i32 {
    let mut acc = FastAccum {
        weights: &DEFAULT_WEIGHTS,
        score: Score::new(board.psqt_mg(), board.psqt_eg()) + pawn_score,
    };
    accumulate_side(
        board,
        Color::White,
        passed[Color::White.index()],
        config,
        false,
        &mut acc,
    );
    let w_total = acc.score;

    acc.score = Score::ZERO;
    accumulate_side(
        board,
        Color::Black,
        passed[Color::Black.index()],
        config,
        false,
        &mut acc,
    );
    let total = w_total - acc.score;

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

/// Evaluates `board` with explicit [`EvalWeights`] (used to verify feature/runtime parity).
pub fn evaluate_with_weights(board: &Board, weights: &EvalWeights, config: &EvalConfig) -> i32 {
    let mut acc = FastAccum {
        weights,
        score: Score::ZERO,
    };
    let white_pawns = board.pieces(Color::White, PieceType::Pawn);
    let black_pawns = board.pieces(Color::Black, PieceType::Pawn);

    let w_passed = if white_pawns.is_empty() && black_pawns.is_empty() {
        Bitboard::EMPTY
    } else {
        accumulate_pawn_structure(
            white_pawns,
            black_pawns,
            Color::White,
            config.use_connected_pawns,
            &mut acc,
        )
    };
    accumulate_side(board, Color::White, w_passed, config, true, &mut acc);
    let w_score = acc.score;

    acc.score = Score::ZERO;
    let b_passed = if white_pawns.is_empty() && black_pawns.is_empty() {
        Bitboard::EMPTY
    } else {
        accumulate_pawn_structure(
            black_pawns,
            white_pawns,
            Color::Black,
            config.use_connected_pawns,
            &mut acc,
        )
    };
    accumulate_side(board, Color::Black, b_passed, config, true, &mut acc);
    let total = w_score - acc.score;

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

/// Extracts sparse white-POV linear feature coefficients and scaling metadata for Texel tuning.
pub fn trace_eval_features(
    board: &Board,
    baseline: &EvalWeights,
    config: &EvalConfig,
) -> EvalTrace {
    let mut acc = TraceAccum {
        terms: [0i32; NUM_FEATS],
        fixed: Score::ZERO,
        sign: 1,
    };
    let white_pawns = board.pieces(Color::White, PieceType::Pawn);
    let black_pawns = board.pieces(Color::Black, PieceType::Pawn);

    let w_passed = if white_pawns.is_empty() && black_pawns.is_empty() {
        Bitboard::EMPTY
    } else {
        accumulate_pawn_structure(white_pawns, black_pawns, Color::White, true, &mut acc)
    };
    accumulate_side(board, Color::White, w_passed, config, true, &mut acc);

    acc.sign = -1;
    let b_passed = if white_pawns.is_empty() && black_pawns.is_empty() {
        Bitboard::EMPTY
    } else {
        accumulate_pawn_structure(black_pawns, white_pawns, Color::Black, true, &mut acc)
    };
    accumulate_side(board, Color::Black, b_passed, config, true, &mut acc);

    let mut total = acc.fixed;
    let mut coeffs = Vec::with_capacity(48);
    for (idx, &c) in acc.terms.iter().enumerate() {
        if c != 0 {
            total.mg += baseline.mg[idx] * c;
            total.eg += baseline.eg[idx] * c;
            coeffs.push((idx as u16, c as i16));
        }
    }

    let phase = board.raw_game_phase().clamp(0, TOTAL_PHASE);
    let raw_white_pov = (total.mg * phase + total.eg * (TOTAL_PHASE - phase)) / TOTAL_PHASE;
    let scale_pct = if config.use_endgame_scaling {
        endgame_scale_factor(board, raw_white_pov, config.use_eval_scale_v2)
    } else {
        100
    };
    let white_pov_seeded = (raw_white_pov * scale_pct) / 100;

    EvalTrace {
        coeffs,
        fixed_mg: acc.fixed.mg,
        fixed_eg: acc.fixed.eg,
        phase,
        scale_pct,
        white_pov_seeded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bitboard::init_tables;

    #[test]
    fn fast_eval_matches_sparse_trace_dot_product_exactly() {
        init_tables();
        let seeded = EvalWeights::seeded_baseline();
        let tuned = EvalWeights::tuned();
        let cfg = EvalConfig::default();
        let mut table = crate::evaluation::PawnTable::new();
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "5R2/8/5r2/5kp1/7p/5P2/6K1/8 w - - 12 61",
            "8/8/8/8/3k4/2R5/1p2r3/1K6 w - - 14 76",
            "7k/8/5K2/8/8/8/6N1/5B2 w - - 0 1",
            "4k3/2p2p2/8/3P4/2P5/8/5PPP/4K3 b - - 0 1",
        ] {
            let b = Board::from_fen(fen).unwrap();
            let direct = evaluate_with_weights(&b, &seeded, &cfg);
            let tr = trace_eval_features(&b, &seeded, &cfg);
            let stm_seeded = if b.side_to_move() == Color::White {
                tr.white_pov_seeded
            } else {
                -tr.white_pov_seeded
            };
            assert_eq!(direct, stm_seeded, "seeded mismatch on {fen}");

            let via_psqt = crate::evaluation::evaluate_with_config(&b, &cfg);
            let via_cache = crate::evaluation::evaluate_with_cache(&b, &cfg, &mut table);
            let via_weights = evaluate_with_weights(&b, &tuned, &cfg);
            assert_eq!(via_psqt, via_weights, "PSQT parity mismatch on {fen}");
            assert_eq!(via_cache, via_weights, "cache parity mismatch on {fen}");
        }
        assert_eq!(evaluate_with_weights(&Board::startpos(), &tuned, &cfg), 0);
    }
}
