//! Bitboard representation, bit manipulation primitives, and magic attack tables.
//!
//! Sliding-piece attacks use fancy magic bitboards initialized deterministically at
//! startup via a fixed-seed SplitMix64 PRNG and stored inside a safe [`OnceLock`].
//! This keeps the entire crate `#![forbid(unsafe_code)]` while providing O(1) sliding
//! attack lookups.

use std::fmt;
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign, BitXor, BitXorAssign, Not, Shl, Shr};
use std::sync::OnceLock;

use crate::constants::{Color, Square};

/// A 64-bit board mask (`A1 = bit 0`, ..., `H8 = bit 63`).
#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug, Default)]
#[repr(transparent)]
pub struct Bitboard(pub u64);

/// File masks (`A` = 0 .. `H` = 7).
pub const FILE_A: Bitboard = Bitboard(0x0101_0101_0101_0101);
pub const FILE_B: Bitboard = Bitboard(FILE_A.0 << 1);
pub const FILE_C: Bitboard = Bitboard(FILE_A.0 << 2);
pub const FILE_D: Bitboard = Bitboard(FILE_A.0 << 3);
pub const FILE_E: Bitboard = Bitboard(FILE_A.0 << 4);
pub const FILE_F: Bitboard = Bitboard(FILE_A.0 << 5);
pub const FILE_G: Bitboard = Bitboard(FILE_A.0 << 6);
pub const FILE_H: Bitboard = Bitboard(FILE_A.0 << 7);
pub const FILES: [Bitboard; 8] = [
    FILE_A, FILE_B, FILE_C, FILE_D, FILE_E, FILE_F, FILE_G, FILE_H,
];

/// Rank masks (`1` = 0 .. `8` = 7).
pub const RANK_1: Bitboard = Bitboard(0x0000_0000_0000_00FF);
pub const RANK_2: Bitboard = Bitboard(RANK_1.0 << 8);
pub const RANK_3: Bitboard = Bitboard(RANK_1.0 << 16);
pub const RANK_4: Bitboard = Bitboard(RANK_1.0 << 24);
pub const RANK_5: Bitboard = Bitboard(RANK_1.0 << 32);
pub const RANK_6: Bitboard = Bitboard(RANK_1.0 << 40);
pub const RANK_7: Bitboard = Bitboard(RANK_1.0 << 48);
pub const RANK_8: Bitboard = Bitboard(RANK_1.0 << 56);
pub const RANKS: [Bitboard; 8] = [
    RANK_1, RANK_2, RANK_3, RANK_4, RANK_5, RANK_6, RANK_7, RANK_8,
];

pub const NOT_FILE_A: Bitboard = Bitboard(!FILE_A.0);
pub const NOT_FILE_H: Bitboard = Bitboard(!FILE_H.0);
pub const NOT_FILE_AB: Bitboard = Bitboard(!(FILE_A.0 | FILE_B.0));
pub const NOT_FILE_GH: Bitboard = Bitboard(!(FILE_G.0 | FILE_H.0));

/// Square-color masks (`a1` is dark, `h1` is light).
pub const DARK_SQUARES: Bitboard = Bitboard(0xAA55_AA55_AA55_AA55);
pub const LIGHT_SQUARES: Bitboard = Bitboard(0x55AA_55AA_55AA_55AA);

impl Bitboard {
    pub const EMPTY: Bitboard = Bitboard(0);
    pub const ALL: Bitboard = Bitboard(!0u64);

    #[inline]
    pub const fn from_square(sq: Square) -> Bitboard {
        Bitboard(1u64 << sq.raw())
    }
    #[inline]
    pub const fn raw(self) -> u64 {
        self.0
    }
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
    #[inline]
    pub const fn is_not_empty(self) -> bool {
        self.0 != 0
    }
    #[inline]
    pub const fn contains(self, sq: Square) -> bool {
        (self.0 & (1u64 << sq.raw())) != 0
    }
    #[inline]
    pub fn set(&mut self, sq: Square) {
        self.0 |= 1u64 << sq.raw();
    }
    #[inline]
    pub fn clear(&mut self, sq: Square) {
        self.0 &= !(1u64 << sq.raw());
    }
    #[inline]
    pub fn toggle(&mut self, sq: Square) {
        self.0 ^= 1u64 << sq.raw();
    }
    #[inline]
    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }

    #[inline]
    pub const fn lsb(self) -> Option<Square> {
        if self.0 == 0 {
            None
        } else {
            Some(Square::from_u8_masked(self.0.trailing_zeros() as u8))
        }
    }

    /// Pops and returns the least-significant set square.
    ///
    /// Uses `trailing_zeros()` (`tzcnt`/`bsf` on x86_64) paired with Kernighan's bit
    /// trick `x & (x - 1)` to clear the lowest set bit in a single instruction pair.
    #[inline]
    pub fn pop_lsb(&mut self) -> Option<Square> {
        if self.0 == 0 {
            None
        } else {
            let idx = self.0.trailing_zeros() as u8;
            self.0 &= self.0 - 1;
            Some(Square::from_u8_masked(idx))
        }
    }

    #[inline]
    pub const fn north(self) -> Bitboard {
        Bitboard(self.0 << 8)
    }
    #[inline]
    pub const fn south(self) -> Bitboard {
        Bitboard(self.0 >> 8)
    }
    #[inline]
    pub const fn east(self) -> Bitboard {
        Bitboard((self.0 << 1) & NOT_FILE_A.0)
    }
    #[inline]
    pub const fn west(self) -> Bitboard {
        Bitboard((self.0 >> 1) & NOT_FILE_H.0)
    }
    #[inline]
    pub const fn north_east(self) -> Bitboard {
        Bitboard((self.0 << 9) & NOT_FILE_A.0)
    }
    #[inline]
    pub const fn north_west(self) -> Bitboard {
        Bitboard((self.0 << 7) & NOT_FILE_H.0)
    }
    #[inline]
    pub const fn south_east(self) -> Bitboard {
        Bitboard((self.0 >> 7) & NOT_FILE_A.0)
    }
    #[inline]
    pub const fn south_west(self) -> Bitboard {
        Bitboard((self.0 >> 9) & NOT_FILE_H.0)
    }
    #[inline]
    pub const fn file_mask(file: u8) -> Bitboard {
        FILES[(file & 7) as usize]
    }
    #[inline]
    pub const fn rank_mask(rank: u8) -> Bitboard {
        RANKS[(rank & 7) as usize]
    }
}

impl Iterator for Bitboard {
    type Item = Square;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        self.pop_lsb()
    }
}

impl BitAnd for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn bitand(self, rhs: Bitboard) -> Bitboard {
        Bitboard(self.0 & rhs.0)
    }
}
impl BitAndAssign for Bitboard {
    #[inline]
    fn bitand_assign(&mut self, rhs: Bitboard) {
        self.0 &= rhs.0;
    }
}
impl BitOr for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn bitor(self, rhs: Bitboard) -> Bitboard {
        Bitboard(self.0 | rhs.0)
    }
}
impl BitOrAssign for Bitboard {
    #[inline]
    fn bitor_assign(&mut self, rhs: Bitboard) {
        self.0 |= rhs.0;
    }
}
impl BitXor for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn bitxor(self, rhs: Bitboard) -> Bitboard {
        Bitboard(self.0 ^ rhs.0)
    }
}
impl BitXorAssign for Bitboard {
    #[inline]
    fn bitxor_assign(&mut self, rhs: Bitboard) {
        self.0 ^= rhs.0;
    }
}
impl Not for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn not(self) -> Bitboard {
        Bitboard(!self.0)
    }
}
impl Shl<u32> for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn shl(self, rhs: u32) -> Bitboard {
        Bitboard(self.0 << rhs)
    }
}
impl Shr<u32> for Bitboard {
    type Output = Bitboard;
    #[inline]
    fn shr(self, rhs: u32) -> Bitboard {
        Bitboard(self.0 >> rhs)
    }
}

impl fmt::Display for Bitboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for rank in (0..8).rev() {
            write!(f, "{} ", rank + 1)?;
            for file in 0..8 {
                let sq = Square::from_coords(file, rank).expect("valid coords");
                write!(f, "{} ", if self.contains(sq) { '1' } else { '.' })?;
            }
            writeln!(f)?;
        }
        writeln!(f, "  a b c d e f g h")
    }
}

#[derive(Copy, Clone, Debug)]
struct MagicEntry {
    mask: u64,
    magic: u64,
    offset: usize,
    shift: u32,
}

/// Precomputed non-sliding, ray, and fancy magic bitboard attack tables.
pub struct AttackTables {
    pawn_attacks: [[Bitboard; 64]; 2],
    knight_attacks: [Bitboard; 64],
    king_attacks: [Bitboard; 64],
    between: [[Bitboard; 64]; 64],
    line: [[Bitboard; 64]; 64],
    rook_magics: [MagicEntry; 64],
    rook_table: Vec<u64>,
    bishop_magics: [MagicEntry; 64],
    bishop_table: Vec<u64>,
}

static TABLES: OnceLock<AttackTables> = OnceLock::new();

/// Forces initialization of the global attack and magic tables.
pub fn init_tables() {
    let _ = tables();
}

#[inline]
fn tables() -> &'static AttackTables {
    TABLES.get_or_init(AttackTables::build)
}

#[inline]
pub fn pawn_attacks(color: Color, sq: Square) -> Bitboard {
    tables().pawn_attacks[color.index()][sq.index()]
}
#[inline]
pub fn knight_attacks(sq: Square) -> Bitboard {
    tables().knight_attacks[sq.index()]
}
#[inline]
pub fn king_attacks(sq: Square) -> Bitboard {
    tables().king_attacks[sq.index()]
}

#[inline]
pub fn bishop_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    let t = tables();
    let entry = t.bishop_magics[sq.index()];
    let idx =
        entry.offset + (((occ.0 & entry.mask).wrapping_mul(entry.magic)) >> entry.shift) as usize;
    Bitboard(t.bishop_table[idx])
}

#[inline]
pub fn rook_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    let t = tables();
    let entry = t.rook_magics[sq.index()];
    let idx =
        entry.offset + (((occ.0 & entry.mask).wrapping_mul(entry.magic)) >> entry.shift) as usize;
    Bitboard(t.rook_table[idx])
}

#[inline]
pub fn queen_attacks(sq: Square, occ: Bitboard) -> Bitboard {
    bishop_attacks(sq, occ) | rook_attacks(sq, occ)
}

#[inline]
pub fn between_bb(sq1: Square, sq2: Square) -> Bitboard {
    tables().between[sq1.index()][sq2.index()]
}

#[inline]
pub fn line_bb(sq1: Square, sq2: Square) -> Bitboard {
    tables().line[sq1.index()][sq2.index()]
}

struct SplitMix64(u64);

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_sparse(&mut self) -> u64 {
        self.next_u64() & self.next_u64() & self.next_u64()
    }
}

impl AttackTables {
    fn build() -> Self {
        let mut pawn_attacks = [[Bitboard::EMPTY; 64]; 2];
        let mut knight_attacks = [Bitboard::EMPTY; 64];
        let mut king_attacks = [Bitboard::EMPTY; 64];
        const KNIGHT_DELTAS: [(i8, i8); 8] = [
            (1, 2),
            (2, 1),
            (2, -1),
            (1, -2),
            (-1, -2),
            (-2, -1),
            (-2, 1),
            (-1, 2),
        ];

        for idx in 0..64 {
            let sq = Square::from_u8_masked(idx as u8);
            let bb = Bitboard::from_square(sq);
            pawn_attacks[Color::White.index()][idx] = bb.north_east() | bb.north_west();
            pawn_attacks[Color::Black.index()][idx] = bb.south_east() | bb.south_west();

            let mut k = Bitboard::EMPTY;
            for &(df, dr) in &KNIGHT_DELTAS {
                if let Some(target) = sq.offset(df, dr) {
                    k.set(target);
                }
            }
            knight_attacks[idx] = k;

            let mut kg = Bitboard::EMPTY;
            for df in -1..=1 {
                for dr in -1..=1 {
                    if df != 0 || dr != 0 {
                        if let Some(target) = sq.offset(df, dr) {
                            kg.set(target);
                        }
                    }
                }
            }
            king_attacks[idx] = kg;
        }

        let mut between = [[Bitboard::EMPTY; 64]; 64];
        let mut line = [[Bitboard::EMPTY; 64]; 64];
        for s1_idx in 0..64 {
            let s1 = Square::from_u8_masked(s1_idx as u8);
            let bb1 = Bitboard::from_square(s1);
            let r_rays_1 = rook_attacks_on_the_fly(s1, Bitboard::EMPTY);
            let b_rays_1 = bishop_attacks_on_the_fly(s1, Bitboard::EMPTY);

            for s2_idx in 0..64 {
                if s1_idx == s2_idx {
                    continue;
                }
                let s2 = Square::from_u8_masked(s2_idx as u8);
                let bb2 = Bitboard::from_square(s2);
                if r_rays_1.contains(s2) {
                    between[s1_idx][s2_idx] =
                        rook_attacks_on_the_fly(s1, bb2) & rook_attacks_on_the_fly(s2, bb1);
                    line[s1_idx][s2_idx] =
                        (r_rays_1 & rook_attacks_on_the_fly(s2, Bitboard::EMPTY)) | bb1 | bb2;
                } else if b_rays_1.contains(s2) {
                    between[s1_idx][s2_idx] =
                        bishop_attacks_on_the_fly(s1, bb2) & bishop_attacks_on_the_fly(s2, bb1);
                    line[s1_idx][s2_idx] =
                        (b_rays_1 & bishop_attacks_on_the_fly(s2, Bitboard::EMPTY)) | bb1 | bb2;
                }
            }
        }

        let mut rng = SplitMix64::new(0xA37E_2026_1337_C0DE);
        let (rook_magics, rook_table) = build_slider_magics(&mut rng, true);
        let (bishop_magics, bishop_table) = build_slider_magics(&mut rng, false);

        Self {
            pawn_attacks,
            knight_attacks,
            king_attacks,
            between,
            line,
            rook_magics,
            rook_table,
            bishop_magics,
            bishop_table,
        }
    }
}

fn build_slider_magics(rng: &mut SplitMix64, is_rook: bool) -> ([MagicEntry; 64], Vec<u64>) {
    let mut entries = [MagicEntry {
        mask: 0,
        magic: 0,
        offset: 0,
        shift: 64,
    }; 64];
    let mut table = Vec::with_capacity(if is_rook { 102_400 } else { 5_248 });
    let mut occupancies = [0u64; 4096];
    let mut attacks = [0u64; 4096];
    let mut used = [0u64; 4096];
    let mut epoch = [0u32; 4096];
    let mut current_epoch = 0u32;

    for (sq_idx, entry_slot) in entries.iter_mut().enumerate() {
        let sq = Square::from_u8_masked(sq_idx as u8);
        let mask = if is_rook {
            rook_relevant_mask(sq)
        } else {
            bishop_relevant_mask(sq)
        };
        let bits = mask.count_ones();
        let shift = 64 - bits;
        let subtable_len = 1usize << bits;

        // Carry-Rippler bit trick: `occ = (occ - mask) & mask` iterates through all 2^k
        // subsets of `mask` in increasing order without recursion or heap allocation.
        let mut occ = 0u64;
        let mut subset_count = 0usize;
        loop {
            occupancies[subset_count] = occ;
            attacks[subset_count] = if is_rook {
                rook_attacks_on_the_fly(sq, Bitboard(occ)).raw()
            } else {
                bishop_attacks_on_the_fly(sq, Bitboard(occ)).raw()
            };
            subset_count += 1;
            occ = occ.wrapping_sub(mask) & mask;
            if occ == 0 {
                break;
            }
        }

        let mut attempts = 0u32;
        let magic = loop {
            attempts += 1;
            let candidate = rng.next_sparse();
            if attempts < 50_000
                && ((mask.wrapping_mul(candidate)) & 0xFF00_0000_0000_0000).count_ones() < 6
            {
                continue;
            }
            current_epoch = current_epoch.wrapping_add(1);
            if current_epoch == 0 {
                epoch.fill(0);
                current_epoch = 1;
            }
            let mut collision = false;
            for i in 0..subset_count {
                let idx = (occupancies[i].wrapping_mul(candidate) >> shift) as usize;
                if epoch[idx] != current_epoch {
                    epoch[idx] = current_epoch;
                    used[idx] = attacks[i];
                } else if used[idx] != attacks[i] {
                    collision = true;
                    break;
                }
            }
            if !collision {
                break candidate;
            }
        };

        let offset = table.len();
        for idx in 0..subtable_len {
            table.push(if epoch[idx] == current_epoch {
                used[idx]
            } else {
                0
            });
        }
        *entry_slot = MagicEntry {
            mask,
            magic,
            offset,
            shift,
        };
    }
    (entries, table)
}

fn rook_relevant_mask(sq: Square) -> u64 {
    let (f, r) = (sq.file(), sq.rank());
    let mut mask = 0u64;
    for nr in (r + 1)..7 {
        mask |= 1u64 << ((nr << 3) | f);
    }
    for nr in 1..r {
        mask |= 1u64 << ((nr << 3) | f);
    }
    for nf in (f + 1)..7 {
        mask |= 1u64 << ((r << 3) | nf);
    }
    for nf in 1..f {
        mask |= 1u64 << ((r << 3) | nf);
    }
    mask
}

fn bishop_relevant_mask(sq: Square) -> u64 {
    let (f, r) = (sq.file() as i8, sq.rank() as i8);
    let mut mask = 0u64;
    for &(df, dr) in &[(1, 1), (-1, 1), (1, -1), (-1, -1)] {
        let (mut nf, mut nr) = (f + df, r + dr);
        while nf > 0 && nf < 7 && nr > 0 && nr < 7 {
            mask |= 1u64 << (((nr as u8) << 3) | (nf as u8));
            nf += df;
            nr += dr;
        }
    }
    mask
}

fn rook_attacks_on_the_fly(sq: Square, occ: Bitboard) -> Bitboard {
    ray_attacks(sq, occ, &[(0, 1), (0, -1), (1, 0), (-1, 0)])
}

fn bishop_attacks_on_the_fly(sq: Square, occ: Bitboard) -> Bitboard {
    ray_attacks(sq, occ, &[(1, 1), (-1, 1), (1, -1), (-1, -1)])
}

fn ray_attacks(sq: Square, occ: Bitboard, dirs: &[(i8, i8)]) -> Bitboard {
    let (f0, r0) = (sq.file() as i8, sq.rank() as i8);
    let mut result = Bitboard::EMPTY;
    for &(df, dr) in dirs {
        let (mut nf, mut nr) = (f0 + df, r0 + dr);
        while (0..8).contains(&nf) && (0..8).contains(&nr) {
            let target = Square::from_u8_masked(((nr as u8) << 3) | (nf as u8));
            result.set(target);
            if occ.contains(target) {
                break;
            }
            nf += df;
            nr += dr;
        }
    }
    result
}
