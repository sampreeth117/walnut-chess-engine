use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Vec2,
};

use crate::assets::PieceTextures;
use crate::audio::{SoundEngine, SoundKind};
use crate::engine::eval::{describe_phase, PhaseInfo};
use crate::engine::pgn::{export_pgn, parse_pgn};
use crate::engine::position::Position;
use crate::engine::search::SearchInfo;
use crate::engine::types::{
    make_piece, make_sq, piece_color, sq_file, sq_rank, sq_to_alg, Color, Move,
    PieceType, EMPTY, START_FEN,
};
use crate::engine::{EngineHandle, EngineResponse};
use crate::storage::{
    load_portable_save, save_portable_save, AppMode, EngineRole, PortableSave, ThemeKind,
};
use crate::theme::{palette, Palette};

const PRESETS: [(&str, &str); 5] = [
    ("Starting Position", START_FEN),
    (
        "Kiwipete (Tactical)",
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    ),
    (
        "Mate in 2 Puzzle",
        "r2qkb1r/pp2nppp/3p4/2pNN1B1/2BnP3/3P4/PPP2PPP/R2bK2R w KQkq - 1 10",
    ),
    (
        "Rook Endgame",
        "8/5k2/4R3/3P4/1p3K2/6r1/8/8 w - - 0 1",
    ),
    (
        "Sicilian Najdorf",
        "rnbqkb1r/1p2pppp/p2p1n2/8/3NP3/2N5/PPP2PPP/R1BQKB1R w KQkq - 0 6",
    ),
];

struct PendingPromo {
    from: u8,
    to: u8,
    color: Color,
}

struct DragState {
    from: u8,
    piece: u8,
    start_pos: Pos2,
    dragging: bool,
    was_selected: bool,
}

struct GameSnapshot {
    pos: Position,
    fen: String,
    last_move: Option<Move>,
    in_check: bool,
    game_over: bool,
    status_text: String,
    is_check_or_mate: bool,
    captured_by_white: Vec<PieceType>,
    captured_by_black: Vec<PieceType>,
    white_adv: i32,
    black_adv: i32,
    initial_turn: Color,
    initial_move_no: u16,
}

fn build_position_and_fens(initial_fen: &str, moves: &[String], ply: usize) -> (Position, Vec<String>, Option<Move>) {
    let mut pos = Position::from_fen(initial_fen).unwrap_or_else(|_| Position::startpos());
    let mut fens = Vec::with_capacity(ply + 1);
    fens.push(pos.to_fen());
    let mut last_mv = None;
    let limit = ply.min(moves.len());
    for san in &moves[..limit] {
        if let Ok(m) = pos.parse_san(san) {
            pos.make_move(m);
            fens.push(pos.to_fen());
            last_mv = Some(m);
        } else {
            break;
        }
    }
    (pos, fens, last_mv)
}

fn compute_snapshot(initial_fen: &str, moves: &[String], ply: usize) -> (GameSnapshot, Vec<String>) {
    let init_pos = Position::from_fen(initial_fen).unwrap_or_else(|_| Position::startpos());
    let initial_turn = init_pos.side;
    let initial_move_no = init_pos.full_move;

    let (mut pos, fens, last_move) = build_position_and_fens(initial_fen, moves, ply);
    let fen = pos.to_fen();
    let in_check = pos.side_in_check();
    let legals = pos.legal_moves();

    let (game_over, status_text, is_check_or_mate) = if legals.is_empty() {
        if in_check {
            let winner = if pos.side == Color::White { "Black" } else { "White" };
            (true, format!("Checkmate — {winner} wins"), true)
        } else {
            (true, "Draw by stalemate".to_string(), false)
        }
    } else if pos.repetition_count() >= 3 {
        (true, "Draw by repetition".to_string(), false)
    } else if pos.is_insufficient_material() {
        (true, "Draw by insufficient material".to_string(), false)
    } else if pos.half_move >= 100 {
        (true, "Draw by 50-move rule".to_string(), false)
    } else {
        let side = if pos.side == Color::White { "White" } else { "Black" };
        if in_check {
            (false, format!("{side} to move — Check!"), true)
        } else {
            (false, format!("{side} to move"), false)
        }
    };

    // Captured pieces & material advantage
    const START_COUNTS: [i32; 5] = [8, 2, 2, 2, 1];
    const ORDER: [PieceType; 5] = [
        PieceType::Queen,
        PieceType::Rook,
        PieceType::Bishop,
        PieceType::Knight,
        PieceType::Pawn,
    ];
    let mut w_mat = 0i32;
    let mut b_mat = 0i32;
    let mut cap_by_w = Vec::new();
    let mut cap_by_b = Vec::new();

    for pt in ORDER {
        let rem_w = pos.piece_bb(Color::White, pt).count_ones() as i32;
        let rem_b = pos.piece_bb(Color::Black, pt).count_ones() as i32;
        w_mat += rem_w * pt.material_value();
        b_mat += rem_b * pt.material_value();
        for _ in 0..(START_COUNTS[pt.idx()] - rem_b).max(0) {
            cap_by_w.push(pt);
        }
        for _ in 0..(START_COUNTS[pt.idx()] - rem_w).max(0) {
            cap_by_b.push(pt);
        }
    }

    let snap = GameSnapshot {
        pos,
        fen,
        last_move,
        in_check,
        game_over,
        status_text,
        is_check_or_mate,
        captured_by_white: cap_by_w,
        captured_by_black: cap_by_b,
        white_adv: (w_mat - b_mat).max(0),
        black_adv: (b_mat - w_mat).max(0),
        initial_turn,
        initial_move_no,
    };
    (snap, fens)
}

fn format_eval(info: Option<&SearchInfo>, snap: &GameSnapshot) -> String {
    if snap.game_over {
        if snap.in_check {
            return if snap.pos.side == Color::White {
                "0-1".to_string()
            } else {
                "1-0".to_string()
            };
        }
        return "1/2".to_string();
    }
    let Some(info) = info else {
        return "0.00".to_string();
    };
    if info.is_mate {
        if let Some(m) = info.mate {
            if m == 0 {
                return if snap.pos.side == Color::White {
                    "0-1".to_string()
                } else {
                    "1-0".to_string()
                };
            }
            return if m > 0 {
                format!("M{m}")
            } else {
                format!("-M{}", m.abs())
            };
        }
    }
    let pawns = info.score_cp as f32 / 100.0;
    if pawns.abs() < 0.005 {
        "0.00".to_string()
    } else if pawns > 0.0 {
        format!("+{pawns:.2}")
    } else {
        format!("{pawns:.2}")
    }
}

fn eval_white_pct(info: Option<&SearchInfo>, snap: &GameSnapshot) -> f32 {
    if snap.game_over {
        if snap.in_check {
            return if snap.pos.side == Color::White { 0.0 } else { 1.0 };
        }
        return 0.5;
    }
    let Some(info) = info else {
        return 0.5;
    };
    if info.is_mate {
        if let Some(m) = info.mate {
            return if m > 0 { 1.0 } else { 0.0 };
        }
    }
    let win = 0.5 + 0.5 * (2.0 / (1.0 + (-0.00368208 * info.score_cp as f32).exp()) - 1.0);
    win.clamp(0.03, 0.97)
}

fn fmt_compact(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 10_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        let s = n.to_string();
        let mut out = String::with_capacity(s.len() + s.len() / 3);
        for (i, ch) in s.chars().enumerate() {
            if i > 0 && (s.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
        out
    }
}

fn format_pv_numbered(fen: &str, pv_san: &[String]) -> String {
    if pv_san.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = fen.split_whitespace().collect();
    let is_black = parts.get(1) == Some(&"b");
    let mut move_no = parts
        .get(5)
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);
    let mut tokens = Vec::with_capacity(pv_san.len());
    for (i, san) in pv_san.iter().enumerate() {
        let white_turn = (i == 0 && !is_black) || (if is_black { i % 2 == 1 } else { i % 2 == 0 });
        if white_turn {
            tokens.push(format!("{move_no}. {san}"));
        } else if i == 0 {
            tokens.push(format!("{move_no}... {san}"));
            move_no += 1;
        } else {
            tokens.push(san.clone());
            move_no += 1;
        }
    }
    tokens.join(" ")
}

fn board_coords(sq: u8, flipped: bool) -> (usize, usize) {
    let f = sq_file(sq) as usize;
    let r = sq_rank(sq) as usize;
    let col = if flipped { 7 - f } else { f };
    let row = if flipped { r } else { 7 - r };
    (col, row)
}

fn coords_to_sq(col: usize, row: usize, flipped: bool) -> u8 {
    let f = if flipped { 7 - col } else { col };
    let r = if flipped { row } else { 7 - row };
    make_sq(f as u8, r as u8)
}

pub struct WalnutChessApp {
    save: PortableSave,
    textures: PieceTextures,
    audio: SoundEngine,
    engine: EngineHandle,

    selected_sq: Option<u8>,
    drag: Option<DragState>,
    pending_promo: Option<PendingPromo>,

    // Engine analysis state
    last_info: Option<SearchInfo>,
    analyzed_fen: String,
    requested_key: String,
    pause_auto_reply: bool,
    pending_play_best: bool,
    pending_auto_move: Option<(String, String, Instant)>,
    eval_bar_anim: f32,

    // FEN / PGN drawer
    drawer_open: bool,
    fen_draft: String,
    pgn_draft: String,
    drawer_error: String,
    drawer_feedback: String,
}

impl WalnutChessApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut save = load_portable_save();
        save.engine_state.depth = save.engine_state.depth.clamp(1, 12);
        let textures = PieceTextures::load(&cc.egui_ctx);
        let audio = SoundEngine::new();
        let engine = EngineHandle::new(64);

        let app = Self {
            save,
            textures,
            audio,
            engine,
            selected_sq: None,
            drag: None,
            pending_promo: None,
            last_info: None,
            analyzed_fen: String::new(),
            requested_key: String::new(),
            pause_auto_reply: false,
            pending_play_best: false,
            pending_auto_move: None,
            eval_bar_anim: 0.5,
            drawer_open: false,
            fen_draft: String::new(),
            pgn_draft: String::new(),
            drawer_error: String::new(),
            drawer_feedback: String::new(),
        };
        app.apply_egui_visuals(&cc.egui_ctx);
        app
    }

    fn persist(&self) {
        save_portable_save(&self.save);
    }

    fn apply_egui_visuals(&self, ctx: &egui::Context) {
        let pal = palette(self.save.theme);
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = pal.bg_canvas;
        visuals.window_fill = pal.surface;
        visuals.extreme_bg_color = pal.surface_sunk;
        visuals.widgets.noninteractive.bg_fill = pal.surface;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.inactive.bg_fill = pal.surface_elevated;
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.inactive.weak_bg_fill = pal.surface_elevated;
        visuals.widgets.hovered.bg_fill = pal.surface;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
        visuals.widgets.active.bg_fill = pal.accent_soft;
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.accent);
        visuals.selection.bg_fill = pal.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0_f32, pal.accent);
        ctx.set_visuals(visuals);
    }

    fn current_meta(&self) -> (&str, &[String], usize, bool) {
        match self.save.active_mode {
            AppMode::Pass => {
                let s = &self.save.pass_state;
                (&s.initial_fen, &s.moves, s.current_ply, s.flipped)
            }
            AppMode::Engine => {
                let s = &self.save.engine_state;
                (&s.initial_fen, &s.moves, s.current_ply, s.flipped)
            }
        }
    }

    fn current_flipped(&self, turn: Color) -> bool {
        if self.save.active_mode == AppMode::Pass && self.save.pass_state.auto_flip {
            turn == Color::Black
        } else if self.save.active_mode == AppMode::Pass {
            self.save.pass_state.flipped
        } else {
            self.save.engine_state.flipped
        }
    }

    fn classify_sound(&self, mv: Move, pos_after: &mut Position) -> SoundKind {
        let legals = pos_after.legal_moves();
        if legals.is_empty()
            || pos_after.repetition_count() >= 3
            || pos_after.half_move >= 100
            || pos_after.is_insufficient_material()
        {
            SoundKind::GameOver
        } else if pos_after.side_in_check() {
            SoundKind::Check
        } else if mv.is_promo() {
            SoundKind::Promote
        } else if mv.is_castle() {
            SoundKind::Castle
        } else if mv.is_capture() {
            SoundKind::Capture
        } else {
            SoundKind::Move
        }
    }

    fn commit_move(&mut self, mode: AppMode, mv_req_from: u8, mv_req_to: u8, promo: Option<PieceType>) -> bool {
        let (init_fen, moves, ply) = match mode {
            AppMode::Pass => (
                self.save.pass_state.initial_fen.clone(),
                self.save.pass_state.moves.clone(),
                self.save.pass_state.current_ply,
            ),
            AppMode::Engine => (
                self.save.engine_state.initial_fen.clone(),
                self.save.engine_state.moves.clone(),
                self.save.engine_state.current_ply,
            ),
        };
        let (mut pos, _, _) = build_position_and_fens(&init_fen, &moves, ply);
        let found = pos
            .legal_moves()
            .into_iter()
            .find(|m| m.from() == mv_req_from && m.to() == mv_req_to && m.promo() == promo);
        let Some(mv) = found else {
            return false;
        };

        let san = pos.move_to_san(mv);
        pos.make_move(mv);
        let sound = self.classify_sound(mv, &mut pos);

        match mode {
            AppMode::Pass => {
                let st = &mut self.save.pass_state;
                st.moves.truncate(st.current_ply);
                st.moves.push(san);
                st.current_ply = st.moves.len();
                if st.auto_flip {
                    st.flipped = pos.side == Color::Black;
                }
            }
            AppMode::Engine => {
                let st = &mut self.save.engine_state;
                st.moves.truncate(st.current_ply);
                st.moves.push(san);
                st.current_ply = st.moves.len();
            }
        }

        self.selected_sq = None;
        self.pending_promo = None;
        self.audio.play(sound, self.save.sound_enabled);
        self.persist();
        true
    }

    fn commit_uci(&mut self, mode: AppMode, uci: &str) -> bool {
        let (init_fen, moves, ply) = match mode {
            AppMode::Pass => (
                self.save.pass_state.initial_fen.clone(),
                self.save.pass_state.moves.clone(),
                self.save.pass_state.current_ply,
            ),
            AppMode::Engine => (
                self.save.engine_state.initial_fen.clone(),
                self.save.engine_state.moves.clone(),
                self.save.engine_state.current_ply,
            ),
        };
        let (mut pos, _, _) = build_position_and_fens(&init_fen, &moves, ply);
        let Some(mv) = pos.find_uci_move(uci) else {
            return false;
        };
        self.commit_move(mode, mv.from(), mv.to(), mv.promo())
    }

    fn handle_undo(&mut self) {
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.selected_sq = None;
        self.pending_promo = None;

        match self.save.active_mode {
            AppMode::Pass => {
                let st = &mut self.save.pass_state;
                if st.current_ply == 0 {
                    return;
                }
                st.current_ply -= 1;
                st.moves.truncate(st.current_ply);
                if st.auto_flip {
                    let (pos, _, _) = build_position_and_fens(&st.initial_fen, &st.moves, st.current_ply);
                    st.flipped = pos.side == Color::Black;
                }
            }
            AppMode::Engine => {
                let st = &mut self.save.engine_state;
                if st.current_ply == 0 {
                    return;
                }
                let (pos, _, _) = build_position_and_fens(&st.initial_fen, &st.moves, st.current_ply);
                let is_human_turn = (st.role == EngineRole::White && pos.side == Color::White)
                    || (st.role == EngineRole::Black && pos.side == Color::Black);
                let pop = if st.role != EngineRole::Analysis && is_human_turn && st.current_ply >= 2 {
                    self.pause_auto_reply = false;
                    2
                } else {
                    if st.role != EngineRole::Analysis {
                        self.pause_auto_reply = true;
                    }
                    1
                };
                st.current_ply = st.current_ply.saturating_sub(pop);
                st.moves.truncate(st.current_ply);
            }
        }
        self.persist();
    }

    fn handle_new_game(&mut self) {
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.pause_auto_reply = false;
        self.selected_sq = None;
        self.pending_promo = None;

        match self.save.active_mode {
            AppMode::Pass => {
                let auto_flip = self.save.pass_state.auto_flip;
                self.save.pass_state.initial_fen = START_FEN.to_string();
                self.save.pass_state.moves.clear();
                self.save.pass_state.current_ply = 0;
                self.save.pass_state.flipped = false;
                self.save.pass_state.auto_flip = auto_flip;
            }
            AppMode::Engine => {
                self.engine.clear();
                self.last_info = None;
                self.analyzed_fen.clear();
                self.requested_key.clear();
                let role = self.save.engine_state.role;
                self.save.engine_state.initial_fen = START_FEN.to_string();
                self.save.engine_state.moves.clear();
                self.save.engine_state.current_ply = 0;
                self.save.engine_state.flipped = role == EngineRole::Black;
            }
        }
        self.persist();
    }

    fn jump_ply(&mut self, ply: usize) {
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.selected_sq = None;
        self.pending_promo = None;
        match self.save.active_mode {
            AppMode::Pass => {
                let st = &mut self.save.pass_state;
                st.current_ply = ply.min(st.moves.len());
                if st.auto_flip {
                    let (pos, _, _) = build_position_and_fens(&st.initial_fen, &st.moves, st.current_ply);
                    st.flipped = pos.side == Color::Black;
                }
            }
            AppMode::Engine => {
                let st = &mut self.save.engine_state;
                let target = ply.min(st.moves.len());
                st.current_ply = target;
                self.pause_auto_reply = target < st.moves.len();
            }
        }
        self.persist();
    }

    fn open_drawer(&mut self, snap: &GameSnapshot) {
        let pgn = {
            let (init_fen, moves, _, _) = self.current_meta();
            let (white_name, black_name) = self.player_names();
            export_pgn(init_fen, moves, white_name, black_name)
        };
        self.fen_draft = snap.fen.clone();
        self.pgn_draft = pgn;
        self.drawer_error.clear();
        self.drawer_feedback.clear();
        self.drawer_open = true;
    }

    fn load_fen_str(&mut self, fen: &str) -> Result<(), String> {
        let pos = Position::from_fen(fen.trim())?;
        let clean = pos.to_fen();
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.pause_auto_reply =
            self.save.active_mode == AppMode::Engine && self.save.engine_state.role != EngineRole::Analysis;
        self.selected_sq = None;
        self.pending_promo = None;

        match self.save.active_mode {
            AppMode::Pass => {
                let st = &mut self.save.pass_state;
                st.initial_fen = clean;
                st.moves.clear();
                st.current_ply = 0;
                if st.auto_flip {
                    st.flipped = pos.side == Color::Black;
                }
            }
            AppMode::Engine => {
                let st = &mut self.save.engine_state;
                st.initial_fen = clean;
                st.moves.clear();
                st.current_ply = 0;
                self.requested_key.clear();
            }
        }
        self.persist();
        Ok(())
    }

    fn load_pgn_str(&mut self, pgn: &str) -> Result<(), String> {
        let (init_fen, moves) = parse_pgn(pgn)?;
        let (end_pos, _, _) = build_position_and_fens(&init_fen, &moves, moves.len());
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.pause_auto_reply =
            self.save.active_mode == AppMode::Engine && self.save.engine_state.role != EngineRole::Analysis;
        self.selected_sq = None;
        self.pending_promo = None;

        match self.save.active_mode {
            AppMode::Pass => {
                let st = &mut self.save.pass_state;
                st.initial_fen = init_fen;
                st.current_ply = moves.len();
                st.moves = moves;
                if st.auto_flip {
                    st.flipped = end_pos.side == Color::Black;
                }
            }
            AppMode::Engine => {
                let st = &mut self.save.engine_state;
                st.initial_fen = init_fen;
                st.current_ply = moves.len();
                st.moves = moves;
                self.requested_key.clear();
            }
        }
        self.persist();
        Ok(())
    }

    fn player_names(&self) -> (&'static str, &'static str) {
        if self.save.active_mode == AppMode::Pass {
            ("White", "Black")
        } else {
            match self.save.engine_state.role {
                EngineRole::White => ("White", "Engine"),
                EngineRole::Black => ("Engine", "Black"),
                EngineRole::Analysis => ("White", "Black"),
            }
        }
    }

    fn sync_engine(&mut self, snap: &GameSnapshot, fens: &[String], ctx: &egui::Context) {
        // Apply delayed engine reply if due
        if let Some((expected_fen, uci, when)) = self.pending_auto_move.clone() {
            if expected_fen != snap.fen || self.save.active_mode != AppMode::Engine {
                self.pending_auto_move = None;
            } else if Instant::now() >= when {
                self.pending_auto_move = None;
                self.commit_uci(AppMode::Engine, &uci);
                return;
            } else {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }

        if self.save.active_mode != AppMode::Engine {
            if self.engine.searching || !self.requested_key.is_empty() {
                self.engine.stop();
                self.requested_key.clear();
            }
            return;
        }

        let depth = self.save.engine_state.depth;
        let role = self.save.engine_state.role;
        let req_key = format!("{}|{}|{:?}", snap.fen, depth, role);

        if self.requested_key != req_key {
            self.requested_key = req_key;
            self.engine
                .analyze(snap.fen.clone(), fens.to_vec(), depth, 0);
        }

        let is_engine_turn = !self.pause_auto_reply
            && role != EngineRole::Analysis
            && self.save.engine_state.current_ply == self.save.engine_state.moves.len()
            && !snap.game_over
            && ((role == EngineRole::White && snap.pos.side == Color::Black)
                || (role == EngineRole::Black && snap.pos.side == Color::White));

        for msg in self.engine.poll() {
            match msg {
                EngineResponse::Info { fen, info, .. } => {
                    if fen == snap.fen {
                        self.last_info = Some(info);
                        self.analyzed_fen = fen;
                    }
                }
                EngineResponse::Done { fen, info, .. } => {
                    if fen == snap.fen {
                        let best = info.best_move_uci.clone();
                        self.last_info = Some(info);
                        self.analyzed_fen = fen.clone();
                        if !best.is_empty() && (is_engine_turn || self.pending_play_best) {
                            let delay = if self.pending_play_best { 40 } else { 150 };
                            self.pending_play_best = false;
                            self.pending_auto_move =
                                Some((fen, best, Instant::now() + Duration::from_millis(delay)));
                            ctx.request_repaint_after(Duration::from_millis(delay));
                        }
                    }
                }
            }
        }

        if self.engine.searching {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
    }

    fn can_pick_piece(&self, piece: u8, snap: &GameSnapshot) -> bool {
        if piece == EMPTY || snap.game_over {
            return false;
        }
        let pc = piece_color(piece);
        if pc != snap.pos.side {
            return false;
        }
        if self.save.active_mode == AppMode::Engine {
            match self.save.engine_state.role {
                EngineRole::White => pc == Color::White,
                EngineRole::Black => pc == Color::Black,
                EngineRole::Analysis => true,
            }
        } else {
            true
        }
    }

    fn try_move(&mut self, from: u8, to: u8, snap: &GameSnapshot) {
        let mut temp = snap.pos.clone();
        let candidates: Vec<Move> = temp
            .legal_moves()
            .into_iter()
            .filter(|m| m.from() == from && m.to() == to)
            .collect();
        if candidates.is_empty() {
            return;
        }
        if candidates.iter().any(|m| m.is_promo()) {
            self.pending_promo = Some(PendingPromo {
                from,
                to,
                color: snap.pos.side,
            });
            return;
        }
        self.pending_auto_move = None;
        self.pending_play_best = false;
        self.pause_auto_reply = false;
        self.commit_move(self.save.active_mode, from, to, None);
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        if self.drawer_open || ctx.wants_keyboard_input() {
            return;
        }
        let (_, moves, cur_ply, _) = self.current_meta();
        let len = moves.len();
        ctx.input(|inp| {
            if inp.key_pressed(egui::Key::Escape) {
                self.pending_promo = None;
                self.selected_sq = None;
            } else if inp.key_pressed(egui::Key::ArrowLeft) && cur_ply > 0 {
                self.jump_ply(cur_ply - 1);
            } else if inp.key_pressed(egui::Key::ArrowRight) && cur_ply < len {
                self.jump_ply(cur_ply + 1);
            } else if inp.key_pressed(egui::Key::Home) {
                self.jump_ply(0);
            } else if inp.key_pressed(egui::Key::End) {
                self.jump_ply(len);
            }
        });
    }

    fn draw_topbar(&mut self, ctx: &egui::Context, snap: &GameSnapshot, pal: Palette) {
        egui::TopBottomPanel::top("topbar")
            .frame(
                egui::Frame::NONE
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Brand
                    let (mark_rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    ui.painter().rect_filled(mark_rect, CornerRadius::same(7), pal.surface_elevated);
                    ui.painter().rect_stroke(
                        mark_rect,
                        CornerRadius::same(7),
                        Stroke::new(1.0_f32, pal.border_strong),
                        StrokeKind::Inside,
                    );
                    let tex = self.textures.get(make_piece(Color::White, PieceType::Pawn));
                    ui.painter().image(
                        tex.id(),
                        mark_rect.shrink(3.0),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(
                            RichText::new("Walnut Chess")
                                .size(16.0)
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new("RUST BITBOARD STUDIO")
                                .size(9.5)
                                .color(pal.text_muted),
                        );
                    });

                    ui.add_space(18.0);

                    // Mode toggle
                    egui::Frame::NONE
                        .fill(pal.surface_sunk)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::same(3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for (mode, label) in [
                                    (AppMode::Pass, "Pass & Play"),
                                    (AppMode::Engine, "Engine & Analysis"),
                                ] {
                                    let active = self.save.active_mode == mode;
                                    let btn = egui::Button::new(
                                        RichText::new(label)
                                            .size(12.5)
                                            .strong()
                                            .color(if active {
                                                pal.accent_ink
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .fill(if active { pal.accent } else { Color32::TRANSPARENT })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(Vec2::new(0.0, 26.0));
                                    if ui.add(btn).clicked() && !active {
                                        self.save.active_mode = mode;
                                        self.pending_auto_move = None;
                                        self.pending_play_best = false;
                                        self.selected_sq = None;
                                        self.pending_promo = None;
                                        self.persist();
                                    }
                                }
                            });
                        });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;

                        if pill_btn(ui, "FEN / PGN", false, pal).clicked() {
                            self.open_drawer(snap);
                        }

                        let sound_label = if self.save.sound_enabled {
                            "Sound On"
                        } else {
                            "Muted"
                        };
                        if pill_btn(ui, sound_label, self.save.sound_enabled, pal).clicked() {
                            self.save.sound_enabled = !self.save.sound_enabled;
                            self.persist();
                        }

                        egui::Frame::NONE
                            .fill(pal.surface_sunk)
                            .stroke(Stroke::new(1.0_f32, pal.border))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(egui::Margin::same(3))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 2.0;
                                    for (t, label) in [
                                        (ThemeKind::Emerald, "Emerald"),
                                        (ThemeKind::Slate, "Slate"),
                                        (ThemeKind::Walnut, "Walnut"),
                                    ] {
                                        let active = self.save.theme == t;
                                        let btn = egui::Button::new(
                                            RichText::new(label).size(11.5).strong().color(
                                                if active {
                                                    pal.text_primary
                                                } else {
                                                    pal.text_muted
                                                },
                                            ),
                                        )
                                        .fill(if active {
                                            pal.surface_elevated
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(if active {
                                            Stroke::new(1.0_f32, pal.border_strong)
                                        } else {
                                            Stroke::NONE
                                        })
                                        .corner_radius(CornerRadius::same(6))
                                        .min_size(Vec2::new(0.0, 24.0));
                                        if ui.add(btn).clicked() && !active {
                                            self.save.theme = t;
                                            self.apply_egui_visuals(ctx);
                                            self.persist();
                                        }
                                    }
                                });
                            });
                    });
                });
            });
    }

    fn draw_player_strip(
        &self,
        ui: &mut egui::Ui,
        color: Color,
        name: &str,
        role_tag: &str,
        is_turn: bool,
        captured: &[PieceType],
        adv: i32,
        width: f32,
        pal: Palette,
    ) {
        let desired = Vec2::new(width, 32.0);
        let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), pal.surface);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, if is_turn { pal.border_strong } else { pal.border }),
            StrokeKind::Inside,
        );

        let pip_rect = Rect::from_center_size(Pos2::new(rect.left() + 18.0, rect.center().y), Vec2::splat(13.0));
        p.rect_filled(
            pip_rect,
            CornerRadius::same(3),
            if color == Color::White {
                Color32::from_rgb(0xf3, 0xec, 0xe0)
            } else {
                Color32::from_rgb(0x23, 0x1e, 0x19)
            },
        );
        p.rect_stroke(
            pip_rect,
            CornerRadius::same(3),
            Stroke::new(1.0_f32, pal.border_strong),
            StrokeKind::Inside,
        );

        let name_galley = p.layout_no_wrap(name.to_string(), FontId::proportional(13.0), pal.text_primary);
        let name_x = pip_rect.right() + 8.0;
        p.galley(
            Pos2::new(name_x, rect.center().y - name_galley.size().y * 0.5),
            name_galley.clone(),
            pal.text_primary,
        );

        let tag_x = name_x + name_galley.size().x + 8.0;
        let tag_galley = p.layout_no_wrap(role_tag.to_uppercase(), FontId::proportional(9.5), pal.text_muted);
        let tag_rect = Rect::from_min_size(
            Pos2::new(tag_x, rect.center().y - 9.0),
            Vec2::new(tag_galley.size().x + 12.0, 18.0),
        );
        p.rect_filled(tag_rect, CornerRadius::same(9), pal.surface_sunk);
        p.rect_stroke(tag_rect, CornerRadius::same(9), Stroke::new(1.0_f32, pal.border), StrokeKind::Inside);
        p.galley(
            Pos2::new(tag_rect.left() + 6.0, rect.center().y - tag_galley.size().y * 0.5),
            tag_galley,
            pal.text_muted,
        );

        if is_turn {
            p.circle_filled(Pos2::new(tag_rect.right() + 10.0, rect.center().y), 4.0, pal.accent);
        }

        // Captured pieces tray on the right
        let mut right_x = rect.right() - 10.0;
        if adv > 0 {
            let adv_txt = format!("+{adv}");
            let adv_g = p.layout_no_wrap(adv_txt, FontId::monospace(11.0), pal.accent);
            let adv_rect = Rect::from_min_size(
                Pos2::new(right_x - adv_g.size().x - 10.0, rect.center().y - 9.0),
                Vec2::new(adv_g.size().x + 10.0, 18.0),
            );
            p.rect_filled(adv_rect, CornerRadius::same(5), pal.accent_soft);
            p.galley(
                Pos2::new(adv_rect.left() + 5.0, rect.center().y - adv_g.size().y * 0.5),
                adv_g,
                pal.accent,
            );
            right_x = adv_rect.left() - 6.0;
        }

        let cap_color = color.flip();
        let mini = 18.0;
        for pt in captured.iter().rev() {
            if right_x - mini < tag_rect.right() + 20.0 {
                break;
            }
            let r = Rect::from_min_size(Pos2::new(right_x - mini, rect.center().y - mini * 0.5), Vec2::splat(mini));
            let tex = self.textures.get(make_piece(cap_color, *pt));
            p.image(
                tex.id(),
                r,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            right_x -= 13.0;
        }
    }

    fn draw_eval_bar(
        &mut self,
        ui: &mut egui::Ui,
        height: f32,
        flipped: bool,
        snap: &GameSnapshot,
        pal: Palette,
    ) {
        let info = if self.analyzed_fen == snap.fen {
            self.last_info.as_ref()
        } else {
            self.last_info.as_ref()
        };
        let target = eval_white_pct(info, snap);
        self.eval_bar_anim += (target - self.eval_bar_anim) * 0.16;
        if (target - self.eval_bar_anim).abs() > 0.002 {
            ui.ctx().request_repaint();
        } else {
            self.eval_bar_anim = target;
        }

        let (rect, _) = ui.allocate_exact_size(Vec2::new(30.0, height), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(8), pal.eval_black);

        let white_h = (rect.height() * self.eval_bar_anim).clamp(0.0, rect.height());
        let white_rect = if !flipped {
            Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - white_h), rect.max)
        } else {
            Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + white_h))
        };
        p.rect_filled(white_rect, CornerRadius::same(6), pal.eval_white);

        let mid_y = rect.center().y;
        p.line_segment(
            [Pos2::new(rect.left(), mid_y), Pos2::new(rect.right(), mid_y)],
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(140, 128, 112, 110)),
        );
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0_f32, pal.border_strong),
            StrokeKind::Inside,
        );

        let label = format_eval(info, snap);
        let white_ahead = self.eval_bar_anim >= 0.5;
        let (y, text_col) = if !flipped {
            if white_ahead {
                (rect.bottom() - 12.0, pal.eval_white_text)
            } else {
                (rect.top() + 12.0, pal.eval_black_text)
            }
        } else if white_ahead {
            (rect.top() + 12.0, pal.eval_white_text)
        } else {
            (rect.bottom() - 12.0, pal.eval_black_text)
        };
        p.text(
            Pos2::new(rect.center().x, y),
            Align2::CENTER_CENTER,
            label,
            FontId::monospace(9.5),
            text_col,
        );
    }

    fn draw_board(
        &mut self,
        ui: &mut egui::Ui,
        board_size: f32,
        flipped: bool,
        snap: &GameSnapshot,
        pal: Palette,
    ) {
        let frame_pad = 9.0;
        let frame_size = board_size + frame_pad * 2.0;
        let (frame_rect, _) = ui.allocate_exact_size(Vec2::splat(frame_size), Sense::hover());
        let board_rect = frame_rect.shrink(frame_pad);
        let sq_size = board_size / 8.0;

        let p = ui.painter();
        p.rect_filled(frame_rect, CornerRadius::same(12), pal.frame_bg);
        p.rect_stroke(
            frame_rect,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, pal.frame_border),
            StrokeKind::Inside,
        );

        let active_sq = self.drag.as_ref().filter(|d| d.dragging).map(|d| d.from).or(self.selected_sq);
        let mut temp_pos = snap.pos.clone();
        let legal_targets: Vec<Move> = active_sq
            .map(|sq| {
                temp_pos
                    .legal_moves()
                    .into_iter()
                    .filter(|m| m.from() == sq)
                    .collect()
            })
            .unwrap_or_default();

        let king_check_sq = if snap.in_check {
            Some(snap.pos.king_sq[snap.pos.side.idx()])
        } else {
            None
        };

        let response = ui.interact(board_rect, ui.id().with("chessboard"), Sense::click_and_drag());
        let pointer_pos = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
        let hover_sq = pointer_pos.and_then(|pos| {
            if board_rect.contains(pos) {
                let col = ((pos.x - board_rect.left()) / sq_size).floor().clamp(0.0, 7.0) as usize;
                let row = ((pos.y - board_rect.top()) / sq_size).floor().clamp(0.0, 7.0) as usize;
                Some(coords_to_sq(col, row, flipped))
            } else {
                None
            }
        });

        // Handle pointer press / drag / click (unless promotion modal is open)
        if self.pending_promo.is_none() {
            if ui.input(|i| i.pointer.primary_pressed()) {
                if let Some(sq) = hover_sq {
                    let piece = snap.pos.board[sq as usize];
                    if let Some(sel) = self.selected_sq {
                        if sel != sq && legal_targets.iter().any(|m| m.to() == sq) {
                            self.try_move(sel, sq, snap);
                        } else if self.can_pick_piece(piece, snap) {
                            self.drag = Some(DragState {
                                from: sq,
                                piece,
                                start_pos: pointer_pos.unwrap_or(Pos2::ZERO),
                                dragging: false,
                                was_selected: sel == sq,
                            });
                            self.selected_sq = Some(sq);
                        } else {
                            self.selected_sq = None;
                        }
                    } else if self.can_pick_piece(piece, snap) {
                        self.drag = Some(DragState {
                            from: sq,
                            piece,
                            start_pos: pointer_pos.unwrap_or(Pos2::ZERO),
                            dragging: false,
                            was_selected: false,
                        });
                        self.selected_sq = Some(sq);
                    }
                }
            }

            if let Some(ref mut d) = self.drag {
                if let Some(pos) = pointer_pos {
                    if !d.dragging && pos.distance(d.start_pos) > 5.0 {
                        d.dragging = true;
                    }
                }
            }

            if ui.input(|i| i.pointer.primary_released()) {
                if let Some(d) = self.drag.take() {
                    if d.dragging {
                        if let Some(drop_sq) = hover_sq {
                            if drop_sq != d.from {
                                self.try_move(d.from, drop_sq, snap);
                            }
                        }
                    } else if d.was_selected {
                        self.selected_sq = None;
                    }
                }
            }
        }
        let _ = response;

        // Draw 64 squares
        for row in 0..8usize {
            for col in 0..8usize {
                let sq = coords_to_sq(col, row, flipped);
                let is_light = (row + col) % 2 == 0;
                let sq_rect = Rect::from_min_size(
                    Pos2::new(
                        board_rect.left() + col as f32 * sq_size,
                        board_rect.top() + row as f32 * sq_size,
                    ),
                    Vec2::splat(sq_size),
                );
                let is_last = snap
                    .last_move
                    .map(|m| m.from() == sq || m.to() == sq)
                    .unwrap_or(false);
                let fill = match (is_light, is_last) {
                    (true, false) => pal.sq_light,
                    (false, false) => pal.sq_dark,
                    (true, true) => pal.sq_last_light,
                    (false, true) => pal.sq_last_dark,
                };
                p.rect_filled(sq_rect, CornerRadius::ZERO, fill);

                if self.selected_sq == Some(sq) {
                    p.rect_filled(sq_rect, CornerRadius::ZERO, pal.sq_selected);
                }

                if king_check_sq == Some(sq) {
                    p.circle_filled(
                        sq_rect.center(),
                        sq_size * 0.46,
                        Color32::from_rgba_unmultiplied(220, 48, 42, 165),
                    );
                }

                if self.drag.as_ref().is_some_and(|d| d.dragging) && hover_sq == Some(sq) {
                    p.rect_stroke(
                        sq_rect,
                        CornerRadius::ZERO,
                        Stroke::new(3.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 180)),
                        StrokeKind::Inside,
                    );
                }

                let coord_col = if is_light { pal.coord_light } else { pal.coord_dark };
                if col == 0 {
                    p.text(
                        Pos2::new(sq_rect.left() + 3.0, sq_rect.top() + 2.0),
                        Align2::LEFT_TOP,
                        format!("{}", (b'1' + sq_rank(sq)) as char),
                        FontId::proportional(9.5),
                        coord_col,
                    );
                }
                if row == 7 {
                    p.text(
                        Pos2::new(sq_rect.right() - 3.0, sq_rect.bottom() - 2.0),
                        Align2::RIGHT_BOTTOM,
                        format!("{}", (b'a' + sq_file(sq)) as char),
                        FontId::proportional(9.5),
                        coord_col,
                    );
                }

                let piece = snap.pos.board[sq as usize];
                if piece != EMPTY {
                    let is_drag_origin = self.drag.as_ref().is_some_and(|d| d.dragging && d.from == sq);
                    let tint = if is_drag_origin {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 65)
                    } else {
                        Color32::WHITE
                    };
                    let tex = self.textures.get(piece);
                    p.image(
                        tex.id(),
                        sq_rect.shrink(sq_size * 0.05),
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        tint,
                    );
                }

                if let Some(target_mv) = legal_targets.iter().find(|m| m.to() == sq) {
                    if target_mv.is_capture() {
                        p.circle_stroke(
                            sq_rect.center(),
                            sq_size * 0.42,
                            Stroke::new(3.5_f32, pal.move_dot),
                        );
                    } else {
                        p.circle_filled(sq_rect.center(), sq_size * 0.14, pal.move_dot);
                    }
                }
            }
        }

        // Best-move arrow in Engine & Analysis mode
        if self.save.active_mode == AppMode::Engine
            && self.save.engine_state.show_arrow
            && !snap.game_over
            && self.analyzed_fen == snap.fen
        {
            if let Some(ref info) = self.last_info {
                if info.best_move_uci.len() >= 4 {
                    if let (Some(from_sq), Some(to_sq)) = (
                        crate::engine::types::alg_to_sq(&info.best_move_uci[0..2]),
                        crate::engine::types::alg_to_sq(&info.best_move_uci[2..4]),
                    ) {
                        draw_best_move_arrow(p, board_rect, sq_size, from_sq, to_sq, flipped, pal);
                    }
                }
            }
        }

        // Dragged ghost piece on top
        if let (Some(d), Some(pos)) = (&self.drag, pointer_pos) {
            if d.dragging {
                let ghost_rect = Rect::from_center_size(pos, Vec2::splat(sq_size * 1.05));
                let tex = self.textures.get(d.piece);
                ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drag_ghost"))).image(
                    tex.id(),
                    ghost_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            }
        }

        // Promotion picker modal inside the board
        if let Some(promo) = self.pending_promo.as_ref().map(|x| (x.from, x.to, x.color)) {
            let (from, to, color) = promo;
            p.rect_filled(
                board_rect,
                CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(12, 10, 8, 155),
            );
            let modal_id = egui::Area::new(egui::Id::new("promo_modal"))
                .order(egui::Order::Foreground)
                .fixed_pos(board_rect.center() - Vec2::new(146.0, 62.0))
                .show(ui.ctx(), |ui| {
                    egui::Frame::NONE
                        .fill(pal.surface_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("PROMOTE PAWN")
                                        .size(11.5)
                                        .strong()
                                        .color(pal.text_secondary),
                                );
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    for pt in PieceType::PROMOS {
                                        let tex = self.textures.get(make_piece(color, pt));
                                        let img_btn = egui::Button::image(
                                            egui::Image::new((tex.id(), Vec2::splat(46.0))),
                                        )
                                        .fill(pal.sq_light)
                                        .stroke(Stroke::new(1.0_f32, pal.border))
                                        .corner_radius(CornerRadius::same(8))
                                        .min_size(Vec2::splat(58.0));
                                        if ui.add(img_btn).clicked() {
                                            self.pending_auto_move = None;
                                            self.pending_play_best = false;
                                            self.pause_auto_reply = false;
                                            self.commit_move(
                                                self.save.active_mode,
                                                from,
                                                to,
                                                Some(pt),
                                            );
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                if ui.button(RichText::new("Cancel (Esc)").size(11.5).color(pal.text_muted)).clicked() {
                                    self.pending_promo = None;
                                    self.selected_sq = None;
                                }
                            });
                        });
                });
            let _ = modal_id;
        }
    }

    fn draw_analysis_panel(&mut self, ui: &mut egui::Ui, snap: &GameSnapshot, pal: Palette) {
        panel_card(ui, pal, |ui| {
            // Role selector
            egui::Frame::NONE
                .fill(pal.surface_sunk)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(2))
                .show(ui, |ui| {
                    ui.columns(3, |cols| {
                        for (col, (role, label)) in cols.iter_mut().zip([
                            (EngineRole::White, "Play White"),
                            (EngineRole::Black, "Play Black"),
                            (EngineRole::Analysis, "Analysis"),
                        ]) {
                            let active = self.save.engine_state.role == role;
                            let btn = egui::Button::new(
                                RichText::new(label).size(11.5).strong().color(if active {
                                    pal.accent
                                } else {
                                    pal.text_secondary
                                }),
                            )
                            .fill(if active {
                                pal.surface_elevated
                            } else {
                                Color32::TRANSPARENT
                            })
                            .stroke(if active {
                                Stroke::new(1.0_f32, pal.border_strong)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(col.available_width(), 24.0));
                            if col.add(btn).clicked() && !active {
                                self.save.engine_state.role = role;
                                self.pause_auto_reply = false;
                                self.pending_auto_move = None;
                                if role == EngineRole::Black {
                                    self.save.engine_state.flipped = true;
                                } else if role == EngineRole::White {
                                    self.save.engine_state.flipped = false;
                                }
                                self.persist();
                            }
                        }
                    });
                });

            ui.add_space(6.0);

            // Depth slider (1..12 in native Rust!)
            ui.horizontal(|ui| {
                ui.label(RichText::new("Search Depth").size(12.0).color(pal.text_secondary));
                let mut d = self.save.engine_state.depth;
                let resp = ui.add(egui::Slider::new(&mut d, 1..=12).show_value(false));
                if resp.changed() {
                    self.save.engine_state.depth = d;
                    self.persist();
                }
                ui.label(RichText::new(format!("{d}")).monospace().strong().size(13.0).color(pal.accent));
            });

            ui.add_space(6.0);

            // Play Best Move + Arrow toggle
            ui.horizontal(|ui| {
                let arrow_w = 78.0;
                let play_w = (ui.available_width() - arrow_w - 6.0).max(120.0);
                let is_fresh = self.analyzed_fen == snap.fen && self.last_info.is_some();
                let play_lbl = if self.engine.searching && !is_fresh {
                    "Computing…"
                } else {
                    "Play Engine Best Move"
                };
                let play_btn = egui::Button::new(
                    RichText::new(play_lbl).size(12.0).strong().color(pal.accent_ink),
                )
                .fill(pal.accent)
                .stroke(Stroke::NONE)
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(play_w, 28.0));
                if ui.add_enabled(!snap.game_over, play_btn).clicked() {
                    self.pending_auto_move = None;
                    self.pause_auto_reply = false;
                    if is_fresh {
                        if let Some(uci) = self.last_info.as_ref().map(|i| i.best_move_uci.clone()) {
                            self.commit_uci(AppMode::Engine, &uci);
                        }
                    } else {
                        self.pending_play_best = true;
                    }
                }

                let arrow_on = self.save.engine_state.show_arrow;
                let arrow_btn = egui::Button::new(
                    RichText::new(if arrow_on { "Arrow On" } else { "Arrow Off" })
                        .size(11.5)
                        .strong()
                        .color(if arrow_on { pal.accent } else { pal.text_primary }),
                )
                .fill(if arrow_on {
                    pal.accent_soft
                } else {
                    pal.surface_elevated
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if arrow_on { pal.border_strong } else { pal.border },
                ))
                .corner_radius(CornerRadius::same(7))
                .min_size(Vec2::new(arrow_w, 28.0));
                if ui.add(arrow_btn).clicked() {
                    self.save.engine_state.show_arrow = !arrow_on;
                    self.persist();
                }
            });

            ui.add_space(6.0);

            // Eval header
            let info = self.last_info.as_ref();
            let eval_str = format_eval(info, snap);
            ui.horizontal(|ui| {
                ui.label(RichText::new(eval_str).monospace().size(19.0).strong().color(pal.text_primary));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let time_str = info
                        .map(|i| format!("{}ms", i.elapsed_ms))
                        .unwrap_or_else(|| "—".to_string());
                    ui.label(RichText::new(time_str).monospace().size(11.0).color(pal.text_muted));
                    let depth_txt = if self.engine.searching {
                        format!("● d{}/{}", info.map(|i| i.depth).unwrap_or(0), self.save.engine_state.depth)
                    } else {
                        format!(
                            "d{}/{}",
                            info.map(|i| i.depth).unwrap_or(0),
                            info.map(|i| i.sel_depth).unwrap_or(0)
                        )
                    };
                    ui.label(
                        RichText::new(depth_txt)
                            .monospace()
                            .size(11.0)
                            .color(if self.engine.searching { pal.accent } else { pal.text_muted }),
                    );
                });
            });

            ui.add_space(4.0);

            // PV box
            let pv_text = if self.analyzed_fen == snap.fen {
                info.map(|i| format_pv_numbered(&snap.fen, &i.pv_san))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            egui::Frame::NONE
                .fill(pal.surface_sunk)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_min_height(32.0);
                    ui.set_max_height(50.0);
                    egui::ScrollArea::vertical().id_salt("pv_scroll").show(ui, |ui| {
                        let text = if !pv_text.is_empty() {
                            format!("PV  {pv_text}")
                        } else if snap.game_over {
                            "PV  Position finished.".to_string()
                        } else {
                            "PV  Searching lines…".to_string()
                        };
                        ui.label(RichText::new(text).monospace().size(11.0).color(pal.text_secondary));
                    });
                });

            ui.add_space(6.0);

            // Phase bar
            let phase: PhaseInfo = info
                .map(|i| i.phase.clone())
                .unwrap_or_else(|| describe_phase(snap.pos.phase));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Phase: {}", phase.label))
                        .size(11.0)
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{}/{}", phase.phase, phase.max_phase))
                            .monospace()
                            .size(11.0)
                            .color(pal.text_muted),
                    );
                });
            });
            let (track_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
            let mg_w = track_rect.width() * (phase.mg_pct as f32 / 100.0);
            ui.painter().rect_filled(track_rect, CornerRadius::same(4), pal.phase_eg);
            let mg_rect = Rect::from_min_size(track_rect.min, Vec2::new(mg_w, track_rect.height()));
            ui.painter().rect_filled(mg_rect, CornerRadius::same(4), pal.phase_mg);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("MG {}%", phase.mg_pct)).monospace().size(10.0).color(pal.text_muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(format!("EG {}%", phase.eg_pct)).monospace().size(10.0).color(pal.text_muted));
                });
            });

            ui.add_space(4.0);

            // Telemetry grid
            let nodes = info.map(|i| i.nodes).unwrap_or(0);
            let nps = info.map(|i| i.nps).unwrap_or(0);
            let tt_rate = info.map(|i| i.tt_hit_rate).unwrap_or(0.0);
            let tt_hits = info.map(|i| i.tt_hits).unwrap_or(0);
            let q_nodes = info.map(|i| i.q_nodes).unwrap_or(0);
            let q_pct = if nodes > 0 {
                (q_nodes * 100) / nodes
            } else {
                0
            };

            ui.columns(4, |cols| {
                tele_cell(&mut cols[0], "NODES", &fmt_compact(nodes), "", pal);
                tele_cell(&mut cols[1], "NPS", &fmt_compact(nps), "", pal);
                tele_cell(
                    &mut cols[2],
                    "TT HIT",
                    &format!("{tt_rate:.1}%"),
                    &fmt_compact(tt_hits),
                    pal,
                );
                tele_cell(
                    &mut cols[3],
                    "Q-NODES",
                    &fmt_compact(q_nodes),
                    &format!("{q_pct}%"),
                    pal,
                );
            });
        });
    }

    fn draw_move_history(&mut self, ui: &mut egui::Ui, snap: &GameSnapshot, pal: Palette, height: f32) {
        let (_, moves_ref, cur_ply, _) = self.current_meta();
        let moves = moves_ref.to_vec();
        let total = moves.len();

        panel_card_sized(ui, pal, height, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("MOVE HISTORY").size(10.5).strong().color(pal.text_muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{cur_ply} / {total}"))
                            .monospace()
                            .size(11.0)
                            .color(pal.text_muted),
                    );
                });
            });

            if cur_ply < total {
                egui::Frame::NONE
                    .fill(pal.accent_soft)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Viewing ply {cur_ply} — moving replaces later moves."))
                                .size(11.0)
                                .color(pal.accent),
                        );
                    });
            }

            let nav_h = 30.0;
            let scroll_h = (ui.available_height() - nav_h - 8.0).max(52.0);
            egui::Frame::NONE
                .fill(pal.surface_sunk)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(5))
                .show(ui, |ui| {
                    ui.set_height(scroll_h);
                    egui::ScrollArea::vertical()
                        .id_salt("history_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if moves.is_empty() {
                                ui.centered_and_justified(|ui| {
                                    ui.label(
                                        RichText::new("No moves yet. Make a move on the board.")
                                            .size(12.0)
                                            .color(pal.text_muted),
                                    );
                                });
                            } else {
                                let mut i = 0usize;
                                let mut move_no = snap.initial_move_no;
                                if snap.initial_turn == Color::Black {
                                    let b_ply = 1usize;
                                    ui.horizontal(|ui| {
                                        ui.add_sized([28.0, 22.0], egui::Label::new(RichText::new(format!("{move_no}.")).monospace().size(11.5).color(pal.text_muted)));
                                        ui.add_sized([ui.available_width() * 0.46, 22.0], egui::Label::new(RichText::new("…").monospace().color(pal.text_muted)));
                                        if move_pill(ui, &moves[0], cur_ply == b_ply, pal).clicked() {
                                            self.jump_ply(b_ply);
                                        }
                                    });
                                    i = 1;
                                    move_no += 1;
                                }
                                while i < moves.len() {
                                    let w_ply = i + 1;
                                    let b_opt = moves.get(i + 1).cloned();
                                    let b_ply = i + 2;
                                    let pill_w = ((ui.available_width() - 40.0) * 0.5).max(56.0);
                                    ui.horizontal(|ui| {
                                        ui.add_sized(
                                            [28.0, 22.0],
                                            egui::Label::new(
                                                RichText::new(format!("{move_no}."))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(pal.text_muted),
                                            ),
                                        );
                                        let w_btn = ui.add_sized([pill_w, 22.0], move_btn_widget(&moves[i], cur_ply == w_ply, pal));
                                        if cur_ply == w_ply {
                                            w_btn.scroll_to_me(Some(Align::Center));
                                        }
                                        if w_btn.clicked() {
                                            self.jump_ply(w_ply);
                                        }
                                        if let Some(bsan) = b_opt {
                                            let b_btn = ui.add_sized([pill_w, 22.0], move_btn_widget(&bsan, cur_ply == b_ply, pal));
                                            if cur_ply == b_ply {
                                                b_btn.scroll_to_me(Some(Align::Center));
                                            }
                                            if b_btn.clicked() {
                                                self.jump_ply(b_ply);
                                            }
                                        }
                                    });
                                    i += 2;
                                    move_no += 1;
                                }
                            }
                        });
                });

            ui.add_space(6.0);
            ui.columns(4, |cols| {
                let items = [("|<", 0usize, cur_ply > 0), ("<", cur_ply.saturating_sub(1), cur_ply > 0), (">", (cur_ply + 1).min(total), cur_ply < total), (">|", total, cur_ply < total)];
                for (col, (lbl, target, enabled)) in cols.iter_mut().zip(items) {
                    let btn = egui::Button::new(RichText::new(lbl).monospace().strong().size(12.5))
                        .fill(pal.surface_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(col.available_width(), 26.0));
                    if col.add_enabled(enabled, btn).clicked() {
                        self.jump_ply(target);
                    }
                }
            });
        });
    }

    fn draw_drawer(&mut self, ctx: &egui::Context, snap: &GameSnapshot, pal: Palette) {
        if !self.drawer_open {
            return;
        }
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::new("drawer_scrim")))
            .rect_filled(screen, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(8, 6, 5, 150));

        let panel_w = 420.0f32.min(screen.width() - 24.0);
        egui::Area::new(egui::Id::new("fen_pgn_drawer"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(screen.right() - panel_w, screen.top()))
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(pal.surface)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .inner_margin(egui::Margin::same(18))
                    .show(ui, |ui| {
                        ui.set_width(panel_w - 36.0);
                        ui.set_min_height(screen.height() - 36.0);

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("FEN & PGN").size(18.0).strong().color(pal.text_primary));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if pill_btn(ui, "Close", false, pal).clicked() {
                                    self.drawer_open = false;
                                }
                            });
                        });
                        ui.separator();

                        if !self.drawer_error.is_empty() {
                            ui.label(RichText::new(&self.drawer_error).size(12.0).color(pal.danger));
                        }
                        if !self.drawer_feedback.is_empty() {
                            ui.label(RichText::new(&self.drawer_feedback).size(12.0).color(pal.accent));
                        }

                        ui.add_space(8.0);
                        ui.label(RichText::new("FEN (CURRENT POSITION)").size(10.5).strong().color(pal.text_muted));
                        ui.add(egui::TextEdit::singleline(&mut self.fen_draft).desired_width(f32::INFINITY).font(FontId::monospace(11.5)));
                        ui.horizontal(|ui| {
                            if primary_btn(ui, "Load FEN", pal).clicked() {
                                let draft = self.fen_draft.clone();
                                match self.load_fen_str(&draft) {
                                    Ok(()) => {
                                        self.drawer_error.clear();
                                        self.drawer_feedback = "FEN position loaded.".to_string();
                                    }
                                    Err(e) => {
                                        self.drawer_error = e;
                                        self.drawer_feedback.clear();
                                    }
                                }
                            }
                            if ctrl_btn(ui, "Copy FEN", false, pal).clicked() {
                                ctx.copy_text(snap.fen.clone());
                                self.drawer_feedback = "FEN copied to clipboard.".to_string();
                            }
                        });

                        ui.add_space(12.0);
                        ui.label(RichText::new("PGN (MOVE HISTORY)").size(10.5).strong().color(pal.text_muted));
                        ui.add(
                            egui::TextEdit::multiline(&mut self.pgn_draft)
                                .desired_width(f32::INFINITY)
                                .desired_rows(7)
                                .font(FontId::monospace(11.5)),
                        );
                        ui.horizontal(|ui| {
                            if primary_btn(ui, "Load PGN", pal).clicked() {
                                let draft = self.pgn_draft.clone();
                                match self.load_pgn_str(&draft) {
                                    Ok(()) => {
                                        self.drawer_error.clear();
                                        self.drawer_feedback = "PGN game loaded.".to_string();
                                    }
                                    Err(e) => {
                                        self.drawer_error = e;
                                        self.drawer_feedback.clear();
                                    }
                                }
                            }
                            if ctrl_btn(ui, "Copy PGN", false, pal).clicked() {
                                let (init_fen, moves, _, _) = self.current_meta();
                                let (wn, bn) = self.player_names();
                                let pgn = export_pgn(init_fen, moves, wn, bn);
                                ctx.copy_text(pgn);
                                self.drawer_feedback = "PGN copied to clipboard.".to_string();
                            }
                        });

                        ui.add_space(14.0);
                        ui.label(RichText::new("QUICK POSITIONS").size(10.5).strong().color(pal.text_muted));
                        ui.horizontal_wrapped(|ui| {
                            for (label, fen) in PRESETS {
                                if ctrl_btn(ui, label, false, pal).clicked() {
                                    self.fen_draft = fen.to_string();
                                    let _ = self.load_fen_str(fen);
                                    self.drawer_error.clear();
                                    self.drawer_feedback = format!("Loaded {label}.");
                                }
                            }
                        });
                    });
            });
    }
}

impl eframe::App for WalnutChessApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_keyboard(ctx);

        let (snap, fens, moves_len, prev_ply) = {
            let (init_fen, moves, ply, _) = self.current_meta();
            let (s, f) = compute_snapshot(init_fen, moves, ply);
            (s, f, moves.len(), ply)
        };
        self.sync_engine(&snap, &fens, ctx);

        // Recompute snapshot cleanly if engine just committed an auto-move
        let (init_fen2, moves2, ply2, _) = self.current_meta();
        let (snap, _) = if moves2.len() != moves_len || ply2 != prev_ply {
            compute_snapshot(init_fen2, moves2, ply2)
        } else {
            (snap, fens)
        };

        let pal = palette(self.save.theme);
        let flipped = self.current_flipped(snap.pos.side);

        self.draw_topbar(ctx, &snap, pal);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg_canvas).inner_margin(egui::Margin::symmetric(18, 12)))
            .show(ctx, |ui| {
                let avail = ui.available_size();
                let show_eval = self.save.active_mode == AppMode::Engine;
                let eval_space = if show_eval { 40.0 } else { 0.0 };
                let rail_w = 380.0f32.min((avail.x * 0.34).max(330.0));
                let gap = 22.0;
                let max_board_w = (avail.x - rail_w - gap - eval_space - 22.0).max(300.0);
                let max_board_h = (avail.y - 102.0).max(300.0);
                let board_size = max_board_w.min(max_board_h).min(640.0);
                let frame_w = board_size + 18.0;
                let total_w = eval_space + frame_w + gap + rail_w;
                let left_pad = ((avail.x - total_w) * 0.5).max(0.0);

                ui.horizontal_top(|ui| {
                    ui.add_space(left_pad);

                    // Left: Player strips + optional eval bar + board
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 8.0;

                        let (w_name, b_name) = self.player_names();
                        let (w_tag, b_tag) = if self.save.active_mode == AppMode::Pass {
                            ("Local".to_string(), "Local".to_string())
                        } else {
                            let d = format!("Depth {}", self.save.engine_state.depth);
                            match self.save.engine_state.role {
                                EngineRole::White => ("You".to_string(), d),
                                EngineRole::Black => (d, "You".to_string()),
                                EngineRole::Analysis => ("Analysis".to_string(), "Analysis".to_string()),
                            }
                        };

                        let top_is_white = flipped;
                        let strip_w = frame_w + eval_space;
                        if top_is_white {
                            self.draw_player_strip(ui, Color::White, w_name, &w_tag, snap.pos.side == Color::White && !snap.game_over, &snap.captured_by_white, snap.white_adv, strip_w, pal);
                        } else {
                            self.draw_player_strip(ui, Color::Black, b_name, &b_tag, snap.pos.side == Color::Black && !snap.game_over, &snap.captured_by_black, snap.black_adv, strip_w, pal);
                        }

                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            if show_eval {
                                self.draw_eval_bar(ui, board_size + 18.0, flipped, &snap, pal);
                            }
                            self.draw_board(ui, board_size, flipped, &snap, pal);
                        });

                        if top_is_white {
                            self.draw_player_strip(ui, Color::Black, b_name, &b_tag, snap.pos.side == Color::Black && !snap.game_over, &snap.captured_by_black, snap.black_adv, strip_w, pal);
                        } else {
                            self.draw_player_strip(ui, Color::White, w_name, &w_tag, snap.pos.side == Color::White && !snap.game_over, &snap.captured_by_white, snap.white_adv, strip_w, pal);
                        }
                    });

                    ui.add_space(gap);

                    // Right: Studio Rail
                    ui.vertical(|ui| {
                        ui.set_width(rail_w);
                        ui.spacing_mut().item_spacing.y = 9.0;
                        let start_y = ui.cursor().top();
                        let total_rail_h = board_size + 18.0 + 32.0 * 2.0 + 16.0;

                        // Status card
                        panel_card(ui, pal, |ui| {
                            ui.horizontal(|ui| {
                                let dot_col = if snap.is_check_or_mate { pal.danger } else { pal.accent };
                                let (dr, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                                ui.painter().circle_filled(dr.center(), 4.2, dot_col);
                                ui.label(RichText::new(&snap.status_text).size(13.5).strong().color(pal.text_primary));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    let badge = if self.save.active_mode == AppMode::Pass {
                                        "2P Local"
                                    } else if self.save.engine_state.role == EngineRole::Analysis {
                                        "Free Analysis"
                                    } else {
                                        "vs Engine"
                                    };
                                    ui.label(RichText::new(badge).monospace().size(10.5).color(pal.text_muted));
                                });
                            });
                        });

                        if show_eval {
                            self.draw_analysis_panel(ui, &snap, pal);
                        }

                        // Controls card (single crisp row!)
                        panel_card(ui, pal, |ui| {
                            let cur_ply = match self.save.active_mode {
                                AppMode::Pass => self.save.pass_state.current_ply,
                                AppMode::Engine => self.save.engine_state.current_ply,
                            };
                            let count = if self.save.active_mode == AppMode::Pass { 4 } else { 3 };
                            ui.columns(count, |cols| {
                                let mut idx = 0;
                                if self.save.active_mode == AppMode::Pass {
                                    let af = self.save.pass_state.auto_flip;
                                    let lbl = if af { "Auto-Flip On" } else { "Auto-Flip Off" };
                                    if col_ctrl_btn(&mut cols[idx], lbl, af, true, pal).clicked() {
                                        let next = !af;
                                        self.save.pass_state.auto_flip = next;
                                        if next {
                                            self.save.pass_state.flipped = snap.pos.side == Color::Black;
                                        }
                                        self.persist();
                                    }
                                    idx += 1;
                                }
                                if col_ctrl_btn(&mut cols[idx], "Flip Board", false, true, pal).clicked() {
                                    match self.save.active_mode {
                                        AppMode::Pass => {
                                            self.save.pass_state.auto_flip = false;
                                            self.save.pass_state.flipped = !flipped;
                                        }
                                        AppMode::Engine => {
                                            self.save.engine_state.flipped = !flipped;
                                        }
                                    }
                                    self.persist();
                                }
                                idx += 1;
                                if col_ctrl_btn(&mut cols[idx], "Undo", false, cur_ply > 0, pal).clicked() {
                                    self.handle_undo();
                                }
                                idx += 1;
                                if col_ctrl_btn(&mut cols[idx], "New Game", false, true, pal).clicked() {
                                    self.handle_new_game();
                                }
                            });
                        });

                        let used_h = ui.cursor().top() - start_y;
                        let rem_h = (total_rail_h - used_h).max(165.0);
                        self.draw_move_history(ui, &snap, pal, rem_h);
                    });
                });
            });

        self.draw_drawer(ctx, &snap, pal);
    }
}

fn draw_best_move_arrow(
    p: &egui::Painter,
    board_rect: Rect,
    sq_size: f32,
    from: u8,
    to: u8,
    flipped: bool,
    pal: Palette,
) {
    if from == to {
        return;
    }
    let (fc, fr) = board_coords(from, flipped);
    let (tc, tr) = board_coords(to, flipped);
    let p1 = Pos2::new(
        board_rect.left() + (fc as f32 + 0.5) * sq_size,
        board_rect.top() + (fr as f32 + 0.5) * sq_size,
    );
    let p2 = Pos2::new(
        board_rect.left() + (tc as f32 + 0.5) * sq_size,
        board_rect.top() + (tr as f32 + 0.5) * sq_size,
    );

    let dir = p2 - p1;
    let len = dir.length();
    if len < 1.0 {
        return;
    }
    let u = dir / len;
    let n = Vec2::new(-u.y, u.x);

    let start = p1 + u * (sq_size * 0.18);
    let tip = p2 - u * (sq_size * 0.04);
    let head_len = sq_size * 0.35;
    let base = tip - u * head_len;
    let shaft_hw = sq_size * 0.088;
    let head_hw = sq_size * 0.22;

    let pts = vec![
        start + n * shaft_hw,
        base + n * shaft_hw,
        base + n * head_hw,
        tip,
        base - n * head_hw,
        base - n * shaft_hw,
        start - n * shaft_hw,
    ];
    p.add(Shape::convex_polygon(
        pts,
        pal.arrow,
        Stroke::new(1.5_f32, pal.arrow_stroke),
    ));
}

fn panel_card(ui: &mut egui::Ui, pal: Palette, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(pal.surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn panel_card_sized(ui: &mut egui::Ui, pal: Palette, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::NONE
        .fill(pal.surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height((height - 20.0).max(120.0));
            add(ui);
        });
}

fn tele_cell(ui: &mut egui::Ui, label: &str, val: &str, sub: &str, pal: Palette) {
    egui::Frame::NONE
        .fill(pal.surface_sunk)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(egui::Margin::symmetric(6, 5))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(label).size(8.8).color(pal.text_muted));
                ui.label(RichText::new(val).monospace().strong().size(11.5).color(pal.text_primary));
                if !sub.is_empty() {
                    ui.label(RichText::new(sub).monospace().size(9.0).color(pal.text_muted));
                }
            });
        });
}

fn pill_btn(ui: &mut egui::Ui, label: &str, active: bool, pal: Palette) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label).size(12.0).strong().color(if active {
            pal.accent
        } else {
            pal.text_secondary
        }),
    )
    .fill(if active { pal.accent_soft } else { pal.surface_elevated })
    .stroke(Stroke::new(1.0_f32, if active { pal.border_strong } else { pal.border }))
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

fn primary_btn(ui: &mut egui::Ui, label: &str, pal: Palette) -> egui::Response {
    let btn = egui::Button::new(RichText::new(label).size(12.0).strong().color(pal.accent_ink))
        .fill(pal.accent)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(0.0, 28.0));
    ui.add(btn)
}

fn ctrl_btn(ui: &mut egui::Ui, label: &str, toggled: bool, pal: Palette) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label).size(11.5).strong().color(if toggled {
            pal.accent
        } else {
            pal.text_primary
        }),
    )
    .fill(if toggled { pal.accent_soft } else { pal.surface_elevated })
    .stroke(Stroke::new(1.0_f32, if toggled { pal.border_strong } else { pal.border }))
    .corner_radius(CornerRadius::same(7))
    .min_size(Vec2::new(0.0, 26.0));
    ui.add(btn)
}

fn col_ctrl_btn(
    ui: &mut egui::Ui,
    label: &str,
    toggled: bool,
    enabled: bool,
    pal: Palette,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label).size(11.5).strong().color(if toggled {
            pal.accent
        } else {
            pal.text_primary
        }),
    )
    .fill(if toggled { pal.accent_soft } else { pal.surface_elevated })
    .stroke(Stroke::new(1.0_f32, if toggled { pal.border_strong } else { pal.border }))
    .corner_radius(CornerRadius::same(7))
    .min_size(Vec2::new(ui.available_width(), 28.0));
    ui.add_enabled(enabled, btn)
}

fn move_btn_widget(san: &str, active: bool, pal: Palette) -> egui::Button<'_> {
    egui::Button::new(
        RichText::new(san).monospace().strong().size(12.0).color(if active {
            pal.accent_ink
        } else {
            pal.text_secondary
        }),
    )
    .fill(if active { pal.accent } else { Color32::TRANSPARENT })
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(5))
}

fn move_pill(ui: &mut egui::Ui, san: &str, active: bool, pal: Palette) -> egui::Response {
    ui.add(move_btn_widget(san, active, pal))
}

// Re-export unused helper check cleanly
#[allow(dead_code)]
fn _unused_alg_helper() -> String {
    sq_to_alg(0)
}
