//! Tapered static evaluation (midgame/endgame interpolation, pawn structure,
//! passed pawns, bishop pair, mobility, king safety, center control, piece activity).

use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

use crate::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, rook_attacks, Bitboard, FILES,
    FILE_C, FILE_D, FILE_E, FILE_F, RANKS, RANK_4, RANK_5,
};
use crate::board::Board;
use crate::constants::{Color, PieceType, Square};

/// Midgame and endgame packed evaluation pair (`Copy` value type passed by register).
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default)]
struct Score {
    mg: i32,
    eg: i32,
}

impl Score {
    const ZERO: Score = Score { mg: 0, eg: 0 };
    #[inline] const fn new(mg: i32, eg: i32) -> Self { Self { mg, eg } }
}

impl Add for Score {
    type Output = Self;
    #[inline] fn add(self, rhs: Self) -> Self { Self::new(self.mg + rhs.mg, self.eg + rhs.eg) }
}
impl AddAssign for Score {
    #[inline] fn add_assign(&mut self, rhs: Self) { self.mg += rhs.mg; self.eg += rhs.eg; }
}
impl Sub for Score {
    type Output = Self;
    #[inline] fn sub(self, rhs: Self) -> Self { Self::new(self.mg - rhs.mg, self.eg - rhs.eg) }
}
impl SubAssign for Score {
    #[inline] fn sub_assign(&mut self, rhs: Self) { self.mg -= rhs.mg; self.eg -= rhs.eg; }
}
impl Neg for Score {
    type Output = Self;
    #[inline] fn neg(self) -> Self { Self::new(-self.mg, -self.eg) }
}

const TOTAL_PHASE: i32 = 24;
const PHASE_WEIGHTS: [i32; 6] = [0, 1, 1, 2, 4, 0];

const MG_VALUES: [i32; 6] = [100, 320, 330, 500, 900, 0];
const EG_VALUES: [i32; 6] = [120, 310, 330, 520, 950, 0];

const CORE_CENTER: Bitboard = Bitboard((FILE_D.0 | FILE_E.0) & (RANK_4.0 | RANK_5.0));
const CENTRAL_FILES: Bitboard = Bitboard(FILE_C.0 | FILE_D.0 | FILE_E.0 | FILE_F.0);

const ADJACENT_FILES: [Bitboard; 8] = [
    FILES[1],
    Bitboard(FILES[0].0 | FILES[2].0),
    Bitboard(FILES[1].0 | FILES[3].0),
    Bitboard(FILES[2].0 | FILES[4].0),
    Bitboard(FILES[3].0 | FILES[5].0),
    Bitboard(FILES[4].0 | FILES[6].0),
    Bitboard(FILES[5].0 | FILES[7].0),
    FILES[6],
];

const PASSED_BONUS_MG: [i32; 8] = [0, 5, 10, 20, 35, 60, 100, 0];
const PASSED_BONUS_EG: [i32; 8] = [0, 10, 20, 40, 70, 115, 175, 0];

#[rustfmt::skip]
const PAWN_MG_PST: [i32; 64] = [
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
const PAWN_EG_PST: [i32; 64] = [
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
const KNIGHT_PST: [i32; 64] = [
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
const BISHOP_PST: [i32; 64] = [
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
const ROOK_PST: [i32; 64] = [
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
const QUEEN_PST: [i32; 64] = [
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
const KING_MG_PST: [i32; 64] = [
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
const KING_EG_PST: [i32; 64] = [
    -50, -40, -30, -20, -20, -30, -40, -50,
    -30, -20, -10,   0,   0, -10, -20, -30,
    -30, -10,  20,  30,  30,  20, -10, -30,
    -30, -10,  30,  40,  40,  30, -10, -30,
    -30, -10,  30,  40,  40,  30, -10, -30,
    -30, -10,  20,  30,  30,  20, -10, -30,
    -30, -30,   0,   0,   0,   0, -30, -30,
    -50, -30, -30, -30, -30, -30, -30, -50,
];

#[inline]
fn pst_index(color: Color, sq: Square) -> usize {
    match color {
        Color::White => sq.flip_rank().index(),
        Color::Black => sq.index(),
    }
}

#[inline]
fn relative_rank(color: Color, sq: Square) -> u8 {
    match color {
        Color::White => sq.rank(),
        Color::Black => 7 - sq.rank(),
    }
}

fn ranks_ahead_mask(color: Color, rank: u8) -> Bitboard {
    let mut mask = Bitboard::EMPTY;
    match color {
        Color::White => {
            for r in (rank + 1)..8 {
                mask |= RANKS[r as usize];
            }
        }
        Color::Black => {
            for r in 0..rank {
                mask |= RANKS[r as usize];
            }
        }
    }
    mask
}

fn ranks_behind_or_equal_mask(color: Color, rank: u8) -> Bitboard {
    let mut mask = Bitboard::EMPTY;
    match color {
        Color::White => {
            for r in 0..=rank {
                mask |= RANKS[r as usize];
            }
        }
        Color::Black => {
            for r in rank..8 {
                mask |= RANKS[r as usize];
            }
        }
    }
    mask
}

fn pawn_attacks_all(pawns: Bitboard, color: Color) -> Bitboard {
    match color {
        Color::White => pawns.north_east() | pawns.north_west(),
        Color::Black => pawns.south_east() | pawns.south_west(),
    }
}

/// Evaluates `board` in centipawns from the side-to-move's perspective.
pub fn evaluate(board: &Board) -> i32 {
    let mut total = Score::ZERO;
    let mut phase = 0i32;

    for color in Color::ALL {
        let sign = if color == Color::White { 1 } else { -1 };
        let (side_score, side_phase) = evaluate_side(board, color);
        if sign > 0 {
            total += side_score;
        } else {
            total -= side_score;
        }
        phase += side_phase;
    }

    let clamped_phase = phase.clamp(0, TOTAL_PHASE);
    let white_pov =
        (total.mg * clamped_phase + total.eg * (TOTAL_PHASE - clamped_phase)) / TOTAL_PHASE;

    if board.side_to_move() == Color::White {
        white_pov
    } else {
        -white_pov
    }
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

fn evaluate_side(board: &Board, color: Color) -> (Score, i32) {
    let mut score = Score::ZERO;
    let mut phase = 0i32;

    let us_occ = board.color_occupancy(color);
    let all_occ = board.all_occupancy();
    let our_pawns = board.pieces(color, PieceType::Pawn);
    let their_pawns = board.pieces(!color, PieceType::Pawn);
    let enemy_pawn_ctrl = pawn_attacks_all(their_pawns, !color);
    let safe_mobility_area = !us_occ & !enemy_pawn_ctrl;

    // 1. Material, PSTs, and game phase accumulation.
    for pt in PieceType::ALL {
        let bb = board.pieces(color, pt);
        phase += (bb.count() as i32) * PHASE_WEIGHTS[pt.index()];
        let mat_mg = MG_VALUES[pt.index()];
        let mat_eg = EG_VALUES[pt.index()];

        for sq in bb {
            let idx = pst_index(color, sq);
            let (pst_mg, pst_eg) = match pt {
                PieceType::Pawn => (PAWN_MG_PST[idx], PAWN_EG_PST[idx]),
                PieceType::Knight => (KNIGHT_PST[idx], KNIGHT_PST[idx]),
                PieceType::Bishop => (BISHOP_PST[idx], BISHOP_PST[idx]),
                PieceType::Rook => (ROOK_PST[idx], ROOK_PST[idx]),
                PieceType::Queen => (QUEEN_PST[idx], QUEEN_PST[idx]),
                PieceType::King => (KING_MG_PST[idx], KING_EG_PST[idx]),
            };
            score += Score::new(mat_mg + pst_mg, mat_eg + pst_eg);
        }
    }

    // 2. Bishop pair.
    if board.pieces(color, PieceType::Bishop).count() >= 2 {
        score += Score::new(30, 50);
    }

    // 3. Pawn structure (doubled, isolated, backward) & passed pawns.
    score += evaluate_pawns(our_pawns, their_pawns, all_occ, color);

    // 4. Center control (pawns occupying core center + pawn attacks on core center).
    let center_pawns = (our_pawns & CORE_CENTER).count() as i32;
    let center_pawn_ctrl = (pawn_attacks_all(our_pawns, color) & CORE_CENTER).count() as i32;
    score += Score::new(center_pawns * 15 + center_pawn_ctrl * 6, center_pawns * 5);

    // 5. Piece activity (mobility, knight outposts, rooks on open/semi-open files & 7th, king safety).
    let enemy_king_sq = board.king_square(!color);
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
    score += evaluate_king_safety(board.king_square(color), color, our_pawns, their_pawns);

    (score, phase)
}

fn evaluate_pawns(
    our_pawns: Bitboard,
    their_pawns: Bitboard,
    all_occ: Bitboard,
    color: Color,
) -> Score {
    let mut score = Score::ZERO;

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
            score += Score::new(PASSED_BONUS_MG[rel_rank], PASSED_BONUS_EG[rel_rank]);
            if (pawn_attacks(!color, sq) & our_pawns).is_not_empty() {
                score += Score::new(6, 12);
            }
            if let Some(stop_sq) = sq.offset(0, color.pawn_push_delta().signum()) {
                if !all_occ.contains(stop_sq) {
                    score += Score::new(0, 10);
                }
            }
        }
    }

    score
}

fn is_knight_outpost(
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
        let ranks: Vec<String> = f[0].split('/').rev().map(|r| {
            r.chars().map(|ch| match ch {
                'A'..='Z' => ch.to_ascii_lowercase(),
                'a'..='z' => ch.to_ascii_uppercase(),
                _ => ch,
            }).collect()
        }).collect();
        let stm = if f[1] == "w" { "b" } else { "w" };
        let castling: String = if f[2] == "-" { "-".into() } else {
            [('k', 'K'), ('q', 'Q'), ('K', 'k'), ('Q', 'q')]
                .into_iter().filter(|&(s, _)| f[2].contains(s)).map(|(_, d)| d).collect()
        };
        let ep = if f[3] == "-" { "-".into() } else {
            Square::from_algebraic(f[3]).unwrap().flip_rank().to_string()
        };
        format!("{} {} {} {} {} {}", ranks.join("/"), stm, castling, ep, f[4], f[5])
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
        ] {
            assert_eq!(ev(fen), ev(&mirror_fen(fen)), "eval asymmetry on {fen}");
        }
    }

    #[test]
    fn tapered_game_phase_scoring() {
        init_tables();
        assert_eq!(game_phase(&Board::startpos()), 24);
        assert_eq!(game_phase(&Board::from_fen("4k3/4p3/8/8/8/8/4P3/4K3 w - - 0 1").unwrap()), 0);
        assert!(ev("7k/8/8/8/4K3/8/8/8 w - - 0 1") > ev("7k/8/8/8/8/8/8/6K1 w - - 0 1"));
    }

    #[test]
    fn pawn_structure_and_passed_pawns() {
        init_tables();
        assert!(ev("4k3/2p2p2/8/8/8/8/2PP4/4K3 w - - 0 1") > ev("4k3/2p2p2/8/8/8/2P5/2P5/4K3 w - - 0 1"));
        assert!(ev("4k3/8/8/8/8/8/2PP4/4K3 w - - 0 1") > ev("4k3/8/8/8/8/8/P2P4/4K3 w - - 0 1"));
        assert!(ev("4k3/2pp4/8/4p3/8/2PP4/8/4K3 w - - 0 1") > ev("4k3/2pp4/8/4p3/2P5/3P4/8/4K3 w - - 0 1"));
        assert!(ev("4k3/8/3P4/8/8/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/3P4/8/8/4K3 w - - 0 1"));
    }

    #[test]
    fn bishop_pair_mobility_and_center_control() {
        init_tables();
        assert!(ev("4k3/8/8/8/8/8/2BB4/4K3 w - - 0 1") > ev("4k3/8/8/8/8/8/2BN4/4K3 w - - 0 1") + 25);
        assert!(ev("4k3/8/8/8/3B4/8/PPPPPPPP/4K3 w - - 0 1") > ev("4k3/8/8/8/8/8/PPPPPPPP/B3K3 w - - 0 1"));
        assert!(ev("4k3/8/8/8/3PP3/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/P6P/8/8/4K3 w - - 0 1"));
    }

    #[test]
    fn king_safety_and_piece_activity() {
        init_tables();
        assert!(ev("4k3/8/8/8/8/8/5PPP/6K1 w - - 0 1") > ev("4k3/8/8/8/8/8/8/6K1 w - - 0 1"));
        assert!(ev("4k3/8/8/8/q6r/8/8/6K1 w - - 0 1") > ev("4k3/8/8/8/4q2r/8/8/6K1 w - - 0 1"));
        assert!(ev("4k3/p7/8/8/8/8/P7/3RK3 w - - 0 1") > ev("4k3/3p4/8/8/8/8/3P4/3RK3 w - - 0 1"));
        assert!(ev("4k3/1R6/8/8/8/8/8/4K3 w - - 0 1") > ev("4k3/8/8/8/8/1R6/8/4K3 w - - 0 1"));
        assert!(ev("4k3/8/8/3N4/2P5/8/8/4K3 w - - 0 1") > ev("4k3/2p5/8/3N4/2P5/8/8/4K3 w - - 0 1"));
    }
}
