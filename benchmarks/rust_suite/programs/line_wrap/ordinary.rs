//! Lays out paragraphs in lines of equal width by spreading the spaces between words.
const WIDTH: usize = 64;
const WORDS: [&str; 24] = [
    "a",
    "the",
    "of",
    "and",
    "river",
    "mountain",
    "quiet",
    "village",
    "walked",
    "under",
    "bright",
    "morning",
    "nobody",
    "remembered",
    "lantern",
    "between",
    "stories",
    "old",
    "extraordinary",
    "is",
    "we",
    "crossing",
    "bridge",
    "slowly",
];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_paragraph(words: usize, rng: &mut Rng) -> String {
    let parts: Vec<&str> = (0..words)
        .map(|_| WORDS[(rng.next() % 24) as usize])
        .collect();
    parts.join(" ") + "."
}

/// The gaps on the left get one more space when they cannot all be equal.
fn spread_words(words: &[&str], letters: usize) -> String {
    let gaps = words.len() - 1;
    if gaps == 0 {
        return words[0].to_string();
    }
    let spaces = WIDTH - letters;
    let mut line = words[0].to_string();
    for (i, word) in words.iter().enumerate().skip(1) {
        line += &" ".repeat(spaces / gaps + if i <= spaces % gaps { 1 } else { 0 });
        line += word;
    }
    line
}

fn wrap(paragraph: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut letters = 0;
    for word in paragraph.split(' ') {
        if letters + words.len() + word.len() > WIDTH {
            lines.push(spread_words(&words, letters));
            words.clear();
            letters = 0;
        }
        letters += word.len();
        words.push(word);
    }
    lines.push(words.join(" "));
    lines
}

fn main() {
    let paragraphs: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 163 };
    let mut lines = 0;
    let mut checksum = 0;
    let mut last = String::new();
    for number in 0..paragraphs {
        let words = 40 + rng.next() as usize % 160;
        let text = make_paragraph(words, &mut rng);
        for (index, line) in wrap(&text).into_iter().enumerate() {
            let quoted = if number % 5 == 0 {
                "> ".to_string() + &line
            } else {
                line
            };
            let middle = quoted.as_bytes()[quoted.len() / 2] as usize;
            checksum = (checksum * 31 + middle * (index + 1) + quoted.len()) % 1000000007;
            lines += 1;
            last = quoted;
        }
    }
    println!("line_wrap paragraphs={paragraphs} lines={lines} checksum={checksum} last={last}");
}
