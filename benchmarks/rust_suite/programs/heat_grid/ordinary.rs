//! Spreads heat over a metal plate until it settles, on a two-dimensional array.
use ndarray::Array2;

fn start_plate(size: usize) -> Array2<f64> {
    let mut plate = Array2::zeros((size, size));
    for i in 0..size {
        plate[[0, i]] = 100.0;
        plate[[i, 0]] = 75.0;
        plate[[i, size - 1]] = 50.0;
    }
    plate
}

/// Writes one step into `next` and returns the largest change.
fn spread(plate: &Array2<f64>, next: &mut Array2<f64>, size: usize) -> f64 {
    let mut change: f64 = 0.0;
    for row in 1..size - 1 {
        for column in 1..size - 1 {
            let old = plate[[row, column]];
            let around = plate[[row - 1, column]]
                + plate[[row + 1, column]]
                + plate[[row, column - 1]]
                + plate[[row, column + 1]];
            let new = old + 0.2 * (around - 4.0 * old);
            next[[row, column]] = new;
            change = change.max((new - old).abs());
        }
    }
    change
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut plate = start_plate(size);
    let mut next = plate.clone();
    let mut change = 0.0;
    for _ in 0..steps / 2 {
        spread(&plate, &mut next, size);
        change = spread(&next, &mut plate, size);
    }
    println!(
        "heat_grid size={size} steps={steps} change={change:.9} middle={:.9} mean={:.9}",
        plate[[size / 4, size / 2]],
        plate.mean().unwrap()
    );
}
