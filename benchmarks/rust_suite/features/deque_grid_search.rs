//! Walks a maze outwards with a deque of positions.
use std::collections::VecDeque;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut far = vec![vec![-1i64; n as usize]; n as usize];
    let mut queue = VecDeque::new();
    far[0][0] = 0;
    queue.push_back((0i64, 0i64));
    let mut total = 0;
    while let Some((row, column)) = queue.pop_front() {
        let distance = far[row as usize][column as usize];
        total += distance;
        for (down, right) in vec![(1, 0), (0, 1), (-1, 0), (0, -1)] {
            let next_row = row + down;
            let next_column = column + right;
            if next_row < 0 || next_column < 0 || next_row >= n || next_column >= n {
                continue;
            }
            if far[next_row as usize][next_column as usize] >= 0
                || next_row * 7 % 5 == 3 && next_column % 9 != 4
            {
                continue;
            }
            far[next_row as usize][next_column as usize] = distance + 1;
            queue.push_back((next_row, next_column));
        }
    }
    println!(
        "deque_grid_search n={n} total={total} corner={}",
        far[n as usize - 1][n as usize - 1]
    );
}
