//! Tidies messages in several scripts: plain quotes and dashes, single spaces, no
//! invisible characters, and a count of each script.
const PHRASES: [&str; 8] = [
    "“Smart quotes” and an em—dash",
    "naïve café,\u{a0}déjà vu…",
    "Καλημέρα  κόσμε",
    "Привет,\tмир!",
    "ship it 🚀🎉 now",
    "zero\u{200b}width\u{200b} joins",
    "plain old ASCII text, nothing odd",
    "日本語の文章です。",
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

#[derive(Default)]
struct Tally {
    latin: i64,
    greek: i64,
    cyrillic: i64,
    asian: i64,
    emoji: i64,
}

fn tidy(text: &str, tally: &mut Tally) -> String {
    let mut out = String::new();
    let mut spaced = false;
    for ch in text.chars() {
        let code = ch as u32;
        if code == 0x200b {
            continue;
        }
        if ch == ' ' || ch == '\t' || code == 0xa0 {
            if !spaced {
                out.push(' ');
            }
            spaced = true;
            continue;
        }
        spaced = false;
        match ch {
            '“' | '”' => out.push('"'),
            '—' => out.push_str(" - "),
            '…' => out.push_str("..."),
            _ => {
                match code {
                    0x1f300.. => tally.emoji += 1,
                    0x3000.. => tally.asian += 1,
                    0x400..0x500 => tally.cyrillic += 1,
                    0x370..0x400 => tally.greek += 1,
                    0x61..=0x7a | 0x41..=0x5a | 0xc0..0x250 => tally.latin += 1,
                    _ => {}
                }
                out.push(ch);
            }
        }
    }
    out
}

/// The first `width` characters, with dots when there are more.
fn preview(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    text.chars().take(width - 1).collect::<String>() + "…"
}

fn main() {
    let messages: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 139 };
    let mut tally = Tally::default();
    let mut characters = 0;
    let mut bytes = 0;
    let mut checksum = 0;
    let mut last = String::new();
    for _ in 0..messages {
        let mut parts = Vec::new();
        for _ in 0..3 + rng.next() % 5 {
            parts.push(PHRASES[(rng.next() % 8) as usize]);
        }
        let clean = tidy(&parts.join(" "), &mut tally);
        characters += clean.chars().count();
        bytes += clean.len();
        last = preview(&clean, 24);
        for ch in last.to_uppercase().chars() {
            checksum = (checksum * 31 + ch as u64) % 1000000007;
        }
    }
    println!(
        "unicode_clean messages={messages} characters={characters} bytes={bytes} latin={} greek={} cyrillic={} asian={} emoji={} checksum={checksum} last={last}",
        tally.latin, tally.greek, tally.cyrillic, tally.asian, tally.emoji
    );
}
