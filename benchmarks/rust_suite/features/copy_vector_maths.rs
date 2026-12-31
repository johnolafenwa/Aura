//! Adds and scales small vectors with operators.
#[derive(Clone, Copy)]
struct Vector {
    x: f64,
    y: f64,
    z: f64,
}

impl Vector {
    fn dot(self, other: Vector) -> f64 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }

    fn scaled(self, factor: f64) -> Vector {
        Vector {
            x: self.x * factor,
            y: self.y * factor,
            z: self.z * factor,
        }
    }
}

impl std::ops::Add for Vector {
    type Output = Vector;

    fn add(self, rhs: Vector) -> Vector {
        Vector {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
            z: self.z + rhs.z,
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 43;
    let mut vectors = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        vectors.push(Vector {
            x: (seed % 10) as f64,
            y: (seed % 7) as f64,
            z: (seed % 3) as f64,
        });
    }
    let mut middle = Vector {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let mut spin = 0.0;
    for _ in 0..5 {
        for &vector in &vectors {
            middle = middle + vector.scaled(0.25);
            spin += middle.dot(vector) * 0.001;
        }
    }
    println!(
        "copy_vector_maths n={n} x={:.2} y={:.2} z={:.2} spin={spin:.3}",
        middle.x, middle.y, middle.z
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
