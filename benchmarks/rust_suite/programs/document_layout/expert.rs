//! Stream the display records through the specified base-131 recurrence.
//! Short lines avoid the multi-line DP. Both paths retain display validation.
mod layout;

use layout::{Display, Paint, Rect};

const FAST: bool = true;
const MODULUS: u64 = 1_000_000_007;
const BASE: u64 = 131;

// Decimal triplets with leading zeroes have fixed encoded length.
const TRIPLETS: [u64; 1000] = {
    let mut table = [0; 1000];
    let mut i = 0;
    while i < table.len() {
        let x = i as u64;
        let a = 48 + x / 100;
        let b = 48 + x / 10 % 10;
        let c = 48 + x % 10;
        table[i] = (a * BASE + b) * BASE + c;
        i += 1;
    }
    table
};

struct Digest(u64);

impl Digest {
    fn byte(&mut self, byte: u8) {
        self.0 = (self.0 * BASE + byte as u64) % MODULUS;
    }

    fn text(&mut self, text: &str) {
        // A four-byte update fits u64 for any incoming residue.
        let chunks = text.as_bytes().chunks_exact(4);
        let tail = chunks.remainder();
        for b in chunks {
            let first = b[0] as u64 * BASE + b[1] as u64;
            let last = b[2] as u64 * BASE + b[3] as u64;
            self.0 = (self.0 * BASE.pow(4) + first * BASE.pow(2) + last) % MODULUS;
        }
        for &b in tail {
            self.byte(b);
        }
    }

    fn number(&mut self, n: usize) {
        // Every decimal field starts with a space. Encode the first
        // group without leading zeroes and all further groups in threes.
        if n >= 1000 {
            self.number(n / 1000);
            self.0 = (self.0 * BASE.pow(3) + TRIPLETS[n % 1000]) % MODULUS;
        } else if n >= 100 {
            self.0 = (self.0 * BASE.pow(4) + 32 * BASE.pow(3) + TRIPLETS[n]) % MODULUS;
        } else if n >= 10 {
            let two = (48 + n as u64 / 10) * BASE + 48 + n as u64 % 10;
            self.0 = (self.0 * BASE.pow(3) + 32 * BASE.pow(2) + two) % MODULUS;
        } else {
            self.0 = (self.0 * BASE.pow(2) + 32 * BASE + 48 + n as u64) % MODULUS;
        }
    }

    fn rect(&mut self, rect: Rect) {
        self.number(rect.x);
        self.number(rect.y);
        self.number(rect.w);
        self.number(rect.h);
    }

    fn field(&mut self, value: &str) {
        self.byte(b' ');
        self.text(value);
    }
}

fn checksum(display: &Display<'_>) -> u64 {
    let mut h = Digest(0);
    for &record in &display.paint {
        match record {
            Paint::Page(p) => {
                h.text("PAGE");
                h.number(p);
                h.number(display.paper.width);
                h.number(display.paper.height);
            }
            Paint::Box(i) => {
                let panel = &display.boxes[i];
                h.text("BOX");
                h.number(panel.loc.block);
                h.number(panel.loc.column);
                h.rect(panel.rect);
                h.field(panel.kind);
            }
            Paint::Line(i) => {
                let line = &display.lines[i];
                h.text("LINE");
                h.number(i + 1);
                h.number(line.loc.block);
                h.number(line.loc.column);
                h.rect(line.rect);
            }
            Paint::Word(i) => {
                let word = &display.words[i];
                h.text("WORD");
                h.number(i + 1);
                h.rect(word.rect);
                h.field(word.token.face.name());
                h.field(word.token.link);
                h.field(word.token.text);
            }
        }
        h.byte(b'\n');
    }
    h.0
}

fn main() -> std::io::Result<()> {
    layout::main()
}
