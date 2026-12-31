//! Finds the longest passage that occurs twice, with a suffix array built by doubling.
struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_text(size: usize, rng: &mut Rng) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut length = 0;
    while length < size {
        // Now and then a stretch of earlier text comes back.
        if length > 1000 && rng.next() % 40 == 0 {
            let first = rng.next() as usize % parts.len();
            let second = rng.next() as usize % parts.len();
            let part = format!("{}{}", parts[first], parts[second]);
            length += part.len();
            parts.push(part);
        } else {
            parts.push(
                (0..8)
                    .map(|_| (b'a' + (rng.next() % 4) as u8) as char)
                    .collect(),
            );
            length += 8;
        }
    }
    parts.concat()[..size].to_string()
}

/// The start of every suffix, in the order of the suffixes.
fn suffix_order(text: &[u8]) -> Vec<usize> {
    let n = text.len();
    let mut order: Vec<usize> = (0..n).collect();
    let mut rank: Vec<i64> = text.iter().map(|&byte| byte as i64).collect();
    let mut length = 1;
    loop {
        order
            .sort_by_cached_key(|&i| (rank[i], if i + length < n { rank[i + length] } else { -1 }));
        let mut next = vec![0; n];
        for at in 1..n {
            let before = order[at - 1];
            let here = order[at];
            let same = rank[before] == rank[here]
                && before + length < n
                && here + length < n
                && rank[before + length] == rank[here + length];
            next[here] = next[before] + if same { 0 } else { 1 };
        }
        rank = next;
        if rank[order[n - 1]] == n as i64 - 1 {
            return order;
        }
        length *= 2;
    }
}

/// How many bytes each suffix shares with the one before it in the order (Kasai's method).
fn shared_lengths(text: &[u8], order: &[usize]) -> Vec<usize> {
    let n = text.len();
    let mut place = vec![0; n];
    for at in 0..n {
        place[order[at]] = at;
    }
    let mut shared = vec![0; n];
    let mut length: usize = 0;
    for start in 0..n {
        if place[start] == 0 {
            length = 0;
            continue;
        }
        let other = order[place[start] - 1];
        while start + length < n
            && other + length < n
            && text[start + length] == text[other + length]
        {
            length += 1;
        }
        shared[place[start]] = length;
        length = length.saturating_sub(1);
    }
    shared
}

fn main() {
    let size: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 157 };
    let text = make_text(size, &mut rng);
    let order = suffix_order(text.as_bytes());
    let shared = shared_lengths(text.as_bytes(), &order);
    let mut best = 0;
    let mut checksum = 0;
    for at in 0..size {
        if shared[at] > shared[best] {
            best = at;
        }
        checksum = (checksum * 31 + order[at]) % 1000000007;
    }
    // A text of n letters has n(n+1)/2 passages; the shared ones are counted once.
    let distinct = size * (size + 1) / 2 - shared.iter().sum::<usize>();
    let start = order[best];
    let passage = &text[start..start + shared[best]];
    println!(
        "repeated_text size={size} longest={} starts={} distinct={distinct} checksum={checksum}",
        passage.len(),
        &passage[..12]
    );
}
