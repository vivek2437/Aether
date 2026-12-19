//! Chessboard representation, FEN parsing/serialization, Zobrist state, and draw rules.

use std::fmt;

use crate::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, rook_attacks, Bitboard,
    DARK_SQUARES, LIGHT_SQUARES,
};
use crate::chess_move::Move;
use crate::constants::{squares, CastlingRights, Color, Piece, PieceType, Square};
use crate::evaluation::{PHASE_WEIGHTS, PSQT};
use crate::zobrist::ZOBRIST;

/// Standard starting position FEN.
pub const STARTPOS_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";

/// Detailed error returned when parsing an invalid FEN string.
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct FenError {
    pub message: String,
}

impl FenError {
    fn new(msg: impl Into<String>) -> Self {
        Self {
            message: msg.into(),
        }
    }
}

impl fmt::Display for FenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid FEN: {}", self.message)
    }
}

impl std::error::Error for FenError {}

/// Reversible state snapshot pushed onto `Board::history` during `make_move`.
#[derive(Copy, Clone, Debug)]
struct UndoInfo {
    captured_piece: Option<Piece>,
    castling: CastlingRights,
    ep_square: Option<Square>,
    halfmove_clock: u16,
    zobrist_key: u64,
    pawn_key: u64,
    psqt_mg: i32,
    psqt_eg: i32,
    game_phase: i32,
}

/// Complete chessboard state using redundant bitboards, a 64-square mailbox,
/// incremental Zobrist hashing, incremental pawn key / PSQT eval, and irreversible-window history.
///
/// The search owns a single mutable `Board` mutated in-place via `make_move`/`unmake_move`
/// rather than cloning per ply; the UCI thread clones the root `Board` once per `go`
/// so the background worker has exclusive ownership without mutex synchronization.
#[derive(Clone, Debug)]
pub struct Board {
    piece_bb: [[Bitboard; 6]; 2],
    color_bb: [Bitboard; 2],
    all_bb: Bitboard,
    mailbox: [Option<Piece>; 64],
    side_to_move: Color,
    castling: CastlingRights,
    ep_square: Option<Square>,
    halfmove_clock: u16,
    fullmove_number: u32,
    zobrist_key: u64,
    pawn_key: u64,
    psqt_mg: i32,
    psqt_eg: i32,
    game_phase: i32,
    history: Vec<UndoInfo>,
}

impl Default for Board {
    fn default() -> Self {
        Self::startpos()
    }
}

impl Board {
    fn empty() -> Self {
        Self {
            piece_bb: [[Bitboard::EMPTY; 6]; 2],
            color_bb: [Bitboard::EMPTY; 2],
            all_bb: Bitboard::EMPTY,
            mailbox: [None; 64],
            side_to_move: Color::White,
            castling: CastlingRights::NONE,
            ep_square: None,
            halfmove_clock: 0,
            fullmove_number: 1,
            zobrist_key: 0,
            pawn_key: 0,
            psqt_mg: 0,
            psqt_eg: 0,
            game_phase: 0,
            history: Vec::with_capacity(256),
        }
    }

    /// Returns the standard chess starting position.
    pub fn startpos() -> Self {
        Self::from_fen(STARTPOS_FEN).expect("STARTPOS_FEN is valid")
    }

    /// Parses and validates a 6-field FEN string without panicking on malformed input.
    pub fn from_fen(fen: &str) -> Result<Self, FenError> {
        let fields: Vec<&str> = fen.split_whitespace().collect();
        if fields.len() != 6 {
            return Err(FenError::new(format!(
                "expected 6 space-separated fields, found {}",
                fields.len()
            )));
        }

        let mut board = Self::empty();
        board.parse_piece_placement(fields[0])?;
        board.side_to_move = match fields[1] {
            "w" => Color::White,
            "b" => Color::Black,
            other => return Err(FenError::new(format!("invalid active color '{other}'"))),
        };
        board.castling = parse_castling(fields[2], &board)?;
        board.ep_square = parse_ep_square(fields[3], &board)?;
        board.halfmove_clock = fields[4]
            .parse::<u16>()
            .map_err(|_| FenError::new(format!("invalid halfmove clock '{}'", fields[4])))?;
        let fullmove = fields[5]
            .parse::<u32>()
            .map_err(|_| FenError::new(format!("invalid fullmove number '{}'", fields[5])))?;
        if fullmove == 0 {
            return Err(FenError::new("fullmove number must be at least 1"));
        }
        board.fullmove_number = fullmove;
        if board.is_color_in_check(!board.side_to_move) {
            return Err(FenError::new("opponent king is already in check"));
        }
        board.zobrist_key = board.compute_zobrist_key();
        Ok(board)
    }

    fn parse_piece_placement(&mut self, placement: &str) -> Result<(), FenError> {
        let ranks: Vec<&str> = placement.split('/').collect();
        if ranks.len() != 8 {
            return Err(FenError::new(format!(
                "expected 8 ranks, found {}",
                ranks.len()
            )));
        }
        for (i, rank_str) in ranks.iter().enumerate() {
            let rank = (7 - i) as u8;
            let mut file = 0u8;
            let mut prev_digit = false;
            for ch in rank_str.chars() {
                if let Some(skip) = ch.to_digit(10) {
                    if prev_digit || !(1..=8).contains(&skip) {
                        return Err(FenError::new(format!("invalid empty run in '{rank_str}'")));
                    }
                    file += skip as u8;
                    if file > 8 {
                        return Err(FenError::new(format!("rank '{rank_str}' exceeds 8 files")));
                    }
                    prev_digit = true;
                } else if let Some(piece) = Piece::from_fen_char(ch) {
                    if file >= 8 {
                        return Err(FenError::new(format!("rank '{rank_str}' exceeds 8 files")));
                    }
                    if piece.piece_type() == PieceType::Pawn && (rank == 0 || rank == 7) {
                        return Err(FenError::new("pawns cannot be placed on rank 1 or 8"));
                    }
                    self.put_piece(
                        Square::from_coords(file, rank).expect("valid coords"),
                        piece,
                    );
                    file += 1;
                    prev_digit = false;
                } else {
                    return Err(FenError::new(format!("invalid piece character '{ch}'")));
                }
            }
            if file != 8 {
                return Err(FenError::new(format!("rank '{rank_str}' has {file} files")));
            }
        }
        let wk = self.pieces(Color::White, PieceType::King).count();
        let bk = self.pieces(Color::Black, PieceType::King).count();
        if wk != 1 || bk != 1 {
            return Err(FenError::new(format!(
                "expected one king per side (W:{wk}, B:{bk})"
            )));
        }
        Ok(())
    }

    /// Serializes the board state as a canonical 6-field FEN string.
    pub fn to_fen(&self) -> String {
        let mut out = String::with_capacity(96);
        for rank in (0..8).rev() {
            let mut empty = 0u8;
            for file in 0..8 {
                let sq = Square::from_coords(file, rank).expect("valid coords");
                if let Some(piece) = self.mailbox[sq.index()] {
                    if empty > 0 {
                        out.push((b'0' + empty) as char);
                        empty = 0;
                    }
                    out.push(piece.to_fen_char());
                } else {
                    empty += 1;
                }
            }
            if empty > 0 {
                out.push((b'0' + empty) as char);
            }
            if rank > 0 {
                out.push('/');
            }
        }

        out.push(' ');
        out.push(if self.side_to_move == Color::White {
            'w'
        } else {
            'b'
        });
        out.push(' ');
        out.push_str(&self.castling.to_string());
        out.push(' ');
        match self.ep_square {
            Some(sq) => out.push_str(&sq.to_string()),
            None => out.push('-'),
        }
        out.push_str(&format!(
            " {} {}",
            self.halfmove_clock, self.fullmove_number
        ));
        out
    }

    #[inline]
    pub const fn pieces(&self, color: Color, piece_type: PieceType) -> Bitboard {
        self.piece_bb[color.index()][piece_type.index()]
    }
    #[inline]
    pub const fn color_occupancy(&self, color: Color) -> Bitboard {
        self.color_bb[color.index()]
    }
    #[inline]
    pub const fn all_occupancy(&self) -> Bitboard {
        self.all_bb
    }
    #[inline]
    pub const fn piece_on(&self, sq: Square) -> Option<Piece> {
        self.mailbox[sq.index()]
    }
    #[inline]
    pub const fn side_to_move(&self) -> Color {
        self.side_to_move
    }
    #[inline]
    pub const fn castling_rights(&self) -> CastlingRights {
        self.castling
    }
    #[inline]
    pub const fn ep_square(&self) -> Option<Square> {
        self.ep_square
    }
    #[inline]
    pub const fn halfmove_clock(&self) -> u16 {
        self.halfmove_clock
    }
    #[inline]
    pub const fn fullmove_number(&self) -> u32 {
        self.fullmove_number
    }
    /// Incrementally maintained 64-bit Zobrist hash of the position.
    #[inline]
    pub const fn zobrist_key(&self) -> u64 {
        self.zobrist_key
    }
    /// Incrementally maintained 64-bit Zobrist hash of pawns only (for pawn hash table).
    #[inline]
    pub const fn pawn_key(&self) -> u64 {
        self.pawn_key
    }
    /// Incrementally maintained White-POV midgame material + PST score.
    #[inline]
    pub const fn psqt_mg(&self) -> i32 {
        self.psqt_mg
    }
    /// Incrementally maintained White-POV endgame material + PST score.
    #[inline]
    pub const fn psqt_eg(&self) -> i32 {
        self.psqt_eg
    }
    /// Incrementally maintained raw game-phase counter.
    #[inline]
    pub const fn raw_game_phase(&self) -> i32 {
        self.game_phase
    }

    /// Recomputes the full 64-bit pawn-only Zobrist hash from scratch (used for verification).
    pub fn compute_pawn_key(&self) -> u64 {
        let mut key = 0u64;
        for color in Color::ALL {
            let piece = Piece::new(color, PieceType::Pawn);
            for sq in self.pieces(color, PieceType::Pawn) {
                key ^= ZOBRIST.piece(piece, sq);
            }
        }
        key
    }

    /// Recomputes the full 64-bit Zobrist hash from scratch (used for verification).
    pub fn compute_zobrist_key(&self) -> u64 {
        let mut key = 0u64;
        for (idx, slot) in self.mailbox.iter().enumerate() {
            if let Some(piece) = slot {
                key ^= ZOBRIST.piece(*piece, Square::from_u8_masked(idx as u8));
            }
        }
        if self.side_to_move == Color::Black {
            key ^= ZOBRIST.side();
        }
        key ^= ZOBRIST.castling(self.castling);
        if let Some(ep) = self.ep_square {
            key ^= ZOBRIST.ep_file(ep.file());
        }
        key
    }

    #[inline]
    pub fn king_square(&self, color: Color) -> Square {
        self.pieces(color, PieceType::King)
            .lsb()
            .expect("board invariant: king exists")
    }
    #[inline]
    pub fn diag_sliders(&self, color: Color) -> Bitboard {
        self.pieces(color, PieceType::Bishop) | self.pieces(color, PieceType::Queen)
    }
    #[inline]
    pub fn ortho_sliders(&self, color: Color) -> Bitboard {
        self.pieces(color, PieceType::Rook) | self.pieces(color, PieceType::Queen)
    }

    /// Bitboard of all pieces (both colors) attacking `sq` assuming board occupancy `occ`.
    #[inline]
    pub fn attackers_to(&self, sq: Square, occ: Bitboard) -> Bitboard {
        let white_pawns = self.pieces(Color::White, PieceType::Pawn);
        let black_pawns = self.pieces(Color::Black, PieceType::Pawn);
        let knights = self.pieces(Color::White, PieceType::Knight)
            | self.pieces(Color::Black, PieceType::Knight);
        let kings =
            self.pieces(Color::White, PieceType::King) | self.pieces(Color::Black, PieceType::King);
        let diag = self.diag_sliders(Color::White) | self.diag_sliders(Color::Black);
        let ortho = self.ortho_sliders(Color::White) | self.ortho_sliders(Color::Black);

        (pawn_attacks(Color::Black, sq) & white_pawns)
            | (pawn_attacks(Color::White, sq) & black_pawns)
            | (knight_attacks(sq) & knights)
            | (king_attacks(sq) & kings)
            | (bishop_attacks(sq, occ) & diag)
            | (rook_attacks(sq, occ) & ortho)
    }

    #[inline]
    pub fn is_square_attacked(&self, sq: Square, by_color: Color) -> bool {
        self.is_square_attacked_with_occ(sq, by_color, self.all_bb, Bitboard::ALL)
    }
    #[inline]
    pub fn is_color_in_check(&self, color: Color) -> bool {
        self.is_square_attacked(self.king_square(color), !color)
    }
    #[inline]
    pub fn is_in_check(&self) -> bool {
        self.is_color_in_check(self.side_to_move)
    }

    #[inline]
    pub fn is_square_attacked_with_occ(
        &self,
        sq: Square,
        by_color: Color,
        occ: Bitboard,
        active_attackers: Bitboard,
    ) -> bool {
        (pawn_attacks(!by_color, sq) & self.pieces(by_color, PieceType::Pawn) & active_attackers)
            .is_not_empty()
            || (knight_attacks(sq) & self.pieces(by_color, PieceType::Knight) & active_attackers)
                .is_not_empty()
            || (king_attacks(sq) & self.pieces(by_color, PieceType::King) & active_attackers)
                .is_not_empty()
            || (bishop_attacks(sq, occ) & self.diag_sliders(by_color) & active_attackers)
                .is_not_empty()
            || (rook_attacks(sq, occ) & self.ortho_sliders(by_color) & active_attackers)
                .is_not_empty()
    }

    /// Counts how many times the current Zobrist key appears in the reversible move window.
    pub fn repetition_count(&self) -> usize {
        let mut count = 1;
        let limit = (self.halfmove_clock as usize).min(self.history.len());
        let mut dist = 2usize;
        while dist <= limit {
            if self.history[self.history.len() - dist].zobrist_key == self.zobrist_key {
                count += 1;
            }
            dist += 2;
        }
        count
    }

    /// Returns `true` if the current position has occurred at least 3 times (threefold repetition).
    #[inline]
    pub fn is_threefold_repetition(&self) -> bool {
        self.repetition_count() >= 3
    }

    /// Search repetition check: detects 2-fold inside the search tree (`dist <= ply`)
    /// or 3-fold across prior game history.
    pub fn is_repetition_for_search(&self, ply: usize) -> bool {
        let limit = (self.halfmove_clock as usize).min(self.history.len());
        let mut matches = 0usize;
        let mut dist = 2usize;
        while dist <= limit {
            if self.history[self.history.len() - dist].zobrist_key == self.zobrist_key {
                matches += 1;
                if dist <= ply || matches >= 2 {
                    return true;
                }
            }
            dist += 2;
        }
        false
    }

    /// Returns `true` when the fifty-move clock has reached 100 halfmoves.
    #[inline]
    pub const fn is_fifty_move_draw(&self) -> bool {
        self.halfmove_clock >= 100
    }

    /// Returns `true` for theoretical insufficient mating material:
    /// K vs K, K+minor vs K, and kings with only same-colored bishops.
    pub fn is_insufficient_material(&self) -> bool {
        let heavy_or_pawns = self.pieces(Color::White, PieceType::Pawn)
            | self.pieces(Color::Black, PieceType::Pawn)
            | self.pieces(Color::White, PieceType::Rook)
            | self.pieces(Color::Black, PieceType::Rook)
            | self.pieces(Color::White, PieceType::Queen)
            | self.pieces(Color::Black, PieceType::Queen);
        if heavy_or_pawns.is_not_empty() {
            return false;
        }

        let knights = self.pieces(Color::White, PieceType::Knight).count()
            + self.pieces(Color::Black, PieceType::Knight).count();
        let bishops = self.pieces(Color::White, PieceType::Bishop)
            | self.pieces(Color::Black, PieceType::Bishop);
        if knights + bishops.count() <= 1 {
            return true;
        }
        knights == 0
            && ((bishops & DARK_SQUARES).is_empty() || (bishops & LIGHT_SQUARES).is_empty())
    }

    /// Returns `true` if any claimable/automatic draw rule applies (50-move, 3-fold, insufficient material).
    #[inline]
    pub fn is_draw(&self) -> bool {
        self.is_fifty_move_draw()
            || self.is_threefold_repetition()
            || self.is_insufficient_material()
    }

    #[inline]
    fn put_piece(&mut self, sq: Square, piece: Piece) {
        let bb = Bitboard::from_square(sq);
        let c = piece.color().index();
        let pt = piece.piece_type().index();
        self.piece_bb[c][pt] |= bb;
        self.color_bb[c] |= bb;
        self.all_bb |= bb;
        self.mailbox[sq.index()] = Some(piece);
        let zk = ZOBRIST.piece(piece, sq);
        self.zobrist_key ^= zk;
        if pt == 0 {
            self.pawn_key ^= zk;
        }
        let s = PSQT[c][pt][sq.index()];
        let sign = if c == 0 { 1 } else { -1 };
        self.psqt_mg += sign * s.mg;
        self.psqt_eg += sign * s.eg;
        self.game_phase += PHASE_WEIGHTS[pt];
    }

    #[inline]
    fn remove_piece(&mut self, sq: Square) -> Option<Piece> {
        let piece = self.mailbox[sq.index()]?;
        let mask = !Bitboard::from_square(sq);
        let c = piece.color().index();
        let pt = piece.piece_type().index();
        self.piece_bb[c][pt] &= mask;
        self.color_bb[c] &= mask;
        self.all_bb &= mask;
        self.mailbox[sq.index()] = None;
        let zk = ZOBRIST.piece(piece, sq);
        self.zobrist_key ^= zk;
        if pt == 0 {
            self.pawn_key ^= zk;
        }
        let s = PSQT[c][pt][sq.index()];
        let sign = if c == 0 { 1 } else { -1 };
        self.psqt_mg -= sign * s.mg;
        self.psqt_eg -= sign * s.eg;
        self.game_phase -= PHASE_WEIGHTS[pt];
        Some(piece)
    }

    #[inline]
    fn move_piece(&mut self, from: Square, to: Square) {
        let piece = self.mailbox[from.index()].expect("move_piece: empty source");
        let toggle = Bitboard::from_square(from) | Bitboard::from_square(to);
        let c = piece.color().index();
        let pt = piece.piece_type().index();
        self.piece_bb[c][pt] ^= toggle;
        self.color_bb[c] ^= toggle;
        self.all_bb ^= toggle;
        self.mailbox[from.index()] = None;
        self.mailbox[to.index()] = Some(piece);
        let zk = ZOBRIST.piece(piece, from) ^ ZOBRIST.piece(piece, to);
        self.zobrist_key ^= zk;
        if pt == 0 {
            self.pawn_key ^= zk;
        }
        let s_from = PSQT[c][pt][from.index()];
        let s_to = PSQT[c][pt][to.index()];
        let sign = if c == 0 { 1 } else { -1 };
        self.psqt_mg += sign * (s_to.mg - s_from.mg);
        self.psqt_eg += sign * (s_to.eg - s_from.eg);
    }

    #[inline]
    fn put_piece_raw(&mut self, sq: Square, piece: Piece) {
        let bb = Bitboard::from_square(sq);
        let c = piece.color().index();
        let pt = piece.piece_type().index();
        self.piece_bb[c][pt] |= bb;
        self.color_bb[c] |= bb;
        self.all_bb |= bb;
        self.mailbox[sq.index()] = Some(piece);
    }

    #[inline]
    fn remove_piece_raw(&mut self, sq: Square) {
        if let Some(piece) = self.mailbox[sq.index()] {
            let mask = !Bitboard::from_square(sq);
            let c = piece.color().index();
            let pt = piece.piece_type().index();
            self.piece_bb[c][pt] &= mask;
            self.color_bb[c] &= mask;
            self.all_bb &= mask;
            self.mailbox[sq.index()] = None;
        }
    }

    #[inline]
    fn move_piece_raw(&mut self, from: Square, to: Square) {
        let piece = self.mailbox[from.index()].expect("move_piece_raw: empty source");
        let toggle = Bitboard::from_square(from) | Bitboard::from_square(to);
        let c = piece.color().index();
        let pt = piece.piece_type().index();
        self.piece_bb[c][pt] ^= toggle;
        self.color_bb[c] ^= toggle;
        self.all_bb ^= toggle;
        self.mailbox[from.index()] = None;
        self.mailbox[to.index()] = Some(piece);
    }

    #[inline]
    fn move_castle_rook(&mut self, color: Color, kingside: bool, undo: bool) {
        let rank = color.back_rank();
        let rook_file = if kingside { 7 } else { 0 };
        let target_file = if kingside { 5 } else { 3 };
        let r_from = Square::from_coords(rook_file, rank).expect("valid rook sq");
        let r_to = Square::from_coords(target_file, rank).expect("valid rook sq");
        if undo {
            self.move_piece_raw(r_to, r_from);
        } else {
            self.move_piece(r_from, r_to);
        }
    }

    #[inline]
    const fn snapshot_undo(&self) -> UndoInfo {
        UndoInfo {
            captured_piece: None,
            castling: self.castling,
            ep_square: self.ep_square,
            halfmove_clock: self.halfmove_clock,
            zobrist_key: self.zobrist_key,
            pawn_key: self.pawn_key,
            psqt_mg: self.psqt_mg,
            psqt_eg: self.psqt_eg,
            game_phase: self.game_phase,
        }
    }

    /// Applies `mv` to the board and updates Zobrist hash and undo history incrementally.
    pub fn make_move(&mut self, mv: Move) {
        let mut undo = self.snapshot_undo();

        if let Some(old_ep) = self.ep_square {
            self.zobrist_key ^= ZOBRIST.ep_file(old_ep.file());
            self.ep_square = None;
        }

        let us = self.side_to_move;
        let from = mv.from_sq();
        let to = mv.to_sq();
        let moving = self.mailbox[from.index()].expect("make_move from empty square");

        self.halfmove_clock = self.halfmove_clock.saturating_add(1);
        if moving.piece_type() == PieceType::Pawn {
            self.halfmove_clock = 0;
        }

        if mv.is_en_passant() {
            let cap_sq = Square::from_coords(to.file(), from.rank()).expect("valid ep cap sq");
            undo.captured_piece = self.remove_piece(cap_sq);
            self.move_piece(from, to);
            self.halfmove_clock = 0;
        } else {
            if mv.is_capture() {
                undo.captured_piece = self.remove_piece(to);
                self.halfmove_clock = 0;
            }
            if let Some(promo) = mv.promotion_piece() {
                let _ = self.remove_piece(from);
                self.put_piece(to, Piece::new(us, promo));
                self.halfmove_clock = 0;
            } else {
                self.move_piece(from, to);
                if mv.is_double_push() {
                    let ep_rank = (from.rank() + to.rank()) / 2;
                    self.ep_square = Square::from_coords(from.file(), ep_rank);
                    if let Some(sq) = self.ep_square {
                        self.zobrist_key ^= ZOBRIST.ep_file(sq.file());
                    }
                } else if mv.is_castle() {
                    self.move_castle_rook(us, mv.is_kingside_castle(), false);
                }
            }
        }

        let new_castling = self.castling.update(from, to);
        if new_castling != self.castling {
            self.zobrist_key ^= ZOBRIST.castling(self.castling) ^ ZOBRIST.castling(new_castling);
            self.castling = new_castling;
        }
        if us == Color::Black {
            self.fullmove_number += 1;
        }
        self.side_to_move = !us;
        self.zobrist_key ^= ZOBRIST.side();
        self.history.push(undo);
    }

    /// Reverts the most recent `mv` applied by [`Board::make_move`].
    pub fn unmake_move(&mut self, mv: Move) {
        let undo = self.history.pop().expect("unmake_move on empty history");
        self.side_to_move = !self.side_to_move;
        let us = self.side_to_move;
        if us == Color::Black {
            self.fullmove_number -= 1;
        }
        self.castling = undo.castling;
        self.ep_square = undo.ep_square;
        self.halfmove_clock = undo.halfmove_clock;

        let (from, to) = (mv.from_sq(), mv.to_sq());
        if mv.is_promotion() {
            self.remove_piece_raw(to);
            self.put_piece_raw(from, Piece::new(us, PieceType::Pawn));
            if let Some(cap) = undo.captured_piece {
                self.put_piece_raw(to, cap);
            }
        } else if mv.is_en_passant() {
            self.move_piece_raw(to, from);
            let cap_sq = Square::from_coords(to.file(), from.rank()).expect("valid ep cap sq");
            if let Some(cap) = undo.captured_piece {
                self.put_piece_raw(cap_sq, cap);
            }
        } else {
            if mv.is_castle() {
                self.move_castle_rook(us, mv.is_kingside_castle(), true);
            }
            self.move_piece_raw(to, from);
            if let Some(cap) = undo.captured_piece {
                self.put_piece_raw(to, cap);
            }
        }
        self.zobrist_key = undo.zobrist_key;
        self.pawn_key = undo.pawn_key;
        self.psqt_mg = undo.psqt_mg;
        self.psqt_eg = undo.psqt_eg;
        self.game_phase = undo.game_phase;
    }

    /// Passes the turn without moving a piece (for null-move pruning in search).
    pub fn make_null_move(&mut self) {
        let undo = self.snapshot_undo();
        if let Some(ep) = self.ep_square {
            self.zobrist_key ^= ZOBRIST.ep_file(ep.file());
            self.ep_square = None;
        }
        self.halfmove_clock = self.halfmove_clock.saturating_add(1);
        self.side_to_move = !self.side_to_move;
        self.zobrist_key ^= ZOBRIST.side();
        self.history.push(undo);
    }

    /// Reverts a null move made by [`Board::make_null_move`].
    pub fn unmake_null_move(&mut self) {
        let undo = self
            .history
            .pop()
            .expect("unmake_null_move on empty history");
        self.side_to_move = !self.side_to_move;
        self.castling = undo.castling;
        self.ep_square = undo.ep_square;
        self.halfmove_clock = undo.halfmove_clock;
        self.zobrist_key = undo.zobrist_key;
    }

    /// Formats a readable ASCII diagram of the board and metadata (for UCI `d`).
    pub fn pretty_print(&self) -> String {
        let mut out = String::from("  +---+---+---+---+---+---+---+---+\n");
        for rank in (0..8).rev() {
            out.push_str(&format!("{} |", rank + 1));
            for file in 0..8 {
                let sq = Square::from_coords(file, rank).expect("valid coords");
                out.push_str(&format!(
                    " {} |",
                    self.mailbox[sq.index()].map_or(' ', Piece::to_fen_char)
                ));
            }
            out.push_str("\n  +---+---+---+---+---+---+---+---+\n");
        }
        out.push_str(&format!(
            "    a   b   c   d   e   f   g   h\nFEN: {}\nKey: {:016X}\n",
            self.to_fen(),
            self.zobrist_key
        ));
        out
    }
}

impl fmt::Display for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.pretty_print())
    }
}

fn parse_castling(s: &str, board: &Board) -> Result<CastlingRights, FenError> {
    if s == "-" {
        return Ok(CastlingRights::NONE);
    }
    let mut bits = 0u8;
    for ch in s.chars() {
        let flag = match ch {
            'K' => CastlingRights::WHITE_OO,
            'Q' => CastlingRights::WHITE_OOO,
            'k' => CastlingRights::BLACK_OO,
            'q' => CastlingRights::BLACK_OOO,
            _ => return Err(FenError::new(format!("invalid castling char '{ch}'"))),
        };
        if (bits & flag) != 0 {
            return Err(FenError::new(format!("duplicate castling flag '{ch}'")));
        }
        bits |= flag;
    }
    let rights = CastlingRights::from_bits(bits);
    let checks = [
        (
            CastlingRights::WHITE_OO,
            squares::E1,
            Piece::WhiteKing,
            squares::H1,
            Piece::WhiteRook,
        ),
        (
            CastlingRights::WHITE_OOO,
            squares::E1,
            Piece::WhiteKing,
            squares::A1,
            Piece::WhiteRook,
        ),
        (
            CastlingRights::BLACK_OO,
            squares::E8,
            Piece::BlackKing,
            squares::H8,
            Piece::BlackRook,
        ),
        (
            CastlingRights::BLACK_OOO,
            squares::E8,
            Piece::BlackKing,
            squares::A8,
            Piece::BlackRook,
        ),
    ];
    for (flag, k_sq, k_pc, r_sq, r_pc) in checks {
        if rights.has(flag)
            && (board.piece_on(k_sq) != Some(k_pc) || board.piece_on(r_sq) != Some(r_pc))
        {
            return Err(FenError::new(
                "castling right lacks king/rook on home square",
            ));
        }
    }
    Ok(rights)
}

fn parse_ep_square(s: &str, board: &Board) -> Result<Option<Square>, FenError> {
    if s == "-" {
        return Ok(None);
    }
    let sq = Square::from_algebraic(s)
        .ok_or_else(|| FenError::new(format!("invalid en passant square '{s}'")))?;
    let (expected_rank, pawn_offset, expected_pawn) = match board.side_to_move {
        Color::White => (5u8, -1i8, Piece::BlackPawn),
        Color::Black => (2u8, 1i8, Piece::WhitePawn),
    };
    if sq.rank() != expected_rank {
        return Err(FenError::new(format!(
            "en passant square '{s}' on wrong rank"
        )));
    }
    if board.piece_on(sq).is_some() {
        return Err(FenError::new(format!(
            "en passant square '{s}' is occupied"
        )));
    }
    let pushed_pawn_sq = sq
        .offset(0, pawn_offset)
        .ok_or_else(|| FenError::new("invalid en passant offset"))?;
    if board.piece_on(pushed_pawn_sq) != Some(expected_pawn) {
        return Err(FenError::new(format!(
            "en passant square '{s}' lacks pushed pawn on {pushed_pawn_sq}"
        )));
    }
    Ok(Some(sq))
}
