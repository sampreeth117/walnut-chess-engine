use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::engine::eval::{describe_phase, evaluate, PawnHashTable, PhaseInfo};
use crate::engine::pesto::SEE_VALUE;
use crate::engine::position::Position;
use crate::engine::tt::{
    score_from_tt, TranspositionTable, EVAL_NONE, TT_EXACT, TT_LOWER, TT_UPPER,
};
use crate::engine::types::{
    piece_type, Color, Move, MoveList, PieceType, EMPTY, INF, MATE_BOUND, MATE_SCORE, MAX_PLY,
};

const SCORE_TT: i32 = 10_000_000;
const SCORE_GOOD_CAP: i32 = 5_000_000;
const SCORE_PROMO: i32 = 4_000_000;
const SCORE_KILLER_0: i32 = 900_000;
const SCORE_KILLER_1: i32 = 800_000;
const SCORE_COUNTER: i32 = 700_000;
const SCORE_BAD_CAP: i32 = -1_000_000;
const HISTORY_MAX: i32 = 600_000;

const DELTA_MARGIN: i32 = 220;
const MAX_CHECK_EXT: i32 = 14;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct SearchInfo {
    pub depth: i32,
    pub sel_depth: i32,
    pub score_cp: i32, // White perspective
    pub is_mate: bool,
    pub mate: Option<i32>, // White perspective (+ = White mates in N, - = Black mates in N)
    pub game_over: bool,
    pub best_move_uci: String,
    pub pv_uci: Vec<String>,
    pub pv_san: Vec<String>,
    pub nodes: u64,
    pub q_nodes: u64,
    pub tt_hits: u64,
    pub tt_lookups: u64,
    pub tt_hit_rate: f32,
    pub hashfull: u32,
    pub elapsed_ms: u64,
    pub nps: u64,
    pub phase: PhaseInfo,
    pub static_eval_cp: i32,
}

pub struct SearchEngine {
    pub tt: TranspositionTable,
    pawn_tt: PawnHashTable,
    killers: [[Move; 2]; MAX_PLY],
    counter_moves: [[Move; 64]; 12],
    history: [[[i32; 64]; 64]; 2],
    static_eval_stack: [i32; MAX_PLY],
    move_stack: [Move; MAX_PLY],
    pv_table: [[Move; MAX_PLY]; MAX_PLY],
    pv_len: [usize; MAX_PLY],
    lmr_table: [[i32; 64]; 64],

    // Telemetry
    nodes: u64,
    q_nodes: u64,
    tt_lookups: u64,
    tt_hits: u64,
    sel_depth: i32,
    stop_flag: Arc<AtomicBool>,
    stopped: bool,
    start_time: Instant,
    time_limit_ms: u64,
}

impl SearchEngine {
    pub fn new(tt_mb: usize) -> Self {
        let mut lmr_table = [[0i32; 64]; 64];
        for d in 1..64usize {
            for m in 1..64usize {
                let r = (0.75 + (d as f64).ln() * (m as f64).ln() / 2.25).round() as i32;
                lmr_table[d][m] = r.max(0);
            }
        }
        Self {
            tt: TranspositionTable::new_mb(tt_mb),
            pawn_tt: PawnHashTable::new(),
            killers: [[Move::NONE; 2]; MAX_PLY],
            counter_moves: [[Move::NONE; 64]; 12],
            history: [[[0i32; 64]; 64]; 2],
            static_eval_stack: [0; MAX_PLY],
            move_stack: [Move::NONE; MAX_PLY],
            pv_table: [[Move::NONE; MAX_PLY]; MAX_PLY],
            pv_len: [0; MAX_PLY],
            lmr_table,
            nodes: 0,
            q_nodes: 0,
            tt_lookups: 0,
            tt_hits: 0,
            sel_depth: 0,
            stop_flag: Arc::new(AtomicBool::new(false)),
            stopped: false,
            start_time: Instant::now(),
            time_limit_ms: 0,
        }
    }

    pub fn clear(&mut self) {
        self.tt.clear();
        self.pawn_tt.clear();
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        self.counter_moves = [[Move::NONE; 64]; 12];
        self.history = [[[0i32; 64]; 64]; 2];
    }

    #[inline]
    fn check_stop(&mut self) {
        if (self.nodes & 2047) == 0 {
            if self.stop_flag.load(Ordering::Relaxed) {
                self.stopped = true;
                return;
            }
            if self.time_limit_ms > 0
                && self.start_time.elapsed().as_millis() as u64 >= self.time_limit_ms
            {
                self.stopped = true;
            }
        }
    }

    #[inline]
    fn update_pv(&mut self, ply: usize, mv: Move) {
        self.pv_table[ply][0] = mv;
        let next_len = self.pv_len[ply + 1];
        for i in 0..next_len {
            self.pv_table[ply][i + 1] = self.pv_table[ply + 1][i];
        }
        self.pv_len[ply] = next_len + 1;
    }

    #[inline]
    fn update_history(&mut self, side: Color, mv: Move, bonus: i32) {
        let slot = &mut self.history[side.idx()][mv.from() as usize][mv.to() as usize];
        let clamped = bonus.clamp(-HISTORY_MAX, HISTORY_MAX);
        *slot += clamped - (*slot * clamped.abs()) / HISTORY_MAX;
    }

    fn score_moves(
        &self,
        pos: &Position,
        list: &MoveList,
        scores: &mut [i32; 256],
        tt_move: Move,
        ply: usize,
        prev_move: Move,
    ) {
        let k0 = self.killers[ply][0];
        let k1 = self.killers[ply][1];
        let counter = if !prev_move.is_none() {
            self.counter_moves[prev_move.piece() as usize][prev_move.to() as usize]
        } else {
            Move::NONE
        };
        let side = pos.side.idx();

        for i in 0..list.len {
            let m = list.moves[i];
            if m == tt_move && !tt_move.is_none() {
                scores[i] = SCORE_TT;
                continue;
            }
            if m.is_capture() {
                let victim = if m.is_ep() {
                    PieceType::Pawn
                } else {
                    piece_type(m.captured())
                };
                let attacker = piece_type(m.piece());
                let mvv_lva = SEE_VALUE[victim.idx()] * 16 - SEE_VALUE[attacker.idx()];
                let see_val = pos.see(m);
                if see_val >= 0 {
                    scores[i] = SCORE_GOOD_CAP + mvv_lva + see_val;
                } else {
                    scores[i] = SCORE_BAD_CAP + see_val;
                }
            } else if let Some(pt) = m.promo() {
                scores[i] = SCORE_PROMO + SEE_VALUE[pt.idx()];
            } else if m == k0 {
                scores[i] = SCORE_KILLER_0;
            } else if m == k1 {
                scores[i] = SCORE_KILLER_1;
            } else if m == counter {
                scores[i] = SCORE_COUNTER;
            } else {
                scores[i] = self.history[side][m.from() as usize][m.to() as usize];
            }
        }
    }

    #[inline]
    fn pick_next(list: &mut MoveList, scores: &mut [i32; 256], start: usize) {
        let mut best_idx = start;
        let mut best_score = scores[start];
        for i in (start + 1)..list.len {
            if scores[i] > best_score {
                best_score = scores[i];
                best_idx = i;
            }
        }
        if best_idx != start {
            list.moves.swap(start, best_idx);
            scores.swap(start, best_idx);
        }
    }

    fn quiesce(&mut self, pos: &mut Position, mut alpha: i32, beta: i32, ply: usize) -> i32 {
        self.nodes += 1;
        self.q_nodes += 1;
        if ply as i32 > self.sel_depth {
            self.sel_depth = ply as i32;
        }
        self.check_stop();
        if self.stopped {
            return 0;
        }

        if ply >= MAX_PLY - 1 {
            return evaluate(pos, &mut self.pawn_tt);
        }

        if pos.is_repetition() || pos.half_move >= 100 || pos.is_insufficient_material() {
            return 0;
        }

        let in_check = pos.side_in_check();
        let mut stand_pat = -INF;

        if !in_check {
            stand_pat = evaluate(pos, &mut self.pawn_tt);
            if stand_pat >= beta {
                return beta;
            }
            if stand_pat > alpha {
                alpha = stand_pat;
            }
        }

        let mut list = MoveList::new();
        pos.generate_moves(&mut list, !in_check);
        let mut scores = [0i32; 256];
        let prev = if ply > 0 {
            self.move_stack[ply - 1]
        } else {
            Move::NONE
        };
        self.score_moves(pos, &list, &mut scores, Move::NONE, ply, prev);

        let allow_pruning = !in_check && pos.phase > 4;
        let mut legal_count = 0usize;

        for i in 0..list.len {
            Self::pick_next(&mut list, &mut scores, i);
            let m = list.moves[i];

            if allow_pruning && !m.is_promo() {
                // SEE pruning: skip obviously losing captures in quiescence
                if m.is_capture() && scores[i] < SCORE_BAD_CAP + 1_000_000 && pos.see(m) < 0 {
                    continue;
                }
                // Delta pruning
                let cap_val = if m.is_ep() {
                    SEE_VALUE[PieceType::Pawn.idx()]
                } else if m.captured() != EMPTY {
                    SEE_VALUE[piece_type(m.captured()).idx()]
                } else {
                    0
                };
                if stand_pat + cap_val + DELTA_MARGIN < alpha {
                    continue;
                }
            }

            if !pos.make_move(m) {
                pos.unmake_move();
                continue;
            }
            legal_count += 1;
            self.move_stack[ply] = m;

            let score = -self.quiesce(pos, -beta, -alpha, ply + 1);
            pos.unmake_move();

            if self.stopped {
                return 0;
            }
            if score >= beta {
                return beta;
            }
            if score > alpha {
                alpha = score;
            }
        }

        if in_check && legal_count == 0 {
            return -MATE_SCORE + ply as i32;
        }

        alpha
    }

    fn negamax(
        &mut self,
        pos: &mut Position,
        mut depth: i32,
        mut alpha: i32,
        beta: i32,
        ply: usize,
        allow_null: bool,
        mut extensions: i32,
    ) -> i32 {
        self.pv_len[ply] = 0;
        self.check_stop();
        if self.stopped {
            return 0;
        }

        if ply as i32 > self.sel_depth {
            self.sel_depth = ply as i32;
        }

        let is_root = ply == 0;
        let is_pv = beta - alpha > 1;

        if !is_root && (pos.is_repetition() || pos.half_move >= 100 || pos.is_insufficient_material())
        {
            return 0;
        }

        // Mate distance pruning
        if !is_root {
            alpha = alpha.max(-MATE_SCORE + ply as i32);
            let adj_beta = beta.min(MATE_SCORE - ply as i32 - 1);
            if alpha >= adj_beta {
                return alpha;
            }
        }

        let in_check = pos.side_in_check();
        if in_check && extensions < MAX_CHECK_EXT && ply < MAX_PLY - 4 {
            depth += 1;
            extensions += 1;
        }

        if depth <= 0 || ply >= MAX_PLY - 2 {
            return self.quiesce(pos, alpha, beta, ply);
        }

        self.nodes += 1;

        let orig_alpha = alpha;
        let key = pos.hash;

        // Transposition Table probe
        self.tt_lookups += 1;
        let mut tt_move = Move::NONE;
        let mut tt_eval = EVAL_NONE;
        if let Some(entry) = self.tt.probe(key) {
            self.tt_hits += 1;
            tt_move = entry.best_move();
            tt_eval = entry.static_eval;
            if !is_pv && !is_root && entry.depth as i32 >= depth {
                let tt_score = score_from_tt(entry.score, ply);
                match entry.flag() {
                    TT_EXACT => return tt_score,
                    TT_LOWER if tt_score >= beta => return tt_score,
                    TT_UPPER if tt_score <= alpha => return tt_score,
                    _ => {}
                }
            }
        }

        // Static evaluation (reused from TT when present)
        let static_eval = if in_check {
            -INF
        } else if tt_eval != EVAL_NONE {
            tt_eval as i32
        } else {
            evaluate(pos, &mut self.pawn_tt)
        };
        self.static_eval_stack[ply] = static_eval;
        let improving = !in_check && ply >= 2 && static_eval > self.static_eval_stack[ply - 2];

        // Pruning at non-PV, non-check nodes
        if !is_pv && !in_check && beta.abs() < MATE_BOUND {
            // Reverse Futility Pruning (RFP)
            if depth <= 6 && static_eval - (if improving { 68 } else { 85 }) * depth >= beta {
                return static_eval;
            }

            // Null-Move Pruning (NMP)
            if allow_null
                && depth >= 3
                && static_eval >= beta
                && pos.has_non_pawn_material(pos.side)
            {
                let r = 3 + depth / 6 + ((static_eval - beta) / 200).min(2);
                self.move_stack[ply] = Move::NONE;
                pos.make_null_move();
                let score =
                    -self.negamax(pos, depth - 1 - r, -beta, -beta + 1, ply + 1, false, extensions);
                pos.unmake_null_move();
                if self.stopped {
                    return 0;
                }
                if score >= beta && score < MATE_BOUND {
                    return beta;
                }
            }
        }

        // Internal Iterative Reduction (IIR)
        if depth >= 4 && tt_move.is_none() && !in_check {
            depth -= 1;
        }

        let mut list = MoveList::new();
        pos.generate_moves(&mut list, false);
        let mut scores = [0i32; 256];
        let prev_move = if ply > 0 {
            self.move_stack[ply - 1]
        } else {
            Move::NONE
        };
        self.score_moves(pos, &list, &mut scores, tt_move, ply, prev_move);

        let mut quiet_tried = [Move::NONE; 64];
        let mut quiet_count = 0usize;
        let mut legal_count = 0usize;
        let mut best_score = -INF;
        let mut best_move = Move::NONE;
        let side = pos.side;

        let lmp_limit = match depth {
            1 => 6,
            2 => 10,
            3 => 16,
            _ => 256,
        };

        for i in 0..list.len {
            Self::pick_next(&mut list, &mut scores, i);
            let m = list.moves[i];
            let is_quiet = !m.is_noisy();
            let is_killer = m == self.killers[ply][0] || m == self.killers[ply][1];

            // Pre-move pruning on quiet moves in shallow non-PV nodes
            if !is_root && !is_pv && !in_check && is_quiet && !is_killer && best_score > -MATE_BOUND
            {
                if depth <= 3 && quiet_count >= lmp_limit {
                    continue;
                }
                if depth <= 2 && static_eval + 120 * depth + (if improving { 60 } else { 0 }) <= alpha
                {
                    continue;
                }
            }

            if !pos.make_move(m) {
                pos.unmake_move();
                continue;
            }
            legal_count += 1;
            self.move_stack[ply] = m;
            let gives_check = pos.side_in_check();

            let score;
            if legal_count == 1 {
                score = -self.negamax(pos, depth - 1, -beta, -alpha, ply + 1, true, extensions);
            } else {
                // Late Move Reductions (LMR)
                let mut r = 0i32;
                if depth >= 3 && legal_count >= 4 && is_quiet && !in_check && !gives_check {
                    r = self.lmr_table[depth.min(63) as usize][legal_count.min(63)];
                    if is_pv {
                        r -= 1;
                    }
                    if improving {
                        r -= 1;
                    }
                    if is_killer {
                        r -= 1;
                    }
                    r = r.clamp(0, depth - 2);
                }

                let mut s = -self.negamax(
                    pos,
                    depth - 1 - r,
                    -alpha - 1,
                    -alpha,
                    ply + 1,
                    true,
                    extensions,
                );
                if !self.stopped && s > alpha && r > 0 {
                    // Re-search at full depth with null window
                    s = -self.negamax(pos, depth - 1, -alpha - 1, -alpha, ply + 1, true, extensions);
                }
                if !self.stopped && s > alpha && s < beta {
                    // Full window PV re-search
                    s = -self.negamax(pos, depth - 1, -beta, -alpha, ply + 1, true, extensions);
                }
                score = s;
            }

            pos.unmake_move();
            if self.stopped {
                return 0;
            }

            if is_quiet && quiet_count < 64 {
                quiet_tried[quiet_count] = m;
                quiet_count += 1;
            }

            if score > best_score {
                best_score = score;
                best_move = m;
                if score > alpha {
                    alpha = score;
                    self.update_pv(ply, m);
                    if alpha >= beta {
                        if is_quiet {
                            if self.killers[ply][0] != m {
                                self.killers[ply][1] = self.killers[ply][0];
                                self.killers[ply][0] = m;
                            }
                            if !prev_move.is_none() {
                                self.counter_moves[prev_move.piece() as usize]
                                    [prev_move.to() as usize] = m;
                            }
                            let bonus = depth * depth * 12;
                            self.update_history(side, m, bonus);
                            for &qm in &quiet_tried[..quiet_count.saturating_sub(1)] {
                                self.update_history(side, qm, -bonus / 2);
                            }
                        }
                        break;
                    }
                }
            }
        }

        if legal_count == 0 {
            return if in_check {
                -MATE_SCORE + ply as i32
            } else {
                0
            };
        }

        let flag = if best_score <= orig_alpha {
            TT_UPPER
        } else if best_score >= beta {
            TT_LOWER
        } else {
            TT_EXACT
        };

        let store_eval = if in_check {
            EVAL_NONE
        } else {
            static_eval.clamp(i16::MIN as i32 + 1, i16::MAX as i32) as i16
        };
        self.tt
            .store(key, depth, best_score, store_eval, flag, best_move, ply);

        best_score
    }

    pub fn search<F>(
        &mut self,
        pos: &mut Position,
        target_depth: i32,
        time_limit_ms: u64,
        stop_flag: Arc<AtomicBool>,
        mut on_info: F,
    ) -> SearchInfo
    where
        F: FnMut(&SearchInfo),
    {
        let max_depth = target_depth.clamp(1, 20);
        self.tt.new_search();
        self.killers = [[Move::NONE; 2]; MAX_PLY];
        // Gentle history aging
        for s in 0..2 {
            for f in 0..64 {
                for t in 0..64 {
                    self.history[s][f][t] /= 2;
                }
            }
        }

        self.nodes = 0;
        self.q_nodes = 0;
        self.tt_lookups = 0;
        self.tt_hits = 0;
        self.sel_depth = 0;
        self.stop_flag = stop_flag;
        self.stopped = false;
        self.start_time = Instant::now();
        self.time_limit_ms = time_limit_ms;

        let phase_info = describe_phase(pos.phase);
        let side_sign = if pos.side == Color::White { 1 } else { -1 };
        let static_eval_white = evaluate(pos, &mut self.pawn_tt) * side_sign;
        let legal_moves = pos.legal_moves();

        if legal_moves.is_empty() {
            let in_check = pos.side_in_check();
            let info = SearchInfo {
                depth: 0,
                sel_depth: 0,
                score_cp: if in_check { -side_sign * MATE_SCORE } else { 0 },
                is_mate: in_check,
                mate: if in_check { Some(0) } else { None },
                game_over: true,
                best_move_uci: String::new(),
                pv_uci: Vec::new(),
                pv_san: Vec::new(),
                nodes: 0,
                q_nodes: 0,
                tt_hits: 0,
                tt_lookups: 0,
                tt_hit_rate: 0.0,
                hashfull: self.tt.hashfull_permille(),
                elapsed_ms: 0,
                nps: 0,
                phase: phase_info,
                static_eval_cp: static_eval_white,
            };
            on_info(&info);
            return info;
        }

        let mut last_best_move = legal_moves[0];
        let mut last_info: Option<SearchInfo> = None;
        let mut prev_score = 0i32;

        for d in 1..=max_depth {
            let mut score = if d >= 4 && prev_score.abs() < MATE_BOUND {
                // Aspiration windows
                let mut delta = 28i32;
                let mut alpha = (prev_score - delta).max(-INF);
                let mut beta = (prev_score + delta).min(INF);
                loop {
                    let s = self.negamax(pos, d, alpha, beta, 0, true, 0);
                    if self.stopped {
                        break 0;
                    }
                    if s <= alpha {
                        alpha = (alpha - delta).max(-INF);
                        delta *= 2;
                        if delta > 800 {
                            alpha = -INF;
                            beta = INF;
                        }
                    } else if s >= beta {
                        beta = (beta + delta).min(INF);
                        delta *= 2;
                        if delta > 800 {
                            alpha = -INF;
                            beta = INF;
                        }
                    } else {
                        break s;
                    }
                }
            } else {
                self.negamax(pos, d, -INF, INF, 0, true, 0)
            };

            if self.stopped {
                break;
            }
            prev_score = score;

            let pv_len = self.pv_len[0];
            let mut pv_uci = Vec::with_capacity(pv_len);
            for i in 0..pv_len {
                pv_uci.push(self.pv_table[0][i].to_uci());
            }
            if pv_len > 0 {
                last_best_move = self.pv_table[0][0];
            } else {
                pv_uci.push(last_best_move.to_uci());
            }
            let pv_san = pos.pv_to_san(&pv_uci);

            let elapsed_ms = self.start_time.elapsed().as_millis().max(1) as u64;
            let score_white = score * side_sign;
            let is_mate = score_white.abs() > MATE_BOUND;
            let mate = if is_mate {
                let plies = MATE_SCORE - score_white.abs();
                let moves = (plies + 1) / 2;
                Some(if score_white > 0 { moves } else { -moves })
            } else {
                None
            };

            let info = SearchInfo {
                depth: d,
                sel_depth: self.sel_depth,
                score_cp: score_white,
                is_mate,
                mate,
                game_over: false,
                best_move_uci: last_best_move.to_uci(),
                pv_uci,
                pv_san,
                nodes: self.nodes,
                q_nodes: self.q_nodes,
                tt_hits: self.tt_hits,
                tt_lookups: self.tt_lookups,
                tt_hit_rate: if self.tt_lookups > 0 {
                    ((self.tt_hits as f32 / self.tt_lookups as f32) * 1000.0).round() / 10.0
                } else {
                    0.0
                },
                hashfull: self.tt.hashfull_permille(),
                elapsed_ms,
                nps: (self.nodes as u128 * 1000 / elapsed_ms as u128) as u64,
                phase: phase_info.clone(),
                static_eval_cp: static_eval_white,
            };

            on_info(&info);
            last_info = Some(info);

            // Stop early once a proven mate within current search depth is found
            if is_mate {
                if let Some(m) = mate {
                    if m.abs() <= d {
                        break;
                    }
                }
            }
            let _ = &mut score;
        }

        last_info.unwrap_or_else(|| {
            let elapsed_ms = self.start_time.elapsed().as_millis().max(1) as u64;
            let uci = last_best_move.to_uci();
            let pv_uci = vec![uci.clone()];
            let pv_san = pos.pv_to_san(&pv_uci);
            SearchInfo {
                depth: 0,
                sel_depth: self.sel_depth,
                score_cp: static_eval_white,
                is_mate: false,
                mate: None,
                game_over: false,
                best_move_uci: uci,
                pv_uci,
                pv_san,
                nodes: self.nodes,
                q_nodes: self.q_nodes,
                tt_hits: self.tt_hits,
                tt_lookups: self.tt_lookups,
                tt_hit_rate: 0.0,
                hashfull: self.tt.hashfull_permille(),
                elapsed_ms,
                nps: (self.nodes as u128 * 1000 / elapsed_ms as u128) as u64,
                phase: phase_info,
                static_eval_cp: static_eval_white,
            }
        })
    }
}
