//! Conway's game of life on a wrapped square board, one of rayon's demos. Every
//! cell of the next board is one item of a parallel iterator.
use rayon::prelude::*;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn step(board: &[u8], size: usize) -> Vec<u8> {
    (0..size * size)
        .into_par_iter()
        .map(|cell| {
            let (y, x) = (cell / size, cell % size);
            let (up, down) = ((y + size - 1) % size, (y + 1) % size);
            let (left, right) = ((x + size - 1) % size, (x + 1) % size);
            let neighbors = board[up * size + left]
                + board[up * size + x]
                + board[up * size + right]
                + board[y * size + left]
                + board[y * size + right]
                + board[down * size + left]
                + board[down * size + x]
                + board[down * size + right];
            (neighbors == 3 || neighbors == 2 && board[cell] == 1) as u8
        })
        .collect()
}

// The same four bands as the Aura version, so that the checksums agree.
fn checksum(board: &[u8], size: usize) -> u64 {
    (0..4).fold(0, |sum, band| {
        let cells = &board[size * band / 4 * size..size * (band + 1) / 4 * size];
        let part = cells
            .iter()
            .fold(0, |part, cell| (part * 31 + *cell as u64) % 1000000007);
        (sum * 31 + part) % 1000000007
    })
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 53 };
    let mut board: Vec<u8> = (0..size * size)
        .map(|_| (rng.next() % 3 == 0) as u8)
        .collect();
    for _ in 0..steps {
        board = step(&board, size);
    }
    let alive: u64 = board.iter().map(|cell| *cell as u64).sum();
    println!(
        "rayon_life size={size} steps={steps} alive={alive} checksum={}",
        checksum(&board, size)
    );
}
