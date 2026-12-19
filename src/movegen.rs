//! Pseudo-legal, legal, and tactical move generation, legality checks, and perft.

use crate::bitboard::{
    between_bb, bishop_attacks, king_attacks, knight_attacks, line_bb, pawn_attacks, queen_attacks,
    rook_attacks, Bitboard, RANK_1, RANK_2, RANK_4, RANK_5, RANK_7, RANK_8,
};
use crate::board::Board;
use crate::chess_move::{Move, MoveFlags, MoveList};
use crate::constants::{Color, PieceType, Square};

/// Controls which subsets of moves are emitted by the generator.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum GenMode {
    /// All moves (quiet, captures, promotions, castling, en passant).
    All,
    /// Captures (including en passant) and promotions (quiet + capturing) for quiescence search.
    CapturesAndPromotions,
    /// Captures only (including en passant and capturing promotions).
    CapturesOnly,
}

/// Game-state classification with respect to legal move availability.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum GameStatus {
    Ongoing,
    Checkmate,
    Stalemate,
}

/// Precomputed check and pin information for fast O(1) legality testing in a position.
#[derive(Copy, Clone, Debug)]
pub struct LegalityContext {
    king_sq: Square,
    checkers: Bitboard,
    num_checkers: u32,
    evasion_mask: Bitboard,
    pinned: Bitboard,
}

impl LegalityContext {
    /// Computes checkers, evasion ray mask, and pinned friendly pieces for `board`.
    pub fn new(board: &Board) -> Self {
        let us = board.side_to_move();
        let them = !us;
        let king_sq = board.king_square(us);
        let all_occ = board.all_occupancy();
        let us_occ = board.color_occupancy(us);

        let checkers = (pawn_attacks(us, king_sq) & board.pieces(them, PieceType::Pawn))
            | (knight_attacks(king_sq) & board.pieces(them, PieceType::Knight))
            | (bishop_attacks(king_sq, all_occ) & board.diag_sliders(them))
            | (rook_attacks(king_sq, all_occ) & board.ortho_sliders(them));

        let num_checkers = checkers.count();
        let evasion_mask = if num_checkers == 1 {
            let checker_sq = checkers.lsb().expect("num_checkers == 1");
            between_bb(king_sq, checker_sq) | Bitboard::from_square(checker_sq)
        } else {
            Bitboard::ALL
        };

        let mut pinned = Bitboard::EMPTY;
        let xray_pinners = (bishop_attacks(king_sq, Bitboard::EMPTY) & board.diag_sliders(them))
            | (rook_attacks(king_sq, Bitboard::EMPTY) & board.ortho_sliders(them));

        for pinner_sq in xray_pinners {
            let blockers = between_bb(king_sq, pinner_sq) & all_occ;
            if blockers.count() == 1 {
                pinned |= blockers & us_occ;
            }
        }

        Self {
            king_sq,
            checkers,
            num_checkers,
            evasion_mask,
            pinned,
        }
    }

    /// Returns `true` if the side to move is in check.
    #[inline]
    pub const fn in_check(&self) -> bool {
        self.num_checkers > 0
    }

    /// Bitboard of enemy pieces giving check.
    #[inline]
    pub const fn checkers(&self) -> Bitboard {
        self.checkers
    }

    /// Returns `true` if a pseudo-legal move `mv` on `board` is strictly legal.
    pub fn is_legal(&self, board: &Board, mv: Move) -> bool {
        let us = board.side_to_move();
        let them = !us;
        let from = mv.from_sq();
        let to = mv.to_sq();
        let all_occ = board.all_occupancy();

        if from == self.king_sq {
            if mv.is_castle() {
                if self.num_checkers > 0 {
                    return false;
                }
                let rank = us.back_rank();
                let transit_file = if mv.is_kingside_castle() { 5 } else { 3 };
                let transit_sq = Square::from_coords(transit_file, rank).expect("valid transit sq");
                return !board.is_square_attacked(transit_sq, them)
                    && !board.is_square_attacked(to, them);
            }
            let occ_without_king = all_occ ^ Bitboard::from_square(self.king_sq);
            return !board.is_square_attacked_with_occ(to, them, occ_without_king, Bitboard::ALL);
        }

        if self.num_checkers >= 2 {
            return false;
        }

        if mv.is_en_passant() {
            let cap_sq = Square::from_coords(to.file(), from.rank()).expect("valid ep cap sq");
            let occ_after = (all_occ ^ Bitboard::from_square(from) ^ Bitboard::from_square(cap_sq))
                | Bitboard::from_square(to);
            let active_enemies = !Bitboard::from_square(cap_sq);
            return !board.is_square_attacked_with_occ(
                self.king_sq,
                them,
                occ_after,
                active_enemies,
            );
        }

        if self.num_checkers == 1 && !self.evasion_mask.contains(to) {
            return false;
        }

        if self.pinned.contains(from) && !line_bb(self.king_sq, from).contains(to) {
            return false;
        }

        true
    }
}

/// Generates all pseudo-legal moves into `list` (clearing `list` first).
pub fn generate_pseudo_legal(board: &Board, list: &mut MoveList) {
    generate_pseudo_with_mode(board, list, GenMode::All);
}

/// Generates pseudo-legal captures only into `list` (clearing `list` first).
pub fn generate_pseudo_captures(board: &Board, list: &mut MoveList) {
    generate_pseudo_with_mode(board, list, GenMode::CapturesOnly);
}

/// Generates pseudo-legal captures and promotions into `list` (clearing `list` first).
pub fn generate_pseudo_tactical(board: &Board, list: &mut MoveList) {
    generate_pseudo_with_mode(board, list, GenMode::CapturesAndPromotions);
}

/// Generates all strictly legal moves into `list` (clearing `list` first).
pub fn generate_legal(board: &Board, list: &mut MoveList) {
    generate_legal_with_mode(board, list, GenMode::All);
}

/// Generates all strictly legal captures (including en passant and promo-captures) into `list`.
pub fn generate_legal_captures(board: &Board, list: &mut MoveList) {
    generate_legal_with_mode(board, list, GenMode::CapturesOnly);
}

/// Generates all strictly legal captures and promotions into `list`.
pub fn generate_legal_tactical(board: &Board, list: &mut MoveList) {
    generate_legal_with_mode(board, list, GenMode::CapturesAndPromotions);
}

fn generate_legal_with_mode(board: &Board, list: &mut MoveList, mode: GenMode) {
    let ctx = LegalityContext::new(board);
    let mut pseudo = MoveList::new();

    if ctx.num_checkers >= 2 {
        generate_king_moves(board, &mut pseudo, mode);
    } else {
        generate_pseudo_with_mode(board, &mut pseudo, mode);
    }

    list.clear();
    for &mv in &pseudo {
        if ctx.is_legal(board, mv) {
            list.push(mv);
        }
    }
}

/// Returns `true` if `mv` is a legal move in the current `board` position.
pub fn is_move_legal(board: &Board, mv: Move) -> bool {
    let mut list = MoveList::new();
    generate_legal(board, &mut list);
    list.contains(&mv)
}

/// Parses a UCI move string (e.g. `"e2e4"`, `"e7e8q"`) and verifies legality on `board`.
pub fn parse_uci_move(board: &Board, s: &str) -> Option<Move> {
    let bytes = s.as_bytes();
    if bytes.len() != 4 && bytes.len() != 5 {
        return None;
    }
    let from = Square::from_algebraic(&s[0..2])?;
    let to = Square::from_algebraic(&s[2..4])?;
    let promo = if bytes.len() == 5 {
        Some(PieceType::from_promotion_char(bytes[4] as char)?)
    } else {
        None
    };

    let mut legal = MoveList::new();
    generate_legal(board, &mut legal);
    legal
        .iter()
        .copied()
        .find(|m| m.from_sq() == from && m.to_sq() == to && m.promotion_piece() == promo)
}

/// Classifies the board as ongoing, checkmate, or stalemate.
pub fn game_status(board: &Board) -> GameStatus {
    let mut list = MoveList::new();
    generate_legal(board, &mut list);
    if list.is_empty() {
        if board.is_in_check() {
            GameStatus::Checkmate
        } else {
            GameStatus::Stalemate
        }
    } else {
        GameStatus::Ongoing
    }
}

/// Counts leaf nodes at `depth` from `board` (with depth-1 bulk counting).
pub fn perft(board: &mut Board, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }

    let mut moves = MoveList::new();
    generate_legal(board, &mut moves);

    if depth == 1 {
        return moves.len() as u64;
    }

    let mut nodes = 0u64;
    for &mv in &moves {
        board.make_move(mv);
        nodes += perft(board, depth - 1);
        board.unmake_move(mv);
    }
    nodes
}

/// Returns per-root-move node counts at `depth` for debugging move-generation mismatches.
pub fn perft_divide(board: &mut Board, depth: u32) -> Vec<(Move, u64)> {
    let mut moves = MoveList::new();
    generate_legal(board, &mut moves);
    let mut results = Vec::with_capacity(moves.len());

    for &mv in &moves {
        let count = if depth <= 1 {
            1
        } else {
            board.make_move(mv);
            let sub = perft(board, depth - 1);
            board.unmake_move(mv);
            sub
        };
        results.push((mv, count));
    }

    results
}

fn generate_pseudo_with_mode(board: &Board, list: &mut MoveList, mode: GenMode) {
    list.clear();
    let us = board.side_to_move();
    let them_occ = board.color_occupancy(!us);
    let all_occ = board.all_occupancy();
    let targets = match mode {
        GenMode::All => !board.color_occupancy(us),
        GenMode::CapturesAndPromotions | GenMode::CapturesOnly => them_occ,
    };

    generate_pawn_moves(board, list, mode);

    for &pt in &[
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
    ] {
        for from in board.pieces(us, pt) {
            let attacks = match pt {
                PieceType::Knight => knight_attacks(from),
                PieceType::Bishop => bishop_attacks(from, all_occ),
                PieceType::Rook => rook_attacks(from, all_occ),
                PieceType::Queen => queen_attacks(from, all_occ),
                _ => Bitboard::EMPTY,
            } & targets;

            for to in attacks {
                let flags = if them_occ.contains(to) {
                    MoveFlags::CAPTURE
                } else {
                    MoveFlags::QUIET
                };
                list.push(Move::new(from, to, flags));
            }
        }
    }

    generate_king_moves(board, list, mode);
}

fn generate_king_moves(board: &Board, list: &mut MoveList, mode: GenMode) {
    let us = board.side_to_move();
    let king_sq = board.king_square(us);
    let them_occ = board.color_occupancy(!us);
    let all_occ = board.all_occupancy();
    let targets = match mode {
        GenMode::All => !board.color_occupancy(us),
        GenMode::CapturesAndPromotions | GenMode::CapturesOnly => them_occ,
    };

    for to in king_attacks(king_sq) & targets {
        let flags = if them_occ.contains(to) {
            MoveFlags::CAPTURE
        } else {
            MoveFlags::QUIET
        };
        list.push(Move::new(king_sq, to, flags));
    }

    if mode != GenMode::All {
        return;
    }

    let rights = board.castling_rights();
    let rank = us.back_rank();
    let expected_king_sq = Square::from_coords(4, rank).expect("valid king sq");
    if king_sq != expected_king_sq {
        return;
    }

    if rights.has_kingside(us) {
        let f_sq = Square::from_coords(5, rank).expect("valid f sq");
        let g_sq = Square::from_coords(6, rank).expect("valid g sq");
        if !all_occ.contains(f_sq) && !all_occ.contains(g_sq) {
            list.push(Move::new(king_sq, g_sq, MoveFlags::KING_CASTLE));
        }
    }

    if rights.has_queenside(us) {
        let b_sq = Square::from_coords(1, rank).expect("valid b sq");
        let c_sq = Square::from_coords(2, rank).expect("valid c sq");
        let d_sq = Square::from_coords(3, rank).expect("valid d sq");
        if !all_occ.contains(b_sq) && !all_occ.contains(c_sq) && !all_occ.contains(d_sq) {
            list.push(Move::new(king_sq, c_sq, MoveFlags::QUEEN_CASTLE));
        }
    }
}

fn generate_pawn_moves(board: &Board, list: &mut MoveList, mode: GenMode) {
    let us = board.side_to_move();
    let pawns = board.pieces(us, PieceType::Pawn);
    if pawns.is_empty() {
        return;
    }

    let them_occ = board.color_occupancy(!us);
    let empty = !board.all_occupancy();

    let (promo_rank, pre_promo_rank, double_dest_rank, push_delta): (
        Bitboard,
        Bitboard,
        Bitboard,
        i8,
    ) = match us {
        Color::White => (RANK_8, RANK_7, RANK_4, 8),
        Color::Black => (RANK_1, RANK_2, RANK_5, -8),
    };

    let push_bb = |bb: Bitboard| -> Bitboard {
        match us {
            Color::White => bb.north(),
            Color::Black => bb.south(),
        }
    };

    // Quiet single and double pawn pushes.
    if mode == GenMode::All {
        let single = push_bb(pawns & !pre_promo_rank) & empty;
        for to in single {
            let from = Square::from_u8_masked((to.raw() as i8 - push_delta) as u8);
            list.push(Move::new(from, to, MoveFlags::QUIET));
        }

        let double = push_bb(single) & empty & double_dest_rank;
        for to in double {
            let from = Square::from_u8_masked((to.raw() as i8 - 2 * push_delta) as u8);
            list.push(Move::new(from, to, MoveFlags::DOUBLE_PUSH));
        }
    }

    // Quiet promotions.
    if mode != GenMode::CapturesOnly {
        let promo_pushes = push_bb(pawns & pre_promo_rank) & empty;
        for to in promo_pushes {
            let from = Square::from_u8_masked((to.raw() as i8 - push_delta) as u8);
            push_promotions(list, from, to, false);
        }
    }

    // Pawn diagonal captures (west and east).
    let (west_caps, west_delta, east_caps, east_delta): (Bitboard, i8, Bitboard, i8) = match us {
        Color::White => (
            pawns.north_west() & them_occ,
            7,
            pawns.north_east() & them_occ,
            9,
        ),
        Color::Black => (
            pawns.south_west() & them_occ,
            -9,
            pawns.south_east() & them_occ,
            -7,
        ),
    };

    for to in west_caps & !promo_rank {
        let from = Square::from_u8_masked((to.raw() as i8 - west_delta) as u8);
        list.push(Move::new(from, to, MoveFlags::CAPTURE));
    }
    for to in west_caps & promo_rank {
        let from = Square::from_u8_masked((to.raw() as i8 - west_delta) as u8);
        push_promotions(list, from, to, true);
    }

    for to in east_caps & !promo_rank {
        let from = Square::from_u8_masked((to.raw() as i8 - east_delta) as u8);
        list.push(Move::new(from, to, MoveFlags::CAPTURE));
    }
    for to in east_caps & promo_rank {
        let from = Square::from_u8_masked((to.raw() as i8 - east_delta) as u8);
        push_promotions(list, from, to, true);
    }

    // En passant captures.
    if let Some(ep_sq) = board.ep_square() {
        let ep_attackers = pawn_attacks(!us, ep_sq) & pawns;
        for from in ep_attackers {
            list.push(Move::new(from, ep_sq, MoveFlags::EN_PASSANT));
        }
    }
}

#[inline]
fn push_promotions(list: &mut MoveList, from: Square, to: Square, is_capture: bool) {
    for &promo in &PieceType::PROMOTIONS {
        list.push(Move::new_promotion(from, to, promo, is_capture));
    }
}
