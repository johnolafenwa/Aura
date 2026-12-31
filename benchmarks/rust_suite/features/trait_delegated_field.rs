//! Uses a trait that an object forwards to one of its fields.
trait Counter {
    fn add(&mut self, amount: i64);
    fn value(&self) -> i64;
}

struct Tally {
    total: i64,
}

impl Counter for Tally {
    fn add(&mut self, amount: i64) {
        self.total += amount;
    }

    fn value(&self) -> i64 {
        self.total
    }
}

struct Page {
    title: String,
    visits: Tally,
}

impl Counter for Page {
    fn add(&mut self, amount: i64) {
        self.visits.add(amount);
    }

    fn value(&self) -> i64 {
        self.visits.value()
    }
}

fn fill<C: Counter>(counter: &mut C, n: i64) {
    for i in 0..n {
        counter.add(i % 7 + counter.value() % 3);
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut page = Page {
        title: "home".to_string(),
        visits: Tally { total: 0 },
    };
    fill(&mut page, n);
    let mut plain = Tally { total: 1 };
    fill(&mut plain, n);
    println!(
        "trait_delegated_field n={n} page={} plain={} title={}",
        page.value(),
        plain.value(),
        page.title
    );
}
