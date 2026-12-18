//! Compact 16-bit move encoding and stack-allocated [`MoveList`].
//!
//! Bit layout of [`Move`] (`u16`):
//! - Bits `0..=5`: `from` square (`0..64`)
//! - Bits `6..=11`: `to` square (`0..64`)
//! - Bits `12..=15`: 4-bit flags (promotion bit `0b1000`, capture bit `0b0100`, sub-type `0b0011`)

use std::fmt;
use std::ops::{Deref, DerefMut};

use crate::constants::{PieceType, Square, MAX_MOVES};

/// 4-bit move flag constants packed into bits `12..=15` of [`Move`].
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub struct MoveFlags;

impl MoveFlags {
    pub const QUIET: u16 = 0b0000;
    pub const DOUBLE_PUSH: u16 = 0b0001;
    pub const KING_CASTLE: u16 = 0b0010;
    pub const QUEEN_CASTLE: u16 = 0b0011;
    pub const CAPTURE: u16 = 0b0100;
    pub const EN_PASSANT: u16 = 0b0101;
    pub const PROMO_FLAG: u16 = 0b1000;
    pub const CAPTURE_FLAG: u16 = 0b0100;
    pub const PROMO_KNIGHT: u16 = 0b1000;
    pub const PROMO_BISHOP: u16 = 0b1001;
    pub const PROMO_ROOK: u16 = 0b1010;
    pub const PROMO_QUEEN: u16 = 0b1011;
    pub const PROMO_CAPTURE_KNIGHT: u16 = 0b1100;
    pub const PROMO_CAPTURE_BISHOP: u16 = 0b1101;
    pub const PROMO_CAPTURE_ROOK: u16 = 0b1110;
    pub const PROMO_CAPTURE_QUEEN: u16 = 0b1111;
}

/// Compact 16-bit representation of a chess move.
///
/// `Move::NONE` is encoded as `0` (`a1a1`), which is never a valid chess move.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
#[repr(transparent)]
pub struct Move(u16);

impl Move {
    /// Sentinel value representing no move / null move.
    pub const NONE: Move = Move(0);

    /// Constructs a move from squares and raw 4-bit flags.
    #[inline]
    pub const fn new(from: Square, to: Square, flags: u16) -> Move {
        Move((from.raw() as u16) | ((to.raw() as u16) << 6) | ((flags & 0xF) << 12))
    }

    /// Constructs a promotion move (quiet or capturing).
    #[inline]
    pub const fn new_promotion(
        from: Square,
        to: Square,
        promo: PieceType,
        is_capture: bool,
    ) -> Move {
        let promo_bits = match promo {
            PieceType::Knight => 0,
            PieceType::Bishop => 1,
            PieceType::Rook => 2,
            PieceType::Queen => 3,
            _ => 3,
        };
        let cap_bit = if is_capture {
            MoveFlags::CAPTURE_FLAG
        } else {
            0
        };
        Move::new(from, to, MoveFlags::PROMO_FLAG | cap_bit | promo_bits)
    }

    /// Raw `u16` encoding (useful for storing in transposition table entries).
    #[inline]
    pub const fn raw(self) -> u16 {
        self.0
    }

    /// Reconstructs a [`Move`] from its raw `u16` encoding.
    #[inline]
    pub const fn from_raw(raw: u16) -> Move {
        Move(raw)
    }

    /// Returns `true` if this is the null sentinel [`Move::NONE`].
    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if this is not [`Move::NONE`].
    #[inline]
    pub const fn is_some(self) -> bool {
        self.0 != 0
    }

    /// Origin square (`0..64`).
    #[inline]
    pub const fn from_sq(self) -> Square {
        Square::from_u8_masked((self.0 & 0x3F) as u8)
    }

    /// Destination square (`0..64`).
    #[inline]
    pub const fn to_sq(self) -> Square {
        Square::from_u8_masked(((self.0 >> 6) & 0x3F) as u8)
    }

    /// Raw 4-bit move flags (`0..16`).
    #[inline]
    pub const fn flags(self) -> u16 {
        self.0 >> 12
    }

    /// Returns `true` if the move captures an enemy piece (including en passant and promo-captures).
    #[inline]
    pub const fn is_capture(self) -> bool {
        (self.flags() & MoveFlags::CAPTURE_FLAG) != 0
    }

    /// Returns `true` if the move promotes a pawn.
    #[inline]
    pub const fn is_promotion(self) -> bool {
        (self.flags() & MoveFlags::PROMO_FLAG) != 0
    }

    /// Returns `true` if the move is a capture or promotion (tactical move for quiescence search).
    #[inline]
    pub const fn is_tactical(self) -> bool {
        (self.flags() & (MoveFlags::CAPTURE_FLAG | MoveFlags::PROMO_FLAG)) != 0
    }

    /// Returns `true` if the move is en passant.
    #[inline]
    pub const fn is_en_passant(self) -> bool {
        self.flags() == MoveFlags::EN_PASSANT
    }

    /// Returns `true` if the move is a double pawn push.
    #[inline]
    pub const fn is_double_push(self) -> bool {
        self.flags() == MoveFlags::DOUBLE_PUSH
    }

    /// Returns `true` if the move is kingside or queenside castling.
    #[inline]
    pub const fn is_castle(self) -> bool {
        let f = self.flags();
        f == MoveFlags::KING_CASTLE || f == MoveFlags::QUEEN_CASTLE
    }

    /// Returns `true` if the move is kingside castling.
    #[inline]
    pub const fn is_kingside_castle(self) -> bool {
        self.flags() == MoveFlags::KING_CASTLE
    }

    /// Returns `true` if the move is queenside castling.
    #[inline]
    pub const fn is_queenside_castle(self) -> bool {
        self.flags() == MoveFlags::QUEEN_CASTLE
    }

    /// Returns the promoted piece type, or `None` if not a promotion.
    #[inline]
    pub const fn promotion_piece(self) -> Option<PieceType> {
        if !self.is_promotion() {
            return None;
        }
        match self.flags() & 0b0011 {
            0 => Some(PieceType::Knight),
            1 => Some(PieceType::Bishop),
            2 => Some(PieceType::Rook),
            _ => Some(PieceType::Queen),
        }
    }

    /// Formats the move in UCI long algebraic notation (`e2e4`, `e7e8q`, `e1g1`).
    pub fn to_uci(self) -> String {
        if self.is_none() {
            return String::from("0000");
        }
        let mut s = format!("{}{}", self.from_sq(), self.to_sq());
        if let Some(promo) = self.promotion_piece() {
            if let Some(ch) = promo.promotion_char() {
                s.push(ch);
            }
        }
        s
    }
}

impl fmt::Display for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return f.write_str("0000");
        }
        write!(f, "{}{}", self.from_sq(), self.to_sq())?;
        if let Some(promo) = self.promotion_piece() {
            if let Some(ch) = promo.promotion_char() {
                write!(f, "{ch}")?;
            }
        }
        Ok(())
    }
}

/// Fixed-capacity stack-allocated list of moves (avoids heap allocations in search/perft).
#[derive(Clone, Debug)]
pub struct MoveList {
    moves: [Move; MAX_MOVES],
    len: usize,
}

impl Default for MoveList {
    fn default() -> Self {
        Self::new()
    }
}

impl MoveList {
    /// Creates an empty move list on the stack.
    #[inline]
    pub const fn new() -> Self {
        Self {
            moves: [Move::NONE; MAX_MOVES],
            len: 0,
        }
    }

    /// Appends a move to the list.
    #[inline]
    pub fn push(&mut self, mv: Move) {
        debug_assert!(self.len < MAX_MOVES, "MoveList capacity exceeded");
        if self.len < MAX_MOVES {
            self.moves[self.len] = mv;
            self.len += 1;
        }
    }

    /// Clears all moves in O(1).
    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Number of moves in the list.
    #[inline]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no moves are stored.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns an immutable slice of populated moves.
    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }

    /// Returns a mutable slice of populated moves.
    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [Move] {
        &mut self.moves[..self.len]
    }
}

impl Deref for MoveList {
    type Target = [Move];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl DerefMut for MoveList {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.as_mut_slice()
    }
}

impl<'a> IntoIterator for &'a MoveList {
    type Item = &'a Move;
    type IntoIter = std::slice::Iter<'a, Move>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}
