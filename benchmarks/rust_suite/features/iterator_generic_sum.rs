//! Passes iterators of numbers and objects to generic functions.
#[derive(Clone, Copy)]
struct Point {
    x: i64,
    y: i64,
}

struct Spiral {
    at: Point,
    left: i64,
}

impl Iterator for Spiral {
    type Item = Point;

    fn next(&mut self) -> Option<Point> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        self.at = Point {
            x: (self.at.x + 3) % 101,
            y: (self.at.y + self.at.x) % 97,
        };
        Some(self.at)
    }
}

fn furthest(points: impl IntoIterator<Item = Point>) -> i64 {
    let mut best = 0;
    for point in points {
        best = best.max(point.x * point.x + point.y * point.y);
    }
    best
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let walk = furthest(Spiral {
        at: Point { x: 1, y: 1 },
        left: n,
    });
    let kept = furthest(
        (0..n)
            .map(|i| Point {
                x: i % 50,
                y: i % 60,
            })
            .collect::<Vec<Point>>(),
    );
    println!("iterator_generic_sum n={n} walk={walk} kept={kept}");
}
