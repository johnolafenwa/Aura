//! Keeps pairs of a copy object and a number in a list.
#[derive(Clone, Copy)]
struct Span {
    start: i64,
    end: i64,
}

impl Span {
    fn overlaps(self, other: Span) -> bool {
        self.start < other.end && other.start < self.end
    }
}

fn widest(rows: &[(Span, i64)]) -> (Span, i64) {
    let mut best = rows[0];
    for &row in rows {
        if row.0.end - row.0.start > best.0.end - best.0.start {
            best = row;
        }
    }
    best
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut seed = 59;
    let mut rows = Vec::new();
    for i in 0..n {
        seed = step(seed);
        let start = seed % 10000;
        rows.push((
            Span {
                start,
                end: start + seed / 64 % 500,
            },
            i,
        ));
    }
    let mut meets = 0;
    let mut last = Span {
        start: 0,
        end: 10000,
    };
    for &(span, number) in &rows {
        if span.overlaps(last) {
            meets += number % 10;
        }
        last = span;
    }
    let (best, number) = widest(&rows);
    println!(
        "copy_nested_in_tuple n={n} meets={meets} best={}-{} at={number}",
        best.start, best.end
    );
}

fn step(seed: i64) -> i64 {
    seed * 48271 % 2147483647
}
