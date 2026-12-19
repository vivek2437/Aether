//! Static Exchange Evaluation (SEE) with full sliding-piece x-ray support.

use crate::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, rook_attacks, Bitboard,
};
use crate::board::Board;
use crate::chess_move::Move;
use crate::constants::{Color, PieceType, Square, PIECE_VALUES};

/// Returns the centipawn material value used inside Static Exchange Evaluation.
#[inline]
const fn see_piece_value(pt: PieceType) -> i32 {
    PIECE_VALUES[pt.index()]
}

/// Computes all white and black pieces in `occupied` currently attacking `sq`.
#[inline]
fn all_attackers_to(board: &Board, sq: Square, occupied: Bitboard) -> Bitboard {
    let white_pawns = board.pieces(Color::White, PieceType::Pawn);
    let black_pawns = board.pieces(Color::Black, PieceType::Pawn);
    let knights = board.pieces(Color::White, PieceType::Knight)
        | board.pieces(Color::Black, PieceType::Knight);
    let kings =
        board.pieces(Color::White, PieceType::King) | board.pieces(Color::Black, PieceType::King);
    let bishops_queens = board.pieces(Color::White, PieceType::Bishop)
        | board.pieces(Color::Black, PieceType::Bishop)
        | board.pieces(Color::White, PieceType::Queen)
        | board.pieces(Color::Black, PieceType::Queen);
    let rooks_queens = board.pieces(Color::White, PieceType::Rook)
        | board.pieces(Color::Black, PieceType::Rook)
        | board.pieces(Color::White, PieceType::Queen)
        | board.pieces(Color::Black, PieceType::Queen);

    ((pawn_attacks(Color::Black, sq) & white_pawns)
        | (pawn_attacks(Color::White, sq) & black_pawns)
        | (knight_attacks(sq) & knights)
        | (king_attacks(sq) & kings)
        | (bishop_attacks(sq, occupied) & bishops_queens)
        | (rook_attacks(sq, occupied) & rooks_queens))
        & occupied
}

/// Computes `(initial_gain, piece_type_remaining_on_to)` before any recaptures.
#[inline]
fn initial_see(board: &Board, mv: Move) -> Option<(i32, PieceType)> {
    let from = mv.from_sq();
    let to = mv.to_sq();
    let attacker_piece = board.piece_on(from)?;
    let mut next_victim = attacker_piece.piece_type();

    let mut gain0 = if mv.is_en_passant() {
        see_piece_value(PieceType::Pawn)
    } else if let Some(cap) = board.piece_on(to) {
        see_piece_value(cap.piece_type())
    } else {
        0
    };

    if let Some(promo) = mv.promotion_piece() {
        gain0 += see_piece_value(promo) - see_piece_value(PieceType::Pawn);
        next_victim = promo;
    }

    Some((gain0, next_victim))
}

/// Evaluates the static material balance (centipawns) of the capture/promotion sequence starting with `mv`.
pub fn see(board: &Board, mv: Move) -> i32 {
    let Some((gain0, next_victim)) = initial_see(board, mv) else {
        return 0;
    };
    see_swap(board, mv, gain0, next_victim)
}

fn see_swap(board: &Board, mv: Move, gain0: i32, mut next_victim: PieceType) -> i32 {
    let from = mv.from_sq();
    let to = mv.to_sq();
    let us = board.side_to_move();

    let mut gain = [0i32; 32];
    gain[0] = gain0;

    let mut occupied = board.all_occupancy();
    occupied.clear(from);
    if mv.is_en_passant() {
        if let Some(ep_pawn_sq) = Square::from_coords(to.file(), from.rank()) {
            occupied.clear(ep_pawn_sq);
        }
    }

    let diag_xrayers = board.pieces(Color::White, PieceType::Bishop)
        | board.pieces(Color::Black, PieceType::Bishop)
        | board.pieces(Color::White, PieceType::Queen)
        | board.pieces(Color::Black, PieceType::Queen);
    let ortho_xrayers = board.pieces(Color::White, PieceType::Rook)
        | board.pieces(Color::Black, PieceType::Rook)
        | board.pieces(Color::White, PieceType::Queen)
        | board.pieces(Color::Black, PieceType::Queen);

    let mut attackers = all_attackers_to(board, to, occupied);
    let mut stm = !us;
    let mut depth = 1usize;

    while depth < gain.len() {
        let side_occ = board.color_occupancy(stm);
        let side_attackers = attackers & side_occ & occupied;
        if side_attackers.is_empty() {
            break;
        }

        let mut picked = None;
        for pt in PieceType::ALL {
            let candidates = side_attackers & board.pieces(stm, pt);
            if let Some(sq) = candidates.lsb() {
                picked = Some((pt, sq));
                break;
            }
        }
        let Some((lva_pt, lva_sq)) = picked else {
            break;
        };

        occupied.clear(lva_sq);
        attackers.clear(lva_sq);

        if matches!(
            lva_pt,
            PieceType::Pawn | PieceType::Bishop | PieceType::Queen
        ) {
            attackers |= bishop_attacks(to, occupied) & diag_xrayers & occupied;
        }
        if matches!(lva_pt, PieceType::Rook | PieceType::Queen) {
            attackers |= rook_attacks(to, occupied) & ortho_xrayers & occupied;
        }

        // A king capture is illegal if the opponent still has at least one attacker to `to`.
        if lva_pt == PieceType::King
            && (attackers & board.color_occupancy(!stm) & occupied).is_not_empty()
        {
            break;
        }

        gain[depth] = see_piece_value(next_victim) - gain[depth - 1];
        next_victim = lva_pt;
        stm = !stm;
        depth += 1;
    }

    while depth > 1 {
        depth -= 1;
        gain[depth - 1] = -((-gain[depth - 1]).max(gain[depth]));
    }

    gain[0]
}

/// Returns `true` if `see(board, mv) >= threshold`, short-circuiting trivial exchanges.
#[inline]
pub fn see_ge(board: &Board, mv: Move, threshold: i32) -> bool {
    let Some((gain0, next_victim)) = initial_see(board, mv) else {
        return 0 >= threshold;
    };
    // Opponent can always stand pat, so SEE <= initial gain.
    if gain0 < threshold {
        return false;
    }
    // Even if opponent recaptures unconditionally, SEE >= gain0 - val(moving_piece).
    if gain0 - see_piece_value(next_victim) >= threshold {
        return true;
    }
    see_swap(board, mv, gain0, next_victim) >= threshold
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movegen::parse_uci_move;

    #[test]
    fn see_handles_equal_winning_losing_and_king_guards() {
        // Pawn takes knight defended by pawn: +320 - 100 = +220.
        let b1 = Board::from_fen("4k3/2p5/3n4/4P3/8/8/8/4K3 w - - 0 1").unwrap();
        let pxn = parse_uci_move(&b1, "e5d6").unwrap();
        assert_eq!(see(&b1, pxn), 220);

        // Queen takes pawn defended by pawn: +100 - 900 = -800.
        let b2 = Board::from_fen("4k3/2p5/3p4/8/3Q4/8/8/4K3 w - - 0 1").unwrap();
        let qxp = parse_uci_move(&b2, "d4d6").unwrap();
        assert_eq!(see(&b2, qxp), -800);
        assert!(!see_ge(&b2, qxp, 0));

        // Queen takes pawn defended only by Black king, while White rook defends pawn square: +100.
        let b3 = Board::from_fen("4k3/3p4/8/8/3Q4/8/3R4/4K3 w - - 0 1").unwrap();
        let qxp_guarded = parse_uci_move(&b3, "d4d7").unwrap();
        assert_eq!(see(&b3, qxp_guarded), 100);
    }

    #[test]
    fn see_discovers_xray_batteries_and_promotions() {
        // Rook + Queen battery on d-file vs Rook + Bishop on d5:
        // White Rxd5 (+500), Black Bxd5 (-500+500=0), White Qxd5 (+330).
        // Net if Black recaptures and White takes: Black wouldn't recapture? Wait: Rxd5(+500) - Bxd5(0) -> White wins R (+500) if Black stands pat, OR +500-500+330 = +330!
        // Because +330 < +500, Black tries Bxd5(+500) - Qxd5(+330) -> Black is worse only down 330 vs 500, wait: Black prefers Bxd5 (losing 330 instead of 500? Wait White takes R(+500), Black loses R(-500), or Black takes W-R(+500) and loses B(-330) -> net +330 for White!).
        let b1 = Board::from_fen("4k3/8/4b3/3r4/8/3R4/3Q4/4K3 w - - 0 1").unwrap();
        let rxd5 = parse_uci_move(&b1, "d3d5").unwrap();
        assert_eq!(see(&b1, rxd5), 330);

        // Double x-ray battery along d-file: Rd3xRd5 (+500), Rd7xRd5 (+500), Qd2xRd5? (-400 => stop at 0).
        let b2 = Board::from_fen("3qk3/3r4/8/3r4/8/3R4/3Q4/4K3 w - - 0 1").unwrap();
        let rxd5_double = parse_uci_move(&b2, "d3d5").unwrap();
        assert_eq!(see(&b2, rxd5_double), 0);

        // En passant capturing d6 e.p. defended by Bc7: +100 - 100 = 0.
        let b_ep = Board::from_fen("4k3/2b5/8/3pP3/8/8/8/4K3 w - d6 0 1").unwrap();
        let ep = parse_uci_move(&b_ep, "e5d6").unwrap();
        assert_eq!(see(&b_ep, ep), 0);

        // Promotion capture into defended square: White pawn e7 captures bishop d8=Q (+330 + 800 = +1130), Rook a8 recaptures d8 (-900) => +230.
        let b_promo = Board::from_fen("r2bk3/4P3/8/8/8/8/8/4K3 w - - 0 1").unwrap();
        let promo_q = parse_uci_move(&b_promo, "e7d8q").unwrap();
        assert_eq!(see(&b_promo, promo_q), 230);
    }

    #[test]
    fn see_ge_fast_path_matches_exact_see_across_complex_positions() {
        let fens = [
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
            "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
        ];
        let mut moves = crate::chess_move::MoveList::new();
        for fen in fens {
            let mut b = Board::from_fen(fen).unwrap();
            crate::movegen::generate_legal(&b, &mut moves);
            let root_moves: Vec<Move> = moves.iter().copied().collect();
            for mv in root_moves {
                for th in [-500, -100, 0, 50, 200, 500] {
                    assert_eq!(
                        see_ge(&b, mv, th),
                        see(&b, mv) >= th,
                        "see_ge mismatch on {fen} move {} threshold {th}",
                        mv.to_uci()
                    );
                }
                b.make_move(mv);
                crate::movegen::generate_legal_tactical(&b, &mut moves);
                for &cmv in &moves {
                    for th in [-100, 0, 100] {
                        assert_eq!(
                            see_ge(&b, cmv, th),
                            see(&b, cmv) >= th,
                            "child see_ge mismatch move {} threshold {th}",
                            cmv.to_uci()
                        );
                    }
                }
                b.unmake_move(mv);
            }
        }
    }
}
