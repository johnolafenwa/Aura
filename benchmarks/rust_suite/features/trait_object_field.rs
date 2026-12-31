//! An object swaps the strategy it holds as a trait object.
trait Rule {
    fn next(&self, value: i64) -> i64;
}

struct Double {
    limit: i64,
}

struct Drop {
    by: i64,
}

impl Rule for Double {
    fn next(&self, value: i64) -> i64 {
        value * 2 % self.limit
    }
}

impl Rule for Drop {
    fn next(&self, value: i64) -> i64 {
        (value - self.by).max(1)
    }
}

struct Machine {
    rule: Box<dyn Rule>,
    value: i64,
    changes: i64,
}

impl Machine {
    fn tick(&mut self) {
        self.value = self.rule.next(self.value);
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut machine = Machine {
        rule: Box::new(Double { limit: 10007 }),
        value: 1,
        changes: 0,
    };
    let mut total = 0;
    for i in 0..n {
        machine.tick();
        total += machine.value;
        if i % 100 == 50 {
            machine.rule = Box::new(Drop { by: i % 13 });
            machine.changes += 1;
        } else if i % 100 == 99 {
            machine.rule = Box::new(Double { limit: 10007 });
        }
    }
    println!(
        "trait_object_field n={n} total={total} changes={}",
        machine.changes
    );
}
