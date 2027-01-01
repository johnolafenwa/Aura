//! Moves particles whose position and speed are objects of their own.
struct Point {
    x: f64,
    y: f64,
}

impl Point {
    fn add(&mut self, other: &Point, scale: f64) {
        self.x += other.x * scale;
        self.y += other.y * scale;
    }
}

struct Particle {
    place: Point,
    speed: Point,
    hits: i64,
}

impl Particle {
    fn advance(&mut self) {
        self.place.add(&self.speed, 0.5);
        if self.place.x < 0.0 || self.place.x > 100.0 {
            self.speed.x = -self.speed.x;
            self.hits += 1;
        }
        if self.place.y < 0.0 || self.place.y > 100.0 {
            self.speed.y = -self.speed.y;
            self.hits += 1;
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 7;
    let mut particles = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        particles.push(Particle {
            place: Point {
                x: (seed % 100) as f64,
                y: (seed / 128 % 100) as f64,
            },
            speed: Point {
                x: (seed % 7 - 3) as f64,
                y: (seed % 5 - 2) as f64,
            },
            hits: 0,
        });
    }
    for _ in 0..10 {
        for particle in &mut particles {
            particle.advance();
        }
    }
    let mut hits = 0;
    let mut total = 0.0;
    for particle in &particles {
        hits += particle.hits;
        total += particle.place.x + particle.place.y;
    }
    println!("object_in_object n={n} hits={hits} total={total:.1}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
