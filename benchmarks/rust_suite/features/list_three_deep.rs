//! Updates a block of numbers three lists deep.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let n = n as usize;
    let mut block: Vec<Vec<Vec<f64>>> = Vec::new();
    for i in 0..n {
        let mut plane = Vec::new();
        for j in 0..16 {
            plane.push((0..32).map(|k| (i * j + k) as f64).collect());
        }
        block.push(plane);
    }
    for round in 0..20 {
        for i in 0..n {
            for j in 0..16 {
                for k in 0..32 {
                    block[i][j][k] = block[i][j][k] * 0.5 + (round + k) as f64;
                }
            }
        }
    }
    let mut total = 0.0;
    for plane in &block {
        for row in plane {
            for value in row {
                total += value;
            }
        }
    }
    println!("list_three_deep n={n} total={total:.4}");
}
