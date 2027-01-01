//! Turns what each person watched, searched and bought into one vector, as recommenders
//! do: it gathers a row for every id and takes a weighted sum, a mean or a maximum.
//!
//! One person is finished at a time in small buffers, and the rows of later ids are
//! asked for early.
use multiversion::multiversion;
use std::time::Instant;

const LANES: usize = 16;
/// How many ids ahead a row is asked for.
const AHEAD: usize = 6;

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

struct Bags {
    ids: Vec<u32>,
    weights: Vec<f32>,
    starts: Vec<u32>,
}

impl Bags {
    fn new(count: usize, rows: usize, longest: i64, rng: &mut Rng) -> Bags {
        let mut bags = Bags {
            ids: Vec::new(),
            weights: Vec::new(),
            starts: vec![0],
        };
        for _ in 0..count {
            for _ in 0..rng.next() % (longest + 1) {
                let limit = 1 + rng.next() % rows as i64;
                bags.ids.push((rng.next() % limit) as u32);
                bags.weights.push((0.25 + rng.unit()) as f32);
            }
            bags.starts.push(bags.ids.len() as u32);
        }
        bags
    }
}

struct Table {
    values: Vec<f32>,
    bags: Bags,
}

/// Puts a row for every id of one person together in `out`, with `step` taking the
/// number so far, the number in the row and the weight. Returns how many ids there are.
#[inline(always)]
fn gather(
    table: &Table,
    person: usize,
    start: f32,
    out: &mut [f32],
    step: impl Fn(f32, f32, f32) -> f32,
) -> usize {
    out.fill(start);
    let bags = &table.bags;
    let range = bags.starts[person] as usize..bags.starts[person + 1] as usize;
    for place in range.clone() {
        #[cfg(target_arch = "x86_64")]
        if let Some(&id) = bags.ids.get(place + AHEAD) {
            use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
            for line in table.values[id as usize * out.len()..][..out.len()].chunks(16) {
                // SAFETY: a prefetch reads nothing, and the address is inside the table.
                unsafe { _mm_prefetch::<_MM_HINT_T0>(line.as_ptr().cast()) };
            }
        }
        let weight = bags.weights[place];
        let row = &table.values[bags.ids[place] as usize * out.len()..][..out.len()];
        for (value, next) in out.iter_mut().zip(row) {
            *value = step(*value, *next, weight);
        }
    }
    range.len()
}

/// The sum of the squares of the tastes, and the sum and the largest of the scores.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn run(tables: &[Table; 3], offers: &[f32], size: usize) -> (f64, f64, f32) {
    let mut parts = [(); 3].map(|_| vec![0.0; size]);
    let (mut squares, mut total, mut best) = (0.0, 0.0, f32::NEG_INFINITY);
    for (person, offer) in offers.chunks_exact(size).enumerate() {
        let [watched, searched, bought] = &mut parts;
        gather(&tables[0], person, 0.0, watched, |a, b, weight| {
            a + b * weight
        });
        let count = gather(&tables[1], person, 0.0, searched, |a, b, _| a + b);
        let share = 1.0 / count.max(1) as f32;
        let larger = |a, b, _| if a > b { a } else { b };
        if gather(&tables[2], person, f32::NEG_INFINITY, bought, larger) == 0 {
            bought.fill(0.0);
        }
        let mut square = [0.0f32; LANES];
        let mut score = [0.0f32; LANES];
        for at in (0..size).step_by(LANES) {
            for lane in 0..LANES.min(size - at) {
                let i = at + lane;
                let taste = watched[i] + searched[i] * share + bought[i];
                square[lane] += taste * taste;
                score[lane] += taste * offer[i];
            }
        }
        squares += square.iter().sum::<f32>() as f64;
        let score: f32 = score.iter().sum();
        total += score as f64;
        best = best.max(score);
    }
    (squares, total, best)
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (rows, size, people) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 9241 };
    let values = [1.0, 2.0, 1.0].map(|scale| numbers(rows * size, scale, &mut rng));
    let mut bags = [60, 25, 8]
        .map(|longest| Bags::new(people, rows, longest, &mut rng))
        .into_iter();
    let tables = values.map(|values| Table {
        values,
        bags: bags.next().unwrap(),
    });
    let offers = numbers(people * size, 2.0, &mut rng);
    let started = Instant::now();
    let (squares, total, best) = run(&tables, &offers, size);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "embedding_bag rows={rows} size={size} ids={} length={:.5} score={:.4} best={best:.3}",
        tables
            .iter()
            .map(|table| table.bags.ids.len())
            .sum::<usize>(),
        (squares / offers.len() as f64).sqrt(),
        total / people as f64
    );
}
