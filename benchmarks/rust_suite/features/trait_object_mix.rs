//! Calls methods on a list of three different kinds of object.
trait Shape {
    fn area(&self) -> f64;
    fn grow(&mut self, factor: f64);
}

struct Circle {
    radius: f64,
}

struct Rect {
    width: f64,
    height: f64,
}

struct Named {
    name: String,
    size: f64,
}

impl Shape for Circle {
    fn area(&self) -> f64 {
        3.0 * self.radius * self.radius
    }

    fn grow(&mut self, factor: f64) {
        self.radius *= factor;
    }
}

impl Shape for Rect {
    fn area(&self) -> f64 {
        self.width * self.height
    }

    fn grow(&mut self, factor: f64) {
        self.width *= factor;
    }
}

impl Shape for Named {
    fn area(&self) -> f64 {
        self.size + self.name.len() as f64
    }

    fn grow(&mut self, factor: f64) {
        self.size += factor;
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut shapes: Vec<Box<dyn Shape>> = Vec::new();
    let mut seed = 7;
    for _ in 0..n {
        seed = step(seed);
        let size = (seed % 10) as f64 + 1.0;
        match seed / 16 % 3 {
            0 => shapes.push(Box::new(Circle { radius: size })),
            1 => shapes.push(Box::new(Rect {
                width: size,
                height: 2.0,
            })),
            _ => shapes.push(Box::new(Named {
                name: format!("n{}", seed % 100),
                size,
            })),
        }
    }
    let mut total = 0.0;
    for _ in 0..4 {
        for shape in &mut shapes {
            shape.grow(1.25);
        }
        for shape in &shapes {
            total += shape.area();
        }
    }
    println!("trait_object_mix n={n} total={total:.3}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
