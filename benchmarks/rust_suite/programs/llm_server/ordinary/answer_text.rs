//! The text of an answer while it grows: characters that are not complete and
//! text that may become a stop string are held back.

#[derive(Debug, Default)]
pub struct AnswerText {
    /// Bytes at the end that may still become a character.
    waiting: Vec<u8>,
    text: String,
    /// How much of the text was sent.
    sent: usize,
    stops: Vec<String>,
}

impl AnswerText {
    pub fn new(stops: Vec<String>) -> Self {
        Self {
            stops,
            ..Self::default()
        }
    }

    /// All text so far, or up to the stop string.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Adds the bytes of a token. True if there is a stop string now, and then
    /// the text is cut.
    pub fn push(&mut self, bytes: &[u8]) -> bool {
        self.waiting.extend_from_slice(bytes);
        let mut decoded = 0;
        for chunk in self.waiting.utf8_chunks() {
            let bad = chunk.invalid();
            self.text.push_str(chunk.valid());
            decoded += chunk.valid().len() + bad.len();
            if bad.is_empty() {
                continue;
            }
            if decoded == self.waiting.len() && may_grow(bad) {
                decoded -= bad.len();
            } else {
                self.text.push(char::REPLACEMENT_CHARACTER);
            }
        }
        self.waiting.drain(..decoded);
        // A stop string that starts in what was sent would have been held.
        let place = self
            .stops
            .iter()
            .filter_map(|stop| self.text[self.sent..].find(stop))
            .min();
        if let Some(place) = place {
            self.text.truncate(self.sent + place);
        }
        place.is_some()
    }

    /// The text that can go out now and did not yet.
    pub fn release(&mut self) -> &str {
        let fresh = &self.text[self.sent..];
        let held = self
            .stops
            .iter()
            .map(|stop| held_back(fresh, stop))
            .max()
            .unwrap_or(0);
        self.send_to(self.text.len() - held)
    }

    /// Ends the answer and gives the text that was held. After a stop string,
    /// bytes that wait are no part of the answer.
    pub fn finish(&mut self, stopped: bool) -> &str {
        if !stopped && !self.waiting.is_empty() {
            self.waiting.clear();
            self.text.push(char::REPLACEMENT_CHARACTER);
        }
        self.send_to(self.text.len())
    }

    fn send_to(&mut self, end: usize) -> &str {
        let start = std::mem::replace(&mut self.sent, end);
        &self.text[start..end]
    }
}

/// If these bytes, which are no character, are the start of one.
fn may_grow(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_err_and(|error| error.error_len().is_none())
}

/// The length of the longest end of `text` that starts `stop` but is not all of it.
fn held_back(text: &str, stop: &str) -> usize {
    (1..stop.len().min(text.len() + 1))
        .rev()
        .find(|&length| text.as_bytes().ends_with(&stop.as_bytes()[..length]))
        .unwrap_or(0)
}
