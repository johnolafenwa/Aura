//! Finds the longest passage that occurs twice, with the divsufsort crate's suffix array
//! and shared lengths kept in text order (Karkkainen, Manzini and Puglisi's method).
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_text(size: usize, rng: &mut Rng) -> Vec<u8> {
    let mut text = Vec::with_capacity(size * 2);
    let mut parts: Vec<(usize, usize)> = Vec::new();
    while text.len() < size {
        let start = text.len();
        if start > 1000 && rng.next() % 40 == 0 {
            for _ in 0..2 {
                let (from, to) = parts[rng.next() as usize % parts.len()];
                text.extend_from_within(from..to);
            }
        } else {
            text.extend((0..8).map(|_| b'a' + (rng.next() % 4) as u8));
        }
        parts.push((start, text.len()));
    }
    text.truncate(size);
    text
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 157 };
    let text = make_text(size, &mut rng);
    let (_, order) = divsufsort::sort(&text).into_parts();
    // The suffix that comes just before each one in the order.
    let mut before = vec![-1i32; size];
    for pair in order.windows(2) {
        before[pair[1] as usize] = pair[0];
    }
    let mut length = 0usize;
    let mut sum = 0;
    for start in 0..size {
        if before[start] < 0 {
            length = 0;
        } else {
            let other = &text[before[start] as usize..];
            let here = &text[start..];
            let most = here.len().min(other.len());
            while length < most && here[length] == other[length] {
                length += 1;
            }
        }
        sum += length;
        before[start] = length as i32;
        length = length.saturating_sub(1);
    }
    let mut start = order[0] as usize;
    let mut checksum = 0;
    for &at in &order {
        if before[at as usize] > before[start] {
            start = at as usize;
        }
        checksum = (checksum * 31 + at as u64) % 1000000007;
    }
    let longest = before[start] as usize;
    let distinct = size * (size + 1) / 2 - sum;
    println!(
        "repeated_text size={size} longest={longest} starts={} distinct={distinct} checksum={checksum}",
        std::str::from_utf8(&text[start..start + 12]).unwrap()
    );
}
