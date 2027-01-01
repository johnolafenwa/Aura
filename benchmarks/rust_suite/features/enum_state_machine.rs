//! Drives a parser object whose state is an enum.
enum State {
    Outside,
    Word(i64),
    Number(i64),
}

struct Scanner {
    state: State,
    words: i64,
    letters: i64,
    total: i64,
}

impl Scanner {
    fn feed(&mut self, at: i64, code: u8) {
        let is_digit = code.is_ascii_digit();
        let is_letter = code.is_ascii_lowercase();
        match self.state {
            State::Outside => {
                if is_digit {
                    self.state = State::Number((code - 48) as i64);
                } else if is_letter {
                    self.state = State::Word(at);
                }
            }
            State::Word(start) => {
                if !is_letter {
                    self.words += 1;
                    self.letters += at - start;
                    self.state = State::Outside;
                }
            }
            State::Number(value) => {
                if is_digit {
                    self.state = State::Number(value * 10 + (code - 48) as i64);
                } else {
                    self.total += value;
                    self.state = State::Outside;
                }
            }
        }
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let text = "alpha 12 beta 7 gamma 305 x "
        .repeat(n as usize / 28 + 1)
        .into_bytes();
    let mut scanner = Scanner {
        state: State::Outside,
        words: 0,
        letters: 0,
        total: 0,
    };
    for _ in 0..4 {
        for (at, &code) in text.iter().enumerate() {
            scanner.feed(at as i64, code);
        }
    }
    println!(
        "enum_state_machine n={n} words={} letters={} total={}",
        scanner.words, scanner.letters, scanner.total
    );
}
