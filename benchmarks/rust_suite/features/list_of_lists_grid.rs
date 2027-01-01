//! Smooths a grid kept as a list of lists.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let n = n as usize;
    let mut seed = 7;
    let mut grid: Vec<Vec<i64>> = Vec::new();
    for _ in 0..n {
        let mut row = Vec::new();
        for _ in 0..200 {
            seed = step(seed);
            row.push(seed % 256);
        }
        grid.push(row);
    }
    let mut next = grid.clone();
    for _ in 0..4 {
        for y in 1..n - 1 {
            for x in 1..199 {
                let around = grid[y - 1][x] + grid[y + 1][x] + grid[y][x - 1] + grid[y][x + 1];
                next[y][x] = (around + grid[y][x] * 4) / 8;
            }
        }
        grid = next.clone();
    }
    let total: i64 = grid.iter().flatten().sum();
    println!(
        "list_of_lists_grid n={n} total={total} middle={}",
        grid[n / 2][100]
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
