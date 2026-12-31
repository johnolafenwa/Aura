//! Reads rows of a matrix object as spans of its field.
struct Matrix {
    data: Vec<f32>,
    columns: usize,
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut total = 0.0;
    for i in 0..a.len() {
        total += a[i] * b[i];
    }
    total
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let columns = 64;
    let mut data = Vec::new();
    for i in 0..n * columns as i64 {
        data.push((i * 7 % 13) as f32 / 8.0);
    }
    let matrix = Matrix { data, columns };
    let query: Vec<f32> = (0..columns).map(|k| (k % 5) as f32 / 4.0).collect();
    let mut best = 0;
    let mut top = -1.0;
    let mut total = 0.0;
    for _ in 0..4 {
        for row in 0..n as usize {
            let start = row * matrix.columns;
            let score = dot(&matrix.data[start..start + columns], &query);
            total += score as f64;
            if score > top {
                top = score;
                best = row;
            }
        }
    }
    println!("span_of_field n={n} best={best} top={top:.4} total={total:.3}");
}
