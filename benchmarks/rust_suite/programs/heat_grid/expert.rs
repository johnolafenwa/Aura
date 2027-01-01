//! Spreads heat over a metal plate with whole rows at a time, and measures the change
//! only in the last step.
fn start_plate(size: usize) -> Vec<f64> {
    let mut plate = vec![0.0; size * size];
    for i in 0..size {
        plate[i] = 100.0;
        plate[i * size] = 75.0;
        plate[i * size + size - 1] = 50.0;
    }
    plate
}

fn spread_row(up: &[f64], here: &[f64], down: &[f64], next: &mut [f64]) {
    let inner = next.len();
    let (left, middle, right) = (&here[..inner], &here[1..inner + 1], &here[2..inner + 2]);
    for i in 0..inner {
        let around = up[..inner][i] + down[..inner][i] + left[i] + right[i];
        next[i] = middle[i] + 0.2 * (around - 4.0 * middle[i]);
    }
}

fn spread(plate: &[f64], next: &mut [f64], size: usize) {
    for row in 1..size - 1 {
        let line = |row: usize| &plate[row * size..(row + 1) * size];
        let target = &mut next[row * size + 1..(row + 1) * size - 1];
        spread_row(
            &line(row - 1)[1..size - 1],
            line(row),
            &line(row + 1)[1..size - 1],
            target,
        );
    }
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut plate = start_plate(size);
    let mut next = plate.clone();
    for _ in 0..steps / 2 {
        spread(&plate, &mut next, size);
        spread(&next, &mut plate, size);
    }
    let change = plate
        .iter()
        .zip(&next)
        .fold(0.0f64, |most, (a, b)| most.max((a - b).abs()));
    println!(
        "heat_grid size={size} steps={steps} change={change:.9} middle={:.9} mean={:.9}",
        plate[size / 4 * size + size / 2],
        plate.iter().sum::<f64>() / (size * size) as f64
    );
}
