//! Number syntax, number text, and the random numbers of the benchmark.

/// The largest size of a whole number.
pub const LIMIT: i64 = 1_000_000_000;

/// A number at the start of some text.
pub struct Scanned {
    pub length: usize,
    pub whole: bool,
}

fn digits(bytes: &[u8]) -> usize {
    bytes.iter().take_while(|b| b.is_ascii_digit()).count()
}

/// Finds the longest number that `bytes` starts with, if any.
pub fn scan(bytes: &[u8]) -> Option<Scanned> {
    let mut length = digits(bytes);
    if length == 0 {
        return None;
    }
    let mut whole = true;
    if bytes.get(length) == Some(&b'.') {
        let fraction = digits(&bytes[length + 1..]);
        if fraction > 0 {
            length += 1 + fraction;
            whole = false;
        }
    }
    if matches!(bytes.get(length), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(length + 1), Some(b'+' | b'-')));
        let exponent = digits(&bytes[length + 1 + sign..]);
        if exponent > 0 {
            length += 1 + sign + exponent;
            whole = false;
        }
    }
    Some(Scanned { length, whole })
}

/// The value of a scanned number, or nothing if it is too large.
pub fn value(text: &str, whole: bool) -> Option<f64> {
    let value: f64 = text.parse().ok()?;
    let fits = if whole {
        value <= LIMIT as f64
    } else {
        (value as f32).is_finite()
    };
    fits.then_some(value)
}

/// Reads all of `text` as a number that may have a `-`.
pub fn read(text: &str) -> Option<f64> {
    let size = text.strip_prefix('-').unwrap_or(text);
    let scanned = scan(size.as_bytes())?;
    if scanned.length != size.len() {
        return None;
    }
    let value = value(size, scanned.whole)?;
    Some(if size.len() < text.len() {
        -value
    } else {
        value
    })
}

/// Reads all of `text` as digits.
pub fn read_whole(text: &str) -> Option<i64> {
    let only_digits = text.bytes().all(|b| b.is_ascii_digit());
    if only_digits {
        text.parse().ok()
    } else {
        None
    }
}

/// The text of a tensor value with a fixed number of digits after the point.
pub fn fixed(value: f64, places: usize) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    let text = format!("{value:.places$}");
    match text.strip_prefix('-') {
        Some(size) if size.bytes().all(|b| b == b'0' || b == b'.') => size.to_string(),
        _ => text,
    }
}

/// The shortest text of a constant that reads back as the same value.
pub fn constant(value: f32) -> String {
    let size = value.abs();
    if value.is_finite() && size != 0.0 && !(0.0001..1e16).contains(&size) {
        format!("{value:e}")
    } else if value.is_finite() && value.fract() == 0.0 {
        format!("{value}.0")
    } else {
        value.to_string()
    }
}

/// The minimal standard generator.
pub struct Random {
    state: u64,
}

impl Random {
    pub fn new(seed: i64) -> Self {
        Random { state: seed as u64 }
    }

    pub fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2_147_483_647;
        self.state as i64
    }

    pub fn pick(&mut self, n: i64) -> i64 {
        self.next() % n
    }
}

/// Fills a tensor with numbers from `low` to `high`.
pub fn fill(target: &mut [f32], seed: i64, low: f64, high: f64) {
    let mut random = Random::new(seed);
    for x in target {
        *x = (low + (high - low) * random.pick(257) as f64 / 256.0) as f32;
    }
}
