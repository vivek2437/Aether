//! Bucketed transposition table with depth/age replacement and ply-adjusted mate scores.

use crate::chess_move::Move;
use crate::constants::MATE_THRESHOLD;

/// Default transposition table size in megabytes.
pub const DEFAULT_TT_MB: usize = 64;
/// Hard upper cap for transposition table size in megabytes (hardware RAM limit).
pub const MAX_TT_MB: usize = 256;

/// Bound classification stored in a transposition table entry.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
#[repr(u8)]
pub enum Bound {
    None = 0,
    Exact = 1,
    Lower = 2,
    Upper = 3,
}

impl Bound {
    #[inline]
    const fn from_u8(val: u8) -> Self {
        match val & 0b11 {
            1 => Bound::Exact,
            2 => Bound::Lower,
            3 => Bound::Upper,
            _ => Bound::None,
        }
    }
}

/// Probe result returned on a transposition table hit.
#[derive(Copy, Clone, Debug)]
pub struct TTProbe {
    pub best_move: Move,
    pub score: i32,
    pub depth: u8,
    pub bound: Bound,
}

/// Compact 16-byte TT entry packing bound (2 bits) and generation age (6 bits).
#[derive(Copy, Clone, Default, Debug)]
struct TTEntry {
    key: u64,
    best_move: Move,
    score: i16,
    depth: u8,
    meta: u8,
}

impl TTEntry {
    #[inline]
    const fn bound(self) -> Bound {
        Bound::from_u8(self.meta)
    }

    #[inline]
    const fn age(self) -> u8 {
        self.meta >> 2
    }

    #[inline]
    const fn pack_meta(bound: Bound, age: u8) -> u8 {
        (bound as u8) | ((age & 0x3F) << 2)
    }
}

/// 4-entry bucket (64 bytes, aligned with a typical CPU cache line).
#[derive(Copy, Clone, Default, Debug)]
struct TTBucket {
    entries: [TTEntry; 4],
}

/// Fixed-size bucketed transposition table configurable in megabytes.
pub struct TranspositionTable {
    buckets: Vec<TTBucket>,
    age: u8,
}

impl TranspositionTable {
    /// Allocates a transposition table of approximately `mb` megabytes (`1..=MAX_TT_MB`).
    pub fn new_mb(mb: usize) -> Self {
        let clamped_mb = mb.clamp(1, MAX_TT_MB);
        let bytes = clamped_mb * 1024 * 1024;
        let bucket_size = std::mem::size_of::<TTBucket>();
        let num_buckets = (bytes / bucket_size).max(1);
        Self {
            buckets: vec![TTBucket::default(); num_buckets],
            age: 1,
        }
    }

    /// Resizes the table to `mb` megabytes and clears all entries.
    pub fn resize_mb(&mut self, mb: usize) {
        *self = Self::new_mb(mb);
    }

    /// Returns the number of 4-entry buckets currently allocated.
    pub fn bucket_count(&self) -> usize {
        self.buckets.len()
    }

    /// Clears all entries and resets age (used on `ucinewgame` or `Clear Hash`).
    pub fn clear(&mut self) {
        self.buckets.fill(TTBucket::default());
        self.age = 1;
    }

    /// Advances the table generation counter at the start of each new root search.
    pub fn new_search(&mut self) {
        self.age = (self.age.wrapping_add(1)) & 0x3F;
    }

    #[inline]
    fn bucket_index(&self, key: u64) -> usize {
        // Lemire fast range reduction maps the 64-bit hash uniformly to `0..buckets.len()`.
        ((key as u128 * self.buckets.len() as u128) >> 64) as usize
    }

    /// Probes the table for `key`, adjusting any stored mate score for `ply`.
    pub fn probe(&self, key: u64, ply: usize) -> Option<TTProbe> {
        let idx = self.bucket_index(key);
        let bucket = &self.buckets[idx];
        for &entry in &bucket.entries {
            if entry.bound() != Bound::None && entry.key == key {
                return Some(TTProbe {
                    best_move: entry.best_move,
                    score: score_from_tt(entry.score, ply),
                    depth: entry.depth,
                    bound: entry.bound(),
                });
            }
        }
        None
    }

    /// Stores a position entry using age + depth replacement inside its 4-slot bucket.
    pub fn store(
        &mut self,
        key: u64,
        best_move: Move,
        score: i32,
        depth: u8,
        bound: Bound,
        ply: usize,
    ) {
        let idx = self.bucket_index(key);
        let age = self.age;
        let encoded_score = score_to_tt(score, ply);
        let bucket = &mut self.buckets[idx];

        let mut victim_idx = 0usize;
        let mut best_replace_priority = i32::MIN;

        for (i, entry) in bucket.entries.iter_mut().enumerate() {
            if entry.bound() == Bound::None {
                victim_idx = i;
                break;
            }
            if entry.key == key {
                // Preserve an existing move if this update comes from an upper-bound cutoff without a move.
                let kept_move = if best_move.is_some() {
                    best_move
                } else {
                    entry.best_move
                };
                if bound == Bound::Exact
                    || depth.saturating_add(2) >= entry.depth
                    || entry.age() != age
                {
                    *entry = TTEntry {
                        key,
                        best_move: kept_move,
                        score: encoded_score,
                        depth,
                        meta: TTEntry::pack_meta(bound, age),
                    };
                }
                return;
            }

            let stale_bonus = if entry.age() != age { 64 } else { 0 };
            let priority = stale_bonus - entry.depth as i32;
            if priority > best_replace_priority {
                best_replace_priority = priority;
                victim_idx = i;
            }
        }

        bucket.entries[victim_idx] = TTEntry {
            key,
            best_move,
            score: encoded_score,
            depth,
            meta: TTEntry::pack_meta(bound, age),
        };
    }

    /// Estimates occupancy in permille (`0..=1000`) for UCI `info hashfull`.
    pub fn hashfull(&self) -> u32 {
        let sample_buckets = self.buckets.len().min(250);
        let mut used = 0u32;
        let mut total = 0u32;
        for bucket in &self.buckets[..sample_buckets] {
            for &entry in &bucket.entries {
                total += 1;
                if entry.bound() != Bound::None && entry.age() == self.age {
                    used += 1;
                }
            }
        }
        (used * 1000).checked_div(total).unwrap_or(0)
    }
}

/// Converts a root-relative search score into a node-relative TT score.
#[inline]
pub fn score_to_tt(score: i32, ply: usize) -> i16 {
    let adjusted = if score > MATE_THRESHOLD {
        score + ply as i32
    } else if score < -MATE_THRESHOLD {
        score - ply as i32
    } else {
        score
    };
    adjusted.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

/// Converts a node-relative TT score back into a root-relative score at `ply`.
#[inline]
pub fn score_from_tt(score: i16, ply: usize) -> i32 {
    let s = score as i32;
    if s > MATE_THRESHOLD {
        s - ply as i32
    } else if s < -MATE_THRESHOLD {
        s + ply as i32
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{squares, MATE_SCORE};

    #[test]
    fn mate_score_ply_adjustment_round_trip() {
        let mate_in_3_from_ply_4 = MATE_SCORE - 7;
        let stored = score_to_tt(mate_in_3_from_ply_4, 4);
        assert_eq!(stored as i32, MATE_SCORE - 3);
        assert_eq!(score_from_tt(stored, 2), MATE_SCORE - 5);

        let mated_at_ply_5 = -MATE_SCORE + 5;
        let stored_loss = score_to_tt(mated_at_ply_5, 5);
        assert_eq!(stored_loss as i32, -MATE_SCORE);
        assert_eq!(score_from_tt(stored_loss, 1), -MATE_SCORE + 1);
    }

    #[test]
    fn tt_store_probe_and_age_replacement() {
        let mut tt = TranspositionTable::new_mb(1);
        let mv = Move::new(squares::E2, squares::E4, 0);
        tt.store(0x1234_5678_9ABC_DEF0, mv, 42, 6, Bound::Exact, 0);

        let hit = tt.probe(0x1234_5678_9ABC_DEF0, 0).expect("TT hit");
        assert_eq!(hit.best_move, mv);
        assert_eq!(hit.score, 42);
        assert_eq!(hit.depth, 6);
        assert_eq!(hit.bound, Bound::Exact);

        tt.new_search();
        assert!(tt.probe(0x1234_5678_9ABC_DEF0, 0).is_some());
    }

    #[test]
    fn tt_size_clamped_to_bounds() {
        let bucket_size = std::mem::size_of::<TTBucket>();
        let min_tt = TranspositionTable::new_mb(0);
        assert_eq!(min_tt.bucket_count(), (1024 * 1024) / bucket_size);

        let capped_tt = TranspositionTable::new_mb(MAX_TT_MB * 4);
        assert_eq!(
            capped_tt.bucket_count(),
            (MAX_TT_MB * 1024 * 1024) / bucket_size
        );
    }
}
