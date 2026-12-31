//! Runs events in time order from a heap inside an object.
use std::cmp::Ordering;
use std::collections::BinaryHeap;

struct Event {
    time: i64,
    kind: String,
}

impl PartialEq for Event {
    fn eq(&self, other: &Event) -> bool {
        self.time == other.time
    }
}

impl Eq for Event {}

impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Event) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Event {
    fn cmp(&self, other: &Event) -> Ordering {
        other.time.cmp(&self.time)
    }
}

struct Simulation {
    events: BinaryHeap<Event>,
    clock: i64,
    served: i64,
}

impl Simulation {
    fn run(&mut self, limit: i64) {
        while self.served < limit {
            let Some(event) = self.events.pop() else {
                break;
            };
            self.clock = event.time;
            self.served += 1;
            self.events.push(Event {
                time: event.time + event.time * 48271 % 997 + 1,
                kind: event.kind.clone(),
            });
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut simulation = Simulation {
        events: BinaryHeap::new(),
        clock: 0,
        served: 0,
    };
    for i in 0..200 {
        simulation.events.push(Event {
            time: i * 37 % 1000 * 1000 + i,
            kind: format!("k{}", i % 5),
        });
    }
    simulation.run(n);
    println!(
        "heap_of_objects n={n} clock={} served={}",
        simulation.clock, simulation.served
    );
}
