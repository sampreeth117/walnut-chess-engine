use crate::engine::bitboard::{
    bishop_attacks, king_attacks, knight_attacks, pawn_attacks, pop_lsb, queen_attacks,
    rook_attacks, sq_bb, tables,
};
use crate::engine::pesto::{pesto, SEE_VALUE};
use crate::engine::types::{
    alg_to_sq, char_to_piece, make_piece, piece_color, piece_to_char, piece_type, sq_file,
    sq_rank, sq_to_alg, Color, Move, MoveList, PieceType, CASTLE_BK, CASTLE_BQ, CASTLE_WK,
    CASTLE_WQ, EMPTY, FLAG_CASTLE, FLAG_DOUBLE_PUSH, FLAG_EP, NO_SQ, SQ_A1, SQ_A8, SQ_C1, SQ_C8,
    SQ_D1, SQ_D8, SQ_E1, SQ_E8, SQ_F1, SQ_F8, SQ_G1, SQ_G8, SQ_H1, SQ_H8, START_FEN,
};
use crate::engine::zobrist::keys;

const CASTLE_MASK: [u8; 64] = {
    let mut m = [0x0fu8; 64];
    m[SQ_E1 as usize] = !(CASTLE_WK | CASTLE_WQ) & 0x0f;
    m[SQ_A1 as usize] = !CASTLE_WQ & 0x0f;
    m[SQ_H1 as usize] = !CASTLE_WK & 0x0f;
    m[SQ_E8 as usize] = !(CASTLE_BK | CASTLE_BQ) & 0x0f;
    m[SQ_A8 as usize] = !CASTLE_BQ & 0x0f;
    m[SQ_H8 as usize] = !CASTLE_BK & 0x0f;
    m
};

#[derive(Copy, Clone)]
pub struct UndoInfo {
    pub mv: Move,
    pub castling: u8,
    pub ep_sq: u8,
    pub half_move: u16,
    pub hash: u64,
    pub pawn_hash: u64,
    pub mg_score: i32,
    pub eg_score: i32,
    pub phase: i32,
}

#[derive(Clone)]
pub struct Position {
    pub pieces: [u64; 12],
    pub occ: [u64; 2],
    pub all: u64,
    pub board: [u8; 64],
    pub king_sq: [u8; 2],
    pub side: Color,
    pub castling: u8,
    pub ep_sq: u8,
    pub half_move: u16,
    pub full_move: u16,

    pub hash: u64,
    pub pawn_hash: u64,
    pub mg_score: i32,
    pub eg_score: i32,
    pub phase: i32,

    pub history: Vec<UndoInfo>,
}

impl Default for Position {
    fn default() -> Self {
        Self::startpos()
    }
}

impl Position {
    pub fn startpos() -> Self {
        Self::from_fen(START_FEN).expect("START_FEN is always valid")
    }

    pub fn from_fen(fen: &str) -> Result<Self, String> {
        let mut pos = Self {
            pieces: [0; 12],
            occ: [0; 2],
            all: 0,
            board: [EMPTY; 64],
            king_sq: [NO_SQ; 2],
            side: Color::White,
            castling: 0,
            ep_sq: NO_SQ,
            half_move: 0,
            full_move: 1,
            hash: 0,
            pawn_hash: 0,
            mg_score: 0,
            eg_score: 0,
            phase: 0,
            history: Vec::with_capacity(256),
        };
        pos.load_fen(fen)?;
        Ok(pos)
    }

    #[inline]
    fn put_piece(&mut self, sq: u8, piece: u8) {
        let b = sq_bb(sq);
        let c = piece_color(piece).idx();
        let p = piece as usize;
        let s = sq as usize;

        self.pieces[p] |= b;
        self.occ[c] |= b;
        self.all |= b;
        self.board[s] = piece;

        let zk = keys();
        self.hash ^= zk.pieces[p][s];
        if piece_type(piece) == PieceType::Pawn {
            self.pawn_hash ^= zk.pieces[p][s];
        } else if piece_type(piece) == PieceType::King {
            self.king_sq[c] = sq;
        }

        let pt = pesto();
        self.mg_score += pt.mg_signed[p][s];
        self.eg_score += pt.eg_signed[p][s];
        self.phase += pt.phase_inc[p];
    }

    #[inline]
    fn remove_piece(&mut self, sq: u8, piece: u8) {
        let b = sq_bb(sq);
        let c = piece_color(piece).idx();
        let p = piece as usize;
        let s = sq as usize;

        self.pieces[p] ^= b;
        self.occ[c] ^= b;
        self.all ^= b;
        self.board[s] = EMPTY;

        let zk = keys();
        self.hash ^= zk.pieces[p][s];
        if piece_type(piece) == PieceType::Pawn {
            self.pawn_hash ^= zk.pieces[p][s];
        }

        let pt = pesto();
        self.mg_score -= pt.mg_signed[p][s];
        self.eg_score -= pt.eg_signed[p][s];
        self.phase -= pt.phase_inc[p];
    }

    pub fn load_fen(&mut self, fen: &str) -> Result<(), String> {
        let parts: Vec<&str> = fen.split_whitespace().collect();
        if parts.len() < 4 {
            return Err("Invalid FEN: expected at least 4 fields.".to_string());
        }

        self.pieces = [0; 12];
        self.occ = [0; 2];
        self.all = 0;
        self.board = [EMPTY; 64];
        self.king_sq = [NO_SQ; 2];
        self.hash = 0;
        self.pawn_hash = 0;
        self.mg_score = 0;
        self.eg_score = 0;
        self.phase = 0;
        self.history.clear();

        let rows: Vec<&str> = parts[0].split('/').collect();
        if rows.len() != 8 {
            return Err("Invalid FEN: expected 8 ranks separated by '/'.".to_string());
        }

        for (r_top, row) in rows.iter().enumerate() {
            let rank = (7 - r_top) as u8;
            let mut file = 0u8;
            for ch in row.chars() {
                if ch.is_ascii_digit() {
                    let step = (ch as u8) - b'0';
                    if step == 0 || file + step > 8 {
                        return Err(format!("Invalid FEN rank width in '{row}'."));
                    }
                    file += step;
                } else if let Some(p) = char_to_piece(ch) {
                    if file >= 8 {
                        return Err(format!("Invalid FEN rank width in '{row}'."));
                    }
                    self.put_piece((rank << 3) | file, p);
                    file += 1;
                } else {
                    return Err(format!("Invalid FEN piece character '{ch}'."));
                }
            }
            if file != 8 {
                return Err(format!("Invalid FEN rank width in '{row}'."));
            }
        }

        if self.king_sq[0] == NO_SQ || self.king_sq[1] == NO_SQ {
            return Err("Invalid FEN: both sides must have exactly one king.".to_string());
        }

        self.side = match parts[1] {
            "w" => Color::White,
            "b" => Color::Black,
            other => return Err(format!("Invalid FEN side '{other}'.")),
        };
        let zk = keys();
        if self.side == Color::Black {
            self.hash ^= zk.side;
        }

        let mut castle = 0u8;
        if parts[2] != "-" {
            for ch in parts[2].chars() {
                match ch {
                    'K' => castle |= CASTLE_WK,
                    'Q' => castle |= CASTLE_WQ,
                    'k' => castle |= CASTLE_BK,
                    'q' => castle |= CASTLE_BQ,
                    other => return Err(format!("Invalid castling flag '{other}'.")),
                }
            }
        }
        self.castling = castle;
        self.hash ^= zk.castle[castle as usize];

        if parts[3] == "-" {
            self.ep_sq = NO_SQ;
        } else {
            let sq = alg_to_sq(parts[3])
                .ok_or_else(|| format!("Invalid en passant square '{}'.", parts[3]))?;
            self.ep_sq = sq;
            self.hash ^= zk.ep_file[sq_file(sq) as usize];
        }

        self.half_move = parts
            .get(4)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        self.full_move = parts
            .get(5)
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(1)
            .max(1);

        // Reject positions where the opponent's king is already in check
        if self.is_sq_attacked(self.king_sq[self.side.flip().idx()], self.side) {
            return Err("Invalid FEN: side not to move is left in check.".to_string());
        }

        Ok(())
    }

    pub fn to_fen(&self) -> String {
        let mut s = String::with_capacity(80);
        for r_top in 0..8usize {
            let rank = 7 - r_top;
            let mut empty = 0u8;
            for file in 0..8usize {
                let p = self.board[(rank << 3) | file];
                if p == EMPTY {
                    empty += 1;
                } else {
                    if empty > 0 {
                        s.push((b'0' + empty) as char);
                        empty = 0;
                    }
                    s.push(piece_to_char(p));
                }
            }
            if empty > 0 {
                s.push((b'0' + empty) as char);
            }
            if r_top < 7 {
                s.push('/');
            }
        }

        s.push(' ');
        s.push(if self.side == Color::White { 'w' } else { 'b' });
        s.push(' ');

        let mut any_castle = false;
        if (self.castling & CASTLE_WK) != 0 {
            s.push('K');
            any_castle = true;
        }
        if (self.castling & CASTLE_WQ) != 0 {
            s.push('Q');
            any_castle = true;
        }
        if (self.castling & CASTLE_BK) != 0 {
            s.push('k');
            any_castle = true;
        }
        if (self.castling & CASTLE_BQ) != 0 {
            s.push('q');
            any_castle = true;
        }
        if !any_castle {
            s.push('-');
        }

        s.push(' ');
        if self.ep_sq == NO_SQ {
            s.push('-');
        } else {
            s.push_str(&sq_to_alg(self.ep_sq));
        }

        s.push(' ');
        s.push_str(&self.half_move.to_string());
        s.push(' ');
        s.push_str(&self.full_move.to_string());
        s
    }

    #[inline]
    pub fn piece_bb(&self, color: Color, pt: PieceType) -> u64 {
        self.pieces[make_piece(color, pt) as usize]
    }

    #[inline]
    pub fn has_non_pawn_material(&self, color: Color) -> bool {
        let base = color.idx() * 6;
        (self.pieces[base + PieceType::Knight.idx()]
            | self.pieces[base + PieceType::Bishop.idx()]
            | self.pieces[base + PieceType::Rook.idx()]
            | self.pieces[base + PieceType::Queen.idx()])
            != 0
    }

    #[inline]
    pub fn is_sq_attacked(&self, sq: u8, by: Color) -> bool {
        let base = by.idx() * 6;
        // Pawns attacking `sq` from `by` stand at `pawn_attacks(by.flip(), sq)`
        if (pawn_attacks(by.flip(), sq) & self.pieces[base + PieceType::Pawn.idx()]) != 0 {
            return true;
        }
        if (knight_attacks(sq) & self.pieces[base + PieceType::Knight.idx()]) != 0 {
            return true;
        }
        if (king_attacks(sq) & self.pieces[base + PieceType::King.idx()]) != 0 {
            return true;
        }
        let diag =
            self.pieces[base + PieceType::Bishop.idx()] | self.pieces[base + PieceType::Queen.idx()];
        if (bishop_attacks(sq, self.all) & diag) != 0 {
            return true;
        }
        let ortho =
            self.pieces[base + PieceType::Rook.idx()] | self.pieces[base + PieceType::Queen.idx()];
        (rook_attacks(sq, self.all) & ortho) != 0
    }

    #[inline]
    pub fn in_check(&self, color: Color) -> bool {
        self.is_sq_attacked(self.king_sq[color.idx()], color.flip())
    }

    #[inline]
    pub fn side_in_check(&self) -> bool {
        self.in_check(self.side)
    }

    /// Returns true if the current position appeared earlier within the irreversible window.
    #[inline]
    pub fn is_repetition(&self) -> bool {
        let len = self.history.len();
        let stop = len.saturating_sub(self.half_move as usize);
        let mut i = len as isize - 2;
        while i >= stop as isize {
            if self.history[i as usize].hash == self.hash {
                return true;
            }
            i -= 2;
        }
        false
    }

    /// Counts occurrences of current hash (1 = first time, 3 = threefold repetition).
    pub fn repetition_count(&self) -> usize {
        let mut count = 1usize;
        let len = self.history.len();
        let stop = len.saturating_sub(self.half_move as usize);
        let mut i = len as isize - 2;
        while i >= stop as isize {
            if self.history[i as usize].hash == self.hash {
                count += 1;
            }
            i -= 2;
        }
        count
    }

    pub fn is_insufficient_material(&self) -> bool {
        let w_pawns = self.piece_bb(Color::White, PieceType::Pawn);
        let b_pawns = self.piece_bb(Color::Black, PieceType::Pawn);
        let w_rq =
            self.piece_bb(Color::White, PieceType::Rook) | self.piece_bb(Color::White, PieceType::Queen);
        let b_rq =
            self.piece_bb(Color::Black, PieceType::Rook) | self.piece_bb(Color::Black, PieceType::Queen);
        if (w_pawns | b_pawns | w_rq | b_rq) != 0 {
            return false;
        }
        let wn = self.piece_bb(Color::White, PieceType::Knight).count_ones();
        let wb = self.piece_bb(Color::White, PieceType::Bishop).count_ones();
        let bn = self.piece_bb(Color::Black, PieceType::Knight).count_ones();
        let bb = self.piece_bb(Color::Black, PieceType::Bishop).count_ones();
        let total = wn + wb + bn + bb;
        if total <= 1 {
            return true;
        }
        // K+B vs K+B with same-color bishops
        if total == 2 && wb == 1 && bb == 1 {
            const LIGHT_SQ: u64 = 0x55aa_55aa_55aa_55aa;
            let w_b = self.piece_bb(Color::White, PieceType::Bishop);
            let b_b = self.piece_bb(Color::Black, PieceType::Bishop);
            return (w_b & LIGHT_SQ != 0) == (b_b & LIGHT_SQ != 0);
        }
        false
    }

    pub fn make_move(&mut self, mv: Move) -> bool {
        self.history.push(UndoInfo {
            mv,
            castling: self.castling,
            ep_sq: self.ep_sq,
            half_move: self.half_move,
            hash: self.hash,
            pawn_hash: self.pawn_hash,
            mg_score: self.mg_score,
            eg_score: self.eg_score,
            phase: self.phase,
        });

        let zk = keys();
        let from = mv.from();
        let to = mv.to();
        let piece = mv.piece();
        let captured = mv.captured();
        let promo = mv.promo();
        let us = self.side;

        if self.ep_sq != NO_SQ {
            self.hash ^= zk.ep_file[sq_file(self.ep_sq) as usize];
            self.ep_sq = NO_SQ;
        }

        self.hash ^= zk.castle[self.castling as usize];

        self.remove_piece(from, piece);

        if mv.is_ep() {
            let cap_sq = if us == Color::White { to - 8 } else { to + 8 };
            self.remove_piece(cap_sq, captured);
        } else if captured != EMPTY {
            self.remove_piece(to, captured);
        }

        let placed = if let Some(pt) = promo {
            make_piece(us, pt)
        } else {
            piece
        };
        self.put_piece(to, placed);

        if mv.is_castle() {
            match to {
                SQ_G1 => {
                    let wr = make_piece(Color::White, PieceType::Rook);
                    self.remove_piece(SQ_H1, wr);
                    self.put_piece(SQ_F1, wr);
                }
                SQ_C1 => {
                    let wr = make_piece(Color::White, PieceType::Rook);
                    self.remove_piece(SQ_A1, wr);
                    self.put_piece(SQ_D1, wr);
                }
                SQ_G8 => {
                    let br = make_piece(Color::Black, PieceType::Rook);
                    self.remove_piece(SQ_H8, br);
                    self.put_piece(SQ_F8, br);
                }
                SQ_C8 => {
                    let br = make_piece(Color::Black, PieceType::Rook);
                    self.remove_piece(SQ_A8, br);
                    self.put_piece(SQ_D8, br);
                }
                _ => {}
            }
        }

        if mv.is_double_push() {
            let ep = (from + to) >> 1;
            self.ep_sq = ep;
            self.hash ^= zk.ep_file[sq_file(ep) as usize];
        }

        self.castling &= CASTLE_MASK[from as usize] & CASTLE_MASK[to as usize];
        self.hash ^= zk.castle[self.castling as usize];

        if piece_type(piece) == PieceType::Pawn || captured != EMPTY {
            self.half_move = 0;
        } else {
            self.half_move = self.half_move.saturating_add(1);
        }

        if us == Color::Black {
            self.full_move = self.full_move.saturating_add(1);
        }

        self.side = us.flip();
        self.hash ^= zk.side;

        !self.is_sq_attacked(self.king_sq[us.idx()], self.side)
    }

    pub fn unmake_move(&mut self) {
        let u = self.history.pop().expect("history stack underflow");
        let mv = u.mv;

        self.side = self.side.flip();
        let us = self.side;
        if us == Color::Black {
            self.full_move = self.full_move.saturating_sub(1);
        }

        let from = mv.from();
        let to = mv.to();
        let piece = mv.piece();
        let captured = mv.captured();
        let placed = self.board[to as usize];

        // Remove moved/promoted piece at `to`
        let to_bb = sq_bb(to);
        self.pieces[placed as usize] ^= to_bb;
        self.occ[us.idx()] ^= to_bb;
        self.all ^= to_bb;
        self.board[to as usize] = EMPTY;

        // Restore moving piece at `from`
        let from_bb = sq_bb(from);
        self.pieces[piece as usize] |= from_bb;
        self.occ[us.idx()] |= from_bb;
        self.all |= from_bb;
        self.board[from as usize] = piece;
        if piece_type(piece) == PieceType::King {
            self.king_sq[us.idx()] = from;
        }

        // Restore captured piece
        if mv.is_ep() {
            let cap_sq = if us == Color::White { to - 8 } else { to + 8 };
            let cap_bb = sq_bb(cap_sq);
            self.pieces[captured as usize] |= cap_bb;
            self.occ[us.flip().idx()] |= cap_bb;
            self.all |= cap_bb;
            self.board[cap_sq as usize] = captured;
        } else if captured != EMPTY {
            self.pieces[captured as usize] |= to_bb;
            self.occ[us.flip().idx()] |= to_bb;
            self.all |= to_bb;
            self.board[to as usize] = captured;
        }

        // Restore castled rook
        if mv.is_castle() {
            match to {
                SQ_G1 => {
                    let wr = make_piece(Color::White, PieceType::Rook);
                    let f_bb = sq_bb(SQ_F1);
                    let h_bb = sq_bb(SQ_H1);
                    self.pieces[wr as usize] ^= f_bb | h_bb;
                    self.occ[0] ^= f_bb | h_bb;
                    self.all ^= f_bb | h_bb;
                    self.board[SQ_F1 as usize] = EMPTY;
                    self.board[SQ_H1 as usize] = wr;
                }
                SQ_C1 => {
                    let wr = make_piece(Color::White, PieceType::Rook);
                    let d_bb = sq_bb(SQ_D1);
                    let a_bb = sq_bb(SQ_A1);
                    self.pieces[wr as usize] ^= d_bb | a_bb;
                    self.occ[0] ^= d_bb | a_bb;
                    self.all ^= d_bb | a_bb;
                    self.board[SQ_D1 as usize] = EMPTY;
                    self.board[SQ_A1 as usize] = wr;
                }
                SQ_G8 => {
                    let br = make_piece(Color::Black, PieceType::Rook);
                    let f_bb = sq_bb(SQ_F8);
                    let h_bb = sq_bb(SQ_H8);
                    self.pieces[br as usize] ^= f_bb | h_bb;
                    self.occ[1] ^= f_bb | h_bb;
                    self.all ^= f_bb | h_bb;
                    self.board[SQ_F8 as usize] = EMPTY;
                    self.board[SQ_H8 as usize] = br;
                }
                SQ_C8 => {
                    let br = make_piece(Color::Black, PieceType::Rook);
                    let d_bb = sq_bb(SQ_D8);
                    let a_bb = sq_bb(SQ_A8);
                    self.pieces[br as usize] ^= d_bb | a_bb;
                    self.occ[1] ^= d_bb | a_bb;
                    self.all ^= d_bb | a_bb;
                    self.board[SQ_D8 as usize] = EMPTY;
                    self.board[SQ_A8 as usize] = br;
                }
                _ => {}
            }
        }

        self.castling = u.castling;
        self.ep_sq = u.ep_sq;
        self.half_move = u.half_move;
        self.hash = u.hash;
        self.pawn_hash = u.pawn_hash;
        self.mg_score = u.mg_score;
        self.eg_score = u.eg_score;
        self.phase = u.phase;
    }

    pub fn make_null_move(&mut self) {
        self.history.push(UndoInfo {
            mv: Move::NONE,
            castling: self.castling,
            ep_sq: self.ep_sq,
            half_move: self.half_move,
            hash: self.hash,
            pawn_hash: self.pawn_hash,
            mg_score: self.mg_score,
            eg_score: self.eg_score,
            phase: self.phase,
        });
        let zk = keys();
        if self.ep_sq != NO_SQ {
            self.hash ^= zk.ep_file[sq_file(self.ep_sq) as usize];
            self.ep_sq = NO_SQ;
        }
        self.side = self.side.flip();
        self.hash ^= zk.side;
        self.half_move = self.half_move.saturating_add(1);
    }

    pub fn unmake_null_move(&mut self) {
        let u = self.history.pop().expect("history stack underflow");
        self.side = self.side.flip();
        self.ep_sq = u.ep_sq;
        self.half_move = u.half_move;
        self.hash = u.hash;
    }

    #[inline]
    fn attackers_to(&self, sq: u8, occ: u64) -> u64 {
        let bishops_queens = self.pieces[make_piece(Color::White, PieceType::Bishop) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Bishop) as usize]
            | self.pieces[make_piece(Color::White, PieceType::Queen) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Queen) as usize];
        let rooks_queens = self.pieces[make_piece(Color::White, PieceType::Rook) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Rook) as usize]
            | self.pieces[make_piece(Color::White, PieceType::Queen) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Queen) as usize];

        (pawn_attacks(Color::Black, sq) & self.pieces[make_piece(Color::White, PieceType::Pawn) as usize])
            | (pawn_attacks(Color::White, sq) & self.pieces[make_piece(Color::Black, PieceType::Pawn) as usize])
            | (knight_attacks(sq)
                & (self.pieces[make_piece(Color::White, PieceType::Knight) as usize]
                    | self.pieces[make_piece(Color::Black, PieceType::Knight) as usize]))
            | (king_attacks(sq)
                & (self.pieces[make_piece(Color::White, PieceType::King) as usize]
                    | self.pieces[make_piece(Color::Black, PieceType::King) as usize]))
            | (bishop_attacks(sq, occ) & bishops_queens)
            | (rook_attacks(sq, occ) & rooks_queens)
    }

    /// Static Exchange Evaluation (SEE) returning material gain in centipawns from side to move.
    pub fn see(&self, mv: Move) -> i32 {
        let from = mv.from();
        let to = mv.to();
        let mut occ = self.all;

        let mut gain = [0i32; 32];
        let mut depth = 0usize;

        let attacker_pt = piece_type(mv.piece());
        let mut side = piece_color(mv.piece());

        let initial_cap = if mv.is_ep() {
            SEE_VALUE[PieceType::Pawn.idx()]
        } else if mv.captured() != EMPTY {
            SEE_VALUE[piece_type(mv.captured()).idx()]
        } else {
            0
        };

        gain[0] = initial_cap;
        let mut placed_val = SEE_VALUE[attacker_pt.idx()];
        if let Some(promo) = mv.promo() {
            let bonus = SEE_VALUE[promo.idx()] - SEE_VALUE[PieceType::Pawn.idx()];
            gain[0] += bonus;
            placed_val = SEE_VALUE[promo.idx()];
        }

        occ ^= sq_bb(from);
        if mv.is_ep() {
            let cap_sq = if side == Color::White { to - 8 } else { to + 8 };
            occ ^= sq_bb(cap_sq);
        }

        let mut attackers = self.attackers_to(to, occ) & occ;
        let bishops_queens = self.pieces[make_piece(Color::White, PieceType::Bishop) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Bishop) as usize]
            | self.pieces[make_piece(Color::White, PieceType::Queen) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Queen) as usize];
        let rooks_queens = self.pieces[make_piece(Color::White, PieceType::Rook) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Rook) as usize]
            | self.pieces[make_piece(Color::White, PieceType::Queen) as usize]
            | self.pieces[make_piece(Color::Black, PieceType::Queen) as usize];

        loop {
            side = side.flip();
            depth += 1;
            if depth >= 32 {
                break;
            }
            gain[depth] = placed_val - gain[depth - 1];
            if (-gain[depth - 1]).max(gain[depth]) < 0 {
                break;
            }

            // Pick least valuable attacker for `side`
            let side_base = side.idx() * 6;
            let mut found = false;
            for pt in PieceType::ALL {
                let candidates = attackers & self.pieces[side_base + pt.idx()];
                if candidates != 0 {
                    let sq = candidates.trailing_zeros() as u8;
                    occ ^= sq_bb(sq);
                    if matches!(pt, PieceType::Pawn | PieceType::Bishop | PieceType::Queen) {
                        attackers |= bishop_attacks(to, occ) & bishops_queens;
                    }
                    if matches!(pt, PieceType::Rook | PieceType::Queen) {
                        attackers |= rook_attacks(to, occ) & rooks_queens;
                    }
                    attackers &= occ;
                    placed_val = SEE_VALUE[pt.idx()];
                    found = true;
                    break;
                }
            }
            if !found {
                break;
            }
        }

        while depth > 1 {
            depth -= 1;
            gain[depth - 1] = -((-gain[depth - 1]).max(gain[depth]));
        }
        gain[0]
    }

    pub fn generate_moves(&self, list: &mut MoveList, captures_only: bool) {
        list.clear();
        let us = self.side;
        let them = us.flip();
        let us_occ = self.occ[us.idx()];
        let them_occ = self.occ[them.idx()];
        let empty = !self.all;
        let base = us.idx() * 6;
        let target_mask = if captures_only { them_occ } else { !us_occ };

        // Pawns
        let p_piece = make_piece(us, PieceType::Pawn);
        let pawns = self.pieces[base + PieceType::Pawn.idx()];
        let (push_shift, start_rank_mask, promo_rank_mask) = if us == Color::White {
            (8i8, 0x0000_0000_0000_ff00u64, 0x00ff_0000_0000_0000u64)
        } else {
            (-8i8, 0x00ff_0000_0000_0000u64, 0x0000_0000_0000_ff00u64)
        };

        let non_promo_pawns = pawns & !promo_rank_mask;
        let promo_pawns = pawns & promo_rank_mask;

        // Forward pushes (non-promo)
        if !captures_only {
            let mut single = if us == Color::White {
                (non_promo_pawns << 8) & empty
            } else {
                (non_promo_pawns >> 8) & empty
            };
            let mut s_copy = single;
            while s_copy != 0 {
                let to = pop_lsb(&mut s_copy);
                let from = (to as i8 - push_shift) as u8;
                list.push(Move::new(from, to, p_piece, EMPTY, 0, 0));
            }
            // Double pushes
            let dbl_origin = non_promo_pawns & start_rank_mask;
            let mid = if us == Color::White {
                (dbl_origin << 8) & empty
            } else {
                (dbl_origin >> 8) & empty
            };
            let mut dbl = if us == Color::White {
                (mid << 8) & empty
            } else {
                (mid >> 8) & empty
            };
            while dbl != 0 {
                let to = pop_lsb(&mut dbl);
                let from = (to as i8 - push_shift * 2) as u8;
                list.push(Move::new(from, to, p_piece, EMPTY, 0, FLAG_DOUBLE_PUSH));
            }
            let _ = &mut single;
        }

        // Promotion pushes
        if promo_pawns != 0 {
            let mut p_push = if us == Color::White {
                (promo_pawns << 8) & empty
            } else {
                (promo_pawns >> 8) & empty
            };
            while p_push != 0 {
                let to = pop_lsb(&mut p_push);
                let from = (to as i8 - push_shift) as u8;
                for pt in PieceType::PROMOS {
                    list.push(Move::new(from, to, p_piece, EMPTY, pt as u8, 0));
                }
            }
            let mut pp = promo_pawns;
            while pp != 0 {
                let from = pop_lsb(&mut pp);
                let mut caps = pawn_attacks(us, from) & them_occ;
                while caps != 0 {
                    let to = pop_lsb(&mut caps);
                    let cap = self.board[to as usize];
                    for pt in PieceType::PROMOS {
                        list.push(Move::new(from, to, p_piece, cap, pt as u8, 0));
                    }
                }
            }
        }

        // Non-promo pawn captures & en passant
        let mut np = non_promo_pawns;
        let ep_bb = if self.ep_sq != NO_SQ {
            sq_bb(self.ep_sq)
        } else {
            0
        };
        let ep_pawn = make_piece(them, PieceType::Pawn);
        while np != 0 {
            let from = pop_lsb(&mut np);
            let att = pawn_attacks(us, from);
            let mut caps = att & them_occ;
            while caps != 0 {
                let to = pop_lsb(&mut caps);
                list.push(Move::new(from, to, p_piece, self.board[to as usize], 0, 0));
            }
            if (att & ep_bb) != 0 {
                list.push(Move::new(from, self.ep_sq, p_piece, ep_pawn, 0, FLAG_EP));
            }
        }

        // Knights
        let n_piece = make_piece(us, PieceType::Knight);
        let mut knights = self.pieces[base + PieceType::Knight.idx()];
        while knights != 0 {
            let from = pop_lsb(&mut knights);
            let mut att = knight_attacks(from) & target_mask;
            while att != 0 {
                let to = pop_lsb(&mut att);
                list.push(Move::new(from, to, n_piece, self.board[to as usize], 0, 0));
            }
        }

        // Bishops
        let b_piece = make_piece(us, PieceType::Bishop);
        let mut bishops = self.pieces[base + PieceType::Bishop.idx()];
        while bishops != 0 {
            let from = pop_lsb(&mut bishops);
            let mut att = bishop_attacks(from, self.all) & target_mask;
            while att != 0 {
                let to = pop_lsb(&mut att);
                list.push(Move::new(from, to, b_piece, self.board[to as usize], 0, 0));
            }
        }

        // Rooks
        let r_piece = make_piece(us, PieceType::Rook);
        let mut rooks = self.pieces[base + PieceType::Rook.idx()];
        while rooks != 0 {
            let from = pop_lsb(&mut rooks);
            let mut att = rook_attacks(from, self.all) & target_mask;
            while att != 0 {
                let to = pop_lsb(&mut att);
                list.push(Move::new(from, to, r_piece, self.board[to as usize], 0, 0));
            }
        }

        // Queens
        let q_piece = make_piece(us, PieceType::Queen);
        let mut queens = self.pieces[base + PieceType::Queen.idx()];
        while queens != 0 {
            let from = pop_lsb(&mut queens);
            let mut att = queen_attacks(from, self.all) & target_mask;
            while att != 0 {
                let to = pop_lsb(&mut att);
                list.push(Move::new(from, to, q_piece, self.board[to as usize], 0, 0));
            }
        }

        // King
        let k_piece = make_piece(us, PieceType::King);
        let ksq = self.king_sq[us.idx()];
        let mut katt = king_attacks(ksq) & target_mask;
        while katt != 0 {
            let to = pop_lsb(&mut katt);
            list.push(Move::new(ksq, to, k_piece, self.board[to as usize], 0, 0));
        }

        // Castling
        if !captures_only {
            if us == Color::White {
                let wr = make_piece(Color::White, PieceType::Rook);
                if (self.castling & CASTLE_WK) != 0
                    && ksq == SQ_E1
                    && self.board[SQ_F1 as usize] == EMPTY
                    && self.board[SQ_G1 as usize] == EMPTY
                    && self.board[SQ_H1 as usize] == wr
                    && !self.is_sq_attacked(SQ_E1, Color::Black)
                    && !self.is_sq_attacked(SQ_F1, Color::Black)
                    && !self.is_sq_attacked(SQ_G1, Color::Black)
                {
                    list.push(Move::new(SQ_E1, SQ_G1, k_piece, EMPTY, 0, FLAG_CASTLE));
                }
                if (self.castling & CASTLE_WQ) != 0
                    && ksq == SQ_E1
                    && self.board[SQ_D1 as usize] == EMPTY
                    && self.board[SQ_C1 as usize] == EMPTY
                    && self.board[SQ_A1 as usize] == wr
                    && self.board[1] == EMPTY // b1
                    && !self.is_sq_attacked(SQ_E1, Color::Black)
                    && !self.is_sq_attacked(SQ_D1, Color::Black)
                    && !self.is_sq_attacked(SQ_C1, Color::Black)
                {
                    list.push(Move::new(SQ_E1, SQ_C1, k_piece, EMPTY, 0, FLAG_CASTLE));
                }
            } else {
                let br = make_piece(Color::Black, PieceType::Rook);
                if (self.castling & CASTLE_BK) != 0
                    && ksq == SQ_E8
                    && self.board[SQ_F8 as usize] == EMPTY
                    && self.board[SQ_G8 as usize] == EMPTY
                    && self.board[SQ_H8 as usize] == br
                    && !self.is_sq_attacked(SQ_E8, Color::White)
                    && !self.is_sq_attacked(SQ_F8, Color::White)
                    && !self.is_sq_attacked(SQ_G8, Color::White)
                {
                    list.push(Move::new(SQ_E8, SQ_G8, k_piece, EMPTY, 0, FLAG_CASTLE));
                }
                if (self.castling & CASTLE_BQ) != 0
                    && ksq == SQ_E8
                    && self.board[SQ_D8 as usize] == EMPTY
                    && self.board[SQ_C8 as usize] == EMPTY
                    && self.board[57] == EMPTY // b8
                    && self.board[SQ_A8 as usize] == br
                    && !self.is_sq_attacked(SQ_E8, Color::White)
                    && !self.is_sq_attacked(SQ_D8, Color::White)
                    && !self.is_sq_attacked(SQ_C8, Color::White)
                {
                    list.push(Move::new(SQ_E8, SQ_C8, k_piece, EMPTY, 0, FLAG_CASTLE));
                }
            }
        }
    }

    pub fn legal_moves(&mut self) -> Vec<Move> {
        let mut pseudo = MoveList::new();
        self.generate_moves(&mut pseudo, false);
        let mut legal = Vec::with_capacity(pseudo.len);
        for &m in pseudo.as_slice() {
            if self.make_move(m) {
                legal.push(m);
            }
            self.unmake_move();
        }
        legal
    }

    pub fn find_uci_move(&mut self, uci: &str) -> Option<Move> {
        let uci = uci.trim();
        if uci.len() < 4 {
            return None;
        }
        let from = alg_to_sq(&uci[0..2])?;
        let to = alg_to_sq(&uci[2..4])?;
        let promo = if uci.len() >= 5 {
            match uci.as_bytes()[4] {
                b'n' | b'N' => Some(PieceType::Knight),
                b'b' | b'B' => Some(PieceType::Bishop),
                b'r' | b'R' => Some(PieceType::Rook),
                b'q' | b'Q' => Some(PieceType::Queen),
                _ => return None,
            }
        } else {
            None
        };
        for m in self.legal_moves() {
            if m.from() == from && m.to() == to && m.promo() == promo {
                return Some(m);
            }
        }
        None
    }

    /// Formats a legal move in Standard Algebraic Notation (SAN) relative to `self`.
    pub fn move_to_san(&mut self, mv: Move) -> String {
        if mv.is_castle() {
            let mut s = if sq_file(mv.to()) == 6 {
                "O-O".to_string()
            } else {
                "O-O-O".to_string()
            };
            self.append_check_suffix(mv, &mut s);
            return s;
        }

        let pt = piece_type(mv.piece());
        let mut s = String::with_capacity(8);

        if pt == PieceType::Pawn {
            if mv.is_capture() {
                s.push((b'a' + sq_file(mv.from())) as char);
                s.push('x');
            }
        } else {
            s.push(pt.to_char_upper());
            let legals = self.legal_moves();
            let mut same_file = false;
            let mut same_rank = false;
            let mut need_disambig = false;
            for other in legals {
                if other == mv {
                    continue;
                }
                if other.piece() == mv.piece() && other.to() == mv.to() {
                    need_disambig = true;
                    if sq_file(other.from()) == sq_file(mv.from()) {
                        same_file = true;
                    }
                    if sq_rank(other.from()) == sq_rank(mv.from()) {
                        same_rank = true;
                    }
                }
            }
            if need_disambig {
                if !same_file {
                    s.push((b'a' + sq_file(mv.from())) as char);
                } else if !same_rank {
                    s.push((b'1' + sq_rank(mv.from())) as char);
                } else {
                    s.push((b'a' + sq_file(mv.from())) as char);
                    s.push((b'1' + sq_rank(mv.from())) as char);
                }
            }
            if mv.is_capture() {
                s.push('x');
            }
        }

        s.push_str(&sq_to_alg(mv.to()));
        if let Some(promo) = mv.promo() {
            s.push('=');
            s.push(promo.to_char_upper());
        }

        self.append_check_suffix(mv, &mut s);
        s
    }

    fn append_check_suffix(&mut self, mv: Move, s: &mut String) {
        if self.make_move(mv) {
            if self.side_in_check() {
                if self.legal_moves().is_empty() {
                    s.push('#');
                } else {
                    s.push('+');
                }
            }
        }
        self.unmake_move();
    }

    pub fn parse_san(&mut self, san: &str) -> Result<Move, String> {
        let cleaned = san
            .trim()
            .trim_end_matches(['+', '#', '!', '?'])
            .replace("0-0-0", "O-O-O")
            .replace("0-0", "O-O");
        let legals = self.legal_moves();
        for m in legals {
            let candidate = self
                .move_to_san(m)
                .trim_end_matches(['+', '#'])
                .to_string();
            if candidate == cleaned {
                return Ok(m);
            }
        }
        // Fallback: try raw UCI
        if let Some(m) = self.find_uci_move(&cleaned) {
            return Ok(m);
        }
        Err(format!("Illegal or unrecognized move '{san}'."))
    }

    pub fn pv_to_san(&self, pv_uci: &[String]) -> Vec<String> {
        let mut temp = self.clone();
        let mut out = Vec::with_capacity(pv_uci.len());
        for uci in pv_uci {
            if let Some(m) = temp.find_uci_move(uci) {
                let san = temp.move_to_san(m);
                temp.make_move(m);
                out.push(san);
            } else {
                break;
            }
        }
        out
    }

    /// Verifies bitboard/mailbox/hash/pawn_hash/PeSTO incremental invariants.
    #[cfg(test)]
    pub fn check_integrity(&self) {
        let zk = keys();
        let pt = pesto();
        let mut lo_hash = 0u64;
        let mut p_hash = 0u64;
        let mut mg = 0i32;
        let mut eg = 0i32;
        let mut ph = 0i32;
        let mut occ = [0u64; 2];
        let mut pcs = [0u64; 12];
        let mut kings = [NO_SQ; 2];

        for sq in 0..64u8 {
            let p = self.board[sq as usize];
            if p != EMPTY {
                let b = sq_bb(sq);
                let c = piece_color(p).idx();
                pcs[p as usize] |= b;
                occ[c] |= b;
                lo_hash ^= zk.pieces[p as usize][sq as usize];
                if piece_type(p) == PieceType::Pawn {
                    p_hash ^= zk.pieces[p as usize][sq as usize];
                } else if piece_type(p) == PieceType::King {
                    kings[c] = sq;
                }
                mg += pt.mg_signed[p as usize][sq as usize];
                eg += pt.eg_signed[p as usize][sq as usize];
                ph += pt.phase_inc[p as usize];
            }
        }
        if self.side == Color::Black {
            lo_hash ^= zk.side;
        }
        lo_hash ^= zk.castle[self.castling as usize];
        if self.ep_sq != NO_SQ {
            lo_hash ^= zk.ep_file[sq_file(self.ep_sq) as usize];
        }

        assert_eq!(self.pieces, pcs, "piece bitboards mismatch");
        assert_eq!(self.occ, occ, "occ bitboards mismatch");
        assert_eq!(self.all, occ[0] | occ[1], "all occupancy mismatch");
        assert_eq!(self.king_sq, kings, "king squares mismatch");
        assert_eq!(self.hash, lo_hash, "Zobrist hash mismatch");
        assert_eq!(self.pawn_hash, p_hash, "pawn hash mismatch");
        assert_eq!(self.mg_score, mg, "PeSTO mg mismatch");
        assert_eq!(self.eg_score, eg, "PeSTO eg mismatch");
        assert_eq!(self.phase, ph, "phase mismatch");
        let _ = tables();
    }
}
