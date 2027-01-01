//! Text that is written fast.

use hashbrown::HashMap;

use crate::numbers::constant;

/// A growing text. It remembers the text of constants, which often repeat.
#[derive(Default)]
pub struct Text {
    pub bytes: Vec<u8>,
    constants: HashMap<u32, String>,
}

impl Text {
    pub fn word(&mut self, word: &str) {
        self.bytes.extend_from_slice(word.as_bytes());
    }

    pub fn number(&mut self, number: usize) {
        if number < 10 {
            self.bytes.push(b'0' + number as u8);
        } else {
            self.word(itoa::Buffer::new().format(number));
        }
    }

    /// The text of a constant with these bits.
    pub fn constant(&mut self, bits: u32) {
        let known = self
            .constants
            .entry(bits)
            .or_insert_with(|| constant(f32::from_bits(bits)));
        self.bytes.extend_from_slice(known.as_bytes());
    }

    pub fn brackets(&mut self, list: &[u32]) {
        self.word("[");
        for (i, &x) in list.iter().enumerate() {
            if i > 0 {
                self.word(", ");
            }
            self.number(x as usize);
        }
        self.word("]");
    }

    pub fn into_string(self) -> String {
        String::from_utf8(self.bytes).expect("only text was written")
    }
}
