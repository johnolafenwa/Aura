//! Prices stock options eight at a time, with the wide crate's lanes and its exp, ln and
//! sin_cos.
use std::f64::consts::TAU;
use wide::f64x8;

const LANES: usize = 8;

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
        self.next() as f64 / 2147483647.0
    }
}

fn splat(value: f64) -> f64x8 {
    f64x8::splat(value)
}

fn normal_below(x: f64x8) -> f64x8 {
    let k = splat(1.0) / (splat(1.0) + splat(0.2316419) * x.abs());
    let mut series = splat(1.330274429);
    for factor in [-1.821255978, 1.781477937, -0.356563782, 0.319381530] {
        series = series * k + splat(factor);
    }
    let tail = series * k * (x * x * splat(-0.5)).exp() * splat(1.0 / TAU.sqrt());
    x.simd_ge(splat(0.0)).select(splat(1.0) - tail, tail)
}

fn formula_prices(rng: &mut Rng, count: usize) -> f64 {
    // An empty lane holds terms whose price is not added.
    let mut terms = [[1.0; LANES]; 5];
    for lane in 0..count {
        terms[0][lane] = 50.0 + 100.0 * rng.unit();
        terms[1][lane] = 50.0 + 100.0 * rng.unit();
        terms[2][lane] = 0.05 * rng.unit();
        terms[3][lane] = 0.1 + 0.4 * rng.unit();
        terms[4][lane] = 0.1 + 2.0 * rng.unit();
    }
    let [spot, strike, rate, volatility, years] = terms.map(f64x8::from);
    let spread = volatility * years.sqrt();
    let d1 =
        ((spot / strike).ln() + (rate + volatility * volatility * splat(0.5)) * years) / spread;
    let price =
        spot * normal_below(d1) - strike * (-rate * years).exp() * normal_below(d1 - spread);
    price.to_array()[..count].iter().sum()
}

fn main() {
    let options: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let paths: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let mut rng = Rng { state: 109 };
    let mut formula = 0.0;
    for first in (0..options).step_by(LANES) {
        formula += formula_prices(&mut rng, LANES.min(options - first));
    }
    let (strike, rate, volatility, steps) = (100.0, 0.03, 0.25, 50);
    let dt = 1.0 / steps as f64;
    let drift = splat((rate - volatility * volatility / 2.0) * dt);
    let spread = splat(volatility * dt.sqrt());
    let mut total = 0.0;
    let mut draws = vec![[[0.5; LANES]; 2]; steps / 2];
    for first in (0..paths).step_by(LANES) {
        let count = LANES.min(paths - first);
        for lane in 0..count {
            for draw in &mut draws {
                draw[0][lane] = rng.unit();
                draw[1][lane] = rng.unit();
            }
        }
        let mut price = splat(100.0);
        let mut sum = splat(0.0);
        for draw in &draws {
            let radius = (f64x8::from(draw[0]).ln() * splat(-2.0)).sqrt() * spread;
            let (sin, cos) = (f64x8::from(draw[1]) * splat(TAU)).sin_cos();
            price *= (drift + radius * cos).exp();
            sum += price;
            price *= (drift + radius * sin).exp();
            sum += price;
        }
        let paid = (sum / splat(steps as f64) - splat(strike)).max(splat(0.0));
        total += paid.to_array()[..count].iter().sum::<f64>();
    }
    let average = (-rate).exp() * total / paths as f64;
    println!(
        "option_prices options={options} paths={paths} formula={formula:.4} average={average:.6}"
    );
}
