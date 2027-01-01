//! Moves and measures a drawing made of different shapes without moving anything: every
//! shape keeps its first bounds and area, and one shift applies to the whole drawing.
use std::f64::consts::{PI, TAU};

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
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

#[derive(Clone, Copy)]
struct Shape {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    area: f64,
}

fn polygon(x: f64, y: f64, sides: i64) -> Shape {
    let corner = |side: i64| {
        let angle = TAU * side as f64 / sides as f64;
        (x + 15.0 * angle.cos(), y + 15.0 * angle.sin())
    };
    let mut last = corner(sides - 1);
    let (left, top) = corner(0);
    let mut shape = Shape {
        left,
        top,
        right: left,
        bottom: top,
        area: 0.0,
    };
    for side in 0..sides {
        let point = corner(side);
        shape.left = shape.left.min(point.0);
        shape.top = shape.top.min(point.1);
        shape.right = shape.right.max(point.0);
        shape.bottom = shape.bottom.max(point.1);
        shape.area += last.0 * point.1 - point.0 * last.1;
        last = point;
    }
    shape.area = shape.area.abs() / 2.0;
    shape
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let frames: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 211 };
    let mut shapes = Vec::with_capacity(count);
    for _ in 0..count {
        let kind = rng.next() % 3;
        let x = rng.unit() * 1000.0;
        let y = rng.unit() * 1000.0;
        shapes.push(if kind == 0 {
            let r = rng.unit() * 20.0;
            Shape {
                left: x - r,
                top: y - r,
                right: x + r,
                bottom: y + r,
                area: PI * r * r,
            }
        } else if kind == 1 {
            let (width, height) = (rng.unit() * 40.0, rng.unit() * 40.0);
            Shape {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
                area: width * height,
            }
        } else {
            polygon(x, y, 3 + rng.next() % 5)
        });
    }
    let mut whole = shapes[0];
    for shape in &shapes {
        whole.left = whole.left.min(shape.left);
        whole.top = whole.top.min(shape.top);
        whole.right = whole.right.max(shape.right);
        whole.bottom = whole.bottom.max(shape.bottom);
    }
    let (mut x, mut y) = (0.0, 0.0);
    let mut area = 0.0;
    let mut visible = 0;
    let (mut dx, mut dy) = (0.0, 0.0);
    for _ in 0..frames {
        dx = rng.unit() * 2.0 - 1.0;
        dy = rng.unit() * 2.0 - 1.0;
        x += dx;
        y += dy;
        for shape in &shapes {
            let inside = (shape.right + x > 0.0)
                & (shape.left + x < 800.0)
                & (shape.bottom + y > 0.0)
                & (shape.top + y < 600.0);
            visible += inside as usize;
            area += if inside { shape.area } else { 0.0 };
        }
    }
    // The drawing's size counts where the first shape was before the last move.
    let first = &shapes[0];
    let width = whole.right.max(first.right - dx) - whole.left.min(first.left - dx);
    let height = whole.bottom.max(first.bottom - dy) - whole.top.min(first.top - dy);
    println!("shape_scene count={count} frames={frames} visible={visible} area={area:.3} size={width:.6}x{height:.6}");
}
