//! Gravity between every pair of bodies. Each coordinate has its own array and the
//! sums run in four lanes, so the compiler can use vector instructions.
use rayon::prelude::*;

const SOFTENING: f64 = 0.01;
const STEP: f64 = 0.001;
const LANES: usize = 4;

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

struct Bodies {
    position: [Vec<f64>; 3],
    velocity: [Vec<f64>; 3],
    mass: Vec<f64>,
}

impl Bodies {
    /// Adds what the bodies from `first` on do to a point, lane by lane.
    #[inline(always)]
    fn sum<const N: usize>(
        &self,
        first: usize,
        point: [f64; 3],
        term: impl Fn([f64; 3], f64, f64) -> [f64; N],
    ) -> [f64; N] {
        let [x, y, z] = [0, 1, 2].map(|axis| &self.position[axis][first..]);
        let mass = &self.mass[first..];
        let mut lanes = [[0.0; LANES]; N];
        let whole = mass.len() / LANES * LANES;
        let chunks = x[..whole]
            .chunks_exact(LANES)
            .zip(y[..whole].chunks_exact(LANES))
            .zip(z[..whole].chunks_exact(LANES))
            .zip(mass[..whole].chunks_exact(LANES));
        for (((x, y), z), mass) in chunks {
            for lane in 0..LANES {
                let d = [x[lane] - point[0], y[lane] - point[1], z[lane] - point[2]];
                let square = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + SOFTENING;
                let value = term(d, square, mass[lane]);
                for k in 0..N {
                    lanes[k][lane] += value[k];
                }
            }
        }
        let mut total = lanes.map(|lane| lane.iter().sum::<f64>());
        for j in whole..mass.len() {
            let d = [x[j] - point[0], y[j] - point[1], z[j] - point[2]];
            let square = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + SOFTENING;
            let value = term(d, square, mass[j]);
            for k in 0..N {
                total[k] += value[k];
            }
        }
        total
    }

    fn at(&self, i: usize) -> [f64; 3] {
        [0, 1, 2].map(|axis| self.position[axis][i])
    }

    fn pull(&self, i: usize) -> [f64; 3] {
        self.sum(0, self.at(i), |d, square, mass| {
            let scale = mass / (square * square.sqrt());
            d.map(|part| part * scale)
        })
    }

    fn energy(&self) -> f64 {
        (0..self.mass.len())
            .into_par_iter()
            .map(|i| {
                let speed: f64 = self.velocity.iter().map(|v| v[i] * v[i]).sum();
                let [near] = self.sum(i + 1, self.at(i), |_, square, mass| [mass / square.sqrt()]);
                self.mass[i] * (0.5 * speed - near)
            })
            .sum()
    }
}

fn main() {
    let n: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let steps: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 61 };
    let mut bodies = Bodies {
        position: [0; 3].map(|_| vec![0.0; n]),
        velocity: [0; 3].map(|_| vec![0.0; n]),
        mass: vec![0.0; n],
    };
    for i in 0..n {
        for axis in 0..3 {
            bodies.position[axis][i] = rng.coordinate();
        }
        bodies.mass[i] = (rng.coordinate() + 1.0) / n as f64;
    }
    let mut pulls = vec![[0.0; 3]; n];
    for _ in 0..steps {
        pulls
            .par_iter_mut()
            .enumerate()
            .for_each(|(i, pull)| *pull = bodies.pull(i));
        for axis in 0..3 {
            let moving = bodies.velocity[axis]
                .iter_mut()
                .zip(&mut bodies.position[axis]);
            for ((velocity, position), pull) in moving.zip(&pulls) {
                *velocity += pull[axis] * STEP;
                *position += *velocity * STEP;
            }
        }
    }
    println!(
        "rayon_nbody bodies={n} steps={steps} energy={:.9}",
        bodies.energy()
    );
}
