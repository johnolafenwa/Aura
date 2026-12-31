//! Turns rows of scores into probabilities, as a model's last layer does.
fn softmax(row: &mut [f32]) {
    let mut top = row[0];
    for &value in row.iter() {
        top = top.max(value);
    }
    let mut total = 0.0;
    for value in row.iter_mut() {
        *value = ((*value - top) as f64).exp() as f32;
        total += *value;
    }
    for value in row {
        *value /= total;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut check = 0.0;
    for i in 0..n {
        let mut row: Vec<f32> = (0..64).map(|k| ((i + k * 7) % 23) as f32 / 5.0).collect();
        softmax(&mut row);
        check += row[(i % 64) as usize] as f64;
    }
    println!("float_softmax n={n} check={check:.4}");
}
