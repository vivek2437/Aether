//! Aether chess engine CLI entry point (UCI mode default, plus `bench`, `perft`, `divide`).

#![forbid(unsafe_code)]

use std::env;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use aether::bitboard::init_tables;
use aether::board::{Board, STARTPOS_FEN};
use aether::movegen::{perft, perft_divide};
use aether::search::{SearchLimits, Searcher};
use aether::transposition::TranspositionTable;
use aether::uci::run_uci;

/// 10 fixed benchmark positions spanning opening, middlegame, tactical, and endgame themes.
const BENCH_FENS: [&str; 10] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
    "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
    "r1bqk2r/pp1pppbp/2n2np1/8/3NP3/2N1B3/PPP2PPP/R2QKB1R w KQkq - 2 7",
    "2r1r2k/3q1ppp/8/8/8/4Q3/4RPPP/4R1K1 w - - 0 1",
    "r2q1rk1/ppp2ppp/2n1bn2/2b1p3/4P3/1NN1BP2/PPPQ2PP/2KR1B1R w - - 4 10",
    "4k3/3p1p2/p3p3/P3P3/1P6/5K2/8/8 w - - 0 40",
];

fn main() {
    init_tables();
    let args: Vec<String> = env::args().collect();

    match args.get(1).map(String::as_str) {
        None | Some("uci") => run_uci(),
        Some("bench") => {
            let depth = args
                .get(2)
                .and_then(|s| s.parse::<u8>().ok())
                .unwrap_or(6)
                .max(1);
            run_bench(depth);
        }
        Some("perft") => run_perft_cli(&args[2..], false),
        Some("divide") => run_perft_cli(&args[2..], true),
        Some(other) => {
            eprintln!("Unknown command '{other}'. Usage: aether [uci | bench [depth] | perft <depth> [fen] | divide <depth> [fen]]");
            std::process::exit(1);
        }
    }
}

fn run_bench(depth: u8) {
    let stop = Arc::new(AtomicBool::new(false));
    let mut searcher = Searcher::new(stop);
    let mut tt = TranspositionTable::new_mb(16);
    let limits = SearchLimits {
        max_depth: Some(depth),
        ..Default::default()
    };

    let mut total_nodes = 0u64;
    let start = Instant::now();

    for (idx, fen) in BENCH_FENS.iter().enumerate() {
        let mut board = Board::from_fen(fen).expect("valid bench FEN");
        tt.clear();
        searcher.clear();
        let res = searcher.search(&mut board, &mut tt, &limits, |_| {});
        total_nodes += res.nodes;
        println!(
            "Position {:2}/10: bestmove {} | depth {} | nodes {:9} | score {:6}",
            idx + 1,
            res.best_move,
            res.depth,
            res.nodes,
            res.score
        );
    }

    let elapsed = start.elapsed().as_secs_f64();
    let nps = if elapsed > 0.0 {
        (total_nodes as f64 / elapsed) as u64
    } else {
        total_nodes
    };
    println!("===========================");
    println!("Total nodes: {total_nodes}");
    println!("Elapsed:     {elapsed:.3}s");
    println!("Nodes/sec:   {nps}");
}

fn run_perft_cli(args: &[String], divide: bool) {
    let depth: u32 = match args.first().and_then(|s| s.parse::<u32>().ok()) {
        Some(d) => d,
        None => {
            eprintln!("Usage: aether perft <depth> [fen]");
            std::process::exit(1);
        }
    };

    let fen = if args.len() > 1 {
        args[1..].join(" ")
    } else {
        STARTPOS_FEN.to_string()
    };

    let mut board = match Board::from_fen(&fen) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    let start = Instant::now();
    if divide {
        let items = perft_divide(&mut board, depth);
        let mut total = 0u64;
        for (mv, nodes) in &items {
            println!("{mv}: {nodes}");
            total += *nodes;
        }
        let elapsed = start.elapsed().as_secs_f64();
        let nps = if elapsed > 0.0 {
            (total as f64 / elapsed) as u64
        } else {
            0
        };
        println!("\nNodes: {total} ({elapsed:.3}s, {nps} nps)");
    } else {
        let nodes = perft(&mut board, depth);
        let elapsed = start.elapsed().as_secs_f64();
        let nps = if elapsed > 0.0 {
            (nodes as f64 / elapsed) as u64
        } else {
            0
        };
        println!("perft {depth}: {nodes} nodes in {elapsed:.3}s ({nps} nps)");
    }
}
