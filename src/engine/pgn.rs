use crate::engine::position::Position;
use crate::engine::types::{Color, START_FEN};

pub fn export_pgn(initial_fen: &str, moves_san: &[String], white: &str, black: &str) -> String {
    let mut pos = Position::from_fen(initial_fen).unwrap_or_else(|_| Position::startpos());
    let mut result = "*";
    for san in moves_san {
        if let Ok(m) = pos.parse_san(san) {
            pos.make_move(m);
        } else {
            break;
        }
    }
    let legals = pos.legal_moves();
    if legals.is_empty() {
        if pos.side_in_check() {
            result = if pos.side == Color::White {
                "0-1"
            } else {
                "1-0"
            };
        } else {
            result = "1/2-1/2";
        }
    } else if pos.half_move >= 100 || pos.is_insufficient_material() || pos.repetition_count() >= 3
    {
        result = "1/2-1/2";
    }

    let mut out = String::new();
    out.push_str("[Event \"Walnut Chess Portable Game\"]\n");
    out.push_str("[Site \"Local\"]\n");
    out.push_str(&format!("[White \"{white}\"]\n"));
    out.push_str(&format!("[Black \"{black}\"]\n"));
    out.push_str(&format!("[Result \"{result}\"]\n"));
    if initial_fen != START_FEN {
        out.push_str("[SetUp \"1\"]\n");
        out.push_str(&format!("[FEN \"{initial_fen}\"]\n"));
    }
    out.push('\n');

    let mut start_pos = Position::from_fen(initial_fen).unwrap_or_else(|_| Position::startpos());
    let mut line = String::new();
    let mut move_no = start_pos.full_move;
    let mut side = start_pos.side;

    for (i, san) in moves_san.iter().enumerate() {
        let token = if side == Color::White {
            format!("{move_no}. {san}")
        } else if i == 0 {
            format!("{move_no}... {san}")
        } else {
            san.clone()
        };
        if !line.is_empty() && line.len() + token.len() + 1 > 80 {
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&token);

        if side == Color::Black {
            move_no += 1;
        }
        side = side.flip();
        let _ = &mut start_pos;
    }

    if !line.is_empty() && line.len() + result.len() + 1 > 80 {
        out.push_str(&line);
        out.push('\n');
        line.clear();
    }
    if !line.is_empty() {
        line.push(' ');
    }
    line.push_str(result);
    out.push_str(&line);
    out.push('\n');
    out
}

pub fn parse_pgn(pgn: &str) -> Result<(String, Vec<String>), String> {
    let trimmed = pgn.trim();
    if trimmed.is_empty() {
        return Err("PGN is empty.".to_string());
    }

    let mut initial_fen = START_FEN.to_string();
    let mut body = String::new();

    for line in trimmed.lines() {
        let l = line.trim();
        if l.starts_with('[') && l.ends_with(']') {
            if let Some(rest) = l.strip_prefix("[FEN \"") {
                if let Some(fen) = rest.strip_suffix("\"]") {
                    initial_fen = fen.to_string();
                }
            }
        } else if !l.is_empty() {
            body.push_str(l);
            body.push(' ');
        }
    }

    // Strip {...} comments and ; line comments and (...) variations (simple linear pass)
    let mut cleaned = String::with_capacity(body.len());
    let mut brace_depth = 0usize;
    let mut paren_depth = 0usize;
    for ch in body.chars() {
        match ch {
            '{' => brace_depth += 1,
            '}' => brace_depth = brace_depth.saturating_sub(1),
            '(' if brace_depth == 0 => paren_depth += 1,
            ')' if brace_depth == 0 => paren_depth = paren_depth.saturating_sub(1),
            _ if brace_depth == 0 && paren_depth == 0 => cleaned.push(ch),
            _ => {}
        }
    }

    let mut pos = Position::from_fen(&initial_fen)?;
    let mut moves_san = Vec::new();

    for raw in cleaned.split_whitespace() {
        // Skip results, NAGs, move numbers
        if matches!(raw, "1-0" | "0-1" | "1/2-1/2" | "*") || raw.starts_with('$') {
            continue;
        }
        let tok = if let Some(dot_idx) = raw.rfind('.') {
            &raw[dot_idx + 1..]
        } else {
            raw
        };
        if tok.is_empty() || tok.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let mv = pos.parse_san(tok)?;
        let canonical = pos.move_to_san(mv);
        pos.make_move(mv);
        moves_san.push(canonical);
    }

    Ok((initial_fen, moves_san))
}
