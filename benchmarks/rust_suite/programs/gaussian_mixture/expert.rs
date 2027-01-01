//! Describes a cloud of points as a mix of a few normal distributions, each with its own
//! middle, width and tilt. Finds them by expectation-maximisation.
//!
//! Sixteen points are handled at a time, one in each lane. The sums for the next mix are
//! added up in the same pass, as gaps from the old middles.
use multiversion::multiversion;
use std::f64::consts::PI;

const LANES: usize = 16;

/// One number for each of sixteen points.
type Lanes = [f64; LANES];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }

    /// A number from 0 to 1.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

/// `count` numbers between -scale / 2 and scale / 2.
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f64> {
    (0..count).map(|_| (rng.unit() - 0.5) * scale).collect()
}

/// Each group has a middle, and a matrix that stretches and turns its points.
fn make_points(count: usize, size: usize, groups: usize, rng: &mut Rng) -> Vec<f64> {
    let middles = numbers(groups * size, 12.0, rng);
    let stretches = numbers(groups * size * size, 4.0, rng);
    let mut points = numbers(count * size, 2.0, rng);
    let mut moved = vec![0.0; size];
    for point in points.chunks_exact_mut(size) {
        let limit = 1 + rng.next() as usize % groups;
        let group = rng.next() as usize % limit;
        moved.copy_from_slice(&middles[group * size..][..size]);
        let stretch = stretches[group * size * size..].chunks_exact(size);
        for (value, row) in point.iter().zip(stretch) {
            for (moved, stretch) in moved.iter_mut().zip(row) {
                *moved += value * stretch;
            }
        }
        point.copy_from_slice(&moved);
    }
    points
}

/// exp for x from -700 to 700, from its series. It has no branch, so that loops over it
/// turn into vector code.
#[inline(always)]
fn exp(x: f64) -> f64 {
    let shifted = x * std::f64::consts::LOG2_E + 6755399441055744.0;
    let n = shifted - 6755399441055744.0;
    let r = x - n * 0.693_147_180_369_123_8 - n * 1.908_214_929_270_587_7e-10;
    let mut p = 1.0 / 479001600.0;
    for factorial in [
        39916800.0, 3628800.0, 362880.0, 40320.0, 5040.0, 720.0, 120.0, 24.0, 6.0, 2.0, 1.0, 1.0,
    ] {
        p = p * r + 1.0 / factorial;
    }
    p * f64::from_bits((shifted.to_bits() << 52).wrapping_add(1023 << 52))
}

struct Normal {
    share: f64,
    middle: Vec<f64>,
    /// How the numbers of a point vary together, as the rows of the lower triangle.
    spread: Vec<f64>,
    /// The triangle L with L times its transpose equal to `spread`. The diagonal holds
    /// 1 / L, which is what the solving needs.
    lower: Vec<f64>,
    top: f64,
}

/// Where row i of a lower triangle starts.
#[inline(always)]
fn row(i: usize) -> usize {
    i * (i + 1) / 2
}

impl Normal {
    fn new(share: f64, middle: Vec<f64>, spread: Vec<f64>) -> Normal {
        let size = middle.len();
        let mut lower = spread.clone();
        let mut log_size = 0.0;
        for i in 0..size {
            for j in 0..=i {
                let mut total = lower[row(i) + j];
                for k in 0..j {
                    total -= lower[row(i) + k] * lower[row(j) + k];
                }
                lower[row(i) + j] = if i == j {
                    log_size += total.sqrt().ln();
                    1.0 / total.sqrt()
                } else {
                    total * lower[row(j) + j]
                };
            }
        }
        Normal {
            top: share.ln() - log_size - 0.5 * size as f64 * (2.0 * PI).ln(),
            share,
            middle,
            spread,
            lower,
        }
    }
}

/// Sums over the points for one normal, each point counted by how much it belongs to it.
#[derive(Clone)]
struct Sums {
    weight: Lanes,
    gaps: Vec<Lanes>,
    products: Vec<Lanes>,
}

/// Adds up the next mix. Returns the sum of the fits of all points. In `blocks`, each
/// block has `size` lanes of numbers. The last one can have fewer than sixteen points.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn expect(blocks: &[Lanes], count: usize, mix: &[Normal], sums: &mut [Sums]) -> f64 {
    let size = mix[0].middle.len();
    let mut fit = 0.0;
    let mut gaps = vec![[0.0; LANES]; mix.len() * size];
    let mut steps = vec![[0.0; LANES]; size];
    let mut parts = vec![[0.0; LANES]; mix.len()];
    for (at, block) in blocks.chunks_exact(size).enumerate() {
        let mut peaks = [f64::MIN; LANES];
        for ((normal, part), gaps) in mix.iter().zip(&mut parts).zip(gaps.chunks_exact_mut(size)) {
            let mut square = [0.0; LANES];
            for i in 0..size {
                let mut value = [0.0; LANES];
                for lane in 0..LANES {
                    value[lane] = block[i][lane] - normal.middle[i];
                }
                gaps[i] = value;
                let lower = &normal.lower[row(i)..][..i + 1];
                for (step, factor) in steps[..i].iter().zip(lower) {
                    for lane in 0..LANES {
                        value[lane] -= step[lane] * factor;
                    }
                }
                for lane in 0..LANES {
                    value[lane] *= lower[i];
                    square[lane] += value[lane] * value[lane];
                }
                steps[i] = value;
            }
            for lane in 0..LANES {
                part[lane] = square[lane] * -0.5 + normal.top;
                peaks[lane] = peaks[lane].max(part[lane]);
            }
        }

        let mut totals = [0.0; LANES];
        for part in &mut parts {
            for lane in 0..LANES {
                part[lane] = exp((part[lane] - peaks[lane]).max(-700.0));
                totals[lane] += part[lane];
            }
        }
        let used = LANES.min(count - at * LANES);
        fit += peaks[..used].iter().sum::<f64>();
        // One logarithm for sixteen totals, which are all near 1.
        fit += totals[..used].iter().product::<f64>().ln();
        let mut shares = [0.0; LANES];
        for (share, total) in shares[..used].iter_mut().zip(&totals) {
            *share = 1.0 / total;
        }

        for ((sums, part), gaps) in sums.iter_mut().zip(&parts).zip(gaps.chunks_exact(size)) {
            let mut weight = [0.0; LANES];
            for lane in 0..LANES {
                weight[lane] = part[lane] * shares[lane];
                sums.weight[lane] += weight[lane];
            }
            for i in 0..size {
                let mut weighted = [0.0; LANES];
                for lane in 0..LANES {
                    weighted[lane] = weight[lane] * gaps[i][lane];
                    sums.gaps[i][lane] += weighted[lane];
                }
                let products = &mut sums.products[row(i)..][..i + 1];
                for (product, gap) in products.iter_mut().zip(gaps) {
                    for lane in 0..LANES {
                        product[lane] += weighted[lane] * gap[lane];
                    }
                }
            }
        }
    }
    fit
}

/// Fits a normal to its points again.
fn maximise(old: &Normal, sums: &Sums, count: usize) -> Normal {
    let weight: f64 = sums.weight.iter().sum();
    let mean = |lanes: &Lanes| lanes.iter().sum::<f64>() / weight;
    let moves: Vec<f64> = sums.gaps.iter().map(mean).collect();
    let mut spread: Vec<f64> = sums.products.iter().map(mean).collect();
    for i in 0..moves.len() {
        for j in 0..=i {
            spread[row(i) + j] -= moves[i] * moves[j];
        }
        // Keeps a normal from shrinking to a single point.
        spread[row(i) + i] += 0.000001;
    }
    let middle = old.middle.iter().zip(&moves).map(|(a, b)| a + b);
    Normal::new(weight / count as f64, middle.collect(), spread)
}

/// Normals of the same round shape, each around one of the points.
fn start(points: &[f64], size: usize, groups: usize, rng: &mut Rng) -> Vec<Normal> {
    let mut spread = vec![0.0; row(size)];
    for i in 0..size {
        spread[row(i) + i] = 9.0;
    }
    let mut new = || {
        let chosen = rng.next() as usize % (points.len() / size);
        let middle = points[chosen * size..][..size].to_vec();
        Normal::new(1.0 / groups as f64, middle, spread.clone())
    };
    (0..groups).map(|_| new()).collect()
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size, groups, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 28019 };
    let points = make_points(count, size, groups, &mut rng);
    let mut mix = start(&points, size, groups, &mut rng);
    let mut blocks = vec![[0.0; LANES]; count.div_ceil(LANES) * size];
    for (at, point) in points.chunks_exact(size).enumerate() {
        for (lanes, value) in blocks[at / LANES * size..].iter_mut().zip(point) {
            lanes[at % LANES] = *value;
        }
    }
    let empty = Sums {
        weight: [0.0; LANES],
        gaps: vec![[0.0; LANES]; size],
        products: vec![[0.0; LANES]; row(size)],
    };
    let mut fits = Vec::with_capacity(rounds + 1);
    for round in 0..=rounds {
        let mut sums = vec![empty.clone(); groups];
        fits.push(expect(&blocks, count, &mix, &mut sums) / count as f64);
        if round < rounds {
            let pairs = mix.iter().zip(&sums);
            mix = pairs
                .map(|(old, sums)| maximise(old, sums, count))
                .collect();
        }
    }
    let shares = || mix.iter().map(|normal| normal.share);
    let width = |normal: &Normal| (0..size).map(|i| normal.spread[row(i) + i]).sum::<f64>();
    println!(
        "gaussian_mixture points={count} size={size} groups={groups} rounds={rounds} first={:.6} last={:.6} least={:.5} most={:.5} width={:.5}",
        fits[0],
        fits[rounds],
        shares().fold(1.0, f64::min),
        shares().fold(0.0, f64::max),
        mix.iter().map(|normal| normal.share * width(normal)).sum::<f64>()
    );
}
