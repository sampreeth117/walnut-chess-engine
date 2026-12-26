# Walnut Chess Engine (Portable Rust Edition)

A portable, zero-installer **pure Rust** desktop chess studio featuring Pass-and-Play, a grandmaster-style bitboard analysis engine, crisp vector-rendered Staunton pieces, offline synthesized wooden audio, and Warm Walnut / Slate / Emerald themes.

## Features

- **Portable Single Executable (`walnut-chess.exe`)**: Double-click to run on Windows 10/11 — no installer, no WebView2, no external DLLs. Game saves and preferences persist beside the `.exe` in `walnut-chess-data.json`.
- **Two Modes (Separate Persistence)**:
  - **Pass & Play**: Auto-flip toggle, manual flip, undo, full move history navigation (`|< < > >|`, click any ply, arrow/Home/End keys), captured pieces & material advantage, click & drag moves, and promotion picker.
  - **Engine & Analysis**: Play as White, Play as Black, or free Analysis with animated vertical evaluation bar, best-move vector arrow, depth slider (`1–12`), live SAN Principal Variation, PeSTO MG/EG phase bar, `Nodes / NPS / TT Hit / Q-Nodes` telemetry, and **Play Engine Best Move**.
- **FEN / PGN Drawer**: Load/copy FEN & PGN plus quick tactical and endgame presets.
- **Offline Wooden Audio**: In-memory synthesized PCM WAV sounds played via native Windows `winmm.dll`.
- **Themes**: Walnut (default), Slate, and Emerald.

## Pure-Rust Bitboard Engine (`src/engine/`)

- 64-bit bitboards + mailbox board, branchless ray-XOR sliding attacks (L1-resident, zero magic collisions).
- Verified against canonical Perft suites (Startpos `d1–d5`, Kiwipete `d1–d3`, Positions 3–6) with full incremental Zobrist, pawn-hash, PeSTO, and bitboard↔mailbox integrity checks.
- **Evaluation**: Authentic PeSTO/Rofchade tapered MG/EG tables + cached pawn structure (doubled, isolated, passed + protected passers, endgame king proximity), bishop pair, safe piece mobility, open/semi-open rook files, rook on 7th, king pawn shield, and non-linear king-zone attack safety.
- **Search**: Iterative deepening with Aspiration Windows, PVS, Null-Move Pruning, Reverse Futility Pruning, IIR, Check Extensions, Futility & Late Move Pruning, Late Move Reductions, SEE + MVV-LVA capture ordering, 2-slot Killer Moves, Counter-move Heuristic, Gravity History Heuristic, 64 MB Zobrist Transposition Table (storing static eval & mate-adjusted bounds), and Quiescence Search (check evasions + SEE pruning + delta pruning).

## Build

```bash
# Run perft, integrity, and tactical tests + benchmark
cargo test --release -- --nocapture

# Build portable Windows executable (from Linux with mingw-w64)
cargo build --release --target x86_64-pc-windows-gnu
# Output: target/x86_64-pc-windows-gnu/release/walnut-chess.exe
```

## License

MIT — Personal / non-commercial use welcome.
