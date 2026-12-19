//! Phase 1 special rules, legality, FEN validation, and UCI move formatting tests.

use aether::bitboard::init_tables;
use aether::board::Board;
use aether::chess_move::MoveList;
use aether::constants::PieceType;
use aether::movegen::{
    game_status, generate_legal, generate_legal_captures, generate_legal_tactical, parse_uci_move,
    GameStatus,
};

fn uci_moves(fen: &str) -> Vec<String> {
    init_tables();
    let board = Board::from_fen(fen).expect("valid fen");
    let mut list = MoveList::new();
    generate_legal(&board, &mut list);
    let mut out: Vec<String> = list.iter().map(|m| m.to_uci()).collect();
    out.sort();
    out
}

#[test]
fn fen_round_trip_and_invalid_fens_never_panic() {
    init_tables();
    let valid_fens = [
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1",
        "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    ];
    for fen in valid_fens {
        let board = Board::from_fen(fen).expect("valid fen");
        assert_eq!(board.to_fen(), fen);
    }

    let invalid_fens = [
        "",
        "not a fen",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0", // 5 fields
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1 extra",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP w KQkq - 0 1", // 7 ranks
        "rnbqkbnr/pppppppp/44/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1", // adjacent digits
        "rnbqkbnr/pppppppp/9/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1", // digit 9
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQ1BNR w KQkq - 0 1", // missing white king
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR x KQkq - 0 1", // bad side
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQKq - 0 1", // duplicate castling
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBN1 w KQkq - 0 1", // K without rook on h1
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq e6 0 1", // wrong EP rank for white
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 0", // fullmove 0
        "Pnbqkbnr/pppppppp/8/8/8/8/1PPPPPPP/RNBQKBNR w KQkq - 0 1", // pawn on rank 8
        "4k3/8/8/8/8/8/8/4Q2K w - - 0 1", // black king already in check while white to move
    ];
    for bad in invalid_fens {
        assert!(Board::from_fen(bad).is_err(), "expected error for '{bad}'");
    }
}

#[test]
fn castling_rules_all_cases() {
    // Both castling moves allowed when clear and unattacked; b1 empty check on queenside.
    let free = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";
    let moves = uci_moves(free);
    assert!(moves.contains(&"e1g1".to_string()));
    assert!(moves.contains(&"e1c1".to_string()));

    // b1 occupied blocks queenside even though b1 isn't traversed by the king.
    let b1_blocked = "r3k2r/8/8/8/8/8/8/RN2K2R w KQkq - 0 1";
    let moves = uci_moves(b1_blocked);
    assert!(moves.contains(&"e1g1".to_string()));
    assert!(!moves.contains(&"e1c1".to_string()));

    // b1 attacked does NOT prevent queenside castling (only e1, d1, c1 must be unattacked).
    let b1_attacked = "1r2k2r/8/8/8/8/8/8/R3K2R w KQk - 0 1";
    let moves = uci_moves(b1_attacked);
    assert!(moves.contains(&"e1c1".to_string()));

    // Cannot castle out of check.
    let in_check = "r3k2r/8/8/8/4r3/8/8/R3K2R w KQkq - 0 1";
    let moves = uci_moves(in_check);
    assert!(!moves.contains(&"e1g1".to_string()));
    assert!(!moves.contains(&"e1c1".to_string()));

    // Cannot castle through check on f1 (kingside) or d1 (queenside).
    let f1_attacked = "4k2r/8/8/8/8/5r2/8/R3K2R w KQk - 0 1";
    let moves = uci_moves(f1_attacked);
    assert!(!moves.contains(&"e1g1".to_string()));
    assert!(moves.contains(&"e1c1".to_string()));

    let d1_attacked = "r3k3/8/8/8/8/3r4/8/R3K2R w KQq - 0 1";
    let moves = uci_moves(d1_attacked);
    assert!(moves.contains(&"e1g1".to_string()));
    assert!(!moves.contains(&"e1c1".to_string()));

    // Cannot castle into check on g1 or c1.
    let g1_attacked = "4k2r/8/8/8/8/6r1/8/R3K2R w KQk - 0 1";
    let moves = uci_moves(g1_attacked);
    assert!(!moves.contains(&"e1g1".to_string()));

    // Capturing an unmoved rook clears that side's castling right.
    let mut board = Board::from_fen("r3k2r/8/8/8/8/8/6B1/R3K2R w KQkq - 0 1").unwrap();
    let capture_h8 = parse_uci_move(&board, "g2a8").unwrap();
    board.make_move(capture_h8);
    assert!(!board.castling_rights().has_queenside(aether::Color::Black));
    assert!(board.castling_rights().has_kingside(aether::Color::Black));
    board.unmake_move(capture_h8);
    assert!(board.castling_rights().has_queenside(aether::Color::Black));
}

#[test]
fn en_passant_horizontal_discovered_check_and_check_evasion() {
    // Classic horizontal pin: White Ke5, pawn d5; Black pawn c5 (just double pushed), rook a5.
    // d5xc6 would expose Ke5 to Ra5 along rank 5 -> illegal!
    let horizontal_pin = "4k3/8/8/r1pPK3/8/8/8/8 w - c6 0 1";
    let moves = uci_moves(horizontal_pin);
    assert!(!moves.contains(&"d5c6".to_string()));

    // Diagonal pin: White Ka1, pawn d4, Black Bg7, Black pawn e4 -> d4xe3 exposes Ka1 to Bg7? No, White pawn d4 on a1-h8?
    // Let's use White Kd4, pawn e5, Black Ba8, Black pawn f5 (ep f6): e5xf6 leaves e5-d4? No, e5 isn't on a8-d5?
    // Better: White Ka2, pawn c4, Black Be6, Black pawn d4 (ep d3 for black):
    // Black to move: Ka8, Black pawn d4, White Ba1? No, diagonal through c4 and d4 is impossible.
    // Diagonal through pawn AND king: White Ka2, pawn c4, Black Bf7 -> c4 is on a2-f7 diagonal!
    // Wait: a2=(0,1), b3=(1,2), c4=(2,3), d5=(3,4), e6=(4,5), f7=(5,6).
    // If Black pawn double-pushed d7-d5, ep square is d6! c4 isn't next to d5.
    // Wait: White pawn on c5, White king on a3, Black Bf8 (a3-f8 diagonal passes through b4, c5, d6, e7, f8!).
    // If Black pawn on d5 (ep d6), capturing c5xd6 stays on c5? No, it moves OFF c5 onto d6, which IS on the a3-f8 diagonal!
    // What if White pawn on d5, White king on a2, Black Bg8 (b3, c4, d5, e6, f7, g8), Black pawn c5 (ep c6):
    // d5xc6 leaves the a2-g8 diagonal completely open -> illegal!
    let diag_pin = "6b1/8/8/2pP4/8/8/K7/4k3 w - c6 0 1";
    let moves = uci_moves(diag_pin);
    assert!(!moves.contains(&"d5c6".to_string()));

    // En passant resolving direct check from the double-pushed pawn!
    // Black pawn pushes d7-d5 giving check to Ke4? No, d5 attacks e4!
    // White Ke4, White pawn c5, Black pawn d5 (ep d6) -> c5xd6 removes the checking pawn on d5!
    let ep_evades_check = "4k3/8/8/2Pp4/4K3/8/8/8 w - d6 0 1";
    let moves = uci_moves(ep_evades_check);
    assert!(moves.contains(&"c5d6".to_string()));
}

#[test]
fn promotions_all_four_pieces_quiet_and_capture() {
    let fen = "3n3k/4P3/8/8/8/8/8/4K3 w - - 0 1";
    let moves = uci_moves(fen);
    for promo in [
        "e7e8q", "e7e8r", "e7e8b", "e7e8n", "e7d8q", "e7d8r", "e7d8b", "e7d8n",
    ] {
        assert!(moves.contains(&promo.to_string()), "missing {promo}");
    }

    let board = Board::from_fen(fen).unwrap();
    let mv = parse_uci_move(&board, "e7d8n").unwrap();
    assert!(mv.is_capture());
    assert!(mv.is_promotion());
    assert_eq!(mv.promotion_piece(), Some(PieceType::Knight));

    let mut b2 = board.clone();
    b2.make_move(mv);
    assert_eq!(
        b2.piece_on(aether::constants::squares::D8),
        Some(aether::Piece::WhiteKnight)
    );
    b2.unmake_move(mv);
    assert_eq!(b2.to_fen(), fen);
}

#[test]
fn double_check_pins_checkmate_and_stalemate() {
    // Double check: White Ke1, Nf6 and Rd1 check Black Ke8? Nf6 checks g8/e8? No, Nf6 attacks e8? Yes! (5,5)->(4,7)!
    // Wait: Rd1-e8 isn't on e-file; Re1 checks e8 AND Nf6 checks e8!
    // Black also has Qd7 and Ra8, neither can move in double check; only Ke8 can move.
    let double_check = "r3k3/3q4/5N2/8/8/8/8/4R1K1 b - - 0 1";
    let moves = uci_moves(double_check);
    assert!(!moves.is_empty());
    assert!(moves.iter().all(|m| m.starts_with("e8")));

    // Fool's mate (checkmate)
    let checkmate = "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3";
    let b_mate = Board::from_fen(checkmate).unwrap();
    assert_eq!(game_status(&b_mate), GameStatus::Checkmate);

    // Classic stalemate: Black Ka8, White Kc7 + Qb6? Wait: Ka8 attacked by Qb6? No, Qb6 attacks b7, a7, a6; Kc7 attacks b8, b7.
    let stalemate = "k7/2K5/1Q6/8/8/8/8/8 b - - 0 1";
    let b_stale = Board::from_fen(stalemate).unwrap();
    assert_eq!(game_status(&b_stale), GameStatus::Stalemate);

    // Pinned knight cannot move at all.
    let pinned_knight = "4r3/8/8/8/4N3/8/8/4K2k w - - 0 1";
    let moves = uci_moves(pinned_knight);
    assert!(!moves.iter().any(|m| m.starts_with("e4")));

    // Captures-only vs tactical move generation
    let promo_cap_fen = "4k3/2P5/8/8/8/8/8/4K3 w - - 0 1";
    let board_pc = Board::from_fen(promo_cap_fen).unwrap();
    let mut caps = MoveList::new();
    generate_legal_captures(&board_pc, &mut caps);
    assert_eq!(caps.len(), 0);
    let mut tactical = MoveList::new();
    generate_legal_tactical(&board_pc, &mut tactical);
    assert_eq!(tactical.len(), 4); // 4 quiet promotions
}

fn verify_zobrist_tree(board: &mut aether::Board, depth: u32, visited: &mut u64) {
    assert_eq!(
        board.zobrist_key(),
        board.compute_zobrist_key(),
        "Zobrist mismatch at FEN {}",
        board.to_fen()
    );
    assert_eq!(
        board.pawn_key(),
        board.compute_pawn_key(),
        "Pawn key mismatch at FEN {}",
        board.to_fen()
    );
    *visited += 1;
    if depth == 0 {
        return;
    }
    let mut moves = MoveList::new();
    generate_legal(board, &mut moves);
    for &mv in &moves {
        let before = board.zobrist_key();
        let before_pawn = board.pawn_key();
        let before_mg = board.psqt_mg();
        let before_eg = board.psqt_eg();
        let before_phase = board.raw_game_phase();
        board.make_move(mv);
        verify_zobrist_tree(board, depth - 1, visited);
        board.unmake_move(mv);
        assert_eq!(
            board.zobrist_key(),
            before,
            "Zobrist not restored after unmake"
        );
        assert_eq!(
            board.pawn_key(),
            before_pawn,
            "Pawn key not restored after unmake"
        );
        assert_eq!(
            board.psqt_mg(),
            before_mg,
            "psqt_mg not restored after unmake"
        );
        assert_eq!(
            board.psqt_eg(),
            before_eg,
            "psqt_eg not restored after unmake"
        );
        assert_eq!(
            board.raw_game_phase(),
            before_phase,
            "game_phase not restored after unmake"
        );
    }
}

#[test]
fn zobrist_incremental_matches_recomputed_across_perft_trees() {
    init_tables();
    let cases = [
        (
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            3,
        ),
        (
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
            3,
        ),
        ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", 4),
        (
            "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
            3,
        ),
        (
            "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
            3,
        ),
    ];
    let mut total_checked = 0u64;
    for (fen, depth) in cases {
        let mut board = Board::from_fen(fen).unwrap();
        verify_zobrist_tree(&mut board, depth, &mut total_checked);
    }
    assert!(total_checked > 100_000);

    // Also verify make_null_move / unmake_null_move hash consistency (with ep set).
    let mut ep_board =
        Board::from_fen("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1").unwrap();
    let k0 = ep_board.zobrist_key();
    let pk0 = ep_board.pawn_key();
    ep_board.make_null_move();
    assert_eq!(ep_board.zobrist_key(), ep_board.compute_zobrist_key());
    assert_eq!(ep_board.pawn_key(), ep_board.compute_pawn_key());
    assert_ne!(ep_board.zobrist_key(), k0);
    assert_eq!(ep_board.pawn_key(), pk0);
    ep_board.unmake_null_move();
    assert_eq!(ep_board.zobrist_key(), k0);
    assert_eq!(ep_board.pawn_key(), pk0);
}

#[test]
fn threefold_repetition_and_reversible_window() {
    init_tables();
    let mut board = Board::startpos();
    let cycle = ["g1f3", "g8f6", "f3g1", "f6g8"];

    assert_eq!(board.repetition_count(), 1);
    assert!(!board.is_threefold_repetition());

    for uci in cycle {
        let mv = parse_uci_move(&board, uci).unwrap();
        board.make_move(mv);
    }
    assert_eq!(board.repetition_count(), 2);
    assert!(!board.is_threefold_repetition());
    assert!(board.is_repetition_for_search(4));
    assert!(!board.is_repetition_for_search(2));

    for uci in cycle {
        let mv = parse_uci_move(&board, uci).unwrap();
        board.make_move(mv);
    }
    assert_eq!(board.repetition_count(), 3);
    assert!(board.is_threefold_repetition());
    assert!(board.is_draw());

    // Losing castling rights yields a distinct position (not a repetition of the original).
    let mut castle_board = Board::from_fen("4k2r/8/8/8/8/8/8/4K2R w Kk - 0 1").unwrap();
    let k_dance = ["e1e2", "e8e7", "e2e1", "e7e8"];
    for uci in k_dance {
        let mv = parse_uci_move(&castle_board, uci).unwrap();
        castle_board.make_move(mv);
    }
    assert_eq!(castle_board.repetition_count(), 1);
    for uci in k_dance {
        let mv = parse_uci_move(&castle_board, uci).unwrap();
        castle_board.make_move(mv);
    }
    assert_eq!(castle_board.repetition_count(), 2);
    for uci in k_dance {
        let mv = parse_uci_move(&castle_board, uci).unwrap();
        castle_board.make_move(mv);
    }
    assert_eq!(castle_board.repetition_count(), 3);
}

#[test]
fn fifty_move_rule_draw_and_reset() {
    init_tables();
    let mut board = Board::from_fen("4k3/8/8/8/8/8/4P3/4K1N1 w - - 99 50").unwrap();
    assert!(!board.is_fifty_move_draw());

    let nf3 = parse_uci_move(&board, "g1f3").unwrap();
    board.make_move(nf3);
    assert_eq!(board.halfmove_clock(), 100);
    assert!(board.is_fifty_move_draw());
    assert!(board.is_draw());
    board.unmake_move(nf3);
    assert!(!board.is_fifty_move_draw());

    // Pawn push resets halfmove clock to 0.
    let e4 = parse_uci_move(&board, "e2e4").unwrap();
    board.make_move(e4);
    assert_eq!(board.halfmove_clock(), 0);
    assert!(!board.is_fifty_move_draw());
}

#[test]
fn insufficient_material_rules() {
    init_tables();
    let draws = [
        "4k3/8/8/8/8/8/8/4K3 w - - 0 1",     // K vs K
        "4k3/8/8/8/8/8/8/4K1N1 w - - 0 1",   // K+N vs K
        "4k3/8/8/8/8/8/8/4K1B1 w - - 0 1",   // K+B vs K
        "4kb2/8/8/8/8/8/8/2B1K3 w - - 0 1",  // K+B vs K+B same dark squares (c1 & f8)
        "2b1k3/8/8/8/8/8/8/4KB2 w - - 0 1",  // K+B vs K+B same light squares (f1 & c8)
        "4k3/8/8/8/8/8/8/2B1K1B1 w - - 0 1", // K+BB same color vs K (c1 & g1)
    ];
    for fen in draws {
        let board = Board::from_fen(fen).unwrap();
        assert!(
            board.is_insufficient_material(),
            "expected insufficient material for {fen}"
        );
        assert!(board.is_draw());
    }

    let sufficient = [
        "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1",   // K+P vs K
        "4k3/8/8/8/8/8/8/4K2R w - - 0 1",    // K+R vs K
        "4k3/8/8/8/8/8/8/3QK3 w - - 0 1",    // K+Q vs K
        "4k1b1/8/8/8/8/8/8/2B1K3 w - - 0 1", // K+B vs K+B opposite colors (c1 dark, g8 light)
        "4k1n1/8/8/8/8/8/8/4K1N1 w - - 0 1", // K+N vs K+N
        "4k3/8/8/8/8/8/8/1N2K1N1 w - - 0 1", // K+NN vs K
        "4k3/8/8/8/8/8/8/2B1K1N1 w - - 0 1", // K+B+N vs K
    ];
    for fen in sufficient {
        let board = Board::from_fen(fen).unwrap();
        assert!(
            !board.is_insufficient_material(),
            "did NOT expect insufficient material for {fen}"
        );
    }
}
