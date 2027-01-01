//! Adds up areas of shapes kept as enum values.
use std::f64::consts::PI;

enum Shape {
    Circle(f64),
    Square(f64),
    Rect(f64, f64),
    Nothing,
}

fn area(shape: &Shape) -> f64 {
    match shape {
        Shape::Circle(radius) => PI * radius * radius,
        Shape::Square(side) => side * side,
        Shape::Rect(width, height) => width * height,
        Shape::Nothing => 0.0,
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut shapes = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        let size = (seed % 20) as f64;
        shapes.push(match seed / 64 % 4 {
            0 => Shape::Circle(size),
            1 => Shape::Square(size),
            2 => Shape::Rect(size, size + 1.0),
            _ => Shape::Nothing,
        });
    }
    let mut total = 0.0;
    for _ in 0..5 {
        for shape in &shapes {
            total += area(shape);
        }
    }
    println!("enum_shapes_area n={n} total={total:.2}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
