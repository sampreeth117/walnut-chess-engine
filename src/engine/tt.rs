use crate::engine::types::{Move, MATE_BOUND};

pub const TT_EMPTY: u8 = 0;
pub const TT_EXACT: u8 = 1;
pub const TT_LOWER: u8 = 2; // fail-high (beta cutoff)
pub const TT_UPPER: u8 = 3; // fail-low

pub const EVAL_NONE: i16 = i16::MIN;

#[inline]
pub fn score_to_tt(score: i32, ply: usize) -> i16 {
    if score > MATE_BOUND {
        (score + ply as i32) as i16
    } else if score < -MATE_BOUND {
        (score - ply as i32) as i16
    } else {
        score as i16
    }
}

#[inline]
pub fn score_from_tt(score: i16, ply: usize) -> i32 {
    let s = score as i32;
    if s > MATE_BOUND {
        s - ply as i32
    } else if s < -MATE_BOUND {
        s + ply as i32
    } else {
        s
    }
}

#[derive(Copy, Clone, Default)]
#[repr(C)]
pub struct TTEntry {
    pub key: u64,       // 8
    pub best_move: u32, // 4
    pub score: i16,     // 2
    pub static_eval: i16, // 2
    pub depth: i8,      // 1
    pub meta: u8,       // bits 0..1 = flag, bits 2..7 = generation (6-bit rolling)
    pub _pad: u16,      // 2 -> 20-ish rounded to 24 bytes
}

impl TTEntry {
    #[inline]
    pub fn flag(&self) -> u8 {
        self.meta & 0x03
    }

    #[inline]
    pub fn gen(&self) -> u8 {
        self.meta >> 2
    }

    #[inline]
    pub fn best_move(&self) -> Move {
        Move(self.best_move)
    }
}

pub struct TranspositionTable {
    entries: Vec<TTEntry>,
    mask: usize,
    current_gen: u8,
}

impl TranspositionTable {
    /// Creates a power-of-2 transposition table sized approximately to `mb` megabytes.
    pub fn new_mb(mb: usize) -> Self {
        let entry_size = std::mem::size_of::<TTEntry>().max(1);
        let raw_count = (mb.max(4) * 1024 * 1024) / entry_size;
        let size = raw_count.next_power_of_two() >> 1;
        let size = size.max(1 << 16);
        Self {
            entries: vec![TTEntry::default(); size],
            mask: size - 1,
            current_gen: 1,
        }
    }

    pub fn clear(&mut self) {
        self.entries.fill(TTEntry::default());
        self.current_gen = 1;
    }

    pub fn new_search(&mut self) {
        self.current_gen = (self.current_gen + 1) & 0x3f;
        if self.current_gen == 0 {
            self.current_gen = 1;
        }
    }

    #[inline]
    pub fn probe(&self, key: u64) -> Option<TTEntry> {
        let idx = (key as usize) & self.mask;
        let e = self.entries[idx];
        if e.flag() != TT_EMPTY && e.key == key {
            Some(e)
        } else {
            None
        }
    }

    #[inline]
    pub fn store(
        &mut self,
        key: u64,
        depth: i32,
        score: i32,
        static_eval: i16,
        flag: u8,
        best_move: Move,
        ply: usize,
    ) {
        let idx = (key as usize) & self.mask;
        let old = self.entries[idx];
        let same_key = old.flag() != TT_EMPTY && old.key == key;
        let depth_i8 = depth.clamp(-128, 127) as i8;

        let should_replace = old.flag() == TT_EMPTY
            || old.gen() != self.current_gen
            || flag == TT_EXACT
            || depth_i8 >= old.depth - 1
            || !same_key;

        if !should_replace {
            return;
        }

        let mv_u32 = if !best_move.is_none() {
            best_move.0
        } else if same_key {
            old.best_move
        } else {
            0
        };

        let eval_i16 = if static_eval != EVAL_NONE {
            static_eval
        } else if same_key {
            old.static_eval
        } else {
            EVAL_NONE
        };

        self.entries[idx] = TTEntry {
            key,
            best_move: mv_u32,
            score: score_to_tt(score, ply),
            static_eval: eval_i16,
            depth: depth_i8,
            meta: (flag & 0x03) | (self.current_gen << 2),
            _pad: 0,
        };
    }

    pub fn hashfull_permille(&self) -> u32 {
        let sample = 1000.min(self.entries.len());
        let mut used = 0u32;
        for i in 0..sample {
            let e = self.entries[i];
            if e.flag() != TT_EMPTY && e.gen() == self.current_gen {
                used += 1;
            }
        }
        used
    }
}
