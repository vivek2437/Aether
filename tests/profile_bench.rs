//! Stage 6 component timing micro-benchmark (profile-before-optimizing).
//!
//! Run in release mode:
//! `cargo test --release --test profile_bench -- --ignored --nocapture`

use std::hint::black_box;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use aether::bitboard::{bishop_attacks, init_tables, rook_attacks, Bitboard};
use aether::board::Board;
use aether::chess_move::MoveList;
use aether::constants::Square;
use aether::evaluation::evaluate;
use aether::movegen::{generate_legal, generate_legal_tactical};
use aether::search::{SearchLimits, Searcher};
use aether::see::see_ge;
use aether::transposition::{Bound, TranspositionTable, DEFAULT_TT_MB};

const PROFILE_FENS: [&str; 6] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "r2q1rk1/ppp2ppp/2npbn2/4p3/4P3/2NPBP2/PPPQ2PP/2KR1B1R w - - 6 9",
    "6k1/5ppp/4p3/3pP3/3B4/2P2PP1/6P1/4n1K1 w - - 0 35",
];

#[test]
#[ignore = "Stage 6 profiling diagnostic — run in release mode via --ignored --nocapture"]
fn profile_hot_components() {
    init_tables();

    #[cfg(target_arch = "x86_64")]
    println!(
        "CPU feature bmi2 detected at runtime: {}",
        std::arch::is_x86_feature_detected!("bmi2")
    );

    let boards: Vec<Board> = PROFILE_FENS
        .iter()
        .map(|f| Board::from_fen(f).unwrap())
        .collect();

    // 1. Measure end-to-end depth-8 search on these 6 positions.
    let stop = Arc::new(AtomicBool::new(false));
    let mut searcher = Searcher::new(stop);
    let mut tt = TranspositionTable::new_mb(DEFAULT_TT_MB);
    let mut search_nodes = 0u64;
    let t_search = Instant::now();
    for b in &boards {
        let mut board = b.clone();
        tt.clear();
        searcher.clear();
        let res = searcher.search(
            &mut board,
            &mut tt,
            &SearchLimits {
                max_depth: Some(8),
                ..Default::default()
            },
            |_| {},
        );
        search_nodes += res.nodes;
    }
    let search_ns = t_search.elapsed().as_nanos() as f64;
    println!(
        "Search d8 (6 pos): {} nodes in {:.2}ms ({:.2} ns/node, {:.0} nps)",
        search_nodes,
        search_ns / 1e6,
        search_ns / search_nodes as f64,
        search_nodes as f64 * 1e9 / search_ns
    );

    // 2. Measure per-call latency of hot primitives.
    let iters = 200_000u64;
    let t_eval = Instant::now();
    let mut acc = 0i64;
    for i in 0..iters {
        acc += evaluate(&boards[(i as usize) % boards.len()]) as i64;
    }
    black_box(acc);
    let eval_ns = t_eval.elapsed().as_nanos() as f64 / iters as f64;

    let mut moves = MoveList::new();
    let t_leg = Instant::now();
    for i in 0..iters {
        generate_legal(&boards[(i as usize) % boards.len()], &mut moves);
        black_box(moves.len());
    }
    let leg_ns = t_leg.elapsed().as_nanos() as f64 / iters as f64;

    let t_tac = Instant::now();
    for i in 0..iters {
        generate_legal_tactical(&boards[(i as usize) % boards.len()], &mut moves);
        black_box(moves.len());
    }
    let tac_ns = t_tac.elapsed().as_nanos() as f64 / iters as f64;

    // SEE cost on tactical captures in Kiwipete.
    let kiwi = &boards[1];
    generate_legal_tactical(kiwi, &mut moves);
    let cap_mv = moves[0];
    let mut see_ok = 0u64;
    let t_see = Instant::now();
    for _ in 0..iters {
        if see_ge(kiwi, cap_mv, 0) {
            see_ok += 1;
        }
    }
    black_box(see_ok);
    let see_ns = t_see.elapsed().as_nanos() as f64 / iters as f64;

    // Slider attack lookup cost (rook + bishop).
    let mut sl_acc = 0u64;
    let occ = kiwi.all_occupancy();
    let sq = Square::new(27).unwrap();
    let slider_iters = 2_000_000u64;
    let t_slider = Instant::now();
    for i in 0..slider_iters {
        let m_occ = Bitboard(occ.0 ^ (i & 63));
        sl_acc ^= rook_attacks(sq, m_occ).0 ^ bishop_attacks(sq, m_occ).0;
    }
    black_box(sl_acc);
    let slider_pair_ns = t_slider.elapsed().as_nanos() as f64 / slider_iters as f64;

    // TT probe/store latency across 64MB table.
    let mut tt_hits = 0u64;
    for i in 0..1024u64 {
        tt.store(
            i.wrapping_mul(0x9E37_79B9_7F4A_7C15),
            cap_mv,
            15,
            5,
            Bound::Exact,
            1,
        );
    }
    let t_tt = Instant::now();
    for i in 0..iters {
        if tt.probe(i.wrapping_mul(0x9E37_79B9_7F4A_7C15), 2).is_some() {
            tt_hits += 1;
        }
    }
    black_box(tt_hits);
    let tt_ns = t_tt.elapsed().as_nanos() as f64 / iters as f64;

    println!(
        "Hot primitive latency: evaluate={eval_ns:.1}ns | gen_legal={leg_ns:.1}ns | gen_tactical={tac_ns:.1}ns | see_ge={see_ns:.1}ns | slider_pair={slider_pair_ns:.1}ns | tt_probe={tt_ns:.1}ns"
    );
}
