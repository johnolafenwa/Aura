//! Finds the likeliest continuations of many prompts with beam search, as
//! translation and summary models do.
//!
//! Beams share their tokens through links to the token before, the tables hold
//! scores that are already weighted, and eight scores at a time are compared with the
//! lowest one that still counts. The loops use AVX2 when the processor has it.

const END: usize = 0;
const LENGTH_POWER: f64 = 0.8;
const NONE: u32 = u32::MAX;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state as usize
    }

    fn unit(&mut self) -> f64 {
        self.next() as f64 / 2147483647.0
    }
}

struct Model {
    vocab: usize,
    last: Vec<f64>,
    before: Vec<f64>,
}

fn make_table(vocab: usize, bonus: f64, weight: f64, rng: &mut Rng) -> Vec<f64> {
    let mut table = vec![0.0; vocab * vocab];
    for row in table.chunks_exact_mut(vocab) {
        let mut total = 0.0;
        for (column, score) in row.iter_mut().enumerate() {
            let x = rng.unit() * 2.0 - 1.0;
            *score = 10.0 * x * x * x + if column == END { bonus } else { 0.0 };
            total += score.exp();
        }
        let whole = total.ln();
        for score in row {
            *score = (*score - whole) * weight;
        }
    }
    table
}

#[derive(Clone, Copy)]
struct Node {
    token: u32,
    parent: u32,
}

#[derive(Clone, Copy)]
struct Beam {
    /// The last token.
    node: u32,
    score: f64,
}

#[derive(Clone, Copy)]
struct Candidate {
    node: u32,
    token: u32,
    score: f64,
}

struct Search {
    width: usize,
    longest: usize,
    /// The length penalty for each number of steps.
    penalties: Vec<f64>,
    nodes: Vec<Node>,
    beams: Vec<Beam>,
    best: Vec<Candidate>,
    finished: Vec<Beam>,
    banned: Vec<u32>,
}

fn insert_best<T: Copy>(items: &mut Vec<T>, limit: usize, item: T, score: impl Fn(&T) -> f64) {
    let own = score(&item);
    let mut place = items.len();
    while place > 0 && score(&items[place - 1]) < own {
        place -= 1;
    }
    if place == limit {
        return;
    }
    if items.len() == limit {
        items.pop();
    }
    items.insert(place, item);
}

impl Search {
    #[inline(always)]
    fn run(&mut self, model: &Model, prompt: &[u32]) -> usize {
        self.nodes.clear();
        self.finished.clear();
        self.beams.clear();
        for &token in prompt {
            let parent = (self.nodes.len() as u32).wrapping_sub(1);
            self.nodes.push(Node { token, parent });
        }
        let node = prompt.len() as u32 - 1;
        self.beams.push(Beam { node, score: 0.0 });
        let mut steps = 0;
        while steps < self.longest && !self.settled() {
            steps += 1;
            self.find_best(model);
            self.beams.clear();
            for candidate in &self.best {
                let Candidate { node, token, score } = *candidate;
                if token as usize == END {
                    let score = score / self.penalties[steps];
                    let beam = Beam { node, score };
                    insert_best(&mut self.finished, self.width, beam, |beam| beam.score);
                } else if self.beams.len() < self.width {
                    let parent = node;
                    let node = self.nodes.len() as u32;
                    self.nodes.push(Node { token, parent });
                    self.beams.push(Beam { node, score });
                }
            }
        }
        for beam in &self.beams {
            let score = beam.score / self.penalties[steps];
            let beam = Beam {
                node: beam.node,
                score,
            };
            insert_best(&mut self.finished, self.width, beam, |beam| beam.score);
        }
        steps
    }

    /// Fills in the tokens that came after an earlier copy of the last two tokens.
    fn find_repeats(&mut self, last: Node, before: Node) {
        self.banned.clear();
        let (mut after, mut current) = (last, before);
        while current.parent != NONE {
            let earlier = self.nodes[current.parent as usize];
            if current.token == last.token && earlier.token == before.token {
                self.banned.push(after.token);
            }
            (after, current) = (current, earlier);
        }
    }

    #[inline(always)]
    fn find_best(&mut self, model: &Model) {
        let limit = self.width * 2;
        self.best.clear();
        let mut lowest = f64::NEG_INFINITY;
        for at in 0..self.beams.len() {
            let beam = self.beams[at];
            let last = self.nodes[beam.node as usize];
            let before = self.nodes[last.parent as usize];
            self.find_repeats(last, before);
            let row = |token: u32| token as usize * model.vocab..(token as usize + 1) * model.vocab;
            let rows = model.last[row(last.token)]
                .chunks(8)
                .zip(model.before[row(before.token)].chunks(8));
            for (group, (last, before)) in rows.enumerate() {
                let mut scores = [f64::NEG_INFINITY; 8];
                for ((score, last), before) in scores.iter_mut().zip(last).zip(before) {
                    *score = beam.score + last + before;
                }
                if !scores
                    .iter()
                    .fold(false, |any, score| any | (*score > lowest))
                {
                    continue;
                }
                for (i, &score) in scores.iter().enumerate() {
                    let token = (group * 8 + i) as u32;
                    if score <= lowest || self.banned.contains(&token) {
                        continue;
                    }
                    let node = beam.node;
                    let candidate = Candidate { node, token, score };
                    insert_best(&mut self.best, limit, candidate, |item| item.score);
                    if self.best.len() == limit {
                        lowest = self.best[limit - 1].score;
                    }
                }
            }
        }
    }

    fn settled(&self) -> bool {
        let Some(best) = self.beams.first() else {
            return true;
        };
        self.finished.len() == self.width
            && best.score / self.penalties[self.longest] <= self.finished[self.width - 1].score
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    fn run_avx2(&mut self, model: &Model, prompt: &[u32]) -> usize {
        self.run(model, prompt)
    }

    fn run_fastest(&mut self, model: &Model, prompt: &[u32]) -> usize {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2.
            return unsafe { self.run_avx2(model, prompt) };
        }
        self.run(model, prompt)
    }
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let [prompts, vocab, width, longest] = args[..] else {
        panic!("give the prompts, the vocabulary size, the beams and the longest answer")
    };
    let mut rng = Rng { state: 6301 };
    let last = make_table(vocab, 4.0, 0.7, &mut rng);
    let before = make_table(vocab, 4.0, 0.3, &mut rng);
    let model = Model {
        vocab,
        last,
        before,
    };
    let penalties = (0..=longest)
        .map(|length| ((5.0 + length as f64) / 6.0).powf(LENGTH_POWER))
        .collect();
    let mut search = Search {
        width,
        longest,
        penalties,
        nodes: Vec::new(),
        beams: Vec::new(),
        best: Vec::with_capacity(width * 2),
        finished: Vec::with_capacity(width),
        banned: Vec::new(),
    };
    let mut prompt = Vec::new();
    let mut tokens = Vec::new();
    let mut steps = 0;
    let mut answers = 0;
    let mut checksum = 0;
    let mut scores = 0.0;
    for _ in 0..prompts {
        prompt.clear();
        for _ in 0..2 + rng.next() % 6 {
            prompt.push(1 + (rng.next() % (vocab - 1)) as u32);
        }
        steps += search.run_fastest(&model, &prompt);
        for answer in &search.finished {
            tokens.clear();
            let mut at = answer.node;
            while at != NONE {
                let node = search.nodes[at as usize];
                tokens.push(node.token);
                at = node.parent;
            }
            answers += tokens.len() - prompt.len();
            scores += answer.score;
            for token in tokens.iter().rev() {
                checksum = (checksum * 31 + *token as u64) % 1000000007;
            }
        }
    }
    println!(
        "beam_search prompts={prompts} vocab={vocab} beams={width} steps={steps} tokens={answers} scores={scores:.6} checksum={checksum}"
    );
}
