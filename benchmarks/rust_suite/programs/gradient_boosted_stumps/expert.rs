// Trains gradient boosted one-split trees on 8 features.
// Each feature keeps its rows in sorted order as packed numbers. The running
// sum is made first, and the gains are then worked out a block at a time.
const FEATURES: usize = 8;
const ROUNDS: usize = 20;
const RATE: f64 = 0.3;
const BLOCK: usize = 512;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

impl Rng {
    fn unit(&mut self) -> f64 {
        (self.next() % 1000000) as f64 / 1000000.0
    }
}

/// Runs `$body` compiled for AVX2 where the CPU has it. The arithmetic is the
/// same either way, so the result is too.
macro_rules! widest {
    ($name:ident, $body:ident, ($($arg:ident: $kind:ty),*) $(-> $out:ty)?) => {
        fn $name($($arg: $kind),*) $(-> $out)? {
            #[cfg(target_arch = "x86_64")]
            if is_x86_feature_detected!("avx2") {
                #[target_feature(enable = "avx2")]
                unsafe fn wide($($arg: $kind),*) $(-> $out)? {
                    $body($($arg),*)
                }
                // SAFETY: the CPU has just been found to support AVX2.
                return unsafe { wide($($arg),*) };
            }
            $body($($arg),*)
        }
    };
}

struct Column {
    /// In row order.
    values: Vec<f64>,
    /// In sorted order.
    rows: Vec<u32>,
    /// Whether a split may follow each sorted place: 1.0, or a value that no gain beats.
    allowed: Vec<f64>,
}

impl Column {
    fn new(values: Vec<f64>) -> Column {
        // Values are millionths below one, so a value and its row fit in 64 bits.
        let mut keys: Vec<u64> = values
            .iter()
            .enumerate()
            .map(|(row, value)| ((value * 1000000.0).round() as u64) << 32 | row as u64)
            .collect();
        keys.sort_unstable();
        let allowed = keys
            .windows(2)
            .map(|pair| {
                if pair[0] >> 32 == pair[1] >> 32 {
                    f64::NEG_INFINITY
                } else {
                    0.0
                }
            })
            .collect();
        Column {
            values,
            rows: keys.iter().map(|&key| key as u32).collect(),
            allowed,
        }
    }
}

struct Best {
    gain: f64,
    feature: usize,
    place: usize,
    left: f64,
}

#[inline(always)]
fn scan_body(feature: usize, column: &Column, residuals: &[f64], total: f64, best: &mut Best) {
    let count = residuals.len();
    let mut left = 0.0;
    let mut sums = [0.0f64; BLOCK];
    let mut gains = [0.0f64; BLOCK];
    let last = count.saturating_sub(1);
    let mut start = 0;
    while start < last {
        let size = BLOCK.min(last - start);
        for (sum, &row) in sums.iter_mut().zip(&column.rows[start..start + size]) {
            // SAFETY: `rows` holds each row number below `residuals.len()` once.
            left += unsafe { *residuals.get_unchecked(row as usize) };
            *sum = left;
        }
        let first = start as i32;
        let all = count as f64;
        let mut found = false;
        for (i, ((gain, &sum), &allowed)) in gains
            .iter_mut()
            .zip(&sums)
            .zip(&column.allowed[start..start + size])
            .enumerate()
        {
            let left_count = (first + i as i32 + 1) as f64;
            let right = total - sum;
            *gain = sum * sum / left_count + right * right / (all - left_count) + allowed;
            found |= *gain > best.gain;
        }
        if found {
            for i in 0..size {
                if gains[i] > best.gain {
                    *best = Best {
                        gain: gains[i],
                        feature,
                        place: start + i,
                        left: sums[i],
                    };
                }
            }
        }
        start += size;
    }
}

widest!(scan, scan_body, (feature: usize, column: &Column, residuals: &[f64], total: f64, best: &mut Best));

#[inline(always)]
fn update_body(residuals: &mut [f64], values: &[f64], threshold: f64, left: f64, right: f64) {
    for (residual, &value) in residuals.iter_mut().zip(values) {
        *residual -= if value <= threshold { left } else { right };
    }
}

widest!(update, update_body, (residuals: &mut [f64], values: &[f64], threshold: f64, left: f64, right: f64));

fn mean_square(residuals: &[f64]) -> f64 {
    residuals.iter().map(|r| r * r).sum::<f64>() / residuals.len() as f64
}

fn main() {
    let rows: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(0);
    let mut rng = Rng { state: 37 };
    let mut values: Vec<Vec<f64>> = vec![Vec::with_capacity(rows); FEATURES];
    let mut residuals = Vec::with_capacity(rows);
    for _ in 0..rows {
        let row: [f64; FEATURES] = std::array::from_fn(|_| rng.unit());
        for (column, value) in values.iter_mut().zip(row) {
            column.push(value);
        }
        let mut y = 3.0 * row[0] + 2.0 * row[1] * row[2];
        if row[3] > 0.6 {
            y += 1.5;
        }
        residuals.push(y + 0.2 * rng.unit());
    }
    let columns: Vec<Column> = values.into_iter().map(Column::new).collect();
    let first = mean_square(&residuals);
    let mut used = 0u32;
    for _ in 0..ROUNDS {
        let total: f64 = residuals.iter().sum();
        let mut best = Best {
            gain: -1.0,
            feature: 0,
            place: usize::MAX,
            left: 0.0,
        };
        for (feature, column) in columns.iter().enumerate() {
            scan(feature, column, &residuals, total, &mut best);
        }
        used |= 1 << best.feature;
        if best.place == usize::MAX {
            continue;
        }
        let column = &columns[best.feature];
        let value = column.values[column.rows[best.place] as usize];
        let following = column.values[column.rows[best.place + 1] as usize];
        let left = best.left / (best.place + 1) as f64;
        let right = (total - best.left) / (rows - best.place - 1) as f64;
        update(
            &mut residuals,
            &column.values,
            (value + following) / 2.0,
            RATE * left,
            RATE * right,
        );
    }
    println!(
        "gradient_boosted_stumps rows={rows} first={first:.6} last={:.6} used={}",
        mean_square(&residuals),
        used.count_ones()
    );
}
