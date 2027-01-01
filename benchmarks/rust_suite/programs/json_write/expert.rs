//! Writes each record as JSON with serde_json into one reused buffer.
use serde::Serialize;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

// The fields are in alphabetical order, because Aura's json.dumps sorts keys.
#[derive(Serialize)]
struct Reading {
    ok: bool,
    sensor: String,
    value: f64,
}

#[derive(Serialize)]
struct Report {
    device: String,
    id: usize,
    location: Option<String>,
    message: String,
    readings: Vec<Reading>,
}

fn make_report(rng: &mut Rng, id: usize) -> Report {
    let sensors = ["temperature", "humidity", "pressure", "battery"];
    let messages = [
        "all systems normal",
        "sensor said \"offline\"\nretrying",
        "path C:\\data\\new",
        "température élevée",
    ];
    let r = rng.next();
    let readings = (0..4 + r % 8)
        .map(|_| {
            let s = rng.next();
            Reading {
                ok: s % 10 != 0,
                sensor: sensors[(s % 4) as usize].to_string(),
                value: (s % 100000) as f64 / 8.0 + 0.5,
            }
        })
        .collect();
    Report {
        device: format!("device-{}", r % 5000),
        id,
        location: (r % 3 != 0).then(|| format!("building {}, room {}", r % 40, r % 700)),
        message: messages[(r % 4) as usize].to_string(),
        readings,
    }
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 107 };
    let reports: Vec<Report> = (0..1000).map(|id| make_report(&mut rng, id)).collect();
    let mut text = Vec::new();
    let mut written = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        text.clear();
        serde_json::to_writer(&mut text, &reports[turn % 1000]).unwrap();
        written += text.len();
        if turn < 1000 {
            for byte in text.iter().copied() {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!("json_write reports={count} bytes={written} checksum={checksum}");
}
