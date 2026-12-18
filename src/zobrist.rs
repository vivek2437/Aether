//! Deterministic compile-time Zobrist hashing keys for board positions.
//!
//! Keys are generated at compile time using a fixed-seed SplitMix64 PRNG so
//! incremental position hashes are reproducible across builds and runs.

use crate::constants::{CastlingRights, Piece, Square};

/// Global compile-time Zobrist key table.
pub static ZOBRIST: ZobristKeys = ZobristKeys::new();

/// Zobrist random 64-bit keys for pieces, side to move, castling rights, and en passant files.
pub struct ZobristKeys {
    piece_keys: [[u64; 64]; 12],
    side_key: u64,
    castling_keys: [u64; 16],
    ep_file_keys: [u64; 8],
}

const fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl ZobristKeys {
    const fn new() -> Self {
        let mut seed = 0x4D59_5DF4_D0F3_3173u64;

        let mut piece_keys = [[0u64; 64]; 12];
        let mut p = 0;
        while p < 12 {
            let mut sq = 0;
            while sq < 64 {
                piece_keys[p][sq] = splitmix64(&mut seed);
                sq += 1;
            }
            p += 1;
        }

        let side_key = splitmix64(&mut seed);

        let mut castling_keys = [0u64; 16];
        let mut c = 0;
        while c < 16 {
            castling_keys[c] = splitmix64(&mut seed);
            c += 1;
        }

        let mut ep_file_keys = [0u64; 8];
        let mut f = 0;
        while f < 8 {
            ep_file_keys[f] = splitmix64(&mut seed);
            f += 1;
        }

        Self {
            piece_keys,
            side_key,
            castling_keys,
            ep_file_keys,
        }
    }

    /// Zobrist key for `piece` on `sq`.
    #[inline]
    pub const fn piece(&self, piece: Piece, sq: Square) -> u64 {
        self.piece_keys[piece.index()][sq.index()]
    }

    /// Zobrist key XORed when Black is to move.
    #[inline]
    pub const fn side(&self) -> u64 {
        self.side_key
    }

    /// Zobrist key for the 4-bit `castling` rights mask.
    #[inline]
    pub const fn castling(&self, rights: CastlingRights) -> u64 {
        self.castling_keys[rights.bits() as usize]
    }

    /// Zobrist key for an en passant target `file` (`0..8`).
    #[inline]
    pub const fn ep_file(&self, file: u8) -> u64 {
        self.ep_file_keys[(file & 7) as usize]
    }
}
