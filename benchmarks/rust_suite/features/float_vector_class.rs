//! Moves a point around with an operator class.
use std::ops::Add;

#[derive(Clone, Copy)]
struct Vector {
    x: f64,
    y: f64,
    z: f64,
}

impl Vector {
    fn length(&self) -> f64 {
        (self.x * self.x + self.y * self.y + self.z * self.z).sqrt()
    }

    fn scaled(&self, by: f64) -> Vector {
        Vector {
            x: self.x * by,
            y: self.y * by,
            z: self.z * by,
        }
    }
}

impl Add for Vector {
    type Output = Vector;

    fn add(self, other: Vector) -> Vector {
        Vector {
            x: self.x + other.x,
            y: self.y + other.y,
            z: self.z + other.z,
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut position = Vector {
        x: 1.0,
        y: 2.0,
        z: 3.0,
    };
    let mut speed = Vector {
        x: 0.1,
        y: -0.2,
        z: 0.05,
    };
    let mut path = 0.0;
    for _ in 0..n {
        let pull = position.scaled(-0.01 / position.length());
        speed = speed + pull;
        position = position + speed;
        path += speed.length();
    }
    println!(
        "float_vector_class n={n} path={path:.6} x={:.6}",
        position.x
    );
}
