//! Conversion and diagnostic EPD validation test suite.

use std::fs;
use std::path::Path;

use aether::board::Board;
use aether::movegen::{game_status, GameStatus};

#[derive(Clone, Debug)]
struct ConversionCase {
    id: String,
    category: String,
    target: String,
    max_moves: usize,
}

fn split_epd_ops_quoted(ops_part: &str) -> Vec<String> {
    let mut ops = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for ch in ops_part.chars() {
        if ch == '"' {
            in_q = !in_q;
            cur.push(ch);
        } else if ch == ';' && !in_q {
            let t = cur.trim();
            if !t.is_empty() {
                ops.push(t.to_string());
            }
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    let tail = cur.trim();
    if !tail.is_empty() {
        ops.push(tail.to_string());
    }
    ops
}

fn parse_epd_cases(path: &Path) -> Vec<ConversionCase> {
    let text = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let mut cases = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (fen_part, ops_part) = line
            .split_once(';')
            .unwrap_or_else(|| panic!("line {}: expected ';' separating FEN and ops", idx + 1));
        let fen = fen_part.trim();
        let board = Board::from_fen(fen)
            .unwrap_or_else(|e| panic!("line {}: invalid FEN '{fen}': {e}", idx + 1));
        assert!(
            matches!(game_status(&board), GameStatus::Ongoing),
            "line {}: position is already terminal: {fen}",
            idx + 1
        );

        let mut id = format!("case-{}", idx + 1);
        let mut category = String::new();
        let mut target = String::new();
        let mut max_moves = 50usize;

        for op in split_epd_ops_quoted(ops_part) {
            if let Some(rest) = op.strip_prefix("id ") {
                id = rest.trim().trim_matches('"').to_string();
            } else if let Some(rest) = op.strip_prefix("c0 ") {
                let inner = rest.trim().trim_matches('"');
                for tok in inner.split([';', ' ']) {
                    let tok = tok.trim();
                    if let Some((k, v)) = tok.split_once('=') {
                        match k.trim() {
                            "category" => category = v.trim().to_string(),
                            "target" => target = v.trim().to_string(),
                            "max_moves" => {
                                max_moves = v.trim().parse::<usize>().unwrap_or_else(|_| {
                                    panic!("line {}: bad max_moves '{v}'", idx + 1)
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        cases.push(ConversionCase {
            id,
            category,
            target,
            max_moves,
        });
    }
    cases
}

#[test]
fn diagnostic_epd_positions_are_valid_and_non_terminal() {
    aether::bitboard::init_tables();
    let path = Path::new("tests/conversion/diagnostic.epd");
    let cases = parse_epd_cases(path);
    assert_eq!(
        cases.len(),
        24,
        "expected 24 positions across 12 diagnostic games"
    );
}

#[test]
fn winning_epd_positions_are_valid_and_non_terminal() {
    aether::bitboard::init_tables();
    let path = Path::new("tests/conversion/winning.epd");
    let cases = parse_epd_cases(path);
    assert!(
        (30..=50).contains(&cases.len()),
        "expected 30..=50 winning positions, found {}",
        cases.len()
    );
    for c in &cases {
        assert!(!c.category.is_empty(), "missing category on {}", c.id);
        assert!(
            matches!(c.target.as_str(), "mate" | "win"),
            "invalid target '{}' on {}",
            c.target,
            c.id
        );
        assert!(c.max_moves > 0, "invalid max_moves on {}", c.id);
    }
}
