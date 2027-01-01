//! Turns what each person watched, searched and bought into one vector, as recommenders
//! do: it gathers a row for every id and takes a weighted sum, a mean or a maximum.
use std::time::Instant;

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

#[derive(Clone, Copy)]
enum Mode {
    WeightedSum,
    Mean,
    Largest,
}

/// One list of ids for each person, all in one row. Person i has the ids from
/// starts[i] to starts[i + 1]. Some people have none.
struct Bags {
    ids: Vec<usize>,
    weights: Vec<f32>,
    starts: Vec<usize>,
}

impl Bags {
    /// Low ids are popular.
    fn new(count: usize, rows: usize, longest: i64, rng: &mut Rng) -> Bags {
        let mut bags = Bags {
            ids: Vec::new(),
            weights: Vec::new(),
            starts: vec![0],
        };
        for _ in 0..count {
            for _ in 0..rng.next() % (longest + 1) {
                let limit = 1 + rng.next() % rows as i64;
                bags.ids.push((rng.next() % limit) as usize);
                bags.weights.push((0.25 + rng.unit()) as f32);
            }
            bags.starts.push(bags.ids.len());
        }
        bags
    }
}

/// One row of `size` numbers for each bag.
fn embed(table: &[f32], size: usize, bags: &Bags, mode: Mode) -> Vec<f32> {
    let mut result = vec![0.0; (bags.starts.len() - 1) * size];
    for (bag, result) in bags.starts.windows(2).zip(result.chunks_exact_mut(size)) {
        let (first, last) = (bag[0], bag[1]);
        if first == last {
            continue;
        }
        let ids = &bags.ids[first..last];
        let row = |id: usize| &table[id * size..(id + 1) * size];
        match mode {
            Mode::WeightedSum => {
                for (&id, weight) in ids.iter().zip(&bags.weights[first..last]) {
                    for (sum, value) in result.iter_mut().zip(row(id)) {
                        *sum += weight * value;
                    }
                }
            }
            Mode::Mean => {
                for &id in ids {
                    for (sum, value) in result.iter_mut().zip(row(id)) {
                        *sum += value;
                    }
                }
                let share = 1.0 / ids.len() as f32;
                for sum in result {
                    *sum *= share;
                }
            }
            Mode::Largest => {
                result.copy_from_slice(row(ids[0]));
                for &id in &ids[1..] {
                    for (largest, value) in result.iter_mut().zip(row(id)) {
                        *largest = largest.max(*value);
                    }
                }
            }
        }
    }
    result
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, size, people) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 9241 };
    let watched = numbers(rows * size, 1.0, &mut rng);
    let searched = numbers(rows * size, 2.0, &mut rng);
    let bought = numbers(rows * size, 1.0, &mut rng);
    let watched_bags = Bags::new(people, rows, 60, &mut rng);
    let searched_bags = Bags::new(people, rows, 25, &mut rng);
    let bought_bags = Bags::new(people, rows, 8, &mut rng);
    let offers = numbers(people * size, 2.0, &mut rng);
    let started = Instant::now();
    let by_watched = embed(&watched, size, &watched_bags, Mode::WeightedSum);
    let by_searched = embed(&searched, size, &searched_bags, Mode::Mean);
    let by_bought = embed(&bought, size, &bought_bags, Mode::Largest);
    let taste: Vec<f32> = by_watched
        .iter()
        .zip(&by_searched)
        .zip(&by_bought)
        .map(|((a, b), c)| a + b + c)
        .collect();
    // How well each person's offer fits.
    let scores: Vec<f32> = taste
        .chunks_exact(size)
        .zip(offers.chunks_exact(size))
        .map(|(taste, offer)| taste.iter().zip(offer).map(|(a, b)| a * b).sum())
        .collect();
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let ids = watched_bags.ids.len() + searched_bags.ids.len() + bought_bags.ids.len();
    let square: f64 = taste.iter().map(|value| (value * value) as f64).sum();
    let score: f64 = scores.iter().map(|&score| score as f64).sum();
    println!(
        "embedding_bag rows={rows} size={size} ids={ids} length={:.5} score={:.4} best={:.3}",
        (square / taste.len() as f64).sqrt(),
        score / people as f64,
        scores.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b))
    );
}
