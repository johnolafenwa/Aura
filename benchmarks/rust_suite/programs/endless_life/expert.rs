//! Conway's game of life on a board that grows as far as life can reach: one bit for each
//! cell, and 64 cells at a time.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

/// Counts the eight neighbours of 64 cells with one-bit adders.
fn next_word(above: [u64; 3], row: [u64; 3], below: [u64; 3]) -> u64 {
    let west = |line: [u64; 3]| line[1] << 1 | line[0] >> 63;
    let east = |line: [u64; 3]| line[1] >> 1 | line[2] << 63;
    let add = |a: u64, b: u64, c: u64| (a ^ b ^ c, (a & b) | (c & (a ^ b)));
    let (one_a, two_a) = add(west(above), above[1], east(above));
    let (one_b, two_b) = add(west(below), below[1], east(below));
    let (one_c, two_c) = (west(row) ^ east(row), west(row) & east(row));
    let (ones, two_d) = add(one_a, one_b, one_c);
    let (twos, four_a) = add(two_a, two_b, two_c);
    let four_b = twos & two_d;
    let twos = twos ^ two_d;
    twos & !(four_a | four_b) & (ones | row[1])
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 193 };
    // Life moves at most one cell in a step. The last word on each side stays empty.
    let shift = (steps / 64 + 2) * 64;
    let width = (size + 2 * shift).div_ceil(64);
    let height = size + 2 * shift;
    let mut board = vec![0u64; width * height];
    for x in 0..size {
        for y in 0..size {
            if rng.next() % 3 == 0 {
                board[(x + shift) * width + (y + shift) / 64] |= 1 << ((y + shift) % 64);
            }
        }
    }
    let alive = |board: &[u64]| {
        board
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum::<usize>()
    };
    let mut most = alive(&board);
    let mut next = board.clone();
    for step in 1..=steps {
        let mut living = 0;
        for x in shift - step..shift + size + step {
            let line = |x: usize| &board[x * width..(x + 1) * width];
            let (above, row, below) = (line(x - 1), line(x), line(x + 1));
            let target = &mut next[x * width..(x + 1) * width];
            for at in 1..width - 1 {
                let near = |line: &[u64]| [line[at - 1], line[at], line[at + 1]];
                target[at] = next_word(near(above), near(row), near(below));
                living += target[at].count_ones() as usize;
            }
        }
        std::mem::swap(&mut board, &mut next);
        most = most.max(living);
    }
    let mut left = 0;
    let mut right = 0;
    let mut sum = 0;
    for x in 0..height {
        for at in 0..width {
            let mut word = board[x * width + at];
            while word != 0 {
                let y = (at * 64 + word.trailing_zeros() as usize) as i64 - shift as i64;
                let x = x as i64 - shift as i64;
                left = left.min(x);
                right = right.max(x);
                sum += (x * 31 + y) * (x * 31 + y) % 1000003;
                word &= word - 1;
            }
        }
    }
    println!(
        "endless_life size={size} steps={steps} living={} most={most} from={left} to={right} sum={sum}",
        alive(&board)
    );
}
