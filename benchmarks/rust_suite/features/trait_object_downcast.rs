//! Finds one kind of object among trait objects with match.
use std::any::Any;

trait Event {
    fn cost(&self) -> i64;
    fn as_any(&self) -> &dyn Any;
}

struct Click {
    x: i64,
    y: i64,
}

struct Key {
    code: i64,
}

struct Close {
    reason: String,
}

impl Event for Click {
    fn cost(&self) -> i64 {
        self.x + self.y
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Event for Key {
    fn cost(&self) -> i64 {
        self.code
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Event for Close {
    fn cost(&self) -> i64 {
        self.reason.len() as i64
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut events: Vec<Box<dyn Event>> = Vec::new();
    let mut seed = 11;
    for _ in 0..n {
        seed = step(seed);
        match seed / 8 % 3 {
            0 => events.push(Box::new(Click {
                x: seed % 100,
                y: seed % 50,
            })),
            1 => events.push(Box::new(Key { code: seed % 128 })),
            _ => events.push(Box::new(Close {
                reason: format!("r{}", seed % 1000),
            })),
        }
    }
    let mut clicks = 0;
    let mut rest = 0;
    for _ in 0..4 {
        for event in &events {
            match event.as_any().downcast_ref::<Click>() {
                Some(click) => clicks += click.x - click.y,
                None => rest += event.cost(),
            }
        }
    }
    println!("trait_object_downcast n={n} clicks={clicks} rest={rest}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
