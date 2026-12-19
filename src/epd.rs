//! EPD (Extended Position Description) parser, SAN move resolver, and tactical suite runner.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use crate::board::Board;
use crate::chess_move::{Move, MoveList};
use crate::constants::{PieceType, Square};
use crate::movegen::{generate_legal, parse_uci_move};
use crate::search::{SearchLimits, SearchStats, Searcher};
use crate::transposition::{TranspositionTable, DEFAULT_TT_MB};

/// A parsed EPD test position with expected (`bm`) and/or avoided (`am`) moves.
#[derive(Clone, Debug)]
pub struct EpdEntry {
    pub id: Option<String>,
    pub fen: String,
    pub best_moves: Vec<Move>,
    pub avoid_moves: Vec<Move>,
}

/// Summary statistics from running an EPD tactical suite.
#[derive(Clone, Debug)]
pub struct EpdSummary {
    pub total: usize,
    pub solved: usize,
    pub nodes: u64,
    pub elapsed_ms: u64,
    pub nps: u64,
    pub stats: SearchStats,
}

/// Parses either a UCI coordinate move (`"e2e4"`, `"e7e8q"`) or a SAN token (`"Nf3"`, `"O-O"`, `"exd8=Q+"`).
pub fn parse_san_or_uci_move(board: &Board, token: &str) -> Option<Move> {
    let clean = token.trim().trim_end_matches(['+', '#', '!', '?']);
    if clean.is_empty() {
        return None;
    }

    // Fast path for coordinate UCI notation (`e2e4`, `a7a8q`).
    let first = clean.as_bytes()[0];
    if (b'a'..=b'h').contains(&first)
        && (clean.len() == 4 || clean.len() == 5)
        && clean.as_bytes()[1].is_ascii_digit()
        && clean
            .as_bytes()
            .get(2)
            .is_some_and(|b| (b'a'..=b'h').contains(b))
    {
        if let Some(mv) = parse_uci_move(board, clean) {
            return Some(mv);
        }
    }

    let mut legal = MoveList::new();
    generate_legal(board, &mut legal);

    if matches!(clean, "O-O" | "o-o" | "0-0") {
        return legal.iter().copied().find(|mv| mv.is_kingside_castle());
    }
    if matches!(clean, "O-O-O" | "o-o-o" | "0-0-0") {
        return legal.iter().copied().find(|mv| mv.is_queenside_castle());
    }

    let (piece_type, mut body) = match clean.chars().next()? {
        'K' => (PieceType::King, &clean[1..]),
        'Q' => (PieceType::Queen, &clean[1..]),
        'R' => (PieceType::Rook, &clean[1..]),
        'B' => (PieceType::Bishop, &clean[1..]),
        'N' => (PieceType::Knight, &clean[1..]),
        _ => (PieceType::Pawn, clean),
    };

    let mut promo = None;
    if let Some(eq_idx) = body.rfind('=') {
        let promo_str = &body[eq_idx + 1..];
        let mut chars = promo_str.chars();
        let ch = chars.next()?;
        if chars.next().is_some() {
            return None;
        }
        promo = Some(PieceType::from_promotion_char(ch)?);
        body = &body[..eq_idx];
    } else if piece_type == PieceType::Pawn && body.len() >= 3 {
        let last = body.chars().last()?;
        if matches!(last, 'Q' | 'R' | 'B' | 'N' | 'q' | 'r' | 'b' | 'n') {
            promo = PieceType::from_promotion_char(last);
            body = &body[..body.len() - 1];
        }
    }

    if body.len() < 2 {
        return None;
    }
    let dest_sq = Square::from_algebraic(&body[body.len() - 2..])?;
    let mut disambig = &body[..body.len() - 2];

    let expect_capture = disambig.ends_with('x');
    if expect_capture {
        disambig = &disambig[..disambig.len() - 1];
    }

    let mut from_file: Option<u8> = None;
    let mut from_rank: Option<u8> = None;
    for ch in disambig.chars() {
        if ('a'..='h').contains(&ch) && from_file.is_none() {
            from_file = Some(ch as u8 - b'a');
        } else if ('1'..='8').contains(&ch) && from_rank.is_none() {
            from_rank = Some(ch as u8 - b'1');
        } else {
            return None;
        }
    }

    let mut matched: Option<Move> = None;
    for &mv in legal.iter() {
        if mv.to_sq() != dest_sq || mv.promotion_piece() != promo {
            continue;
        }
        let Some(piece) = board.piece_on(mv.from_sq()) else {
            continue;
        };
        if piece.piece_type() != piece_type {
            continue;
        }
        if expect_capture && !mv.is_capture() {
            continue;
        }
        if let Some(f) = from_file {
            if mv.from_sq().file() != f {
                continue;
            }
        }
        if let Some(r) = from_rank {
            if mv.from_sq().rank() != r {
                continue;
            }
        }
        if matched.is_some() {
            return None;
        }
        matched = Some(mv);
    }
    matched
}

/// Splits semicolon-terminated EPD operations while respecting double-quoted strings.
fn split_epd_ops(ops_str: &str) -> Vec<String> {
    let mut ops = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut prev_escape = false;

    for ch in ops_str.chars() {
        if in_quotes {
            current.push(ch);
            if ch == '"' && !prev_escape {
                in_quotes = false;
            }
            prev_escape = ch == '\\' && !prev_escape;
        } else if ch == '"' {
            in_quotes = true;
            current.push(ch);
        } else if ch == ';' {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                ops.push(trimmed.to_string());
            }
            current.clear();
        } else {
            current.push(ch);
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        ops.push(tail.to_string());
    }
    ops
}

/// Parses a single EPD line. Returns `Ok(None)` on blank or `#` comment lines.
pub fn parse_epd_line(line: &str) -> Result<Option<EpdEntry>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(None);
    }

    // Extract the first 4 whitespace-separated FEN fields (or 6 if halfmove/fullmove are present).
    let mut field_spans = Vec::new();
    let mut idx = 0usize;
    let bytes = trimmed.as_bytes();
    while field_spans.len() < 6 && idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let start = idx;
        while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        field_spans.push((start, idx));
    }

    if field_spans.len() < 4 {
        return Err(format!("EPD line has fewer than 4 FEN fields: '{trimmed}'"));
    }

    let (fen, ops_start) = if field_spans.len() >= 6
        && trimmed[field_spans[4].0..field_spans[4].1]
            .parse::<u32>()
            .is_ok()
        && trimmed[field_spans[5].0..field_spans[5].1]
            .parse::<u32>()
            .is_ok()
    {
        (trimmed[..field_spans[5].1].to_string(), field_spans[5].1)
    } else {
        (
            format!("{} 0 1", &trimmed[..field_spans[3].1]),
            field_spans[3].1,
        )
    };

    let board = Board::from_fen(&fen).map_err(|e| format!("{e} in line '{trimmed}'"))?;
    let ops = split_epd_ops(&trimmed[ops_start..]);

    let mut id = None;
    let mut best_moves = Vec::new();
    let mut avoid_moves = Vec::new();

    for op in ops {
        let mut parts = op.splitn(2, char::is_whitespace);
        let opcode = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();
        match opcode {
            "id" => {
                id = Some(arg.trim_matches('"').to_string());
            }
            "bm" => {
                for mv_tok in arg.split_whitespace() {
                    let mv = parse_san_or_uci_move(&board, mv_tok).ok_or_else(|| {
                        format!("invalid/illegal bm move '{mv_tok}' on FEN '{fen}'")
                    })?;
                    best_moves.push(mv);
                }
            }
            "am" => {
                for mv_tok in arg.split_whitespace() {
                    let mv = parse_san_or_uci_move(&board, mv_tok).ok_or_else(|| {
                        format!("invalid/illegal am move '{mv_tok}' on FEN '{fen}'")
                    })?;
                    avoid_moves.push(mv);
                }
            }
            _ => {}
        }
    }

    if best_moves.is_empty() && avoid_moves.is_empty() {
        return Err(format!(
            "EPD line has neither bm nor am opcode: '{trimmed}'"
        ));
    }

    Ok(Some(EpdEntry {
        id,
        fen,
        best_moves,
        avoid_moves,
    }))
}

/// Parses an entire EPD file into validated entries.
pub fn load_epd_file(path: &Path) -> Result<Vec<EpdEntry>, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read EPD file '{}': {e}", path.display()))?;
    let mut entries = Vec::new();
    for (line_no, line) in content.lines().enumerate() {
        match parse_epd_line(line) {
            Ok(Some(entry)) => entries.push(entry),
            Ok(None) => {}
            Err(e) => return Err(format!("line {}: {e}", line_no + 1)),
        }
    }
    Ok(entries)
}

/// Returns whether a chosen root `best_move` satisfies an EPD entry's `bm`/`am` constraints.
pub fn is_epd_solved(entry: &EpdEntry, best_move: Move) -> bool {
    let bm_ok = entry.best_moves.is_empty() || entry.best_moves.contains(&best_move);
    let am_ok = !entry.avoid_moves.contains(&best_move);
    bm_ok && am_ok
}

/// Runs Aether on all entries in `entries` with `movetime_ms` per position.
pub fn run_epd_entries(entries: &[EpdEntry], movetime_ms: u64, verbose: bool) -> EpdSummary {
    let stop = Arc::new(AtomicBool::new(false));
    let mut searcher = Searcher::new(stop);
    let mut tt = TranspositionTable::new_mb(DEFAULT_TT_MB);
    let limits = SearchLimits {
        movetime_ms: Some(movetime_ms.max(1)),
        move_overhead_ms: Some(0),
        ..Default::default()
    };

    let mut solved = 0usize;
    let mut nodes = 0u64;
    let mut stats = SearchStats::default();
    let total_start = Instant::now();

    for (idx, entry) in entries.iter().enumerate() {
        let mut board = Board::from_fen(&entry.fen).expect("validated EPD FEN");
        tt.clear();
        searcher.clear();

        let res = searcher.search(&mut board, &mut tt, &limits, |_| {});
        let ok = is_epd_solved(entry, res.best_move);
        if ok {
            solved += 1;
        }
        nodes += res.nodes;
        stats.beta_cutoffs += res.stats.beta_cutoffs;
        stats.first_move_cutoffs += res.stats.first_move_cutoffs;
        stats.tt_probes += res.stats.tt_probes;
        stats.tt_hits += res.stats.tt_hits;
        stats.tt_cutoffs += res.stats.tt_cutoffs;

        if verbose {
            let label = entry.id.as_deref().unwrap_or("-");
            let status = if ok { "OK  " } else { "MISS" };
            let target: Vec<String> = entry.best_moves.iter().map(|m| m.to_uci()).collect();
            println!(
                "[{:3}/{}] {} {:<12} | got {:<5} (want {:?}) | d{:2}/{} | {} nodes",
                idx + 1,
                entries.len(),
                status,
                label,
                res.best_move.to_uci(),
                target,
                res.depth,
                res.seldepth,
                res.nodes
            );
        }
    }

    let elapsed_ms = total_start.elapsed().as_millis().max(1) as u64;
    let nps = (nodes * 1000) / elapsed_ms;

    EpdSummary {
        total: entries.len(),
        solved,
        nodes,
        elapsed_ms,
        nps,
        stats,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn san_parsing_covers_castling_disambiguation_and_promotions() {
        let castling_fen = "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1";
        let b1 = Board::from_fen(castling_fen).unwrap();
        assert_eq!(parse_san_or_uci_move(&b1, "O-O").unwrap().to_uci(), "e1g1");
        assert_eq!(
            parse_san_or_uci_move(&b1, "O-O-O+").unwrap().to_uci(),
            "e1c1"
        );
        assert_eq!(parse_san_or_uci_move(&b1, "Rc1").unwrap().to_uci(), "a1c1");

        let file_disambig_fen = "4k3/8/8/8/8/8/4K3/R6R w - - 0 1";
        let b_file = Board::from_fen(file_disambig_fen).unwrap();
        assert_eq!(
            parse_san_or_uci_move(&b_file, "Rad1").unwrap().to_uci(),
            "a1d1"
        );
        assert_eq!(
            parse_san_or_uci_move(&b_file, "Rhd1").unwrap().to_uci(),
            "h1d1"
        );

        let rank_disambig_fen = "4k3/8/8/R7/8/8/8/R3K3 w - - 0 1";
        let b_rank = Board::from_fen(rank_disambig_fen).unwrap();
        assert_eq!(
            parse_san_or_uci_move(&b_rank, "R5a3").unwrap().to_uci(),
            "a5a3"
        );
        assert_eq!(
            parse_san_or_uci_move(&b_rank, "R1a3").unwrap().to_uci(),
            "a1a3"
        );

        let promo_fen = "1n2k3/2P5/8/8/8/8/8/4K3 w - - 0 1";
        let b2 = Board::from_fen(promo_fen).unwrap();
        assert_eq!(
            parse_san_or_uci_move(&b2, "cxb8=N").unwrap().to_uci(),
            "c7b8n"
        );
        assert_eq!(
            parse_san_or_uci_move(&b2, "c8=Q+").unwrap().to_uci(),
            "c7c8q"
        );
    }

    #[test]
    fn epd_line_parsing_handles_bm_am_id_and_invalid_input() {
        let line = r#"r1bqkbnr/pppp1ppp/2n5/4p3/2B1P3/5Q2/PPPP1PPP/RNB1K1NR w KQkq - bm Qxf7#; am Qh5; id "Scholar";"#;
        let entry = parse_epd_line(line).unwrap().expect("valid entry");
        assert_eq!(entry.id.as_deref(), Some("Scholar"));
        assert_eq!(entry.best_moves.len(), 1);
        assert_eq!(entry.best_moves[0].to_uci(), "f3f7");
        assert_eq!(entry.avoid_moves.len(), 1);
        assert_eq!(entry.avoid_moves[0].to_uci(), "f3h5");
        assert!(is_epd_solved(&entry, entry.best_moves[0]));
        assert!(!is_epd_solved(&entry, entry.avoid_moves[0]));

        assert!(parse_epd_line("# comment line").unwrap().is_none());
        assert!(parse_epd_line("bad fen line bm e4;").is_err());
    }
}
