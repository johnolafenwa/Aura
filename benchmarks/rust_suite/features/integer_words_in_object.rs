//! Runs a small random number machine kept in an object.
struct Machine {
    words: Vec<u32>,
    at: usize,
}

impl Machine {
    fn next(&mut self) -> u32 {
        let first = self.words[self.at];
        let second = self.words[(self.at + 7) % 16];
        let value = first.wrapping_add(second.rotate_left(9)) ^ (first >> 3);
        self.words[self.at] = value;
        self.at = (self.at + 1) % 16;
        value
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut machine = Machine {
        words: (0..16).map(|i| (i * 2654435 + 1) as u32).collect(),
        at: 0,
    };
    let mut total = 0;
    let mut odd = 0;
    for _ in 0..n {
        let value = machine.next();
        total += (value % 1000) as i64;
        if value & 1 == 1 {
            odd += 1;
        }
    }
    println!("integer_words_in_object n={n} total={total} odd={odd}");
}
