//! An object appends to its own lists of objects and numbers.
struct Event {
    kind: i64,
    size: i64,
}

struct Log {
    events: Vec<Event>,
    sizes: Vec<i64>,
    total: i64,
}

impl Log {
    fn record(&mut self, kind: i64, size: i64) {
        self.events.push(Event { kind, size });
        self.sizes.push(size);
        self.total += size;
    }

    fn of_kind(&self, kind: i64) -> i64 {
        let mut total = 0;
        for event in &self.events {
            if event.kind == kind {
                total += event.size;
            }
        }
        total
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 11;
    let mut log = Log {
        events: Vec::new(),
        sizes: Vec::new(),
        total: 0,
    };
    for _ in 0..n {
        seed = step(seed);
        log.record(seed % 8, seed % 1000);
    }
    let mut weighted = 0;
    for kind in 0..8 {
        weighted += kind * log.of_kind(kind);
    }
    println!(
        "object_list_field_push n={n} total={} most={} weighted={weighted}",
        log.total,
        log.sizes.iter().max().unwrap()
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
