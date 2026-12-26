use crate::engine::bitboard::{
    bishop_attacks, knight_attacks, pop_lsb, queen_attacks, rook_attacks, tables,
    NOT_FILE_A, NOT_FILE_H, RANK_2, RANK_7,
};
use crate::engine::pesto::MAX_PHASE;
use crate::engine::position::Position;
use crate::engine::types::{make_piece, sq_file, sq_rank, Color, PieceType};

const PAWN_HASH_SIZE: usize = 1 << 16; // 65,536 entries (~1 MB)
const PAWN_HASH_MASK: usize = PAWN_HASH_SIZE - 1;

#[derive(Copy, Clone, Default)]
struct PawnEntry {
    key: u64,
    mg: i16,
    eg: i16,
}

pub struct PawnHashTable {
    entries: Vec<PawnEntry>,
}

impl Default for PawnHashTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PawnHashTable {
    pub fn new() -> Self {
        Self {
            entries: vec![PawnEntry::default(); PAWN_HASH_SIZE],
        }
    }

    pub fn clear(&mut self) {
        self.entries.fill(PawnEntry::default());
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PhaseInfo {
    pub phase: i32,
    pub max_phase: i32,
    pub mg_pct: i32,
    pub eg_pct: i32,
    pub label: String,
}

pub fn describe_phase(phase: i32) -> PhaseInfo {
    let mg_phase = phase.clamp(0, MAX_PHASE);
    let mg_pct = ((mg_phase * 100) + MAX_PHASE / 2) / MAX_PHASE;
    let eg_pct = 100 - mg_pct;
    let label = if mg_phase >= 21 {
        "Opening"
    } else if mg_phase <= 6 {
        "Endgame"
    } else if mg_phase <= 11 {
        "Late Middlegame"
    } else {
        "Middlegame"
    }
    .to_string();
    PhaseInfo {
        phase: mg_phase,
        max_phase: MAX_PHASE,
        mg_pct,
        eg_pct,
        label,
    }
}

// Positional tuning weights (MG, EG)
const BISHOP_PAIR: (i32, i32) = (32, 52);
const DOUBLED_PAWN: (i32, i32) = (-10, -18);
const ISOLATED_PAWN: (i32, i32) = (-14, -16);
const PROTECTED_PASSER: (i32, i32) = (12, 22);
const PASSED_MG: [i32; 8] = [0, 5, 10, 20, 42, 78, 130, 0];
const PASSED_EG: [i32; 8] = [0, 12, 22, 42, 76, 128, 200, 0];

const ROOK_OPEN_FILE: (i32, i32) = (22, 10);
const ROOK_SEMI_OPEN: (i32, i32) = (11, 5);
const ROOK_ON_7TH: (i32, i32) = (18, 26);

const KNIGHT_MOB_MG: [i32; 9] = [-26, -14, -4, 4, 10, 15, 19, 22, 24];
const KNIGHT_MOB_EG: [i32; 9] = [-30, -16, -5, 3, 9, 14, 18, 21, 23];

const BISHOP_MOB_MG: [i32; 14] = [-28, -16, -6, 2, 9, 15, 20, 24, 27, 30, 32, 34, 35, 36];
const BISHOP_MOB_EG: [i32; 14] = [-32, -18, -7, 2, 9, 15, 20, 24, 28, 31, 33, 35, 37, 38];

const ROOK_MOB_MG: [i32; 15] = [-18, -10, -4, 1, 5, 8, 11, 14, 16, 18, 20, 21, 22, 23, 24];
const ROOK_MOB_EG: [i32; 15] = [-24, -14, -6, 0, 5, 9, 13, 17, 20, 23, 25, 27, 28, 29, 30];

const QUEEN_MOB_MG: [i32; 28] = [
    -18, -12, -8, -5, -2, 0, 2, 4, 6, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 20, 21,
    21, 22, 22, 22,
];
const QUEEN_MOB_EG: [i32; 28] = [
    -24, -16, -10, -6, -2, 1, 4, 6, 9, 11, 13, 15, 16, 18, 19, 21, 22, 23, 24, 25, 26, 27, 27, 28,
    28, 29, 29, 30,
];

const TEMPO_BONUS: i32 = 10;

// Non-linear king safety attack penalty indexed by total attack weight
const SAFETY_TABLE: [i32; 100] = [
    0, 0, 1, 2, 3, 5, 7, 9, 12, 15, 18, 22, 26, 30, 35, 39, 44, 50, 56, 62, 68, 75, 82, 85, 89,
    97, 105, 113, 122, 131, 140, 150, 169, 180, 191, 202, 213, 225, 237, 248, 260, 272, 283, 295,
    307, 319, 330, 342, 354, 366, 377, 389, 401, 412, 424, 436, 448, 459, 471, 483, 494, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500,
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500,
];

#[inline]
fn pawn_attacks_bb(pawns: u64, color: Color) -> u64 {
    if color == Color::White {
        ((pawns & NOT_FILE_A) << 7) | ((pawns & NOT_FILE_H) << 9)
    } else {
        ((pawns & NOT_FILE_H) >> 7) | ((pawns & NOT_FILE_A) >> 9)
    }
}

#[inline]
fn chebyshev(s1: u8, s2: u8) -> i32 {
    let df = (sq_file(s1) as i32 - sq_file(s2) as i32).abs();
    let dr = (sq_rank(s1) as i32 - sq_rank(s2) as i32).abs();
    df.max(dr)
}

fn eval_pawns(pos: &Position, pawn_tt: &mut PawnHashTable) -> (i32, i32) {
    let idx = (pos.pawn_hash as usize) & PAWN_HASH_MASK;
    if pawn_tt.entries[idx].key == pos.pawn_hash && pos.pawn_hash != 0 {
        return (pawn_tt.entries[idx].mg as i32, pawn_tt.entries[idx].eg as i32);
    }

    let tbl = tables();
    let w_pawns = pos.pieces[make_piece(Color::White, PieceType::Pawn) as usize];
    let b_pawns = pos.pieces[make_piece(Color::Black, PieceType::Pawn) as usize];
    let w_att = pawn_attacks_bb(w_pawns, Color::White);
    let b_att = pawn_attacks_bb(b_pawns, Color::Black);

    let mut mg = 0i32;
    let mut eg = 0i32;

    // File counts for doubled/isolated detection
    for f in 0..8usize {
        let wc = (w_pawns & tbl.file_masks[f]).count_ones() as i32;
        let bc = (b_pawns & tbl.file_masks[f]).count_ones() as i32;
        if wc > 1 {
            mg += DOUBLED_PAWN.0 * (wc - 1);
            eg += DOUBLED_PAWN.1 * (wc - 1);
        }
        if bc > 1 {
            mg -= DOUBLED_PAWN.0 * (bc - 1);
            eg -= DOUBLED_PAWN.1 * (bc - 1);
        }
    }

    // White pawns
    let mut wp = w_pawns;
    while wp != 0 {
        let sq = pop_lsb(&mut wp);
        let f = sq_file(sq) as usize;
        let r = sq_rank(sq) as usize;

        if (w_pawns & tbl.adj_file_masks[f]) == 0 {
            mg += ISOLATED_PAWN.0;
            eg += ISOLATED_PAWN.1;
        }
        if (b_pawns & tbl.passed_pawn_mask[0][sq as usize]) == 0 {
            mg += PASSED_MG[r];
            eg += PASSED_EG[r];
            if (w_att & (1u64 << sq)) != 0 {
                mg += PROTECTED_PASSER.0;
                eg += PROTECTED_PASSER.1;
            }
        }
    }

    // Black pawns
    let mut bp = b_pawns;
    while bp != 0 {
        let sq = pop_lsb(&mut bp);
        let f = sq_file(sq) as usize;
        let r = 7 - sq_rank(sq) as usize;

        if (b_pawns & tbl.adj_file_masks[f]) == 0 {
            mg -= ISOLATED_PAWN.0;
            eg -= ISOLATED_PAWN.1;
        }
        if (w_pawns & tbl.passed_pawn_mask[1][sq as usize]) == 0 {
            mg -= PASSED_MG[r];
            eg -= PASSED_EG[r];
            if (b_att & (1u64 << sq)) != 0 {
                mg -= PROTECTED_PASSER.0;
                eg -= PROTECTED_PASSER.1;
            }
        }
    }

    pawn_tt.entries[idx] = PawnEntry {
        key: pos.pawn_hash,
        mg: mg.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
        eg: eg.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
    };

    (mg, eg)
}

/// Full tapered evaluation from the perspective of `pos.side` (side to move).
pub fn evaluate(pos: &Position, pawn_tt: &mut PawnHashTable) -> i32 {
    let tbl = tables();
    let mut mg = pos.mg_score;
    let mut eg = pos.eg_score;

    // 1. Cached pawn structure
    let (pmg, peg) = eval_pawns(pos, pawn_tt);
    mg += pmg;
    eg += peg;

    let w_pawns = pos.pieces[make_piece(Color::White, PieceType::Pawn) as usize];
    let b_pawns = pos.pieces[make_piece(Color::Black, PieceType::Pawn) as usize];
    let w_pawn_att = pawn_attacks_bb(w_pawns, Color::White);
    let b_pawn_att = pawn_attacks_bb(b_pawns, Color::Black);
    let all_pawns = w_pawns | b_pawns;

    // Passed pawn king proximity in endgame (not stored in pawn hash)
    let wk = pos.king_sq[0];
    let bk = pos.king_sq[1];
    if pos.phase <= 14 {
        let mut wp = w_pawns;
        while wp != 0 {
            let sq = pop_lsb(&mut wp);
            if (b_pawns & tbl.passed_pawn_mask[0][sq as usize]) == 0 && sq_rank(sq) >= 3 {
                eg += (chebyshev(sq, bk) - chebyshev(sq, wk)) * (sq_rank(sq) as i32);
            }
        }
        let mut bp = b_pawns;
        while bp != 0 {
            let sq = pop_lsb(&mut bp);
            if (w_pawns & tbl.passed_pawn_mask[1][sq as usize]) == 0 && sq_rank(sq) <= 4 {
                eg -= (chebyshev(sq, wk) - chebyshev(sq, bk)) * (7 - sq_rank(sq) as i32);
            }
        }
    }

    // 2. Bishop pair
    let w_bishops = pos.pieces[make_piece(Color::White, PieceType::Bishop) as usize];
    let b_bishops = pos.pieces[make_piece(Color::Black, PieceType::Bishop) as usize];
    if w_bishops.count_ones() >= 2 {
        mg += BISHOP_PAIR.0;
        eg += BISHOP_PAIR.1;
    }
    if b_bishops.count_ones() >= 2 {
        mg -= BISHOP_PAIR.0;
        eg -= BISHOP_PAIR.1;
    }

    // 3. Piece mobility, open files, 7th rank, and king-zone attack counts
    let w_safe = !pos.occ[0] & !b_pawn_att;
    let b_safe = !pos.occ[1] & !w_pawn_att;
    let wk_zone = tbl.king_zone[0][wk as usize];
    let bk_zone = tbl.king_zone[1][bk as usize];

    let mut w_att_weight = 0i32;
    let mut b_att_weight = 0i32;
    let mut w_attackers = 0i32;
    let mut b_attackers = 0i32;

    // White knights
    let mut bb = pos.pieces[make_piece(Color::White, PieceType::Knight) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = knight_attacks(sq);
        let mob = (att & w_safe).count_ones() as usize;
        mg += KNIGHT_MOB_MG[mob.min(8)];
        eg += KNIGHT_MOB_EG[mob.min(8)];
        if (att & bk_zone) != 0 {
            w_attackers += 1;
            w_att_weight += 2;
        }
    }
    // Black knights
    bb = pos.pieces[make_piece(Color::Black, PieceType::Knight) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = knight_attacks(sq);
        let mob = (att & b_safe).count_ones() as usize;
        mg -= KNIGHT_MOB_MG[mob.min(8)];
        eg -= KNIGHT_MOB_EG[mob.min(8)];
        if (att & wk_zone) != 0 {
            b_attackers += 1;
            b_att_weight += 2;
        }
    }

    // White bishops
    bb = w_bishops;
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = bishop_attacks(sq, pos.all);
        let mob = (att & w_safe).count_ones() as usize;
        mg += BISHOP_MOB_MG[mob.min(13)];
        eg += BISHOP_MOB_EG[mob.min(13)];
        if (att & bk_zone) != 0 {
            w_attackers += 1;
            w_att_weight += 2;
        }
    }
    // Black bishops
    bb = b_bishops;
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = bishop_attacks(sq, pos.all);
        let mob = (att & b_safe).count_ones() as usize;
        mg -= BISHOP_MOB_MG[mob.min(13)];
        eg -= BISHOP_MOB_EG[mob.min(13)];
        if (att & wk_zone) != 0 {
            b_attackers += 1;
            b_att_weight += 2;
        }
    }

    // White rooks
    bb = pos.pieces[make_piece(Color::White, PieceType::Rook) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let f_mask = tbl.file_masks[sq_file(sq) as usize];
        if (all_pawns & f_mask) == 0 {
            mg += ROOK_OPEN_FILE.0;
            eg += ROOK_OPEN_FILE.1;
        } else if (w_pawns & f_mask) == 0 {
            mg += ROOK_SEMI_OPEN.0;
            eg += ROOK_SEMI_OPEN.1;
        }
        if sq_rank(sq) == 6 && (sq_rank(bk) == 7 || (b_pawns & RANK_7) != 0) {
            mg += ROOK_ON_7TH.0;
            eg += ROOK_ON_7TH.1;
        }
        let att = rook_attacks(sq, pos.all);
        let mob = (att & w_safe).count_ones() as usize;
        mg += ROOK_MOB_MG[mob.min(14)];
        eg += ROOK_MOB_EG[mob.min(14)];
        if (att & bk_zone) != 0 {
            w_attackers += 1;
            w_att_weight += 3;
        }
    }
    // Black rooks
    bb = pos.pieces[make_piece(Color::Black, PieceType::Rook) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let f_mask = tbl.file_masks[sq_file(sq) as usize];
        if (all_pawns & f_mask) == 0 {
            mg -= ROOK_OPEN_FILE.0;
            eg -= ROOK_OPEN_FILE.1;
        } else if (b_pawns & f_mask) == 0 {
            mg -= ROOK_SEMI_OPEN.0;
            eg -= ROOK_SEMI_OPEN.1;
        }
        if sq_rank(sq) == 1 && (sq_rank(wk) == 0 || (w_pawns & RANK_2) != 0) {
            mg -= ROOK_ON_7TH.0;
            eg -= ROOK_ON_7TH.1;
        }
        let att = rook_attacks(sq, pos.all);
        let mob = (att & b_safe).count_ones() as usize;
        mg -= ROOK_MOB_MG[mob.min(14)];
        eg -= ROOK_MOB_EG[mob.min(14)];
        if (att & wk_zone) != 0 {
            b_attackers += 1;
            b_att_weight += 3;
        }
    }

    // White queens
    bb = pos.pieces[make_piece(Color::White, PieceType::Queen) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = queen_attacks(sq, pos.all);
        let mob = (att & w_safe).count_ones() as usize;
        mg += QUEEN_MOB_MG[mob.min(27)];
        eg += QUEEN_MOB_EG[mob.min(27)];
        if (att & bk_zone) != 0 {
            w_attackers += 1;
            w_att_weight += 5;
        }
    }
    // Black queens
    bb = pos.pieces[make_piece(Color::Black, PieceType::Queen) as usize];
    while bb != 0 {
        let sq = pop_lsb(&mut bb);
        let att = queen_attacks(sq, pos.all);
        let mob = (att & b_safe).count_ones() as usize;
        mg -= QUEEN_MOB_MG[mob.min(27)];
        eg -= QUEEN_MOB_EG[mob.min(27)];
        if (att & wk_zone) != 0 {
            b_attackers += 1;
            b_att_weight += 5;
        }
    }

    // 4. King safety (middlegame pawn shield + attacker pressure)
    if pos.phase >= 6 {
        // White king shield
        let w_files = tbl.file_masks[sq_file(wk) as usize] | tbl.adj_file_masks[sq_file(wk) as usize];
        let w_shield_near = (w_pawns & w_files & RANK_2).count_ones() as i32;
        let w_shield_far = (w_pawns & w_files & (RANK_2 << 8)).count_ones() as i32;
        if sq_rank(wk) == 0 {
            mg += w_shield_near * 10 + w_shield_far * 4;
        }

        // Black king shield
        let b_files = tbl.file_masks[sq_file(bk) as usize] | tbl.adj_file_masks[sq_file(bk) as usize];
        let b_shield_near = (b_pawns & b_files & RANK_7).count_ones() as i32;
        let b_shield_far = (b_pawns & b_files & (RANK_7 >> 8)).count_ones() as i32;
        if sq_rank(bk) == 7 {
            mg -= b_shield_near * 10 + b_shield_far * 4;
        }

        // Attack pressure (scales quadratically only with 2+ attackers)
        if w_attackers >= 2 {
            let idx = (w_att_weight * w_attackers).clamp(0, 99) as usize;
            mg += SAFETY_TABLE[idx];
        }
        if b_attackers >= 2 {
            let idx = (b_att_weight * b_attackers).clamp(0, 99) as usize;
            mg -= SAFETY_TABLE[idx];
        }
    }

    let mg_phase = pos.phase.clamp(0, MAX_PHASE);
    let eg_phase = MAX_PHASE - mg_phase;
    let white_score = (mg * mg_phase + eg * eg_phase) / MAX_PHASE;
    let score = if pos.side == Color::White {
        white_score
    } else {
        -white_score
    };
    score + TEMPO_BONUS
}
