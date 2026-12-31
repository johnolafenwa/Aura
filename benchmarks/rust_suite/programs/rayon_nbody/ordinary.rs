//! Gravity between every pair of bodies, one of rayon's demos. Each body's pull is
//! one item of a parallel iterator.
use rayon::prelude::*;

const SOFTENING: f64 = 0.01;
const STEP: f64 = 0.001;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn coordinate(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0 - 0.5
    }
}

#[derive(Clone, Copy)]
struct Body {
    position: [f64; 3],
    velocity: [f64; 3],
    mass: f64,
}

fn pull(body: &Body, bodies: &[Body]) -> [f64; 3] {
    let mut total = [0.0; 3];
    for other in bodies {
        let d = [0, 1, 2].map(|axis| other.position[axis] - body.position[axis]);
        let square = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + SOFTENING;
        let scale = other.mass / (square * square.sqrt());
        for axis in 0..3 {
            total[axis] += d[axis] * scale;
        }
    }
    total
}

fn energy(bodies: &[Body]) -> f64 {
    let mut total = 0.0;
    for (i, body) in bodies.iter().enumerate() {
        let v = body.velocity;
        total += 0.5 * body.mass * (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]);
        for other in &bodies[i + 1..] {
            let d = [0, 1, 2].map(|axis| other.position[axis] - body.position[axis]);
            let square = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + SOFTENING;
            total -= body.mass * other.mass / square.sqrt();
        }
    }
    total
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 61 };
    let mut bodies: Vec<Body> = (0..n)
        .map(|_| Body {
            position: [rng.coordinate(), rng.coordinate(), rng.coordinate()],
            velocity: [0.0; 3],
            mass: (rng.coordinate() + 1.0) / n as f64,
        })
        .collect();
    for _ in 0..steps {
        let pulls: Vec<_> = bodies.par_iter().map(|body| pull(body, &bodies)).collect();
        for (body, pull) in bodies.iter_mut().zip(pulls) {
            for axis in 0..3 {
                body.velocity[axis] += pull[axis] * STEP;
                body.position[axis] += body.velocity[axis] * STEP;
            }
        }
    }
    println!(
        "rayon_nbody bodies={n} steps={steps} energy={:.9}",
        energy(&bodies)
    );
}
