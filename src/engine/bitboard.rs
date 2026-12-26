use std::sync::OnceLock;

use crate::engine::types::Color;

pub const FILE_A: u64 = 0x0101_0101_0101_0101;
pub const FILE_B: u64 = FILE_A << 1;
pub const FILE_G: u64 = FILE_A << 6;
pub const FILE_H: u64 = FILE_A << 7;
pub const NOT_FILE_A: u64 = !FILE_A;
pub const NOT_FILE_H: u64 = !FILE_H;
pub const NOT_FILE_AB: u64 = !(FILE_A | FILE_B);
pub const NOT_FILE_GH: u64 = !(FILE_G | FILE_H);

pub const RANK_1: u64 = 0x0000_0000_0000_00ff;
pub const RANK_2: u64 = RANK_1 << 8;
#[allow(dead_code)]
pub const RANK_3: u64 = RANK_1 << 16;
#[allow(dead_code)]
pub const RANK_4: u64 = RANK_1 << 24;
#[allow(dead_code)]
pub const RANK_5: u64 = RANK_1 << 32;
#[allow(dead_code)]
pub const RANK_6: u64 = RANK_1 << 40;
pub const RANK_7: u64 = RANK_1 << 48;
#[allow(dead_code)]
pub const RANK_8: u64 = RANK_1 << 56;

#[inline]
pub fn pop_lsb(bb: &mut u64) -> u8 {
    let sq = bb.trailing_zeros() as u8;
    *bb &= *bb - 1;
    sq
}

#[inline]
pub const fn sq_bb(sq: u8) -> u64 {
    1u64 << sq
}

// Directions: 0=N, 1=S, 2=E, 3=W, 4=NE, 5=NW, 6=SE, 7=SW
const DIR_N: usize = 0;
const DIR_S: usize = 1;
const DIR_E: usize = 2;
const DIR_W: usize = 3;
const DIR_NE: usize = 4;
const DIR_NW: usize = 5;
const DIR_SE: usize = 6;
const DIR_SW: usize = 7;

pub struct AttackTables {
    pub pawn_attacks: [[u64; 64]; 2],
    pub knight_attacks: [u64; 64],
    pub king_attacks: [u64; 64],
    pub king_zone: [[u64; 64]; 2],
    pub rays: [[u64; 64]; 8],
    pub file_masks: [u64; 8],
    pub adj_file_masks: [u64; 8],
    pub passed_pawn_mask: [[u64; 64]; 2],
    #[allow(dead_code)]
    pub between: [[u64; 64]; 64],
}

static TABLES: OnceLock<AttackTables> = OnceLock::new();

#[inline]
pub fn tables() -> &'static AttackTables {
    TABLES.get_or_init(AttackTables::init)
}

impl AttackTables {
    fn init() -> Self {
        let mut pawn_attacks = [[0u64; 64]; 2];
        let mut knight_attacks = [0u64; 64];
        let mut king_attacks = [0u64; 64];
        let mut king_zone = [[0u64; 64]; 2];
        let mut rays = [[0u64; 64]; 8];
        let mut file_masks = [0u64; 8];
        let mut adj_file_masks = [0u64; 8];
        let mut passed_pawn_mask = [[0u64; 64]; 2];
        let mut between = [[0u64; 64]; 64];

        for f in 0..8usize {
            file_masks[f] = FILE_A << f;
        }
        for f in 0..8usize {
            let mut m = 0u64;
            if f > 0 {
                m |= file_masks[f - 1];
            }
            if f < 7 {
                m |= file_masks[f + 1];
            }
            adj_file_masks[f] = m;
        }

        let dir_deltas: [(i32, i32); 8] = [
            (0, 1),   // N
            (0, -1),  // S
            (1, 0),   // E
            (-1, 0),  // W
            (1, 1),   // NE
            (-1, 1),  // NW
            (1, -1),  // SE
            (-1, -1), // SW
        ];

        for sq in 0..64u8 {
            let b = sq_bb(sq);
            let f = (sq & 7) as i32;
            let r = (sq >> 3) as i32;

            // Pawn attacks
            pawn_attacks[Color::White.idx()][sq as usize] =
                ((b & NOT_FILE_A) << 7) | ((b & NOT_FILE_H) << 9);
            pawn_attacks[Color::Black.idx()][sq as usize] =
                ((b & NOT_FILE_H) >> 7) | ((b & NOT_FILE_A) >> 9);

            // Knight attacks
            knight_attacks[sq as usize] = ((b & NOT_FILE_H) << 17)
                | ((b & NOT_FILE_A) << 15)
                | ((b & NOT_FILE_GH) << 10)
                | ((b & NOT_FILE_AB) << 6)
                | ((b & NOT_FILE_A) >> 17)
                | ((b & NOT_FILE_H) >> 15)
                | ((b & NOT_FILE_AB) >> 10)
                | ((b & NOT_FILE_GH) >> 6);

            // King attacks
            let mut k = ((b & NOT_FILE_A) << 7)
                | (b << 8)
                | ((b & NOT_FILE_H) << 9)
                | ((b & NOT_FILE_A) >> 1)
                | ((b & NOT_FILE_H) << 1)
                | ((b & NOT_FILE_A) >> 9)
                | (b >> 8)
                | ((b & NOT_FILE_H) >> 7);
            king_attacks[sq as usize] = k;

            // King zone (ring + one rank forward for enemy attack evaluation)
            let kw = k | b | ((k | b) << 8);
            let kb = k | b | ((k | b) >> 8);
            king_zone[Color::White.idx()][sq as usize] = kw;
            king_zone[Color::Black.idx()][sq as usize] = kb;
            let _ = &mut k;

            // Sliding rays
            for (d, &(df, dr)) in dir_deltas.iter().enumerate() {
                let mut nf = f + df;
                let mut nr = r + dr;
                let mut mask = 0u64;
                while (0..8).contains(&nf) && (0..8).contains(&nr) {
                    mask |= sq_bb(((nr << 3) | nf) as u8);
                    nf += df;
                    nr += dr;
                }
                rays[d][sq as usize] = mask;
            }

            // Passed pawn masks (ahead on same & adjacent files)
            let span_files = file_masks[f as usize] | adj_file_masks[f as usize];
            let mut white_ahead = 0u64;
            for rr in (r + 1)..8 {
                white_ahead |= RANK_1 << (rr * 8);
            }
            let mut black_ahead = 0u64;
            for rr in 0..r {
                black_ahead |= RANK_1 << (rr * 8);
            }
            passed_pawn_mask[Color::White.idx()][sq as usize] = span_files & white_ahead;
            passed_pawn_mask[Color::Black.idx()][sq as usize] = span_files & black_ahead;
        }

        // Squares strictly between aligned squares
        for s1 in 0..64usize {
            for d in 0..8usize {
                let mut f = (s1 & 7) as i32 + dir_deltas[d].0;
                let mut r = (s1 >> 3) as i32 + dir_deltas[d].1;
                let mut path = 0u64;
                while (0..8).contains(&f) && (0..8).contains(&r) {
                    let s2 = ((r << 3) | f) as usize;
                    between[s1][s2] = path;
                    path |= sq_bb(s2 as u8);
                    f += dir_deltas[d].0;
                    r += dir_deltas[d].1;
                }
            }
        }

        Self {
            pawn_attacks,
            knight_attacks,
            king_attacks,
            king_zone,
            rays,
            file_masks,
            adj_file_masks,
            passed_pawn_mask,
            between,
        }
    }
}

#[inline]
pub fn pawn_attacks(color: Color, sq: u8) -> u64 {
    tables().pawn_attacks[color.idx()][sq as usize]
}

#[inline]
pub fn knight_attacks(sq: u8) -> u64 {
    tables().knight_attacks[sq as usize]
}

#[inline]
pub fn king_attacks(sq: u8) -> u64 {
    tables().king_attacks[sq as usize]
}

// Branchless ray-XOR sliding lookups (exact, L1-resident, zero magic collisions)
#[inline]
fn ray_pos(rays: &[[u64; 64]; 8], dir: usize, sq: u8, occ: u64) -> u64 {
    let att = rays[dir][sq as usize];
    let blockers = occ & att;
    let first = (blockers | (1u64 << 63)).trailing_zeros() as usize;
    att ^ rays[dir][first]
}

#[inline]
fn ray_neg(rays: &[[u64; 64]; 8], dir: usize, sq: u8, occ: u64) -> u64 {
    let att = rays[dir][sq as usize];
    let blockers = occ & att;
    let first = 63 - (blockers | 1u64).leading_zeros() as usize;
    att ^ rays[dir][first]
}

#[inline]
pub fn rook_attacks(sq: u8, occ: u64) -> u64 {
    let r = &tables().rays;
    ray_pos(r, DIR_N, sq, occ)
        | ray_pos(r, DIR_E, sq, occ)
        | ray_neg(r, DIR_S, sq, occ)
        | ray_neg(r, DIR_W, sq, occ)
}

#[inline]
pub fn bishop_attacks(sq: u8, occ: u64) -> u64 {
    let r = &tables().rays;
    ray_pos(r, DIR_NE, sq, occ)
        | ray_pos(r, DIR_NW, sq, occ)
        | ray_neg(r, DIR_SE, sq, occ)
        | ray_neg(r, DIR_SW, sq, occ)
}

#[inline]
pub fn queen_attacks(sq: u8, occ: u64) -> u64 {
    rook_attacks(sq, occ) | bishop_attacks(sq, occ)
}
