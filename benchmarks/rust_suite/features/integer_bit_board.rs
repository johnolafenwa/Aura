//! Counts moves on a board kept as bits.
fn knight_moves(at: i64) -> u64 {
    let bit = 1u64 << at;
    let right = (bit >> 1) & 0x7F7F7F7F7F7F7F7F;
    let left = bit.wrapping_mul(2) & 0xFEFEFEFEFEFEFEFE;
    let far_right = (bit >> 2) & 0x3F3F3F3F3F3F3F3F;
    let far_left = bit.wrapping_mul(4) & 0xFCFCFCFCFCFCFCFC;
    let near = left | right;
    let far = far_left | far_right;
    near.wrapping_mul(65536) | (near >> 16) | far.wrapping_mul(256) | (far >> 8)
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let table: Vec<u64> = (0..64).map(knight_moves).collect();
    let mut board: u64 = 1;
    let mut total = 0;
    for i in 0..n {
        let mut left = board;
        let mut next = 0;
        while left != 0 {
            next |= table[left.trailing_zeros() as usize];
            left &= left - 1;
        }
        total += next.count_ones() as i64;
        board = next & ((i as u64).wrapping_mul(0x9E3779B97F4A7C15) | 1);
        if board == 0 {
            board = 1;
        }
    }
    println!("integer_bit_board n={n} total={total} board={board}");
}
