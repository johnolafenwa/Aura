//! Reads boxes kept as pairs of corner pairs.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 23;
    let mut boxes: Vec<((i64, i64), (i64, i64))> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        let x = seed % 100;
        let y = seed / 128 % 100;
        boxes.push(((x, y), (x + seed % 9, y + seed % 5)));
    }
    let mut area = 0;
    let mut inside = 0;
    for &((left, top), (right, bottom)) in &boxes {
        area += (right - left) * (bottom - top);
        if left <= 50 && right >= 50 && top <= 50 && bottom >= 50 {
            inside += 1;
        }
    }
    println!("tuple_nested_unpack n={n} area={area} inside={inside}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
