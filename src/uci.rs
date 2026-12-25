//! Universal Chess Interface (UCI) protocol loop, command parsing, and search thread orchestration.

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::bitboard::init_tables;
use crate::board::Board;
use crate::constants::{MATE_SCORE, MATE_THRESHOLD};
use crate::movegen::parse_uci_move;
use crate::search::{
    IterationInfo, SearchLimits, Searcher, DEFAULT_MOVE_OVERHEAD_MS, MAX_MOVE_OVERHEAD_MS,
};
use crate::transposition::{TranspositionTable, DEFAULT_TT_MB, MAX_TT_MB};

const ENGINE_NAME: &str = "Aether 0.2.0";
const ENGINE_AUTHOR: &str = "Aether Contributors";

/// Resources moved exclusively between the UCI reader thread and the search worker thread,
/// preventing lock contention on `isready` or `stop` while searching.
struct EngineResources {
    tt: TranspositionTable,
    searcher: Searcher,
}

/// Runs the UCI protocol loop on standard input and standard output.
pub fn run_uci() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    run_uci_loop(stdin.lock(), stdout);
}

/// Runs the UCI protocol loop over arbitrary reader/writer streams (enables deterministic testing).
pub fn run_uci_loop<R: BufRead, W: Write + Send + 'static>(mut reader: R, writer: W) {
    init_tables();

    // `Arc<AtomicBool>` lets `isready` and `stop` execute lock-free on the main thread
    // while the worker thread checks the atomic flag every ~2048 nodes.
    let stop_flag = Arc::new(AtomicBool::new(false));
    let out = Arc::new(Mutex::new(writer));
    let mut board = Board::startpos();
    let mut resources = Some(EngineResources {
        tt: TranspositionTable::new_mb(DEFAULT_TT_MB),
        searcher: Searcher::new(Arc::clone(&stop_flag)),
    });
    let mut active_worker: Option<JoinHandle<EngineResources>> = None;
    let mut last_go_infinite = false;
    let mut move_overhead_ms = DEFAULT_MOVE_OVERHEAD_MS;

    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut tokens = trimmed.split_whitespace();
        let cmd = match tokens.next() {
            Some(c) => c,
            None => continue,
        };

        match cmd {
            "uci" => {
                send_line(&out, &format!("id name {ENGINE_NAME}"));
                send_line(&out, &format!("id author {ENGINE_AUTHOR}"));
                send_line(
                    &out,
                    &format!(
                        "option name Hash type spin default {DEFAULT_TT_MB} min 1 max {MAX_TT_MB}"
                    ),
                );
                send_line(&out, "option name Clear Hash type button");
                send_line(
                    &out,
                    &format!(
                        "option name Move Overhead type spin default {DEFAULT_MOVE_OVERHEAD_MS} min 0 max {MAX_MOVE_OVERHEAD_MS}"
                    ),
                );
                send_line(&out, "option name ConversionTerms type check default true");
                send_line(&out, "option name ProgressSearch type check default true");
                send_line(&out, "option name AdaptiveTime type check default true");
                send_line(&out, "option name NmpGuard type check default true");
                send_line(&out, "option name HistoryPlus type check default true");
                send_line(&out, "option name SeePruning type check default true");
                send_line(&out, "option name EvalScaleV2 type check default true");
                send_line(&out, "option name EvalV2 type check default true");
                send_line(&out, "uciok");
            }
            "isready" => {
                // Responds immediately even while search is running on the worker thread.
                send_line(&out, "readyok");
            }
            "ucinewgame" => {
                reclaim_worker(&mut active_worker, &mut resources, &stop_flag, true);
                if let Some(res) = resources.as_mut() {
                    res.tt.clear();
                    res.searcher.clear();
                }
                board = Board::startpos();
            }
            "setoption" => {
                reclaim_worker(&mut active_worker, &mut resources, &stop_flag, true);
                let rest: Vec<&str> = tokens.collect();
                if let Some(res) = resources.as_mut() {
                    handle_setoption(
                        &rest,
                        &mut res.tt,
                        &mut move_overhead_ms,
                        &mut res.searcher.eval_config,
                        &mut res.searcher.features,
                    );
                }
            }
            "position" => {
                reclaim_worker(&mut active_worker, &mut resources, &stop_flag, true);
                let rest: Vec<&str> = tokens.collect();
                apply_position(&rest, &mut board, &out);
            }
            "go" => {
                reclaim_worker(&mut active_worker, &mut resources, &stop_flag, true);
                let rest: Vec<&str> = tokens.collect();
                let mut limits = parse_go_limits(&rest);
                limits.move_overhead_ms = Some(move_overhead_ms);
                last_go_infinite = limits.infinite;

                if let Some(mut res) = resources.take() {
                    stop_flag.store(false, Ordering::SeqCst);
                    let mut search_board = board.clone();
                    let out_clone = Arc::clone(&out);
                    active_worker = Some(thread::spawn(move || {
                        let result =
                            res.searcher
                                .search(&mut search_board, &mut res.tt, &limits, |info| {
                                    send_line(&out_clone, &format_info_line(info));
                                });
                        send_line(&out_clone, &format!("bestmove {}", result.best_move));
                        res
                    }));
                }
            }
            "stop" => {
                reclaim_worker(&mut active_worker, &mut resources, &stop_flag, true);
            }
            "d" => {
                send_line(&out, board.pretty_print().trim_end());
            }
            "quit" => {
                // Stop `go infinite` immediately; allow finite piped searches (`go depth`, etc.)
                // to emit `info` and `bestmove` cleanly when scripted via stdin.
                reclaim_worker(
                    &mut active_worker,
                    &mut resources,
                    &stop_flag,
                    last_go_infinite,
                );
                break;
            }
            _ => {
                // Unknown UCI commands are silently ignored per specification.
            }
        }
    }

    // On EOF (closed stdin pipe), stop infinite searches immediately but allow
    // finite piped searches (e.g. `printf "go depth 5\n" | aether`) to finish.
    reclaim_worker(
        &mut active_worker,
        &mut resources,
        &stop_flag,
        last_go_infinite,
    );
}

fn reclaim_worker(
    active_worker: &mut Option<JoinHandle<EngineResources>>,
    resources: &mut Option<EngineResources>,
    stop_flag: &Arc<AtomicBool>,
    signal_stop: bool,
) {
    if let Some(handle) = active_worker.take() {
        if signal_stop {
            stop_flag.store(true, Ordering::SeqCst);
        }
        if let Ok(res) = handle.join() {
            *resources = Some(res);
        }
    }
}

fn send_line<W: Write>(out: &Arc<Mutex<W>>, msg: &str) {
    if let Ok(mut guard) = out.lock() {
        let _ = writeln!(guard, "{msg}");
        let _ = guard.flush();
    }
}

fn handle_setoption(
    tokens: &[&str],
    tt: &mut TranspositionTable,
    move_overhead_ms: &mut u64,
    eval_config: &mut crate::evaluation::EvalConfig,
    features: &mut crate::search::SearchFeatures,
) {
    let Some(np) = tokens.iter().position(|t| t.eq_ignore_ascii_case("name")) else {
        return;
    };
    let value_pos = tokens.iter().position(|t| t.eq_ignore_ascii_case("value"));
    let name_end = value_pos.unwrap_or(tokens.len());
    if name_end <= np + 1 {
        return;
    }

    let opt_name = tokens[(np + 1)..name_end].join(" ");
    if opt_name.eq_ignore_ascii_case("clear hash") {
        tt.clear();
        return;
    }

    let Some(vp) = value_pos else {
        return;
    };
    if vp + 1 >= tokens.len() {
        return;
    }

    if opt_name.eq_ignore_ascii_case("hash") {
        if let Ok(mb) = tokens[vp + 1].parse::<usize>() {
            tt.resize_mb(mb);
        }
    } else if opt_name.eq_ignore_ascii_case("move overhead") {
        if let Ok(ms) = tokens[vp + 1].parse::<u64>() {
            *move_overhead_ms = ms.min(MAX_MOVE_OVERHEAD_MS);
        }
    } else if opt_name.eq_ignore_ascii_case("conversionterms") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            eval_config.use_conversion_terms = val;
        }
    } else if opt_name.eq_ignore_ascii_case("evalscalev2") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            eval_config.use_eval_scale_v2 = val;
        }
    } else if opt_name.eq_ignore_ascii_case("evalv2") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            eval_config.use_eval_v2 = val;
            eval_config.use_connected_pawns = val;
        }
    } else if opt_name.eq_ignore_ascii_case("progresssearch") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            features.use_progress_search = val;
        }
    } else if opt_name.eq_ignore_ascii_case("adaptivetime") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            features.use_adaptive_time = val;
        }
    } else if opt_name.eq_ignore_ascii_case("nmpguard") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            features.use_nmp_guard = val;
        }
    } else if opt_name.eq_ignore_ascii_case("historyplus") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            features.use_history_plus = val;
        }
    } else if opt_name.eq_ignore_ascii_case("seepruning") {
        if let Some(val) = parse_uci_bool(tokens[vp + 1]) {
            features.use_see_pruning = val;
        }
    }
}

fn parse_uci_bool(s: &str) -> Option<bool> {
    if s.eq_ignore_ascii_case("true") {
        Some(true)
    } else if s.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

fn apply_position<W: Write>(tokens: &[&str], board: &mut Board, out: &Arc<Mutex<W>>) {
    if tokens.is_empty() {
        return;
    }

    let moves_idx = tokens.iter().position(|&t| t == "moves");
    let end_pos_idx = moves_idx.unwrap_or(tokens.len());

    let new_board = if tokens[0] == "startpos" {
        Some(Board::startpos())
    } else if tokens[0] == "fen" && end_pos_idx > 1 {
        let fen_str = tokens[1..end_pos_idx].join(" ");
        match Board::from_fen(&fen_str) {
            Ok(b) => Some(b),
            Err(e) => {
                send_line(out, &format!("info string {e}"));
                None
            }
        }
    } else {
        None
    };

    if let Some(mut next_board) = new_board {
        if let Some(m_idx) = moves_idx {
            for &mv_str in &tokens[(m_idx + 1)..] {
                if let Some(mv) = parse_uci_move(&next_board, mv_str) {
                    next_board.make_move(mv);
                } else {
                    send_line(
                        out,
                        &format!("info string invalid or illegal move '{mv_str}'"),
                    );
                    break;
                }
            }
        }
        *board = next_board;
    }
}

fn parse_go_limits(tokens: &[&str]) -> SearchLimits {
    let mut limits = SearchLimits::default();
    let mut i = 0;

    while i < tokens.len() {
        match tokens[i] {
            "depth" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u8>().ok()) {
                    limits.max_depth = Some(v.max(1));
                    i += 1;
                }
            }
            "movetime" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.movetime_ms = Some(v);
                    i += 1;
                }
            }
            "wtime" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.wtime_ms = Some(v);
                    i += 1;
                }
            }
            "btime" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.btime_ms = Some(v);
                    i += 1;
                }
            }
            "winc" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.winc_ms = Some(v);
                    i += 1;
                }
            }
            "binc" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.binc_ms = Some(v);
                    i += 1;
                }
            }
            "movestogo" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
                    limits.movestogo = Some(v);
                    i += 1;
                }
            }
            "nodes" => {
                if let Some(v) = tokens.get(i + 1).and_then(|s| s.parse::<u64>().ok()) {
                    limits.max_nodes = Some(v);
                    i += 1;
                }
            }
            "infinite" => {
                limits.infinite = true;
            }
            _ => {}
        }
        i += 1;
    }

    if limits.max_depth.is_none()
        && limits.max_nodes.is_none()
        && limits.movetime_ms.is_none()
        && limits.wtime_ms.is_none()
        && limits.btime_ms.is_none()
        && !limits.infinite
    {
        limits.max_depth = Some(6);
    }

    limits
}

/// Formats a UCI `info` line for a completed iterative-deepening ply.
pub fn format_info_line(info: &IterationInfo) -> String {
    let score_str = if info.score.abs() >= MATE_THRESHOLD {
        let plies = (MATE_SCORE - info.score.abs()).max(1);
        let moves = (plies + 1) / 2;
        if info.score > 0 {
            format!("mate {moves}")
        } else {
            format!("mate -{moves}")
        }
    } else {
        format!("cp {}", info.score)
    };

    let pv_str = info
        .pv
        .iter()
        .map(|m| m.to_uci())
        .collect::<Vec<_>>()
        .join(" ");

    format!(
        "info depth {} seldepth {} score {} nodes {} nps {} time {} hashfull {} pv {}",
        info.depth,
        info.seldepth,
        score_str,
        info.nodes,
        info.nps,
        info.time_ms,
        info.hashfull,
        pv_str
    )
}
