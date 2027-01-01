//! Teaches a small network to balance a pole on a cart. It plays whole games, and then makes
//! the moves that led to long games more likely (REINFORCE).
//!
//! The network keeps the weights of eight hidden numbers next to each other, so that they
//! are worked out together. All moves of a round go into two lists that are used again.
use multiversion::multiversion;

const LANES: usize = 8;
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

/// exp for x from -700 to 700, from its series. It has no branch, so that loops over it
/// turn into vector code.
#[inline(always)]
fn exp(x: f64) -> f64 {
    let shifted = x * std::f64::consts::LOG2_E + 6755399441055744.0;
    let n = shifted - 6755399441055744.0;
    let r = x - n * 0.693_147_180_369_123_8 - n * 1.908_214_929_270_587_7e-10;
    let mut p = 1.0 / 479001600.0;
    for factorial in [
        39916800.0, 3628800.0, 362880.0, 40320.0, 5040.0, 720.0, 120.0, 24.0, 6.0, 2.0, 1.0, 1.0,
    ] {
        p = p * r + 1.0 / factorial;
    }
    p * f64::from_bits((shifted.to_bits() << 52).wrapping_add(1023 << 52))
}

#[inline(always)]
fn tanh(x: f64) -> f64 {
    1.0 - 2.0 / (1.0 + exp((2.0 * x).clamp(-40.0, 40.0)))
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

/// The numbers of eight hidden places. The last block can have places with weight 0.
type Lanes = [f64; LANES];

/// The weights of eight hidden numbers: for each input, for the bias, and to the score.
#[derive(Clone, Copy)]
struct Block {
    inputs: [Lanes; INPUTS],
    bias: Lanes,
    last: Lanes,
}

const EMPTY: Block = Block {
    inputs: [[0.0; LANES]; INPUTS],
    bias: [0.0; LANES],
    last: [0.0; LANES],
};

/// One hidden layer with tanh, then the chance to push right.
struct Policy {
    blocks: Vec<Block>,
    last_bias: f64,
}

/// One step of a game: what the network saw, and how far off its chance was.
struct Move {
    state: [f64; INPUTS],
    error: f64,
    /// The steps that came after it, later ones counting less.
    worth: f64,
}

/// The moves of a round, and their hidden numbers.
struct Moves {
    list: Vec<Move>,
    hidden: Vec<Lanes>,
}

impl Policy {
    fn new(hidden: usize, rng: &mut Rng) -> Policy {
        let mut weight = || (rng.unit() - 0.5) * 0.5;
        let mut blocks = vec![EMPTY; hidden.div_ceil(LANES)];
        for i in 0..hidden {
            let block = &mut blocks[i / LANES];
            for input in &mut block.inputs {
                input[i % LANES] = weight();
            }
            block.bias[i % LANES] = weight();
        }
        for i in 0..hidden {
            blocks[i / LANES].last[i % LANES] = weight();
        }
        Policy {
            blocks,
            last_bias: weight(),
        }
    }

    fn climb(&mut self, slopes: &Policy, step: f64) {
        for (block, slopes) in self.blocks.iter_mut().zip(&slopes.blocks) {
            for lane in 0..LANES {
                for i in 0..INPUTS {
                    block.inputs[i][lane] += slopes.inputs[i][lane] * step;
                }
                block.bias[lane] += slopes.bias[lane] * step;
                block.last[lane] += slopes.last[lane] * step;
            }
        }
        self.last_bias += slopes.last_bias * step;
    }
}

/// Plays one game and adds its moves to the list. Returns how many there are.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn play(policy: &Policy, rng: &mut Rng, moves: &mut Moves) -> usize {
    let mut game = CartPole::new(rng);
    let mut count = 0;
    let mut standing = true;
    while standing && count < MOST_STEPS {
        let state = game.state();
        let mut scores = [0.0; LANES];
        for block in &policy.blocks {
            let mut values = block.bias;
            for (weights, value) in block.inputs.iter().zip(&state) {
                for lane in 0..LANES {
                    values[lane] += weights[lane] * value;
                }
            }
            for lane in 0..LANES {
                values[lane] = tanh(values[lane]);
                scores[lane] += values[lane] * block.last[lane];
            }
            moves.hidden.push(values);
        }
        let score = policy.last_bias + scores.iter().sum::<f64>();
        let chance = 1.0 / (1.0 + (-score).exp());
        let right = rng.unit() < chance;
        standing = game.push(right);
        moves.list.push(Move {
            state,
            error: if right { 1.0 } else { 0.0 } - chance,
            worth: 0.0,
        });
        count += 1;
    }
    let mut after = 0.0;
    let start = moves.list.len() - count;
    for step in moves.list[start..].iter_mut().rev() {
        after = 1.0 + FADE * after;
        step.worth = after;
    }
    count
}

/// Adds the slopes of the logarithms of the chances of all moves, times their worth. The mean
/// worth is taken away and the spread made 1.
#[multiversion(targets("x86_64+avx512f+avx2+fma", "x86_64+avx2+fma"))]
fn add_slopes(policy: &Policy, moves: &Moves) -> Policy {
    let count = moves.list.len() as f64;
    let mean = moves.list.iter().map(|step| step.worth).sum::<f64>() / count;
    let square = moves.list.iter().map(|step| step.worth * step.worth);
    let spread = (square.sum::<f64>() / count - mean * mean).sqrt() + 0.000001;
    let mut slopes = Policy {
        blocks: vec![EMPTY; policy.blocks.len()],
        last_bias: 0.0,
    };
    let hidden = moves.hidden.chunks_exact(policy.blocks.len());
    for (step, hidden) in moves.list.iter().zip(hidden) {
        let error = step.error * (step.worth - mean) / spread;
        let blocks = policy.blocks.iter().zip(&mut slopes.blocks);
        for ((block, slopes), values) in blocks.zip(hidden) {
            let mut back = [0.0; LANES];
            for lane in 0..LANES {
                slopes.last[lane] += error * values[lane];
                back[lane] = error * block.last[lane] * (1.0 - values[lane] * values[lane]);
                slopes.bias[lane] += back[lane];
            }
            for (slopes, input) in slopes.inputs.iter_mut().zip(&step.state) {
                for lane in 0..LANES {
                    slopes[lane] += back[lane] * input;
                }
            }
        }
        slopes.last_bias += error;
    }
    slopes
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
    let mut moves = Moves {
        list: Vec::new(),
        hidden: Vec::new(),
    };
    for _ in 0..rounds {
        moves.list.clear();
        moves.hidden.clear();
        let count: usize = (0..game_count)
            .map(|_| play(&policy, &mut rng, &mut moves))
            .sum();
        let slopes = add_slopes(&policy, &moves);
        policy.climb(&slopes, 8.0 / (hidden * count) as f64);
        steps += count;
        lengths.push(count as f64 / game_count as f64);
    }
    let weights = policy.blocks.iter();
    let size: f64 = weights
        .flat_map(|block| block.inputs.as_flattened().iter().chain(&block.bias))
        .map(|weight| weight * weight)
        .sum();
    println!(
        "policy_gradient hidden={hidden} games={game_count} rounds={rounds} steps={steps} first={:.2} last={:.2} best={:.2} size={size:.4}",
        lengths[0],
        lengths[rounds - 1],
        lengths.iter().fold(0.0f64, |best, &length| best.max(length))
    );
}
