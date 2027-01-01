//! Prices stock options two ways: a formula for simple ones, and simulated prices for
//! ones that pay out on an average.
use std::f64::consts::TAU;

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
    /// A float in (0, 1).
    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

#[derive(Clone, Copy)]
struct Terms {
    spot: f64,
    strike: f64,
    rate: f64,
    volatility: f64,
    years: f64,
}

/// The chance that a standard normal value is below x (Abramowitz and Stegun 26.2.17).
fn normal_below(x: f64) -> f64 {
    let k = 1.0 / (1.0 + 0.2316419 * x.abs());
    let series = k
        * (0.319381530
            + k * (-0.356563782 + k * (1.781477937 + k * (-1.821255978 + k * 1.330274429))));
    let tail = series * (-x * x / 2.0).exp() / TAU.sqrt();
    if x >= 0.0 {
        1.0 - tail
    } else {
        tail
    }
}

fn formula_price(terms: Terms) -> f64 {
    let spread = terms.volatility * terms.years.sqrt();
    let drift = (terms.rate + terms.volatility * terms.volatility / 2.0) * terms.years;
    let d1 = ((terms.spot / terms.strike).ln() + drift) / spread;
    let d2 = d1 - spread;
    let discount = (-terms.rate * terms.years).exp();
    terms.spot * normal_below(d1) - terms.strike * discount * normal_below(d2)
}

/// Two normal values from two uniform ones.
fn normal_pair(rng: &mut Rng) -> (f64, f64) {
    let radius = (-2.0 * rng.unit().ln()).sqrt();
    let angle = TAU * rng.unit();
    (radius * angle.cos(), radius * angle.sin())
}

fn average_price(terms: Terms, paths: usize, steps: usize, rng: &mut Rng) -> f64 {
    let dt = terms.years / steps as f64;
    let drift = (terms.rate - terms.volatility * terms.volatility / 2.0) * dt;
    let spread = terms.volatility * dt.sqrt();
    let mut total = 0.0;
    for _ in 0..paths {
        let mut price = terms.spot;
        let mut sum = 0.0;
        for _ in 0..steps / 2 {
            let (first, second) = normal_pair(rng);
            price *= (drift + spread * first).exp();
            sum += price;
            price *= (drift + spread * second).exp();
            sum += price;
        }
        total += (sum / steps as f64 - terms.strike).max(0.0);
    }
    (-terms.rate * terms.years).exp() * total / paths as f64
}

fn main() {
    let options: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let paths: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 109 };
    let mut formula = 0.0;
    for _ in 0..options {
        let terms = Terms {
            spot: 50.0 + 100.0 * rng.unit(),
            strike: 50.0 + 100.0 * rng.unit(),
            rate: 0.05 * rng.unit(),
            volatility: 0.1 + 0.4 * rng.unit(),
            years: 0.1 + 2.0 * rng.unit(),
        };
        formula += formula_price(terms);
    }
    let terms = Terms {
        spot: 100.0,
        strike: 100.0,
        rate: 0.03,
        volatility: 0.25,
        years: 1.0,
    };
    let average = average_price(terms, paths, 50, &mut rng);
    println!(
        "option_prices options={options} paths={paths} formula={formula:.4} average={average:.6}"
    );
}
