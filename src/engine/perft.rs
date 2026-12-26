use crate::engine::position::Position;
use crate::engine::types::MoveList;

pub fn perft(pos: &mut Position, depth: u32) -> u64 {
    if depth == 0 {
        return 1;
    }
    let mut list = MoveList::new();
    pos.generate_moves(&mut list, false);

    if depth == 1 {
        let mut nodes = 0u64;
        for &m in list.as_slice() {
            if pos.make_move(m) {
                nodes += 1;
            }
            pos.unmake_move();
        }
        return nodes;
    }

    let mut nodes = 0u64;
    for &m in list.as_slice() {
        if pos.make_move(m) {
            nodes += perft(pos, depth - 1);
        }
        pos.unmake_move();
    }
    nodes
}

#[cfg(test)]
pub fn perft_checked(pos: &mut Position, depth: u32) -> u64 {
    if depth == 0 {
        pos.check_integrity();
        return 1;
    }
    let mut list = MoveList::new();
    pos.generate_moves(&mut list, false);
    let mut nodes = 0u64;
    for &m in list.as_slice() {
        if pos.make_move(m) {
            pos.check_integrity();
            nodes += perft_checked(pos, depth - 1);
        }
        pos.unmake_move();
        pos.check_integrity();
    }
    nodes
}
