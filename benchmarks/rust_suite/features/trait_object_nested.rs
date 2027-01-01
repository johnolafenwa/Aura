//! Works out a tree in which each node is a trait object.
trait Node {
    fn value(&self, x: i64) -> i64;
}

struct Constant {
    number: i64,
}

struct Input {
    scale: i64,
}

struct Sum {
    parts: Vec<Box<dyn Node>>,
}

impl Node for Constant {
    fn value(&self, _x: i64) -> i64 {
        self.number
    }
}

impl Node for Input {
    fn value(&self, x: i64) -> i64 {
        x * self.scale
    }
}

impl Node for Sum {
    fn value(&self, x: i64) -> i64 {
        let mut total = 0;
        for part in &self.parts {
            total += part.value(x);
        }
        total % 100003
    }
}

fn build(depth: i64) -> Box<dyn Node> {
    if depth == 0 {
        return Box::new(Input { scale: 3 });
    }
    Box::new(Sum {
        parts: vec![
            build(depth - 1),
            Box::new(Constant { number: depth }),
            build(depth - 1),
        ],
    })
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let tree = build(5);
    let mut total = 0;
    for x in 0..n / 32 + 1 {
        total += tree.value(x);
    }
    println!("trait_object_nested n={n} total={total}");
}
