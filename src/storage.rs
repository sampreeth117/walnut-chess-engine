use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::engine::types::START_FEN;

#[derive(Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeKind {
    Walnut,
    Slate,
    Emerald,
}

#[derive(Copy, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    Pass,
    Engine,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineRole {
    White,
    Black,
    Analysis,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PassGameState {
    pub initial_fen: String,
    pub moves: Vec<String>,
    pub current_ply: usize,
    pub auto_flip: bool,
    pub flipped: bool,
}

impl Default for PassGameState {
    fn default() -> Self {
        Self {
            initial_fen: START_FEN.to_string(),
            moves: Vec::new(),
            current_ply: 0,
            auto_flip: false,
            flipped: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct EngineGameState {
    pub initial_fen: String,
    pub moves: Vec<String>,
    pub current_ply: usize,
    pub role: EngineRole,
    pub depth: i32,
    pub show_arrow: bool,
    pub flipped: bool,
}

impl Default for EngineGameState {
    fn default() -> Self {
        Self {
            initial_fen: START_FEN.to_string(),
            moves: Vec::new(),
            current_ply: 0,
            role: EngineRole::White,
            depth: 8,
            show_arrow: true,
            flipped: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PortableSave {
    pub theme: ThemeKind,
    pub sound_enabled: bool,
    pub active_mode: AppMode,
    pub pass_state: PassGameState,
    pub engine_state: EngineGameState,
}

impl Default for PortableSave {
    fn default() -> Self {
        Self {
            theme: ThemeKind::Walnut,
            sound_enabled: true,
            active_mode: AppMode::Pass,
            pass_state: PassGameState::default(),
            engine_state: EngineGameState::default(),
        }
    }
}

fn portable_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join("walnut-chess-data.json"))
}

pub fn load_portable_save() -> PortableSave {
    let Some(path) = portable_path() else {
        return PortableSave::default();
    };
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<PortableSave>(&s).ok())
        .unwrap_or_default()
}

pub fn save_portable_save(save: &PortableSave) {
    let Some(path) = portable_path() else {
        return;
    };
    if let Ok(json) = serde_json::to_string_pretty(save) {
        let _ = std::fs::write(path, json);
    }
}
