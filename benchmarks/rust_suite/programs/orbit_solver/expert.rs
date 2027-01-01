//! Follows systems that change over time, with a solver compiled for each rule of change
//! and states of a fixed size.
fn moved<const N: usize>(state: &[f64; N], slope: &[f64; N], dt: f64) -> [f64; N] {
    std::array::from_fn(|i| state[i] + dt * slope[i])
}

fn solve<const N: usize>(
    start: [f64; N],
    steps: usize,
    dt: f64,
    slope: impl Fn(&[f64; N]) -> [f64; N],
) -> [f64; N] {
    let mut state = start;
    for _ in 0..steps {
        let k1 = slope(&state);
        let k2 = slope(&moved(&state, &k1, dt / 2.0));
        let k3 = slope(&moved(&state, &k2, dt / 2.0));
        let k4 = slope(&moved(&state, &k3, dt));
        for i in 0..N {
            state[i] += dt / 6.0 * (k1[i] + 2.0 * k2[i] + 2.0 * k3[i] + k4[i]);
        }
    }
    state
}

fn main() {
    let steps: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let planet = solve([1.0, 0.0, 0.0, 1.1], steps, 0.001, |s| {
        let square = s[0] * s[0] + s[1] * s[1];
        let strength = -1.0 / (square * square.sqrt());
        [s[2], s[3], s[0] * strength, s[1] * strength]
    });
    let weather = solve([1.0, 1.0, 1.0], steps.min(10000), 0.001, |s| {
        [
            10.0 * (s[1] - s[0]),
            s[0] * (28.0 - s[2]) - s[1],
            s[0] * s[1] - 8.0 / 3.0 * s[2],
        ]
    });
    let animals = solve([10.0, 5.0], steps, 0.001, |s| {
        let eaten = s[0] * s[1];
        [1.1 * s[0] - 0.4 * eaten, 0.1 * eaten - 0.4 * s[1]]
    });
    println!(
        "orbit_solver steps={steps} planet={:.6},{:.6} weather={:.4},{:.4} animals={:.6},{:.6}",
        planet[0], planet[1], weather[0], weather[2], animals[0], animals[1]
    );
}
