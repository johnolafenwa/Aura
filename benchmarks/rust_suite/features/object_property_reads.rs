//! Reads computed properties of objects in a list.
struct Rect {
    width: i64,
    height: i64,
}

impl Rect {
    fn area(&self) -> i64 {
        self.width * self.height
    }

    fn is_wide(&self) -> bool {
        self.width > self.height
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 29;
    let mut boxes = Vec::new();
    for _ in 0..n {
        seed = step(seed);
        boxes.push(Rect {
            width: seed % 100,
            height: seed / 256 % 100,
        });
    }
    let mut wide = 0;
    let mut area = 0;
    for _ in 0..5 {
        for rect in &boxes {
            if rect.is_wide() {
                wide += 1;
                area += rect.area();
            }
        }
    }
    println!("object_property_reads n={n} wide={wide} area={area}");
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
