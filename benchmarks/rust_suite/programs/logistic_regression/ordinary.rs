//! Learns which advertisements people click with logistic regression. Each view has a few
//! of many thousand features, so only those are stored and only their weights change.
use std::time::Instant;

const BATCH: usize = 256;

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

/// View i has the features from starts[i] to starts[i + 1].
struct Views {
    features: Vec<usize>,
    amounts: Vec<f32>,
    starts: Vec<usize>,
    clicked: Vec<f32>,
}

impl Views {
    /// Features with low numbers are common. Hidden weights decide who clicks.
    fn new(count: usize, features: usize, rng: &mut Rng) -> Views {
        let truth: Vec<f64> = (0..features).map(|_| rng.unit() * 3.0 - 1.5).collect();
        let mut views = Views {
            features: Vec::new(),
            amounts: Vec::new(),
            starts: vec![0],
            clicked: Vec::new(),
        };
        for _ in 0..count {
            let mut score = rng.unit() - 0.5;
            for _ in 0..5 + rng.next() % 30 {
                let limit = 1 + rng.next() as usize % features;
                let feature = rng.next() as usize % limit;
                let amount = (0.5 + rng.unit()) as f32;
                views.features.push(feature);
                views.amounts.push(amount);
                score += truth[feature] * amount as f64;
            }
            views.starts.push(views.features.len());
            views.clicked.push(if score > 0.0 { 1.0 } else { 0.0 });
        }
        views
    }

    fn len(&self) -> usize {
        self.clicked.len()
    }

    /// The features of one view and their amounts.
    fn view(&self, number: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let range = self.starts[number]..self.starts[number + 1];
        let amounts = self.amounts[range.clone()].iter().copied();
        self.features[range].iter().copied().zip(amounts)
    }
}

struct Model {
    weights: Vec<f32>,
    bias: f32,
}

impl Model {
    fn chance(&self, views: &Views, number: usize) -> f32 {
        let mut score = self.bias;
        for (feature, amount) in views.view(number) {
            score += self.weights[feature] * amount;
        }
        (1.0 / (1.0 + (-score as f64).exp())) as f32
    }

    /// One step down the slope of the views from `first` on. Every chance is worked out
    /// before any weight changes.
    fn learn(&mut self, views: &Views, first: usize, speed: f32) {
        let last = (first + BATCH).min(views.len());
        let errors: Vec<f32> = (first..last)
            .map(|i| self.chance(views, i) - views.clicked[i])
            .collect();
        let step = speed / (last - first) as f32;
        for (i, error) in (first..last).zip(errors) {
            let change = error * step;
            self.bias -= change;
            for (feature, amount) in views.view(i) {
                self.weights[feature] -= change * amount;
            }
        }
    }
}

struct Quality {
    loss: f64,
    right: usize,
    /// The share of pairs, one clicked and one not, in the right order.
    area: f64,
}

fn judge(model: &Model, views: &Views) -> Quality {
    let mut loss = 0.0;
    let mut right = 0;
    let mut chances = Vec::new();
    for i in 0..views.len() {
        let chance = model.chance(views, i);
        let clicked = views.clicked[i] > 0.5;
        let likely = if clicked {
            chance as f64
        } else {
            1.0 - chance as f64
        };
        loss -= likely.max(0.0000001).ln();
        if clicked == (chance > 0.5) {
            right += 1;
        }
        chances.push((chance, clicked));
    }
    chances.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut clicks = 0;
    let mut ordered = 0;
    for (_, clicked) in chances.iter().rev() {
        if *clicked {
            clicks += 1;
        } else {
            ordered += clicks;
        }
    }
    let pairs = (clicks * (views.len() - clicks)) as f64;
    Quality {
        loss: loss / views.len() as f64,
        right,
        area: ordered as f64 / pairs,
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, features, epochs) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 19013 };
    let views = Views::new(count, features, &mut rng);
    let mut model = Model {
        weights: vec![0.0; features],
        bias: 0.0,
    };
    let started = Instant::now();
    for epoch in 0..epochs {
        let speed = (2.0 / (1.0 + 0.2 * epoch as f64)) as f32;
        for first in (0..count).step_by(BATCH) {
            model.learn(&views, first, speed);
        }
    }
    let quality = judge(&model, &views);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    let size: f64 = model
        .weights
        .iter()
        .map(|&weight| weight as f64 * weight as f64)
        .sum();
    println!(
        "logistic_regression views={count} features={features} epochs={epochs} stored={} loss={:.5} right={} area={:.5} size={size:.3}",
        views.features.len(),
        quality.loss,
        quality.right,
        quality.area
    );
}
