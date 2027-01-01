//! Conway's game of life on a wrapped square board. Rows run in parallel into a
//! second board that is reused, and the inside of a row has no wrapped index, so
//! the compiler can use vector instructions.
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

fn rule(neighbors: u8, cell: u8) -> u8 {
    ((neighbors == 3) | ((neighbors == 2) & (cell == 1))) as u8
}

fn step(board: &[u8], next: &mut [u8], size: usize) {
    let row = |y: usize| &board[y * size..][..size];
    next.par_chunks_exact_mut(size)
        .enumerate()
        .for_each(|(y, out)| {
            let above = row((y + size - 1) % size);
            let here = row(y);
            let below = row((y + 1) % size);
            let column = |x: usize| above[x] + here[x] + below[x];
            let last = size - 1;
            out[0] = rule(
                column(last) + column(0) + column(1 % size) - here[0],
                here[0],
            );
            out[last] = rule(
                column(last.saturating_sub(1)) + column(last) + column(0) - here[last],
                here[last],
            );
            for (((out, a), h), b) in out[1..last]
                .iter_mut()
                .zip(above.windows(3))
                .zip(here.windows(3))
                .zip(below.windows(3))
            {
                let neighbors = a[0] + a[1] + a[2] + h[0] + h[2] + b[0] + b[1] + b[2];
                *out = rule(neighbors, h[1]);
            }
        });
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
    let mut next = vec![0; size * size];
    for _ in 0..steps {
        step(&board, &mut next, size);
        std::mem::swap(&mut board, &mut next);
    }
    let alive: u64 = board.iter().map(|cell| *cell as u64).sum();
    println!(
        "rayon_life size={size} steps={steps} alive={alive} checksum={}",
        checksum(&board, size)
    );
}
