//! Phase 1 perft verification suite across the six standard reference positions.
//!
//! Deep tests (> 10M nodes) are marked `#[ignore]` so `cargo test` completes rapidly
//! in debug builds; run them in release mode with:
//! `cargo test --release --test perft -- --ignored`

use aether::bitboard::init_tables;
use aether::board::Board;
use aether::movegen::{perft, perft_divide};

const STARTPOS: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";
const POSITION_3: &str = "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1";
const POSITION_4: &str = "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1";
const POSITION_5: &str = "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8";
const POSITION_6: &str =
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10";

fn assert_perft_series(fen: &str, expected: &[u64]) {
    init_tables();
    let mut board = Board::from_fen(fen).expect("valid reference FEN");
    for (i, &want) in expected.iter().enumerate() {
        let depth = (i + 1) as u32;
        let got = perft(&mut board, depth);
        assert_eq!(
            got, want,
            "perft mismatch at depth {depth} for FEN '{fen}': got {got}, want {want}"
        );
        assert_eq!(
            board.to_fen(),
            fen,
            "board state not restored cleanly after perft depth {depth}"
        );
    }
}

#[test]
fn perft_startpos_shallow() {
    assert_perft_series(STARTPOS, &[20, 400, 8_902, 197_281, 4_865_609]);
}

#[test]
#[ignore = "119M nodes — run in release mode with --ignored"]
fn perft_startpos_depth_6() {
    assert_perft_series(STARTPOS, &[20, 400, 8_902, 197_281, 4_865_609, 119_060_324]);
}

#[test]
fn perft_kiwipete_shallow() {
    assert_perft_series(KIWIPETE, &[48, 2_039, 97_862, 4_085_603]);
}

#[test]
#[ignore = "193M nodes — run in release mode with --ignored"]
fn perft_kiwipete_depth_5() {
    assert_perft_series(KIWIPETE, &[48, 2_039, 97_862, 4_085_603, 193_690_690]);
}

#[test]
fn perft_position_3_shallow() {
    assert_perft_series(POSITION_3, &[14, 191, 2_812, 43_238, 674_624]);
}

#[test]
#[ignore = "11M nodes — run in release mode with --ignored"]
fn perft_position_3_depth_6() {
    assert_perft_series(
        POSITION_3,
        &[14, 191, 2_812, 43_238, 674_624, 11_030_083],
    );
}

#[test]
fn perft_position_4_shallow() {
    assert_perft_series(POSITION_4, &[6, 264, 9_467, 422_333]);
}

#[test]
#[ignore = "15.8M nodes — run in release mode with --ignored"]
fn perft_position_4_depth_5() {
    assert_perft_series(POSITION_4, &[6, 264, 9_467, 422_333, 15_833_292]);
}

#[test]
fn perft_position_5_shallow() {
    assert_perft_series(POSITION_5, &[44, 1_486, 62_379, 2_103_487]);
}

#[test]
#[ignore = "89.9M nodes — run in release mode with --ignored"]
fn perft_position_5_depth_5() {
    assert_perft_series(POSITION_5, &[44, 1_486, 62_379, 2_103_487, 89_941_194]);
}

#[test]
fn perft_position_6_shallow() {
    assert_perft_series(POSITION_6, &[46, 2_079, 89_890, 3_894_594]);
}

#[test]
#[ignore = "164M nodes — run in release mode with --ignored"]
fn perft_position_6_depth_5() {
    assert_perft_series(POSITION_6, &[46, 2_079, 89_890, 3_894_594, 164_075_551]);
}

#[test]
fn perft_divide_sums_to_perft() {
    init_tables();
    let mut board = Board::from_fen(KIWIPETE).expect("valid fen");
    let divide = perft_divide(&mut board, 3);
    let total: u64 = divide.iter().map(|&(_, c)| c).sum();
    assert_eq!(divide.len(), 48);
    assert_eq!(total, 97_862);
}

#[test]
fn perft_special_rules_castling_ep_promotions() {
    // Castling + promotions + en passant focused positions verified at shallow depth.
    assert_perft_series("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", &[26, 568, 13_744]);
    assert_perft_series("4k3/8/8/r1pPK3/8/8/8/8 w - c6 0 1", &[7, 90]); // Horizontal EP pin excluded
    assert_perft_series("3n3k/4P3/8/8/8/8/8/4K3 w - - 0 1", &[13, 62]); // 4 quiet + 4 capture promotions
}
