//! Moves a list of (position, speed) pairs in place.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 41;
    let mut bodies: Vec<(f64, f64)> = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        bodies.push(((seed % 1000) as f64, (seed % 7 - 3) as f64));
    }
    for _ in 0..4 {
        for body in &mut bodies {
            let (place, speed) = *body;
            if place > 990.0 || place < 10.0 {
                *body = (place - speed * 0.5, -speed);
            } else {
                *body = (place + speed * 0.5, speed);
            }
        }
    }
    let mut total = 0.0;
    let mut energy = 0.0;
    for &(place, speed) in &bodies {
        total += place;
        energy += speed * speed;
    }
    println!("tuple_mut_loop n={n} total={total:.1} energy={energy:.1}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
