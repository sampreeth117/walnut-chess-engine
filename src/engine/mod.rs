pub mod bitboard;
pub mod eval;
pub mod perft;
pub mod pesto;
pub mod pgn;
pub mod position;
pub mod search;
pub mod tt;
pub mod types;
pub mod zobrist;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;

use crate::engine::position::Position;
use crate::engine::search::{SearchEngine, SearchInfo};

pub enum EngineRequest {
    Analyze {
        id: u64,
        fen: String,
        prior_fens: Vec<String>,
        depth: i32,
        time_limit_ms: u64,
        stop_flag: Arc<AtomicBool>,
    },
    Clear,
    Shutdown,
}

pub enum EngineResponse {
    Info { id: u64, fen: String, info: SearchInfo },
    Done { id: u64, fen: String, info: SearchInfo },
}

/// Non-blocking background chess engine worker running on a dedicated OS thread.
pub struct EngineHandle {
    tx: mpsc::Sender<EngineRequest>,
    rx: mpsc::Receiver<EngineResponse>,
    current_stop: Arc<AtomicBool>,
    next_id: u64,
    pub active_id: u64,
    pub searching: bool,
}

impl Default for EngineHandle {
    fn default() -> Self {
        Self::new(64)
    }
}

impl EngineHandle {
    pub fn new(tt_mb: usize) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<EngineRequest>();
        let (resp_tx, resp_rx) = mpsc::channel::<EngineResponse>();

        thread::Builder::new()
            .name("walnut-engine-worker".to_string())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let mut engine = SearchEngine::new(tt_mb);
                while let Ok(req) = req_rx.recv() {
                    match req {
                        EngineRequest::Analyze {
                            id,
                            fen,
                            prior_fens,
                            depth,
                            time_limit_ms,
                            stop_flag,
                        } => {
                            let Ok(mut pos) = Position::from_fen(&fen) else {
                                continue;
                            };
                            // Seed prior hashes for repetition detection across game history
                            if prior_fens.len() > 1 {
                                pos.history.clear();
                                for pf in &prior_fens[..prior_fens.len() - 1] {
                                    if let Ok(pp) = Position::from_fen(pf) {
                                        pos.history.push(crate::engine::position::UndoInfo {
                                            mv: crate::engine::types::Move::NONE,
                                            castling: pp.castling,
                                            ep_sq: pp.ep_sq,
                                            half_move: 0,
                                            hash: pp.hash,
                                            pawn_hash: pp.pawn_hash,
                                            mg_score: pp.mg_score,
                                            eg_score: pp.eg_score,
                                            phase: pp.phase,
                                        });
                                    }
                                }
                            }
                            let final_info =
                                engine.search(&mut pos, depth, time_limit_ms, stop_flag, |info| {
                                    let _ = resp_tx.send(EngineResponse::Info {
                                        id,
                                        fen: fen.clone(),
                                        info: info.clone(),
                                    });
                                });
                            let _ = resp_tx.send(EngineResponse::Done {
                                id,
                                fen,
                                info: final_info,
                            });
                        }
                        EngineRequest::Clear => {
                            engine.clear();
                        }
                        EngineRequest::Shutdown => break,
                    }
                }
            })
            .expect("failed to spawn engine worker thread");

        Self {
            tx: req_tx,
            rx: resp_rx,
            current_stop: Arc::new(AtomicBool::new(false)),
            next_id: 0,
            active_id: 0,
            searching: false,
        }
    }

    pub fn stop(&mut self) {
        self.current_stop.store(true, Ordering::Relaxed);
        self.searching = false;
    }

    pub fn analyze(
        &mut self,
        fen: String,
        prior_fens: Vec<String>,
        depth: i32,
        time_limit_ms: u64,
    ) -> u64 {
        self.current_stop.store(true, Ordering::Relaxed);
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.current_stop = Arc::clone(&stop_flag);
        self.next_id += 1;
        let id = self.next_id;
        self.active_id = id;
        self.searching = true;

        let _ = self.tx.send(EngineRequest::Analyze {
            id,
            fen,
            prior_fens,
            depth,
            time_limit_ms,
            stop_flag,
        });
        id
    }

    pub fn clear(&mut self) {
        self.stop();
        let _ = self.tx.send(EngineRequest::Clear);
    }

    pub fn poll(&mut self) -> Vec<EngineResponse> {
        let mut out = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match &msg {
                EngineResponse::Info { id, .. } if *id == self.active_id => {
                    out.push(msg);
                }
                EngineResponse::Done { id, .. } if *id == self.active_id => {
                    self.searching = false;
                    out.push(msg);
                }
                _ => {}
            }
        }
        out
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.current_stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(EngineRequest::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::perft::{perft, perft_checked};
    use super::position::Position;
    use super::search::SearchEngine;
    use super::types::START_FEN;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    #[test]
    fn perft_and_integrity_suites() {
        let suites: [(&str, &str, u32, &[(u32, u64)]); 6] = [
            ("Startpos", START_FEN, 3, &[(1, 20), (2, 400), (3, 8902), (4, 197281)]),
            (
                "Kiwipete",
                "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
                2,
                &[(1, 48), (2, 2039), (3, 97862)],
            ),
            (
                "Position 3",
                "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
                3,
                &[(1, 14), (2, 191), (3, 2812), (4, 43238)],
            ),
            (
                "Position 4",
                "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
                2,
                &[(1, 6), (2, 264), (3, 9467)],
            ),
            (
                "Position 5",
                "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
                2,
                &[(1, 44), (2, 1486), (3, 62379)],
            ),
            (
                "Position 6",
                "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
                2,
                &[(1, 46), (2, 2079), (3, 89890)],
            ),
        ];

        for (name, fen, int_d, checks) in suites {
            let mut pos = Position::from_fen(fen).expect(name);
            assert_eq!(pos.to_fen(), fen, "FEN roundtrip failed for {name}");
            for &(d, expected) in checks {
                let got = if d == int_d {
                    perft_checked(&mut pos, d)
                } else {
                    perft(&mut pos, d)
                };
                assert_eq!(got, expected, "perft failed for {name} d{d}");
            }
        }
    }

    #[test]
    fn tactical_mate_in_2_and_horizon() {
        let mut engine = SearchEngine::new(16);
        let stop = Arc::new(AtomicBool::new(false));

        let mut mate2 = Position::from_fen(
            "r2qkb1r/pp2nppp/3p4/2pNN1B1/2BnP3/3P4/PPP2PPP/R2bK2R w KQkq - 1 10",
        )
        .unwrap();
        let res = engine.search(&mut mate2, 6, 0, stop.clone(), |_| {});
        assert_eq!(res.best_move_uci, "d5f6", "expected Nf6+ mate in 2");
        assert_eq!(res.mate, Some(2));
        assert_eq!(res.pv_san, vec!["Nf6+", "gxf6", "Bxf7#"]);

        let mut free_q = Position::from_fen("4k3/8/8/3q4/8/8/3R4/4K3 w - - 0 1").unwrap();
        let res_q = engine.search(&mut free_q, 4, 0, stop.clone(), |_| {});
        assert_eq!(res_q.best_move_uci, "d2d5");

        // Benchmark startpos depth 9 in release
        let mut sp = Position::startpos();
        let res_sp = engine.search(&mut sp, 9, 0, stop, |_| {});
        println!(
            "Startpos d{}/{} best={} score={}cp nodes={} q={} ttHit={}% nps={} time={}ms pv={}",
            res_sp.depth,
            res_sp.sel_depth,
            res_sp.best_move_uci,
            res_sp.score_cp,
            res_sp.nodes,
            res_sp.q_nodes,
            res_sp.tt_hit_rate,
            res_sp.nps,
            res_sp.elapsed_ms,
            res_sp.pv_san.join(" ")
        );
    }

    #[test]
    fn perft_5_startpos_fast() {
        let mut pos = Position::startpos();
        let t0 = std::time::Instant::now();
        let nodes = perft(&mut pos, 5);
        assert_eq!(nodes, 4_865_609);
        println!(
            "Startpos perft(5) = {} in {}ms",
            nodes,
            t0.elapsed().as_millis()
        );
    }
}
