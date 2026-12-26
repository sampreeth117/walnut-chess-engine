use std::fmt;

pub const EMPTY: u8 = 12;

#[derive(Copy, Clone, Eq, PartialEq, Debug, Hash)]
#[repr(u8)]
pub enum Color {
    White = 0,
    Black = 1,
}

impl Color {
    #[inline]
    pub const fn idx(self) -> usize {
        self as usize
    }

    #[inline]
    pub const fn flip(self) -> Color {
        match self {
            Color::White => Color::Black,
            Color::Black => Color::White,
        }
    }

    #[allow(dead_code)]
    #[inline]
    pub const fn from_u8(v: u8) -> Color {
        if v == 0 {
            Color::White
        } else {
            Color::Black
        }
    }
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Hash)]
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
    pub const ALL: [PieceType; 6] = [
        PieceType::Pawn,
        PieceType::Knight,
        PieceType::Bishop,
        PieceType::Rook,
        PieceType::Queen,
        PieceType::King,
    ];

    pub const PROMOS: [PieceType; 4] = [
        PieceType::Queen,
        PieceType::Rook,
        PieceType::Bishop,
        PieceType::Knight,
    ];

    #[inline]
    pub const fn idx(self) -> usize {
        self as usize
    }

    #[inline]
    pub const fn from_u8(v: u8) -> PieceType {
        match v {
            0 => PieceType::Pawn,
            1 => PieceType::Knight,
            2 => PieceType::Bishop,
            3 => PieceType::Rook,
            4 => PieceType::Queen,
            _ => PieceType::King,
        }
    }

    #[inline]
    pub const fn to_char_lower(self) -> char {
        match self {
            PieceType::Pawn => 'p',
            PieceType::Knight => 'n',
            PieceType::Bishop => 'b',
            PieceType::Rook => 'r',
            PieceType::Queen => 'q',
            PieceType::King => 'k',
        }
    }

    #[inline]
    pub const fn to_char_upper(self) -> char {
        match self {
            PieceType::Pawn => 'P',
            PieceType::Knight => 'N',
            PieceType::Bishop => 'B',
            PieceType::Rook => 'R',
            PieceType::Queen => 'Q',
            PieceType::King => 'K',
        }
    }

    #[inline]
    pub const fn material_value(self) -> i32 {
        match self {
            PieceType::Pawn => 1,
            PieceType::Knight => 3,
            PieceType::Bishop => 3,
            PieceType::Rook => 5,
            PieceType::Queen => 9,
            PieceType::King => 0,
        }
    }
}

#[inline]
pub const fn make_piece(color: Color, pt: PieceType) -> u8 {
    (color as u8) * 6 + (pt as u8)
}

#[inline]
pub const fn piece_color(p: u8) -> Color {
    if p < 6 {
        Color::White
    } else {
        Color::Black
    }
}

#[inline]
pub const fn piece_type(p: u8) -> PieceType {
    PieceType::from_u8(if p < 6 { p } else { p - 6 })
}

#[inline]
pub fn char_to_piece(ch: char) -> Option<u8> {
    match ch {
        'P' => Some(0),
        'N' => Some(1),
        'B' => Some(2),
        'R' => Some(3),
        'Q' => Some(4),
        'K' => Some(5),
        'p' => Some(6),
        'n' => Some(7),
        'b' => Some(8),
        'r' => Some(9),
        'q' => Some(10),
        'k' => Some(11),
        _ => None,
    }
}

#[inline]
pub fn piece_to_char(p: u8) -> char {
    match p {
        0 => 'P',
        1 => 'N',
        2 => 'B',
        3 => 'R',
        4 => 'Q',
        5 => 'K',
        6 => 'p',
        7 => 'n',
        8 => 'b',
        9 => 'r',
        10 => 'q',
        11 => 'k',
        _ => '.',
    }
}

// Square indexing: a1 = 0, b1 = 1, ..., h1 = 7, a2 = 8, ..., a8 = 56, ..., h8 = 63
pub const SQ_A1: u8 = 0;
pub const SQ_C1: u8 = 2;
pub const SQ_D1: u8 = 3;
pub const SQ_E1: u8 = 4;
pub const SQ_F1: u8 = 5;
pub const SQ_G1: u8 = 6;
pub const SQ_H1: u8 = 7;

pub const SQ_A8: u8 = 56;
pub const SQ_C8: u8 = 58;
pub const SQ_D8: u8 = 59;
pub const SQ_E8: u8 = 60;
pub const SQ_F8: u8 = 61;
pub const SQ_G8: u8 = 62;
pub const SQ_H8: u8 = 63;

pub const NO_SQ: u8 = 64;

#[inline]
pub const fn sq_rank(sq: u8) -> u8 {
    sq >> 3
}

#[inline]
pub const fn sq_file(sq: u8) -> u8 {
    sq & 7
}

#[inline]
pub const fn make_sq(file: u8, rank: u8) -> u8 {
    (rank << 3) | file
}

pub fn sq_to_alg(sq: u8) -> String {
    if sq >= 64 {
        return "-".to_string();
    }
    let file = (b'a' + sq_file(sq)) as char;
    let rank = (b'1' + sq_rank(sq)) as char;
    let mut s = String::with_capacity(2);
    s.push(file);
    s.push(rank);
    s
}

pub fn alg_to_sq(s: &str) -> Option<u8> {
    let b = s.as_bytes();
    if b.len() < 2 {
        return None;
    }
    let f = b[0].wrapping_sub(b'a');
    let r = b[1].wrapping_sub(b'1');
    if f < 8 && r < 8 {
        Some(make_sq(f, r))
    } else {
        None
    }
}

// Castling flags
pub const CASTLE_WK: u8 = 1;
pub const CASTLE_WQ: u8 = 2;
pub const CASTLE_BK: u8 = 4;
pub const CASTLE_BQ: u8 = 8;

// 32-bit packed Move:
// bits  0..5 : from (0..63)
// bits  6..11: to (0..63)
// bits 12..15: piece (0..11)
// bits 16..19: captured piece (0..11, or 12 = EMPTY)
// bits 20..23: promo piece type (0 = none, 1..4 = N,B,R,Q)
// bit  24    : FLAG_EP
// bit  25    : FLAG_CASTLE
// bit  26    : FLAG_DOUBLE_PUSH
pub const FLAG_EP: u32 = 1 << 24;
pub const FLAG_CASTLE: u32 = 1 << 25;
pub const FLAG_DOUBLE_PUSH: u32 = 1 << 26;

#[derive(Copy, Clone, Eq, PartialEq, Default, Hash)]
pub struct Move(pub u32);

impl Move {
    pub const NONE: Move = Move(0);

    #[inline]
    pub const fn new(from: u8, to: u8, piece: u8, captured: u8, promo: u8, flags: u32) -> Move {
        Move(
            (from as u32)
                | ((to as u32) << 6)
                | ((piece as u32) << 12)
                | ((captured as u32) << 16)
                | ((promo as u32) << 20)
                | flags,
        )
    }

    #[inline]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn from(self) -> u8 {
        (self.0 & 0x3f) as u8
    }

    #[inline]
    pub const fn to(self) -> u8 {
        ((self.0 >> 6) & 0x3f) as u8
    }

    #[inline]
    pub const fn piece(self) -> u8 {
        ((self.0 >> 12) & 0xf) as u8
    }

    #[inline]
    pub const fn captured(self) -> u8 {
        ((self.0 >> 16) & 0xf) as u8
    }

    #[inline]
    pub const fn promo_raw(self) -> u8 {
        ((self.0 >> 20) & 0xf) as u8
    }

    #[inline]
    pub const fn promo(self) -> Option<PieceType> {
        let p = self.promo_raw();
        if p == 0 {
            None
        } else {
            Some(PieceType::from_u8(p))
        }
    }

    #[inline]
    pub const fn is_ep(self) -> bool {
        (self.0 & FLAG_EP) != 0
    }

    #[inline]
    pub const fn is_castle(self) -> bool {
        (self.0 & FLAG_CASTLE) != 0
    }

    #[inline]
    pub const fn is_double_push(self) -> bool {
        (self.0 & FLAG_DOUBLE_PUSH) != 0
    }

    #[inline]
    pub const fn is_capture(self) -> bool {
        self.captured() != EMPTY
    }

    #[inline]
    pub const fn is_promo(self) -> bool {
        self.promo_raw() != 0
    }

    #[inline]
    pub const fn is_noisy(self) -> bool {
        self.is_capture() || self.is_promo()
    }

    pub fn to_uci(self) -> String {
        if self.is_none() {
            return "0000".to_string();
        }
        let mut s = sq_to_alg(self.from());
        s.push_str(&sq_to_alg(self.to()));
        if let Some(pt) = self.promo() {
            s.push(pt.to_char_lower());
        }
        s
    }
}

impl fmt::Debug for Move {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_uci())
    }
}

#[derive(Clone)]
pub struct MoveList {
    pub moves: [Move; 256],
    pub len: usize,
}

impl Default for MoveList {
    fn default() -> Self {
        Self::new()
    }
}

impl MoveList {
    #[inline]
    pub const fn new() -> Self {
        Self {
            moves: [Move::NONE; 256],
            len: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, m: Move) {
        debug_assert!(self.len < 256);
        self.moves[self.len] = m;
        self.len += 1;
    }

    #[inline]
    pub fn as_slice(&self) -> &[Move] {
        &self.moves[..self.len]
    }

    #[inline]
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

pub const START_FEN: &str = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
pub const MAX_PLY: usize = 128;
pub const INF: i32 = 32_000;
pub const MATE_SCORE: i32 = 30_000;
pub const MATE_BOUND: i32 = MATE_SCORE - MAX_PLY as i32;
