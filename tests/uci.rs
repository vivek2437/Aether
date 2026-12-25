//! Phase 5/6 UCI integration tests driving the compiled `aether` binary via stdin/stdout.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use aether::bitboard::init_tables;
use aether::board::Board;
use aether::movegen::{game_status, parse_uci_move, GameStatus};

struct UciProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl UciProcess {
    fn spawn() -> Self {
        let exe = env!("CARGO_BIN_EXE_aether");
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("failed to spawn aether binary");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, cmd: &str) {
        writeln!(self.stdin, "{cmd}").expect("write stdin");
        self.stdin.flush().expect("flush stdin");
    }

    fn read_until(&mut self, prefix: &str) -> Vec<String> {
        let mut lines = Vec::new();
        let start = Instant::now();
        loop {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "timed out waiting for '{prefix}'; received so far: {lines:?}"
            );
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line).expect("read stdout");
            assert!(n > 0, "EOF before '{prefix}'; lines: {lines:?}");
            let trimmed = line.trim().to_string();
            lines.push(trimmed.clone());
            if trimmed.starts_with(prefix) {
                return lines;
            }
        }
    }

    fn quit(mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        let status = self.child.wait().expect("wait child");
        assert!(status.success());
    }
}

#[test]
fn uci_handshake_options_malformed_and_concurrent_stop() {
    let mut proc = UciProcess::spawn();

    proc.send("uci");
    let uci_lines = proc.read_until("uciok");
    assert!(uci_lines.iter().any(|l| l.starts_with("id name Aether")));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name Hash type spin default 64 min 1 max 256"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name Clear Hash type button"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name Move Overhead type spin default 30 min 0 max 1000"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name AdaptiveTime type check default true"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name NmpGuard type check default true"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name HistoryPlus type check default true"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name SeePruning type check default true"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name EvalScaleV2 type check default true"));
    assert!(uci_lines
        .iter()
        .any(|l| l == "option name EvalV2 type check default true"));

    proc.send("setoption name Hash value 8");
    proc.send("setoption name Clear Hash");
    proc.send("setoption name Move Overhead value 25");
    proc.send("setoption name Move Overhead value invalid");
    proc.send("setoption name Hash");
    proc.send("setoption name UnknownOption value abc");
    proc.send("unknown_command foo bar");
    proc.send("position fen bad fen string");
    proc.send("position startpos moves e2e4 e7e5 e1e8"); // e1e8 illegal; must not panic
    proc.send("isready");
    let ready = proc.read_until("readyok");
    assert_eq!(ready.last().map(String::as_str), Some("readyok"));

    // Verify `position fen <fen> moves ...` applies promotion and capture cleanly.
    proc.send(
        "position fen rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8 moves d7c8q d8c8",
    );
    proc.send("d");
    let diag_lines = proc.read_until("Key:");
    assert!(
        !diag_lines
            .iter()
            .any(|l| l.contains("invalid or illegal move")),
        "legal moves after fen must apply cleanly: {diag_lines:?}"
    );
    assert!(
        diag_lines
            .iter()
            .any(|l| l.starts_with("FEN: ") && l.contains(" w KQ - 0 9")),
        "expected side-to-move w, castling KQ, move 9 in FEN: {diag_lines:?}"
    );

    // Start infinite search, verify `isready` responds immediately while searching, then `stop`.
    proc.send("ucinewgame");
    proc.send("position startpos moves e2e4 e7e5");
    proc.send("go infinite");
    std::thread::sleep(Duration::from_millis(30));
    proc.send("isready");
    let ready_during_search = proc.read_until("readyok");
    assert_eq!(
        ready_during_search.last().map(String::as_str),
        Some("readyok")
    );

    proc.send("stop");
    let go_lines = proc.read_until("bestmove");
    let mut combined_search_output = ready_during_search.clone();
    combined_search_output.extend(go_lines.iter().cloned());
    assert!(
        combined_search_output
            .iter()
            .any(|l| l.starts_with("info depth ") && l.contains(" pv ")),
        "expected info lines during infinite search: {combined_search_output:?}"
    );
    let best = go_lines.last().unwrap();
    assert!(best.starts_with("bestmove "));
    assert_ne!(best, "bestmove 0000");

    // Verify `go movetime`, `go wtime/btime`, and `go nodes`.
    proc.send("go movetime 40");
    let mt_lines = proc.read_until("bestmove");
    assert!(mt_lines.last().unwrap().starts_with("bestmove "));

    proc.send("go wtime 1000 btime 1000 winc 50 binc 50 movestogo 20");
    let clk_lines = proc.read_until("bestmove");
    assert!(clk_lines.last().unwrap().starts_with("bestmove "));

    proc.send("go nodes 300");
    let node_lines = proc.read_until("bestmove");
    assert!(node_lines.last().unwrap().starts_with("bestmove "));

    // Verify `d` debug command works cleanly.
    proc.send("d");
    let _fen_line = proc.read_until("Key:");

    proc.quit();
}

#[test]
fn uci_engine_plays_complete_legal_game_against_itself() {
    init_tables();
    let mut white_eng = UciProcess::spawn();
    let mut black_eng = UciProcess::spawn();

    for eng in [&mut white_eng, &mut black_eng] {
        eng.send("uci");
        eng.read_until("uciok");
        eng.send("setoption name Hash value 4");
        eng.send("isready");
        eng.read_until("readyok");
    }

    let mut board = Board::startpos();
    let mut moves_uci: Vec<String> = Vec::new();

    for ply in 0..500 {
        if game_status(&board) != GameStatus::Ongoing || board.is_draw() {
            break;
        }
        let eng = if ply % 2 == 0 {
            &mut white_eng
        } else {
            &mut black_eng
        };

        if moves_uci.is_empty() {
            eng.send("position startpos");
        } else {
            eng.send(&format!("position startpos moves {}", moves_uci.join(" ")));
        }
        eng.send("go depth 3");
        let lines = eng.read_until("bestmove");
        let best_line = lines.last().unwrap();
        let mv_str = best_line.split_whitespace().nth(1).expect("bestmove <mv>");

        let mv = parse_uci_move(&board, mv_str).unwrap_or_else(|| {
            panic!(
                "illegal UCI move '{mv_str}' at ply {ply} on FEN {}",
                board.to_fen()
            )
        });
        board.make_move(mv);
        moves_uci.push(mv_str.to_string());
    }

    assert!(!moves_uci.is_empty(), "game should play at least one move");
    assert!(
        game_status(&board) != GameStatus::Ongoing || board.is_draw(),
        "game did not reach terminal checkmate/stalemate/draw within {} plies (FEN: {})",
        moves_uci.len(),
        board.to_fen()
    );
    white_eng.quit();
    black_eng.quit();
}

#[test]
fn cli_bench_deterministic_and_perft_works() {
    let exe = env!("CARGO_BIN_EXE_aether");
    let out1 = Command::new(exe)
        .args(["bench", "4"])
        .output()
        .expect("run bench 1");
    let out2 = Command::new(exe)
        .args(["bench", "4"])
        .output()
        .expect("run bench 2");
    assert!(out1.status.success());
    assert!(out2.status.success());

    let s1 = String::from_utf8_lossy(&out1.stdout);
    let s2 = String::from_utf8_lossy(&out2.stdout);
    let nodes_line_1 = s1.lines().find(|l| l.starts_with("Total nodes:")).unwrap();
    let nodes_line_2 = s2.lines().find(|l| l.starts_with("Total nodes:")).unwrap();
    assert_eq!(
        nodes_line_1, nodes_line_2,
        "bench node count must be deterministic"
    );
    assert!(s1.contains("Nodes/sec:"));
    assert!(s1.contains("First-move cutoff:"));
    assert!(s1.contains("TT hit rate:"));

    let perft_out = Command::new(exe)
        .args(["perft", "3"])
        .output()
        .expect("run perft 3");
    assert!(perft_out.status.success());
    assert!(String::from_utf8_lossy(&perft_out.stdout).contains("8902 nodes"));

    let epd_path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/tactical_suite.epd"
    );
    let epd_out = Command::new(exe)
        .args(["epd", epd_path, "120"])
        .output()
        .expect("run epd suite");
    assert!(epd_out.status.success());
    let epd_stdout = String::from_utf8_lossy(&epd_out.stdout);
    assert!(epd_stdout.contains("EPD solved:"));
    assert!(epd_stdout.contains("/12"));
}

#[test]
fn uci_piped_finite_go_then_quit_completes_search() {
    let exe = env!("CARGO_BIN_EXE_aether");
    let mut child = Command::new(exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn aether");
    {
        let stdin = child.stdin.as_mut().expect("piped stdin");
        writeln!(
            stdin,
            "uci\nisready\nsetoption name Hash value 64\nsetoption name Move Overhead value 50\nposition startpos\ngo depth 6\nquit"
        )
        .expect("write piped uci commands");
        stdin.flush().expect("flush");
    }
    let output = child.wait_with_output().expect("wait child");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("id name Aether 0.2.0"));
    assert!(stdout.contains("info depth 6 "));
    let best = stdout
        .lines()
        .find(|l| l.starts_with("bestmove "))
        .expect("missing bestmove line");
    assert_ne!(best, "bestmove 0000");
    assert_ne!(best, "bestmove a2a3");
}
