//! Spreads heat over a grid held in an Array.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let size = 100;
    let mut grid = vec![0.0f64; size * size];
    let mut after = vec![0.0f64; size * size];
    grid[50 * size + 50] = 1000.0;
    grid[20 * size + 70] = 500.0;
    for _ in 0..n {
        for row in 1..size - 1 {
            for column in 1..size - 1 {
                let at = row * size + column;
                let near = grid[at - size] + grid[at + size] + grid[at - 1] + grid[at + 1];
                after[at] = grid[at] * 0.6 + near * 0.1;
            }
        }
        for row in 1..size - 1 {
            for column in 1..size - 1 {
                grid[row * size + column] = after[row * size + column];
            }
        }
    }
    println!(
        "array_grid_loops n={n} total={:.6} middle={:.6}",
        grid.iter().sum::<f64>(),
        grid[50 * size + 50]
    );
}
