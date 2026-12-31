//! Writes a stock report into one reused buffer, with prices as whole numbers of cents and
//! its own code for padding.
const ITEMS: [&str; 8] = [
    "bolt",
    "hex nut",
    "washer",
    "wood screw",
    "hinge",
    "bracket",
    "drawer slide",
    "wall anchor",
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

struct Row {
    group: i64,
    number: i64,
    name: &'static str,
    count: i64,
    cents: i64,
    // In thousandths.
    change: i64,
}

fn spaces(out: &mut Vec<u8>, count: usize) {
    out.resize(out.len() + count, b' ');
}

/// Writes `value` with `places` digits after the point, right-aligned in `width`.
fn number(out: &mut Vec<u8>, value: i64, places: usize, width: usize) {
    let mut digits = [0; 24];
    let mut at = digits.len();
    let mut left = value.unsigned_abs();
    let mut written = 0;
    while left > 0 || written <= places {
        if written == places && places > 0 {
            at -= 1;
            digits[at] = b'.';
        }
        at -= 1;
        digits[at] = b'0' + (left % 10) as u8;
        left /= 10;
        written += 1;
    }
    let length = digits.len() - at;
    spaces(out, width.saturating_sub(length));
    out.extend_from_slice(&digits[at..]);
}

fn zeros(out: &mut Vec<u8>, value: i64, width: u32) {
    for place in (0..width).rev() {
        out.push(b'0' + (value / 10i64.pow(place) % 10) as u8);
    }
}

fn format_page(rows: &[Row], page: usize, out: &mut Vec<u8>) {
    out.extend_from_slice(
        b"Code       Item          |  Count      Price   Change          Value\n",
    );
    out.resize(out.len() + 66, b'-');
    out.push(b'\n');
    let mut total = 0;
    for row in rows {
        let value = row.count * row.cents;
        total += value;
        zeros(out, row.group, 3);
        out.push(b'-');
        zeros(out, row.number, 5);
        spaces(out, 2);
        out.extend_from_slice(row.name.as_bytes());
        spaces(out, 14 - row.name.len());
        out.push(b'|');
        number(out, row.count, 0, 7);
        out.push(b' ');
        number(out, row.cents, 2, 10);
        let digits = 3 + (row.change.abs() >= 100) as usize + (row.change.abs() >= 1000) as usize;
        spaces(out, 1 + 6 - digits);
        out.push(if row.change < 0 { b'-' } else { b'+' });
        number(out, row.change, 1, 0);
        out.extend_from_slice(b"% ");
        number(out, value, 2, 14);
        if row.count < 100 {
            out.extend_from_slice(b" low");
        }
        out.push(b'\n');
    }
    let label = format!("page {page}");
    spaces(out, (66 - label.len()) / 2);
    out.extend_from_slice(label.as_bytes());
    spaces(out, (66 - label.len()).div_ceil(2));
    out.extend_from_slice(b"\nTotal                    |");
    number(out, total, 2, 40);
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 151 };
    let rows: Vec<Row> = (0..count)
        .map(|i| Row {
            group: rng.next() % 1000,
            number: i as i64 % 100000,
            name: ITEMS[(rng.next() % 8) as usize],
            count: rng.next() % 5000,
            cents: rng.next() % 100000,
            change: rng.next() % 2001 - 1000,
        })
        .collect();
    let mut bytes = 0;
    let mut checksum = 0;
    let mut text = Vec::with_capacity(4096);
    for (page, rows) in rows.chunks(50).enumerate() {
        text.clear();
        format_page(rows, page + 1, &mut text);
        bytes += text.len();
        for &byte in &text {
            checksum = (checksum * 31 + byte as u64) % 1000000007;
        }
    }
    let last = String::from_utf8_lossy(&text[text.len() - 14..]);
    println!(
        "stock_report rows={count} bytes={bytes} checksum={checksum} last={}",
        last.trim()
    );
}
