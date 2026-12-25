//! Aether — a UCI-compatible chess engine written from scratch in pure Rust.

#![forbid(unsafe_code)]

pub mod bitboard;
pub mod board;
#[path = "move.rs"]
pub mod chess_move;
pub mod constants;
pub mod epd;
pub mod eval_v2;
pub mod evaluation;
pub mod movegen;
pub mod search;
pub mod see;
pub mod transposition;
pub mod uci;
pub mod zobrist;

pub use board::{Board, FenError, STARTPOS_FEN};
pub use chess_move::{Move, MoveFlags, MoveList};
pub use constants::{Color, Piece, PieceType, Square};
