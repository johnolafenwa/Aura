//! Moves and measures a drawing made of different shapes, each behind one shared trait.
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
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Bounds {
    fn join(self, other: Bounds) -> Bounds {
        Bounds {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

trait Shape {
    fn area(&self) -> f64;
    fn bounds(&self) -> Bounds;
    fn shift(&mut self, dx: f64, dy: f64);
}

struct Circle {
    x: f64,
    y: f64,
    radius: f64,
}

struct Rectangle {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

struct Polygon {
    points: Vec<(f64, f64)>,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        PI * self.radius * self.radius
    }

    fn bounds(&self) -> Bounds {
        Bounds {
            left: self.x - self.radius,
            top: self.y - self.radius,
            right: self.x + self.radius,
            bottom: self.y + self.radius,
        }
    }

    fn shift(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
    }
}

impl Shape for Rectangle {
    fn area(&self) -> f64 {
        self.width * self.height
    }

    fn bounds(&self) -> Bounds {
        Bounds {
            left: self.x,
            top: self.y,
            right: self.x + self.width,
            bottom: self.y + self.height,
        }
    }

    fn shift(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
    }
}

impl Shape for Polygon {
    fn area(&self) -> f64 {
        let mut twice = 0.0;
        let mut last = self.points[self.points.len() - 1];
        for &point in &self.points {
            twice += last.0 * point.1 - point.0 * last.1;
            last = point;
        }
        twice.abs() / 2.0
    }

    fn bounds(&self) -> Bounds {
        let (x, y) = self.points[0];
        let mut bounds = Bounds {
            left: x,
            top: y,
            right: x,
            bottom: y,
        };
        for &(x, y) in &self.points {
            bounds = bounds.join(Bounds {
                left: x,
                top: y,
                right: x,
                bottom: y,
            });
        }
        bounds
    }

    fn shift(&mut self, dx: f64, dy: f64) {
        for point in &mut self.points {
            *point = (point.0 + dx, point.1 + dy);
        }
    }
}

fn make_scene(count: usize, rng: &mut Rng) -> Vec<Box<dyn Shape>> {
    let mut scene: Vec<Box<dyn Shape>> = Vec::new();
    for _ in 0..count {
        let kind = rng.next() % 3;
        let x = rng.unit() * 1000.0;
        let y = rng.unit() * 1000.0;
        if kind == 0 {
            scene.push(Box::new(Circle {
                x,
                y,
                radius: rng.unit() * 20.0,
            }));
        } else if kind == 1 {
            let width = rng.unit() * 40.0;
            scene.push(Box::new(Rectangle {
                x,
                y,
                width,
                height: rng.unit() * 40.0,
            }));
        } else {
            let sides = 3 + rng.next() % 5;
            let mut points = Vec::new();
            for side in 0..sides {
                let angle = TAU * side as f64 / sides as f64;
                points.push((x + 15.0 * angle.cos(), y + 15.0 * angle.sin()));
            }
            scene.push(Box::new(Polygon { points }));
        }
    }
    scene
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let frames: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 211 };
    let mut scene = make_scene(count, &mut rng);
    let mut area = 0.0;
    let mut visible = 0;
    let mut whole = scene[0].bounds();
    for _ in 0..frames {
        let dx = rng.unit() * 2.0 - 1.0;
        let dy = rng.unit() * 2.0 - 1.0;
        whole = scene[0].bounds();
        for shape in &mut scene {
            shape.shift(dx, dy);
            let bounds = shape.bounds();
            whole = whole.join(bounds);
            if bounds.right > 0.0
                && bounds.left < 800.0
                && bounds.bottom > 0.0
                && bounds.top < 600.0
            {
                visible += 1;
                area += shape.area();
            }
        }
    }
    let width = whole.right - whole.left;
    let height = whole.bottom - whole.top;
    println!("shape_scene count={count} frames={frames} visible={visible} area={area:.3} size={width:.6}x{height:.6}");
}
