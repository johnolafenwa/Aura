//! Changes several fields through one view of an element.
struct Body {
    name: String,
    mass: f64,
    speed: f64,
    trail: Vec<f64>,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut bodies = Vec::new();
    for i in 0..n / 10 + 1 {
        bodies.push(Body {
            name: format!("b{i}"),
            mass: 1.0 + (i % 5) as f64,
            speed: 0.0,
            trail: Vec::new(),
        });
    }
    let mut seed = 31;
    for _ in 0..n {
        seed = step(seed);
        let at = (seed % bodies.len() as i64) as usize;
        let body = &mut bodies[at];
        body.speed += (seed % 11 - 5) as f64 / body.mass;
        body.trail.push(body.speed);
        if body.trail.len() > 16 {
            body.trail.clear();
        }
    }
    let mut points = 0;
    let mut total = 0.0;
    for body in &bodies {
        points += body.trail.len() + body.name.len();
        for value in &body.trail {
            total += value;
        }
    }
    println!("object_view_updates n={n} points={points} total={total:.4}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
