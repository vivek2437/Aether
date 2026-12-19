//! Deterministic paired-opening self-play A/B ablation harness.
//!
//! Run in release mode for empirical Stage 4 and Stage 5 tuning comparisons:
//! `$env:AETHER_AB_EXP="see_ordering"; cargo test --release --test ab_tuning -- --ignored --nocapture`

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use aether::bitboard::init_tables;
use aether::board::Board;
use aether::epd::parse_san_or_uci_move;
use aether::evaluation::EvalConfig;
use aether::movegen::{game_status, is_move_legal, GameStatus};
use aether::search::{SearchFeatures, SearchLimits, Searcher};
use aether::transposition::TranspositionTable;
use aether::Color;

/// 40 balanced opening lines in SAN (derived from `openings.pgn` plus 20 standard classical lines).
const OPENINGS_SAN: [&str; 40] = [
    "e4 e5 Nf3 Nc6 Bc4 Bc5",
    "e4 e5 Nf3 Nc6 Bb5 a6",
    "e4 e5 Nf3 Nc6 d4 exd4 Nxd4",
    "e4 e5 Nf3 Nf6",
    "e4 e5 Nc3 Nf6",
    "e4 c5 Nf3 d6 d4 cxd4 Nxd4",
    "e4 c5 Nf3 Nc6 Bb5",
    "e4 c5 c3 Nf6",
    "e4 e6 d4 d5 Nc3",
    "e4 c6 d4 d5 Nc3 dxe4 Nxe4",
    "e4 d5 exd5 Qxd5 Nc3",
    "e4 d6 d4 Nf6 Nc3 g6",
    "d4 d5 c4 e6 Nc3 Nf6",
    "d4 d5 c4 dxc4 Nf3 Nf6",
    "d4 d5 c4 c6 Nf3 Nf6",
    "d4 Nf6 c4 e6 Nc3 Bb4",
    "d4 Nf6 c4 g6 Nc3 Bg7",
    "d4 Nf6 c4 g6 Nc3 d5",
    "c4 e5 Nc3 Nf6",
    "Nf3 d5 c4 e6",
    "e4 c5 Nf3 e6 d4 cxd4 Nxd4 a6",
    "e4 e5 Nf3 Nc6 Bc4 Nf6 d3",
    "e4 e5 Nf3 Nc6 Bb5 Nf6 O-O",
    "e4 e6 d4 d5 Nd2 c5",
    "e4 c6 d4 d5 e5 Bf5",
    "e4 d5 exd5 Nf6 d4 Nxd5",
    "e4 Nf6 e5 Nd5 d4 d6",
    "d4 d5 c4 e6 Nf3 Nf6 Bg5",
    "d4 Nf6 c4 c5 d5 e6 Nc3 exd5 cxd5 d6",
    "d4 Nf6 c4 e6 Nf3 b6 g3",
    "d4 Nf6 Nf3 g6 c4 Bg7 Nc3 d6 e4 O-O",
    "d4 f5 g3 Nf6 Bg2 e6",
    "c4 c5 Nc3 Nc6 g3 g6 Bg2 Bg7",
    "c4 Nf6 Nc3 e6 e4 d5",
    "Nf3 Nf6 c4 c5 Nc3 Nc6",
    "e4 e5 Bc4 Nf6 d3 c6",
    "e4 e5 f4 exf4 Nf3 d5",
    "d4 d5 Nf3 Nf6 e3 e6 Bd3",
    "e4 c5 Nc3 Nc6 g3 g6 Bg2 Bg7",
    "b3 e5 Bb2 Nc6 e3 d5 Bb5",
];

fn load_openings() -> Vec<Board> {
    OPENINGS_SAN
        .iter()
        .map(|line| {
            let mut board = Board::startpos();
            for tok in line.split_whitespace() {
                let mv = parse_san_or_uci_move(&board, tok)
                    .unwrap_or_else(|| panic!("invalid opening SAN '{tok}' in '{line}'"));
                board.make_move(mv);
            }
            board
        })
        .collect()
}

#[derive(Copy, Clone, Debug)]
enum GameOutcome {
    WhiteWin,
    BlackWin,
    Draw,
}

#[derive(Copy, Clone)]
struct EngineCfg {
    feat: SearchFeatures,
    eval: EvalConfig,
}

fn play_single_game(
    start_board: &Board,
    white_cfg: EngineCfg,
    black_cfg: EngineCfg,
    nodes_per_move: u64,
    movetime_ms: Option<u64>,
    tt_mb: usize,
) -> (GameOutcome, u64) {
    let mut board = start_board.clone();
    let stop_w = Arc::new(AtomicBool::new(false));
    let stop_b = Arc::new(AtomicBool::new(false));
    let mut search_w = Searcher::new(stop_w);
    let mut search_b = Searcher::new(stop_b);
    search_w.features = white_cfg.feat;
    search_w.eval_config = white_cfg.eval;
    search_b.features = black_cfg.feat;
    search_b.eval_config = black_cfg.eval;

    let mut tt_w = TranspositionTable::new_mb(tt_mb);
    let mut tt_b = TranspositionTable::new_mb(tt_mb);
    let limits = if let Some(ms) = movetime_ms {
        SearchLimits {
            movetime_ms: Some(ms),
            move_overhead_ms: Some(0),
            ..Default::default()
        }
    } else {
        SearchLimits {
            max_nodes: Some(nodes_per_move),
            ..Default::default()
        }
    };

    let mut total_nodes = 0u64;
    let mut high_eval_streak = 0i32;
    let mut draw_streak = 0u32;

    for ply in 0..240 {
        match game_status(&board) {
            GameStatus::Checkmate => {
                return (
                    if board.side_to_move() == Color::White {
                        GameOutcome::BlackWin
                    } else {
                        GameOutcome::WhiteWin
                    },
                    total_nodes,
                );
            }
            GameStatus::Stalemate => return (GameOutcome::Draw, total_nodes),
            GameStatus::Ongoing => {
                if board.is_draw() {
                    return (GameOutcome::Draw, total_nodes);
                }
            }
        }

        let stm = board.side_to_move();
        let res = if stm == Color::White {
            search_w.search(&mut board, &mut tt_w, &limits, |_| {})
        } else {
            search_b.search(&mut board, &mut tt_b, &limits, |_| {})
        };
        total_nodes += res.nodes;
        assert!(
            is_move_legal(&board, res.best_move),
            "ab match produced illegal move {} on {}",
            res.best_move,
            board.to_fen()
        );
        board.make_move(res.best_move);

        let white_score = if stm == Color::White {
            res.score
        } else {
            -res.score
        };

        if ply >= 16 {
            if white_score >= 900 {
                high_eval_streak = if high_eval_streak > 0 {
                    high_eval_streak + 1
                } else {
                    1
                };
            } else if white_score <= -900 {
                high_eval_streak = if high_eval_streak < 0 {
                    high_eval_streak - 1
                } else {
                    -1
                };
            } else {
                high_eval_streak = 0;
            }
            if high_eval_streak >= 6 {
                return (GameOutcome::WhiteWin, total_nodes);
            }
            if high_eval_streak <= -6 {
                return (GameOutcome::BlackWin, total_nodes);
            }
        }

        if ply >= 100 && white_score.abs() <= 15 {
            draw_streak += 1;
            if draw_streak >= 10 {
                return (GameOutcome::Draw, total_nodes);
            }
        } else {
            draw_streak = 0;
        }
    }

    (GameOutcome::Draw, total_nodes)
}

fn experiment_pair(name: &str) -> (EngineCfg, EngineCfg) {
    let feat = SearchFeatures::default();
    let eval = EvalConfig::default();
    let full = EngineCfg { feat, eval };
    match name {
        "see_ordering" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_see_ordering: false,
                    ..feat
                },
                eval,
            },
        ),
        "qsearch_pruning" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_qsearch_pruning: false,
                    ..feat
                },
                eval,
            },
        ),
        "qsearch_tt" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_qsearch_tt: false,
                    ..feat
                },
                eval,
            },
        ),
        "rfp" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_rfp: false,
                    ..feat
                },
                eval,
            },
        ),
        "lmr_table" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_lmr_table: false,
                    ..feat
                },
                eval,
            },
        ),
        "futility" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_futility: false,
                    ..feat
                },
                eval,
            },
        ),
        "lmp" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_lmp: false,
                    ..feat
                },
                eval,
            },
        ),
        "iir" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_iir: false,
                    ..feat
                },
                eval,
            },
        ),
        "countermove" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_countermove: false,
                    ..feat
                },
                eval,
            },
        ),
        "singular_ext" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_singular_ext: false,
                    ..feat
                },
                eval,
            },
        ),
        "adv_pawn_guard" => (
            full,
            EngineCfg {
                feat: SearchFeatures {
                    use_adv_pawn_guard: false,
                    ..feat
                },
                eval,
            },
        ),
        "eval_connected" => (
            EngineCfg {
                feat,
                eval: EvalConfig {
                    use_connected_pawns: true,
                    ..eval
                },
            },
            EngineCfg {
                feat,
                eval: EvalConfig {
                    use_connected_pawns: false,
                    ..eval
                },
            },
        ),
        "eval_king_activity" => (
            full,
            EngineCfg {
                feat,
                eval: EvalConfig {
                    use_eg_king_activity: false,
                    ..eval
                },
            },
        ),
        "eval_scaling" => (
            full,
            EngineCfg {
                feat,
                eval: EvalConfig {
                    use_endgame_scaling: false,
                    ..eval
                },
            },
        ),
        _ => (full, full),
    }
}

#[test]
#[ignore = "self-play ablation harness — run in release mode via --ignored --nocapture"]
fn run_paired_ab_match() {
    init_tables();
    let exp_name = std::env::var("AETHER_AB_EXP").unwrap_or_else(|_| "see_ordering".to_string());
    let nodes_per_move: u64 = std::env::var("AETHER_AB_NODES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10_000);
    let movetime_ms: Option<u64> = std::env::var("AETHER_AB_MS")
        .ok()
        .and_then(|s| s.parse().ok());
    let (cand, base) = experiment_pair(&exp_name);
    let openings = load_openings();

    let tasks: Vec<(usize, bool)> = (0..openings.len())
        .flat_map(|i| [(i, true), (i, false)])
        .collect();

    let start = Instant::now();
    let half = tasks.len() / 2;
    let (left, right) = tasks.split_at(half);

    let run_slice = |slice: &[(usize, bool)]| -> (u32, u32, u32, u64) {
        let mut wins = 0u32;
        let mut draws = 0u32;
        let mut losses = 0u32;
        let mut nodes = 0u64;
        for &(op_idx, cand_is_white) in slice {
            let (wf, bf) = if cand_is_white {
                (cand, base)
            } else {
                (base, cand)
            };
            let (outcome, gnodes) =
                play_single_game(&openings[op_idx], wf, bf, nodes_per_move, movetime_ms, 16);
            nodes += gnodes;
            match (outcome, cand_is_white) {
                (GameOutcome::WhiteWin, true) | (GameOutcome::BlackWin, false) => wins += 1,
                (GameOutcome::BlackWin, true) | (GameOutcome::WhiteWin, false) => losses += 1,
                (GameOutcome::Draw, _) => draws += 1,
            }
        }
        (wins, draws, losses, nodes)
    };

    let (r1, r2) = std::thread::scope(|s| {
        let h1 = s.spawn(|| run_slice(left));
        let h2 = s.spawn(|| run_slice(right));
        (h1.join().unwrap(), h2.join().unwrap())
    });

    let wins = r1.0 + r2.0;
    let draws = r1.1 + r2.1;
    let losses = r1.2 + r2.2;
    let total_nodes = r1.3 + r2.3;
    let total_games = (wins + draws + losses) as f64;
    let score = (wins as f64 + 0.5 * draws as f64) / total_games;
    let elapsed = start.elapsed().as_secs_f64();

    let clamped_score = score.clamp(0.005, 0.995);
    let elo = -400.0 * (1.0 / clamped_score - 1.0).log10();
    let p_w = wins as f64 / total_games;
    let p_d = draws as f64 / total_games;
    let p_l = losses as f64 / total_games;
    let variance =
        p_w * (1.0 - score).powi(2) + p_d * (0.5 - score).powi(2) + p_l * (0.0 - score).powi(2);
    let se = (variance / total_games).sqrt();
    let elo_plus = -400.0 * (1.0 / (score + 1.96 * se).clamp(0.005, 0.995) - 1.0).log10();
    let elo_minus = -400.0 * (1.0 / (score - 1.96 * se).clamp(0.005, 0.995) - 1.0).log10();
    let err_95 = 0.5 * (elo_plus - elo_minus);

    let mode_str = if let Some(ms) = movetime_ms {
        format!("ms={ms}")
    } else {
        format!("nodes={nodes_per_move}")
    };
    println!(
        "AB_RESULT exp={exp_name} {mode_str} games={} W-D-L={wins}-{draws}-{losses} score={:.3} elo={elo:+.1}+/-{err_95:.1} elapsed={elapsed:.2}s nps={}",
        wins + draws + losses,
        score,
        (total_nodes as f64 / elapsed.max(0.001)) as u64
    );
}
