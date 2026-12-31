//! Measures the length of paths, each an object that holds a list of points.
struct Path {
    name: String,
    points: Vec<(f64, f64)>,
}

impl Path {
    fn length(&self) -> f64 {
        let mut total = 0.0;
        for i in 1..self.points.len() {
            let (ax, ay) = self.points[i - 1];
            let (bx, by) = self.points[i];
            total += ((bx - ax) * (bx - ax) + (by - ay) * (by - ay)).sqrt();
        }
        total
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 19;
    let mut paths = Vec::new();
    for i in 0..n {
        let mut points = Vec::new();
        for _ in 0..16 {
            seed = step(seed);
            points.push(((seed % 997) as f64, (seed / 1000 % 997) as f64));
        }
        paths.push(Path {
            name: format!("path{i}"),
            points,
        });
    }
    let mut longest = 0.0f64;
    let mut total = 0.0;
    let mut letters = 0;
    for _ in 0..4 {
        for path in &paths {
            let length = path.length();
            longest = longest.max(length);
            total += length;
            letters += path.name.len();
        }
    }
    println!(
        "tuple_points_in_objects n={n} longest={longest:.4} total={total:.2} letters={letters}"
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
