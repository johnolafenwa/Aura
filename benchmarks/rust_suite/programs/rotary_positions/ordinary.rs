//! Gives queries and keys their places in a text with rotary embeddings: each pair of
//! numbers is turned by an angle that grows with the position.
use ndarray::{s, Array2, Array4, Axis};
use std::time::Instant;

const BASE: f64 = 10000.0;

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

/// Numbers between -1.5 and 1.5.
fn random_array(shape: (usize, usize, usize, usize), rng: &mut Rng) -> Array4<f32> {
    Array4::from_shape_simple_fn(shape, || ((rng.unit() - 0.5) * 3.0) as f32)
}

/// The cosine and sine of every position and pair of numbers.
struct Turns {
    cosines: Array2<f32>,
    sines: Array2<f32>,
}

impl Turns {
    /// Longer contexts than the model was trained on are squeezed by `stretch`.
    fn new(length: usize, size: usize, stretch: f64) -> Turns {
        let mut cosines = Array2::zeros((length, size / 2));
        let mut sines = Array2::zeros((length, size / 2));
        for pair in 0..size / 2 {
            let speed = BASE.powf(-2.0 * pair as f64 / size as f64) / stretch;
            for position in 0..length {
                let angle = position as f64 * speed;
                cosines[[position, pair]] = angle.cos() as f32;
                sines[[position, pair]] = angle.sin() as f32;
            }
        }
        Turns { cosines, sines }
    }
}

/// Turns [text, head, token, size] in place of the pairs (0, 1), (2, 3) and so on.
/// Token t of the block stands at position first + t.
fn rotate(x: &Array4<f32>, turns: &Turns, first: usize) -> Array4<f32> {
    let positions = s![first..first + x.len_of(Axis(2)), ..];
    let cosines = turns.cosines.slice(positions);
    let sines = turns.sines.slice(positions);
    let even = x.slice(s![.., .., .., ..;2]);
    let odd = x.slice(s![.., .., .., 1..;2]);
    let mut turned = Array4::zeros(x.raw_dim());
    turned
        .slice_mut(s![.., .., .., ..;2])
        .assign(&(&even * &cosines - &odd * &sines));
    turned
        .slice_mut(s![.., .., .., 1..;2])
        .assign(&(&even * &sines + &odd * &cosines));
    turned
}

fn mean(values: impl ExactSizeIterator<Item = f32>) -> f64 {
    let count = values.len() as f64;
    values.map(|value| value as f64).sum::<f64>() / count
}

/// The score of each query with the key `distance` tokens before it. It depends on the
/// distance and not on the position.
fn score_at(q: &Array4<f32>, k: &Array4<f32>, distance: usize) -> f64 {
    let length = q.len_of(Axis(2));
    let later = q.slice(s![.., .., distance.., ..]);
    let earlier = k.slice(s![.., .., ..length - distance, ..]);
    mean((&later * &earlier).sum_axis(Axis(3)).into_iter())
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (texts, heads, length, size) = (args[0], args[1], args[2], args[3]);
    let steps = 4;
    let mut rng = Rng { state: 6151 };
    let q = random_array((texts, heads, length, size), &mut rng);
    let k = random_array((texts, heads, length, size), &mut rng);
    let started = Instant::now();
    let turns = Turns::new(length * steps, size, 2.0);
    let (mut first_sum, mut near, mut far) = (0.0, 0.0, 0.0);
    // The text arrives in blocks, as it does while a model writes.
    for step in 0..steps {
        let turned_q = rotate(&q, &turns, step * length);
        let turned_k = rotate(&k, &turns, step * length);
        first_sum += mean(turned_q.iter().copied()) + mean(turned_k.iter().copied());
        near += score_at(&turned_q, &turned_q, 1);
        far += score_at(&turned_q, &turned_k, 0) + score_at(&turned_k, &turned_k, length / 2);
    }
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "rotary_positions tokens={} heads={heads} size={size} mean={first_sum:.5} near={near:.4} far={far:.4}",
        texts * length * steps
    );
}
