//! Sorts points into groups with k-means. The first centres are picked far apart with
//! k-means++, and then every centre moves to the middle of its points until the rounds end.
//!
//! The points are taken in blocks that stay in the cache. The gemm crate multiplies a block
//! by the centres, and the closest centre is searched in lanes.
use gemm::{gemm, Parallelism};
use multiversion::multiversion;

const LANES: usize = 16;
const BLOCK: usize = 256;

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
fn numbers(count: usize, scale: f64, rng: &mut Rng) -> Vec<f32> {
    (0..count)
        .map(|_| ((rng.unit() - 0.5) * scale) as f32)
        .collect()
}

/// A block of numbers, and the steps to the next column and the next row.
type Block<'a> = (&'a [f32], usize, usize);

/// out = keep * out + factor * left * right, with rows of `out` next to each other.
fn multiply(
    out: &mut [f32],
    keep: bool,
    factor: f32,
    (left, left_column, left_row): Block,
    (right, right_column, right_row): Block,
    [rows, inner, columns]: [usize; 3],
) {
    let last = |column, row, rows, columns| column * (columns - 1) + row * (rows - 1);
    assert!(out.len() == rows * columns);
    assert!(last(left_column, left_row, rows, inner) < left.len());
    assert!(last(right_column, right_row, inner, columns) < right.len());
    // SAFETY: the asserts keep every step inside its block.
    unsafe {
        gemm(
            rows,
            columns,
            inner,
            out.as_mut_ptr(),
            1,
            columns as isize,
            keep,
            left.as_ptr(),
            left_column as isize,
            left_row as isize,
            right.as_ptr(),
            right_column as isize,
            right_row as isize,
            1.0,
            factor,
            false,
            false,
            false,
            Parallelism::None,
        );
    }
}

/// The sum of f of each pair of numbers, in lanes.
#[inline(always)]
fn sum(left: &[f32], right: &[f32], f: impl Fn(f32, f32) -> f32) -> f32 {
    let mut lanes = [0.0f32; LANES];
    let (lefts, last_left) = left.as_chunks::<LANES>();
    let (rights, last_right) = right.as_chunks::<LANES>();
    for (left, right) in lefts.iter().zip(rights) {
        for lane in 0..LANES {
            lanes[lane] += f(left[lane], right[lane]);
        }
    }
    let rest = last_left.iter().zip(last_right);
    lanes.iter().sum::<f32>() + rest.map(|(&a, &b)| f(a, b)).sum::<f32>()
}

#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn squares(rows: &[f32], size: usize) -> Vec<f32> {
    let rows = rows.chunks_exact(size);
    rows.map(|row| sum(row, row, |a, b| a * b)).collect()
}

/// Shortens the distances of points that are nearer to this centre.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn approach(points: &[f32], centre: &[f32], nearest: &mut [f32]) {
    for (nearest, point) in nearest.iter_mut().zip(points.chunks_exact(centre.len())) {
        *nearest = nearest.min(sum(point, centre, |a, b| (a - b) * (a - b)));
    }
}

/// Points around hidden middles. Some middles get many more points than others.
fn make_points(count: usize, size: usize, groups: usize, rng: &mut Rng) -> Vec<f32> {
    let middles = numbers(groups * size, 8.0, rng);
    let mut points = numbers(count * size, 5.0, rng);
    for point in points.chunks_exact_mut(size) {
        let limit = 1 + rng.next() as usize % groups;
        let middle = &middles[rng.next() as usize % limit * size..];
        point.iter_mut().zip(middle).for_each(|(a, b)| *a += b);
    }
    points
}

/// Every new centre is a point. Points far from all earlier centres are more likely.
fn pick_centres(points: &[f32], size: usize, groups: usize, rng: &mut Rng) -> Vec<f32> {
    let count = points.len() / size;
    let mut centres = Vec::with_capacity(groups * size);
    let mut chosen = rng.next() as usize % count;
    let mut nearest = vec![f32::INFINITY; count];
    loop {
        let centre = &points[chosen * size..][..size];
        centres.extend_from_slice(centre);
        if centres.len() == groups * size {
            return centres;
        }
        approach(points, centre, &mut nearest);
        let mut left = rng.unit() * nearest.iter().map(|&far| far as f64).sum::<f64>();
        let found = nearest.iter().position(|&far| {
            left -= far as f64;
            left <= 0.0
        });
        chosen = found.unwrap_or(count - 1);
    }
}

/// The place of the smallest score, or the first of them if there are more.
#[inline(always)]
fn smallest(scores: &[f32]) -> usize {
    let mut lanes = [f32::INFINITY; LANES];
    let (chunks, rest) = scores.as_chunks::<LANES>();
    for chunk in chunks {
        for lane in 0..LANES {
            lanes[lane] = lanes[lane].min(chunk[lane]);
        }
    }
    let least = lanes
        .iter()
        .chain(rest)
        .fold(f32::INFINITY, |a, &b| a.min(b));
    scores.iter().position(|&score| score == least).unwrap()
}

struct Round {
    /// The sum of the points of each group.
    sums: Vec<f32>,
    sizes: Vec<usize>,
    spread: f64,
}

/// Finds the closest centre of a block of points, and adds each point to its group.
/// `scores` has -2 * point * centre.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn assign(
    points: &[f32],
    squares: &[f32],
    centre_squares: &[f32],
    scores: &mut [f32],
    round: &mut Round,
) {
    let size = points.len() / squares.len();
    let rows = scores.chunks_exact_mut(centre_squares.len()).zip(squares);
    for ((scores, square), point) in rows.zip(points.chunks_exact(size)) {
        for (score, centre_square) in scores.iter_mut().zip(centre_squares) {
            *score += centre_square;
        }
        let label = smallest(scores);
        round.spread += (square + scores[label]) as f64;
        round.sizes[label] += 1;
        let sums = &mut round.sums[label * size..][..size];
        for (sum, value) in sums.iter_mut().zip(point) {
            *sum += value;
        }
    }
}

/// Finds the closest centre of every point.
fn assign_all(points: &[f32], point_squares: &[f32], centres: &[f32], size: usize) -> Round {
    let groups = centres.len() / size;
    let mut round = Round {
        sums: vec![0.0; centres.len()],
        sizes: vec![0; groups],
        spread: 0.0,
    };
    let centre_squares = squares(centres, size);
    let mut scores = vec![0.0; BLOCK * groups];
    for (points, point_squares) in points.chunks(BLOCK * size).zip(point_squares.chunks(BLOCK)) {
        let rows = point_squares.len();
        let scores = &mut scores[..rows * groups];
        let turned = (centres, size, 1);
        multiply(
            scores,
            false,
            -2.0,
            (points, 1, size),
            turned,
            [rows, size, groups],
        );
        assign(points, point_squares, &centre_squares, scores, &mut round);
    }
    round
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size, groups, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 27011 };
    let points = make_points(count, size, groups, &mut rng);
    let point_squares = squares(&points, size);
    let mut centres = pick_centres(&points, size, groups, &mut rng);
    let mut round = assign_all(&points, &point_squares, &centres, size);
    let first = round.spread;
    let mut sizes = Vec::new();
    for _ in 0..rounds {
        // Every centre moves to the middle of its points. One without points stays.
        let sums = round.sums.chunks_exact(size).zip(&round.sizes);
        for (centre, (sums, &members)) in centres.chunks_exact_mut(size).zip(sums) {
            if members > 0 {
                for (value, sum) in centre.iter_mut().zip(sums) {
                    *value = sum / members as f32;
                }
            }
        }
        sizes = round.sizes;
        round = assign_all(&points, &point_squares, &centres, size);
    }
    sizes.sort_unstable();
    let square: f64 = centres.iter().map(|value| (value * value) as f64).sum();
    println!(
        "kmeans points={count} size={size} groups={groups} rounds={rounds} first={:.3} last={:.3} smallest={} largest={} centre={:.3}",
        first / count as f64,
        round.spread / count as f64,
        sizes[0],
        sizes[sizes.len() - 1],
        square / centres.len() as f64
    );
}
