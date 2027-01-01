//! Decodes map outlines with serde_json.
use serde::Deserialize;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[allow(dead_code)]
#[derive(Deserialize)]
struct Outline {
    name: String,
    rings: Vec<Vec<(f64, f64)>>,
}

fn document(rng: &mut Rng, id: usize) -> String {
    let rings: Vec<String> = (0..20)
        .map(|_| {
            let points: Vec<String> = (0..100)
                .map(|_| {
                    let east = rng.next();
                    let north = rng.next();
                    format!(
                        "[-{}.{:07}{:06},{}.{:06}]",
                        east % 180,
                        rng.next() % 10000000,
                        rng.next() % 1000000,
                        north % 90,
                        north % 1000000
                    )
                })
                .collect();
            format!("[{}]", points.join(","))
        })
        .collect();
    format!(r#"{{"name":"outline {id}","rings":[{}]}}"#, rings.join(","))
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 101 };
    let documents: Vec<String> = (0..10).map(|id| document(&mut rng, id)).collect();
    let mut bytes = 0;
    let mut points = 0;
    let mut area = 0.0;
    let mut north: f64 = 0.0;
    for turn in 0..count {
        let text = &documents[turn % 10];
        bytes += text.len();
        let outline: Outline = serde_json::from_str(text).unwrap();
        for ring in &outline.rings {
            points += ring.len();
            let mut last = ring[ring.len() - 1];
            for &point in ring {
                area += last.0 * point.1 - point.0 * last.1;
                north = north.max(point.1);
                last = point;
            }
        }
    }
    println!(
        "json_points documents={count} bytes={bytes} points={points} area={:.3} north={north:.6}",
        area / 2.0
    );
}
