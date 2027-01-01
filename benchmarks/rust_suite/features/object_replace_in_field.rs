//! Replaces whole objects inside a list that is a field.
struct Slot {
    owner: String,
    marks: Vec<i64>,
}

struct Cache {
    slots: Vec<Slot>,
    evicted: usize,
}

impl Cache {
    fn put(&mut self, key: i64) {
        let at = (key % self.slots.len() as i64) as usize;
        self.evicted += self.slots[at].marks.len();
        self.slots[at] = Slot {
            owner: format!("key{key}"),
            marks: vec![key, key + 1, key + 2],
        };
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut slots = Vec::new();
    for _ in 0..n / 10 + 1 {
        slots.push(Slot {
            owner: String::new(),
            marks: Vec::new(),
        });
    }
    let mut cache = Cache { slots, evicted: 0 };
    let mut seed = 17;
    for _ in 0..n {
        seed = step(seed);
        cache.put(seed);
    }
    let mut letters = 0;
    let mut total = 0;
    for slot in &cache.slots {
        letters += slot.owner.len();
        total += slot.marks.iter().sum::<i64>() % 1000;
    }
    println!(
        "object_replace_in_field n={n} evicted={} letters={letters} total={total}",
        cache.evicted
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
