//! Takes rows out of an Array and puts changed rows back.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let rows = 64;
    let columns = 128;
    let mut table = vec![0.0f32; rows * columns];
    for row in 0..rows {
        for column in 0..columns {
            table[row * columns + column] = ((row * 3 + column) % 7) as f32;
        }
    }
    let mut total = 0.0;
    for round in 0..n {
        for row in 0..rows {
            let line: Vec<f32> = table[row * columns..(row + 1) * columns]
                .iter()
                .map(|value| value * 0.5)
                .collect();
            total += line.iter().sum::<f32>() as f64;
            let shifted: Vec<f32> = line
                .iter()
                .map(|value| value + (round % 3) as f32)
                .collect();
            let next = (row + 1) % rows;
            table[next * columns..(next + 1) * columns].copy_from_slice(&shifted);
        }
    }
    println!("array_row_slices n={n} total={total:.2}");
}
