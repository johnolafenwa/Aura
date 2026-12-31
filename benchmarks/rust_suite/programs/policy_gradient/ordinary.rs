//! Teaches a small network to balance a pole on a cart. It plays whole games, and then makes
//! the moves that led to long games more likely (REINFORCE).

const INPUTS: usize = 4;
const MOST_STEPS: usize = 200;
const FADE: f64 = 0.99;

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

/// A cart on a track with a pole on top, as in the classic control problem.
struct CartPole {
    place: f64,
    speed: f64,
    angle: f64,
    turn: f64,
}

impl CartPole {
    fn new(rng: &mut Rng) -> CartPole {
        let mut near_zero = || (rng.unit() - 0.5) * 0.1;
        CartPole {
            place: near_zero(),
            speed: near_zero(),
            angle: near_zero(),
            turn: near_zero(),
        }
    }

    /// Pushes the cart for a fiftieth of a second. Returns false once the pole has fallen
    /// or the cart has left the track.
    fn push(&mut self, right: bool) -> bool {
        let force = if right { 10.0 } else { -10.0 };
        let (sine, cosine) = self.angle.sin_cos();
        let pull = (force + 0.05 * self.turn * self.turn * sine) / 1.1;
        let fall = (9.8 * sine - cosine * pull) / (0.5 * (4.0 / 3.0 - 0.1 * cosine * cosine / 1.1));
        let rush = pull - 0.05 * fall * cosine / 1.1;
        self.place += 0.02 * self.speed;
        self.speed += 0.02 * rush;
        self.angle += 0.02 * self.turn;
        self.turn += 0.02 * fall;
        self.place.abs() < 2.4 && self.angle.abs() < 0.2094
    }

    /// What the network sees, each number about as large as the others.
    fn state(&self) -> [f64; INPUTS] {
        [
            self.place,
            self.speed * 0.5,
            self.angle * 10.0,
            self.turn * 0.5,
        ]
    }
}

/// One step of a game: what the network saw, and how it chose.
struct Move {
    state: [f64; INPUTS],
    hidden: Vec<f64>,
    chance: f64,
    right: bool,
}

/// One hidden layer with tanh, then the chance to push right.
struct Policy {
    /// The weights of the inputs for each hidden number, and its bias.
    first: Vec<([f64; INPUTS], f64)>,
    /// One weight for each hidden number.
    last: Vec<f64>,
    last_bias: f64,
}

impl Policy {
    fn new(hidden: usize, rng: &mut Rng) -> Policy {
        let mut weight = || (rng.unit() - 0.5) * 0.5;
        Policy {
            first: (0..hidden)
                .map(|_| ([(); INPUTS].map(|_| weight()), weight()))
                .collect(),
            last: (0..hidden).map(|_| weight()).collect(),
            last_bias: weight(),
        }
    }

    fn zeros(hidden: usize) -> Policy {
        Policy {
            first: vec![([0.0; INPUTS], 0.0); hidden],
            last: vec![0.0; hidden],
            last_bias: 0.0,
        }
    }

    fn choose(&self, state: [f64; INPUTS], rng: &mut Rng) -> Move {
        let mut hidden = Vec::with_capacity(self.last.len());
        let mut score = self.last_bias;
        for ((weights, bias), last) in self.first.iter().zip(&self.last) {
            let mut total = *bias;
            for (weight, value) in weights.iter().zip(&state) {
                total += weight * value;
            }
            let value = total.tanh();
            hidden.push(value);
            score += value * last;
        }
        let chance = 1.0 / (1.0 + (-score).exp());
        Move {
            state,
            hidden,
            chance,
            right: rng.unit() < chance,
        }
    }

    /// Adds the slope of the logarithm of the chance of a move, times its worth.
    fn add_slope(&self, step: &Move, worth: f64, slopes: &mut Policy) {
        let error = (if step.right { 1.0 } else { 0.0 } - step.chance) * worth;
        for (i, &value) in step.hidden.iter().enumerate() {
            slopes.last[i] += error * value;
            let back = error * self.last[i] * (1.0 - value * value);
            let (weights, bias) = &mut slopes.first[i];
            for (weight, input) in weights.iter_mut().zip(&step.state) {
                *weight += back * input;
            }
            *bias += back;
        }
        slopes.last_bias += error;
    }

    fn climb(&mut self, slopes: &Policy, step: f64) {
        for ((weights, bias), (slopes, bias_slope)) in self.first.iter_mut().zip(&slopes.first) {
            for (weight, slope) in weights.iter_mut().zip(slopes) {
                *weight += slope * step;
            }
            *bias += bias_slope * step;
        }
        for (weight, slope) in self.last.iter_mut().zip(&slopes.last) {
            *weight += slope * step;
        }
        self.last_bias += slopes.last_bias * step;
    }
}

fn play(policy: &Policy, rng: &mut Rng) -> Vec<Move> {
    let mut game = CartPole::new(rng);
    let mut moves = Vec::new();
    let mut standing = true;
    while standing && moves.len() < MOST_STEPS {
        let step = policy.choose(game.state(), rng);
        standing = game.push(step.right);
        moves.push(step);
    }
    moves
}

/// The worth of every move: the steps that came after it, later ones counting less. The mean
/// is taken away and the spread made 1 over all games of a round.
fn rate_moves(games: &[Vec<Move>]) -> Vec<Vec<f64>> {
    let mut worths = Vec::with_capacity(games.len());
    let mut total = 0.0;
    let mut square = 0.0;
    let mut count = 0;
    for moves in games {
        let mut worth = vec![0.0; moves.len()];
        let mut after = 0.0;
        for worth in worth.iter_mut().rev() {
            after = 1.0 + FADE * after;
            *worth = after;
            total += after;
            square += after * after;
        }
        count += moves.len();
        worths.push(worth);
    }
    let mean = total / count as f64;
    let spread = (square / count as f64 - mean * mean).sqrt() + 0.000001;
    for worth in worths.iter_mut().flatten() {
        *worth = (*worth - mean) / spread;
    }
    worths
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (hidden, game_count, rounds) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 29009 };
    let mut policy = Policy::new(hidden, &mut rng);
    let mut lengths = Vec::with_capacity(rounds);
    let mut steps = 0;
    for _ in 0..rounds {
        let games: Vec<Vec<Move>> = (0..game_count).map(|_| play(&policy, &mut rng)).collect();
        let worths = rate_moves(&games);
        let mut slopes = Policy::zeros(hidden);
        let mut count = 0;
        for (moves, worths) in games.iter().zip(&worths) {
            for (step, &worth) in moves.iter().zip(worths) {
                policy.add_slope(step, worth, &mut slopes);
            }
            count += moves.len();
        }
        policy.climb(&slopes, 8.0 / (hidden * count) as f64);
        steps += count;
        lengths.push(count as f64 / game_count as f64);
    }
    let first = policy.first.iter();
    let size: f64 = first
        .flat_map(|(weights, bias)| weights.iter().chain([bias]))
        .map(|weight| weight * weight)
        .sum();
    println!(
        "policy_gradient hidden={hidden} games={game_count} rounds={rounds} steps={steps} first={:.2} last={:.2} best={:.2} size={size:.4}",
        lengths[0],
        lengths[rounds - 1],
        lengths.iter().fold(0.0f64, |best, &length| best.max(length))
    );
}
