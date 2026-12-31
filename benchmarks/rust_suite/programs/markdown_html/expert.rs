//! Renders a Markdown document to HTML with pulldown-cmark into one reused string.
use pulldown_cmark::{html, Options, Parser};

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn words(rng: &mut Rng, count: i64) -> String {
    let plain = [
        "the", "build", "reads", "every", "module", "once", "and", "keeps", "its", "types", "in",
        "memory",
    ];
    let parts: Vec<String> = (0..count)
        .map(|_| {
            let r = rng.next();
            let word = plain[(r % 12) as usize];
            match r / 12 % 16 {
                0 => format!("**{word} *very* much**"),
                1 => format!("*{word} it*"),
                2 => format!("`{word}<T> && x`"),
                3 => format!(
                    "[{word} **page**](https://example.com/{word}?a={}&b=2)",
                    r % 9
                ),
                4 => format!("{word} < {} & up", r % 100),
                5 => format!("\\*{word}\\*"),
                _ => word.to_string(),
            }
        })
        .collect();
    parts.join(" ")
}

fn generate(rng: &mut Rng, blocks: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    for block in 0..blocks {
        let r = rng.next();
        let size = r / 8 % 4;
        match r % 8 {
            0 => lines.push(format!(
                "{} {}",
                "#".repeat(size as usize + 1),
                words(rng, 4)
            )),
            1 => {
                for _ in 0..size + 2 {
                    lines.push(format!("- {}", words(rng, 5)));
                    if rng.next() % 3 == 0 {
                        lines.push(format!("  - {}", words(rng, 3)));
                        lines.push(format!("  - {}", words(rng, 3)));
                    }
                }
            }
            2 => {
                for number in 1..=size + 2 {
                    lines.push(format!("{number}. {}", words(rng, 5)));
                }
            }
            3 => {
                lines.push("```rust".to_string());
                for number in 0..size + 2 {
                    lines.push(format!(
                        "let x{number} = if a < b && c {{ \"yes\" }} else {{ 'n' }};"
                    ));
                }
                lines.push("```".to_string());
            }
            4 => {
                lines.push("| name | count |".to_string());
                lines.push("|------|------:|".to_string());
                for _ in 0..size + 2 {
                    lines.push(format!("| {} | {} |", words(rng, 2), rng.next() % 1000));
                }
            }
            5 => {
                lines.push(format!("> {}", words(rng, 8)));
                lines.push(format!("> {}", words(rng, 8)));
            }
            _ => {
                for _ in 0..size + 1 {
                    lines.push(words(rng, 10));
                }
            }
        }
        lines.push(String::new());
        if block % 40 == 39 {
            lines.push("---".to_string());
            lines.push(String::new());
        }
    }
    lines.join("\n")
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 109 };
    let documents: Vec<String> = (0..10).map(|_| generate(&mut rng, 200)).collect();
    let mut html = String::new();
    let mut read = 0;
    let mut written = 0;
    let mut checksum: u64 = 0;
    for turn in 0..count {
        let text = &documents[turn % 10];
        read += text.len();
        html.clear();
        html::push_html(&mut html, Parser::new_ext(text, Options::ENABLE_TABLES));
        written += html.len();
        if turn < 10 {
            for byte in html.bytes() {
                checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
            }
        }
    }
    println!("markdown_html documents={count} read={read} written={written} checksum={checksum}");
}
