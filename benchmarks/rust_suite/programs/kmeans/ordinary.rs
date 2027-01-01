//! Sorts points into groups with k-means. The first centres are picked far apart with
//! k-means++, and then every centre moves to the middle of its points until the rounds end.
use ndarray::{Array1, Array2, ArrayView1, Axis, Zip};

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

/// Numbers between -scale / 2 and scale / 2.
fn random_matrix(rows: usize, columns: usize, scale: f64, rng: &mut Rng) -> Array2<f32> {
    Array2::from_shape_simple_fn((rows, columns), || ((rng.unit() - 0.5) * scale) as f32)
}

/// Points around hidden middles. Some middles get many more points than others.
fn make_points(count: usize, size: usize, groups: usize, rng: &mut Rng) -> Array2<f32> {
    let middles = random_matrix(groups, size, 8.0, rng);
    let mut points = random_matrix(count, size, 5.0, rng);
    for mut point in points.outer_iter_mut() {
        let limit = 1 + rng.next() as usize % groups;
        point += &middles.row(rng.next() as usize % limit);
    }
    points
}

fn squares(rows: &Array2<f32>) -> Array1<f32> {
    rows.map_axis(Axis(1), |row| row.dot(&row))
}

/// The square of the distance of a point from a centre.
fn distance(point: ArrayView1<f32>, centre: ArrayView1<f32>) -> f32 {
    let pairs = point.iter().zip(centre);
    pairs.map(|(a, b)| (a - b) * (a - b)).sum()
}

/// Every new centre is a point. Points far from all earlier centres are more likely.
fn pick_centres(points: &Array2<f32>, groups: usize, rng: &mut Rng) -> Array2<f32> {
    let count = points.nrows();
    let mut centres = Array2::zeros((groups, points.ncols()));
    centres
        .row_mut(0)
        .assign(&points.row(rng.next() as usize % count));
    let mut nearest = points.map_axis(Axis(1), |point| distance(point, centres.row(0)));
    for group in 1..groups {
        let mut left = rng.unit() * nearest.iter().map(|&far| far as f64).sum::<f64>();
        let mut chosen = 0;
        while chosen < count - 1 {
            left -= nearest[chosen] as f64;
            if left <= 0.0 {
                break;
            }
            chosen += 1;
        }
        centres.row_mut(group).assign(&points.row(chosen));
        for (nearest, point) in nearest.iter_mut().zip(points.outer_iter()) {
            *nearest = nearest.min(distance(point, centres.row(group)));
        }
    }
    centres
}

/// Finds the closest centre of every point. The square of a distance is
/// point * point - 2 * point * centre + centre * centre, so one matrix product does it. Also
/// returns the sum of the squares of the distances.
fn assign(
    points: &Array2<f32>,
    point_squares: &Array1<f32>,
    centres: &Array2<f32>,
) -> (Vec<usize>, f64) {
    let scores = points.dot(&centres.t()) * -2.0 + squares(centres);
    let mut labels = Vec::with_capacity(points.nrows());
    let mut spread = 0.0;
    for (scores, square) in scores.outer_iter().zip(point_squares) {
        let mut best = 0;
        for (group, &score) in scores.iter().enumerate() {
            if score < scores[best] {
                best = group;
            }
        }
        labels.push(best);
        spread += (square + scores[best]) as f64;
    }
    (labels, spread)
}

/// Moves every centre to the middle of its points. A centre without points stays.
fn move_centres(points: &Array2<f32>, labels: &[usize], centres: &mut Array2<f32>) -> Vec<usize> {
    let mut sums = Array2::<f32>::zeros(centres.dim());
    let mut sizes = vec![0; centres.nrows()];
    for (point, &label) in points.outer_iter().zip(labels) {
        Zip::from(sums.row_mut(label))
            .and(point)
            .for_each(|sum, value| *sum += value);
        sizes[label] += 1;
    }
    for (group, &size) in sizes.iter().enumerate() {
        if size > 0 {
            let middle = &sums.row(group) / size as f32;
            centres.row_mut(group).assign(&middle);
        }
    }
    sizes
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, size, groups, rounds) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 27011 };
    let points = make_points(count, size, groups, &mut rng);
    let point_squares = squares(&points);
    let mut centres = pick_centres(&points, groups, &mut rng);
    let (mut labels, first) = assign(&points, &point_squares, &centres);
    let mut sizes = Vec::new();
    let mut spread = first;
    for _ in 0..rounds {
        sizes = move_centres(&points, &labels, &mut centres);
        (labels, spread) = assign(&points, &point_squares, &centres);
    }
    sizes.sort();
    let square: f64 = centres.iter().map(|value| (value * value) as f64).sum();
    println!(
        "kmeans points={count} size={size} groups={groups} rounds={rounds} first={:.3} last={:.3} smallest={} largest={} centre={:.3}",
        first / count as f64,
        spread / count as f64,
        sizes[0],
        sizes[sizes.len() - 1],
        square / centres.len() as f64
    );
}
