//! Tidies messages in several scripts with reused buffers, a table for plain bytes, and
//! full decoding only for the rest.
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

/// Appends the tidy text to `out` and returns its length in characters.
fn tidy(text: &str, tally: &mut Tally, out: &mut String) -> usize {
    let bytes = text.as_bytes();
    let mut characters = 0;
    let mut spaced = false;
    let mut at = 0;
    while at < bytes.len() {
        // A run of plain characters is copied at once.
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii() && bytes[at] != b' ' && bytes[at] != b'\t' {
            tally.latin += bytes[at].is_ascii_alphabetic() as i64;
            at += 1;
        }
        if at > start {
            out.push_str(&text[start..at]);
            characters += at - start;
            spaced = false;
            if at == bytes.len() {
                break;
            }
        }
        let ch = text[at..].chars().next().unwrap();
        at += ch.len_utf8();
        match ch {
            '\u{200b}' => continue,
            ' ' | '\t' | '\u{a0}' => {
                if !spaced {
                    out.push(' ');
                    characters += 1;
                }
                spaced = true;
                continue;
            }
            '“' | '”' => {
                out.push('"');
                characters += 1;
            }
            '—' => {
                out.push_str(" - ");
                characters += 3;
            }
            '…' => {
                out.push_str("...");
                characters += 3;
            }
            _ => {
                match ch as u32 {
                    0x1f300.. => tally.emoji += 1,
                    0x3000.. => tally.asian += 1,
                    0x400..0x500 => tally.cyrillic += 1,
                    0x370..0x400 => tally.greek += 1,
                    0xc0..0x250 => tally.latin += 1,
                    _ => {}
                }
                out.push(ch);
                characters += 1;
            }
        }
        spaced = false;
    }
    characters
}

fn main() {
    let messages: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 139 };
    let mut tally = Tally::default();
    let mut characters = 0;
    let mut bytes = 0;
    let mut checksum = 0;
    let (mut message, mut clean, mut last) = (String::new(), String::new(), String::new());
    for _ in 0..messages {
        message.clear();
        clean.clear();
        for part in 0..3 + rng.next() % 5 {
            if part > 0 {
                message.push(' ');
            }
            message.push_str(PHRASES[(rng.next() % 8) as usize]);
        }
        let length = tidy(&message, &mut tally, &mut clean);
        characters += length;
        bytes += clean.len();
        last.clear();
        if length <= 24 {
            last.push_str(&clean);
        } else {
            last.extend(clean.chars().take(23));
            last.push('…');
        }
        for ch in last.chars() {
            if ch.is_ascii() {
                checksum = (checksum * 31 + ch.to_ascii_uppercase() as u64) % 1000000007;
            } else {
                for upper in ch.to_uppercase() {
                    checksum = (checksum * 31 + upper as u64) % 1000000007;
                }
            }
        }
    }
    println!(
        "unicode_clean messages={messages} characters={characters} bytes={bytes} latin={} greek={} cyrillic={} asian={} emoji={} checksum={checksum} last={last}",
        tally.latin, tally.greek, tally.cyrillic, tally.asian, tally.emoji
    );
}
