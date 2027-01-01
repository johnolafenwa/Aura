//! Follows systems that change over time, with one solver that takes the rule of change
//! as a function.

/// One Runge-Kutta step of the fourth order.
fn step(state: &[f64], dt: f64, slope: &dyn Fn(&[f64]) -> Vec<f64>) -> Vec<f64> {
    let k1 = slope(state);
    let k2 = slope(&moved(state, &k1, dt / 2.0));
    let k3 = slope(&moved(state, &k2, dt / 2.0));
    let k4 = slope(&moved(state, &k3, dt));
    (0..state.len())
        .map(|i| state[i] + dt / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]))
        .collect()
}

fn moved(state: &[f64], slope: &[f64], dt: f64) -> Vec<f64> {
    (0..state.len()).map(|i| state[i] + dt * slope[i]).collect()
}

fn solve(start: &[f64], steps: usize, dt: f64, slope: &dyn Fn(&[f64]) -> Vec<f64>) -> Vec<f64> {
    let mut state = start.to_vec();
    for _ in 0..steps {
        state = step(&state, dt, slope);
    }
    state
}

/// A planet around a sun at the origin: position, then velocity.
fn pull(state: &[f64]) -> Vec<f64> {
    let distance = (state[0] * state[0] + state[1] * state[1]).sqrt();
    let strength = -1.0 / (distance * distance * distance);
    vec![state[2], state[3], state[0] * strength, state[1] * strength]
}

fn main() {
    let steps: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let planet = solve(&[1.0, 0.0, 0.0, 1.1], steps, 0.001, &pull);
    let sigma = 10.0;
    let rho = 28.0;
    let beta = 8.0 / 3.0;
    let weather = solve(&[1.0, 1.0, 1.0], steps.min(10000), 0.001, &|s| {
        vec![
            sigma * (s[1] - s[0]),
            s[0] * (rho - s[2]) - s[1],
            s[0] * s[1] - beta * s[2],
        ]
    });
    let eaten = 0.4;
    let animals = solve(&[10.0, 5.0], steps, 0.001, &|s| {
        vec![
            1.1 * s[0] - eaten * s[0] * s[1],
            0.1 * s[0] * s[1] - 0.4 * s[1],
        ]
    });
    println!(
        "orbit_solver steps={steps} planet={:.6},{:.6} weather={:.4},{:.4} animals={:.6},{:.6}",
        planet[0], planet[1], weather[0], weather[2], animals[0], animals[1]
    );
}
