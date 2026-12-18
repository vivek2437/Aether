//! Fundamental chess constants, coordinate types, pieces, and engine limits.
//!
//! All board coordinates use little-endian rank-file (LERF) mapping:
//! `A1 = 0`, `B1 = 1`, ..., `H1 = 7`, `A2 = 8`, ..., `H8 = 63`.
//!
//! Primitive domain types (`Color`, `PieceType`, `Piece`, `Square`, `CastlingRights`)
//! derive `Copy` and pack into a single byte (`u8`), avoiding heap indirection and
//! enabling pass-by-value in registers throughout hot move-generation and search loops.

use std::fmt;

/// Maximum search depth in plies.
pub const MAX_PLY: usize = 128;

/// Stack capacity for generated moves in a single position (chess maximum is 218).
pub const MAX_MOVES: usize = 256;

/// Search bound infinity score (kept well within `i32` to allow negation without overflow).
pub const INF_SCORE: i32 = 32_000;

/// Base score assigned to a checkmate at ply 0; ply distance is subtracted from this.
pub const MATE_SCORE: i32 = 31_000;

/// Threshold above which a score represents a forced mate.
pub const MATE_THRESHOLD: i32 = 30_000;

/// Score for drawn positions.
pub const DRAW_SCORE: i32 = 0;

/// Base centipawn piece values indexed by [`PieceType`] (`P, N, B, R, Q, K`).
pub const PIECE_VALUES: [i32; 6] = [100, 320, 330, 500, 900, 20_000];

/// Side to move or piece color.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
#[repr(u8)]
pub enum Color {
    White = 0,
    Black = 1,
}

impl Color {
    /// Both colors in index order.
    pub const ALL: [Color; 2] = [Color::White, Color::Black];

    /// Returns the opposite color.
    #[inline]
    pub const fn flip(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }

    /// Array index (`0` for White, `1` for Black).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Forward single-push square offset (`+8` for White, `-8` for Black).
    #[inline]
    pub const fn pawn_push_delta(self) -> i8 {
        match self {
            Color::White => 8,
            Color::Black => -8,
        }
    }

    /// Starting rank index (`0..8`) for pawns of this color (`1` for White, `6` for Black).
    #[inline]
    pub const fn pawn_start_rank(self) -> u8 {
        match self {
            Color::White => 1,
            Color::Black => 6,
        }
    }

    /// Rank index (`0..8`) where pawns promote (`7` for White, `0` for Black).
    #[inline]
    pub const fn promotion_rank(self) -> u8 {
        match self {
            Color::White => 7,
            Color::Black => 0,
        }
    }

    /// Back rank index (`0..8`) for this color (`0` for White, `7` for Black).
    #[inline]
    pub const fn back_rank(self) -> u8 {
        match self {
            Color::White => 0,
            Color::Black => 7,
        }
    }
}

impl std::ops::Not for Color {
    type Output = Color;

    #[inline]
    fn not(self) -> Self::Output {
        self.flip()
    }
}

/// Chess piece type independent of color.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
#[repr(u8)]
pub enum PieceType {
    Pawn = 0,
    Knight = 1,
    Bishop = 2,
    Rook = 3,
    Queen = 4,
    King = 5,
}

impl PieceType {
    /// All six piece types in ascending order.
    pub const ALL: [PieceType; 6] = [
        PieceType::Pawn,
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
        PieceType::King,
    ];

    /// Piece types eligible for pawn promotion, ordered strongest-first for move ordering.
    pub const PROMOTIONS: [PieceType; 4] = [
        PieceType::Queen,
        PieceType::Rook,
        PieceType::Bishop,
        PieceType::Knight,
    ];

    /// Converts an index `0..6` into a [`PieceType`].
    #[inline]
    pub const fn from_index(idx: usize) -> Option<PieceType> {
        match idx {
            0 => Some(PieceType::Pawn),
            1 => Some(PieceType::Knight),
            2 => Some(PieceType::Bishop),
            3 => Some(PieceType::Rook),
            4 => Some(PieceType::Queen),
            5 => Some(PieceType::King),
            _ => None,
        }
    }

    /// Array index (`0..6`).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Lowercase UCI promotion character (`'q'`, `'r'`, `'b'`, `'n'`), or `None` for non-promotable pieces.
    #[inline]
    pub const fn promotion_char(self) -> Option<char> {
        match self {
            PieceType::Knight => Some('n'),
            PieceType::Bishop => Some('b'),
            PieceType::Rook => Some('r'),
            PieceType::Queen => Some('q'),
            PieceType::Pawn | PieceType::King => None,
        }
    }

    /// Parses a lowercase or uppercase UCI promotion piece character (`q/r/b/n`).
    #[inline]
    pub const fn from_promotion_char(ch: char) -> Option<PieceType> {
        match ch {
            'n' | 'N' => Some(PieceType::Knight),
            'b' | 'B' => Some(PieceType::Bishop),
            'r' | 'R' => Some(PieceType::Rook),
            'q' | 'Q' => Some(PieceType::Queen),
            _ => None,
        }
    }
}

/// Colored chess piece (`0..12`), stored compactly in one byte.
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
#[repr(u8)]
pub enum Piece {
    WhitePawn = 0,
    WhiteKnight = 1,
    WhiteBishop = 2,
    WhiteRook = 3,
    WhiteQueen = 4,
    WhiteKing = 5,
    BlackPawn = 6,
    BlackKnight = 7,
    BlackBishop = 8,
    BlackRook = 9,
    BlackQueen = 10,
    BlackKing = 11,
}

impl Piece {
    /// Constructs a colored piece from a [`Color`] and [`PieceType`].
    #[inline]
    pub const fn new(color: Color, piece_type: PieceType) -> Piece {
        let code = (color as u8) * 6 + (piece_type as u8);
        match code {
            0 => Piece::WhitePawn,
            1 => Piece::WhiteKnight,
            2 => Piece::WhiteBishop,
            3 => Piece::WhiteRook,
            4 => Piece::WhiteQueen,
            5 => Piece::WhiteKing,
            6 => Piece::BlackPawn,
            7 => Piece::BlackKnight,
            8 => Piece::BlackBishop,
            9 => Piece::BlackRook,
            10 => Piece::BlackQueen,
            _ => Piece::BlackKing,
        }
    }

    /// Returns the piece's color.
    #[inline]
    pub const fn color(self) -> Color {
        if (self as u8) < 6 {
            Color::White
        } else {
            Color::Black
        }
    }

    /// Returns the piece's type without color.
    #[inline]
    pub const fn piece_type(self) -> PieceType {
        match (self as u8) % 6 {
            0 => PieceType::Pawn,
            1 => PieceType::Knight,
            2 => PieceType::Bishop,
            3 => PieceType::Rook,
            4 => PieceType::Queen,
            _ => PieceType::King,
        }
    }

    /// Array index (`0..12`).
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Parses a FEN piece character (`PNBRQKpnbrqk`).
    #[inline]
    pub const fn from_fen_char(ch: char) -> Option<Piece> {
        match ch {
            'P' => Some(Piece::WhitePawn),
            'N' => Some(Piece::WhiteKnight),
            'B' => Some(Piece::WhiteBishop),
            'R' => Some(Piece::WhiteRook),
            'Q' => Some(Piece::WhiteQueen),
            'K' => Some(Piece::WhiteKing),
            'p' => Some(Piece::BlackPawn),
            'n' => Some(Piece::BlackKnight),
            'b' => Some(Piece::BlackBishop),
            'r' => Some(Piece::BlackRook),
            'q' => Some(Piece::BlackQueen),
            'k' => Some(Piece::BlackKing),
            _ => None,
        }
    }

    /// Converts the piece to its FEN character.
    #[inline]
    pub const fn to_fen_char(self) -> char {
        match self {
            Piece::WhitePawn => 'P',
            Piece::WhiteKnight => 'N',
            Piece::WhiteBishop => 'B',
            Piece::WhiteRook => 'R',
            Piece::WhiteQueen => 'Q',
            Piece::WhiteKing => 'K',
            Piece::BlackPawn => 'p',
            Piece::BlackKnight => 'n',
            Piece::BlackBishop => 'b',
            Piece::BlackRook => 'r',
            Piece::BlackQueen => 'q',
            Piece::BlackKing => 'k',
        }
    }
}

/// Board square index (`0..64`) using LERF mapping (`A1 = 0`, `H8 = 63`).
///
/// Using a transparent newtype around `u8` prevents mixing square indices with
/// file, rank, or piece values while keeping `Copy` semantics and zero overhead.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
#[repr(transparent)]
pub struct Square(u8);

impl Square {
    /// Total number of squares on a chessboard.
    pub const COUNT: usize = 64;

    /// Creates a [`Square`] from a raw `0..64` index.
    #[inline]
    pub const fn new(raw: u8) -> Option<Square> {
        if raw < 64 {
            Some(Square(raw))
        } else {
            None
        }
    }

    /// Creates a [`Square`] from `file` (`0..8`) and `rank` (`0..8`).
    #[inline]
    pub const fn from_coords(file: u8, rank: u8) -> Option<Square> {
        if file < 8 && rank < 8 {
            Some(Square((rank << 3) | file))
        } else {
            None
        }
    }

    /// Creates a [`Square`] from a raw index, masking to `0..64` for internal bitboard ops.
    #[inline]
    pub const fn from_u8_masked(raw: u8) -> Square {
        Square(raw & 63)
    }

    /// Parses an algebraic square name such as `"e2"`.
    pub fn from_algebraic(s: &str) -> Option<Square> {
        let bytes = s.as_bytes();
        if bytes.len() != 2 {
            return None;
        }
        let file = bytes[0].checked_sub(b'a')?;
        let rank = bytes[1].checked_sub(b'1')?;
        Square::from_coords(file, rank)
    }

    /// Raw square index `0..64`.
    #[inline]
    pub const fn raw(self) -> u8 {
        self.0
    }

    /// Array index `0..64`.
    #[inline]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// File index `0..8` (`0 = a`, `7 = h`).
    #[inline]
    pub const fn file(self) -> u8 {
        self.0 & 7
    }

    /// Rank index `0..8` (`0 = 1`, `7 = 8`).
    #[inline]
    pub const fn rank(self) -> u8 {
        self.0 >> 3
    }

    /// Returns the vertically mirrored square (`rank -> 7 - rank`, same file).
    #[inline]
    pub const fn flip_rank(self) -> Square {
        Square(self.0 ^ 56)
    }

    /// Returns the square shifted by `(df, dr)`, or `None` if off the board.
    #[inline]
    pub const fn offset(self, df: i8, dr: i8) -> Option<Square> {
        let f = self.file() as i8 + df;
        let r = self.rank() as i8 + dr;
        if f >= 0 && f < 8 && r >= 0 && r < 8 {
            Some(Square(((r as u8) << 3) | (f as u8)))
        } else {
            None
        }
    }

    /// Returns `true` if this is a dark square (`(file + rank) % 2 == 0`, since `a1` is dark).
    #[inline]
    pub const fn is_dark(self) -> bool {
        ((self.file() ^ self.rank()) & 1) == 0
    }
}

impl fmt::Display for Square {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = (b'a' + self.file()) as char;
        let rank = (b'1' + self.rank()) as char;
        write!(f, "{file}{rank}")
    }
}

/// Standard square constants (`A1 = 0` .. `H8 = 63`).
#[allow(dead_code)]
pub mod squares {
    use super::Square;

    pub const A1: Square = Square(0);
    pub const B1: Square = Square(1);
    pub const C1: Square = Square(2);
    pub const D1: Square = Square(3);
    pub const E1: Square = Square(4);
    pub const F1: Square = Square(5);
    pub const G1: Square = Square(6);
    pub const H1: Square = Square(7);

    pub const A2: Square = Square(8);
    pub const B2: Square = Square(9);
    pub const C2: Square = Square(10);
    pub const D2: Square = Square(11);
    pub const E2: Square = Square(12);
    pub const F2: Square = Square(13);
    pub const G2: Square = Square(14);
    pub const H2: Square = Square(15);

    pub const A3: Square = Square(16);
    pub const B3: Square = Square(17);
    pub const C3: Square = Square(18);
    pub const D3: Square = Square(19);
    pub const E3: Square = Square(20);
    pub const F3: Square = Square(21);
    pub const G3: Square = Square(22);
    pub const H3: Square = Square(23);

    pub const A4: Square = Square(24);
    pub const B4: Square = Square(25);
    pub const C4: Square = Square(26);
    pub const D4: Square = Square(27);
    pub const E4: Square = Square(28);
    pub const F4: Square = Square(29);
    pub const G4: Square = Square(30);
    pub const H4: Square = Square(31);

    pub const A5: Square = Square(32);
    pub const B5: Square = Square(33);
    pub const C5: Square = Square(34);
    pub const D5: Square = Square(35);
    pub const E5: Square = Square(36);
    pub const F5: Square = Square(37);
    pub const G5: Square = Square(38);
    pub const H5: Square = Square(39);

    pub const A6: Square = Square(40);
    pub const B6: Square = Square(41);
    pub const C6: Square = Square(42);
    pub const D6: Square = Square(43);
    pub const E6: Square = Square(44);
    pub const F6: Square = Square(45);
    pub const G6: Square = Square(46);
    pub const H6: Square = Square(47);

    pub const A7: Square = Square(48);
    pub const B7: Square = Square(49);
    pub const C7: Square = Square(50);
    pub const D7: Square = Square(51);
    pub const E7: Square = Square(52);
    pub const F7: Square = Square(53);
    pub const G7: Square = Square(54);
    pub const H7: Square = Square(55);

    pub const A8: Square = Square(56);
    pub const B8: Square = Square(57);
    pub const C8: Square = Square(58);
    pub const D8: Square = Square(59);
    pub const E8: Square = Square(60);
    pub const F8: Square = Square(61);
    pub const G8: Square = Square(62);
    pub const H8: Square = Square(63);
}

/// 4-bit castling availability mask (`K = 1, Q = 2, k = 4, q = 8`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
#[repr(transparent)]
pub struct CastlingRights(u8);

impl CastlingRights {
    pub const NONE: CastlingRights = CastlingRights(0);
    pub const WHITE_OO: u8 = 0b0001;
    pub const WHITE_OOO: u8 = 0b0010;
    pub const BLACK_OO: u8 = 0b0100;
    pub const BLACK_OOO: u8 = 0b1000;
    pub const ALL: CastlingRights = CastlingRights(0b1111);

    /// Wraps a raw 4-bit mask.
    #[inline]
    pub const fn from_bits(bits: u8) -> CastlingRights {
        CastlingRights(bits & 0b1111)
    }

    /// Raw 4-bit value (`0..16`), usable directly as a Zobrist table index.
    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Checks whether a specific castling bit flag is enabled.
    #[inline]
    pub const fn has(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }

    /// Checks kingside castling availability for `color`.
    #[inline]
    pub const fn has_kingside(self, color: Color) -> bool {
        match color {
            Color::White => self.has(Self::WHITE_OO),
            Color::Black => self.has(Self::BLACK_OO),
        }
    }

    /// Checks queenside castling availability for `color`.
    #[inline]
    pub const fn has_queenside(self, color: Color) -> bool {
        match color {
            Color::White => self.has(Self::WHITE_OOO),
            Color::Black => self.has(Self::BLACK_OOO),
        }
    }

    /// Updates rights after a move from `from` to `to` using precomputed square masks.
    #[inline]
    pub const fn update(self, from: Square, to: Square) -> CastlingRights {
        CastlingRights(self.0 & CASTLING_MASK[from.index()] & CASTLING_MASK[to.index()])
    }
}

impl fmt::Display for CastlingRights {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0 == 0 {
            return f.write_str("-");
        }
        if self.has(Self::WHITE_OO) {
            f.write_str("K")?;
        }
        if self.has(Self::WHITE_OOO) {
            f.write_str("Q")?;
        }
        if self.has(Self::BLACK_OO) {
            f.write_str("k")?;
        }
        if self.has(Self::BLACK_OOO) {
            f.write_str("q")?;
        }
        Ok(())
    }
}

/// Per-square bitmasks cleared when a piece leaves or lands on a corner/king home square.
const CASTLING_MASK: [u8; 64] = {
    let mut table = [0b1111u8; 64];
    table[squares::A1.index()] &= !CastlingRights::WHITE_OOO;
    table[squares::E1.index()] &= !(CastlingRights::WHITE_OO | CastlingRights::WHITE_OOO);
    table[squares::H1.index()] &= !CastlingRights::WHITE_OO;
    table[squares::A8.index()] &= !CastlingRights::BLACK_OOO;
    table[squares::E8.index()] &= !(CastlingRights::BLACK_OO | CastlingRights::BLACK_OOO);
    table[squares::H8.index()] &= !CastlingRights::BLACK_OO;
    table
};
