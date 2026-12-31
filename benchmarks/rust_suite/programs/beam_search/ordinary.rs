//! Finds the likeliest continuations of many prompts with beam search, as
//! translation and summary models do.
//!
//! The scores come from two random tables: one looks at the last token and one at
//! the token before it. A beam may not repeat three tokens in a row that it has
//! used before, and long answers are not punished for their length.

const END: usize = 0;
const LENGTH_POWER: f64 = 0.8;

struct Rng {
    state: i64,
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

/// Rows of log probabilities. The end token gets a bonus.
fn make_table(vocab: usize, bonus: f64, rng: &mut Rng) -> Vec<f64> {
    let mut table = Vec::with_capacity(vocab * vocab);
    for _ in 0..vocab {
        let mut row: Vec<f64> = (0..vocab)
            .map(|column| {
                let x = rng.unit() * 2.0 - 1.0;
                10.0 * x * x * x + if column == END { bonus } else { 0.0 }
            })
            .collect();
        let whole = row.iter().map(|score| score.exp()).sum::<f64>().ln();
        for score in &mut row {
            *score -= whole;
        }
        table.extend(row);
    }
    table
}

struct Beam {
    tokens: Vec<usize>,
    score: f64,
}

struct Candidate {
    beam: usize,
    token: usize,
    score: f64,
}

struct Search {
    width: usize,
    longest: usize,
    beams: Vec<Beam>,
    /// The best finished answers, best first, with scores that allow for the length.
    finished: Vec<Beam>,
}

impl Search {
    fn run(&mut self, model: &Model, prompt: Vec<usize>) -> usize {
        self.beams = vec![Beam {
            tokens: prompt,
            score: 0.0,
        }];
        let mut steps = 0;
        while steps < self.longest && !self.settled() {
            steps += 1;
            let mut following: Vec<Beam> = Vec::new();
            for candidate in self.best_candidates(model) {
                let mut tokens = self.beams[candidate.beam].tokens.clone();
                if candidate.token == END {
                    self.finish(tokens, candidate.score / length_penalty(steps));
                } else if following.len() < self.width {
                    tokens.push(candidate.token);
                    following.push(Beam {
                        tokens,
                        score: candidate.score,
                    });
                }
            }
            self.beams = following;
        }
        for beam in std::mem::take(&mut self.beams) {
            self.finish(beam.tokens, beam.score / length_penalty(steps));
        }
        steps
    }

    /// Twice as many as there are beams, because some of them may be the end token.
    fn best_candidates(&self, model: &Model) -> Vec<Candidate> {
        let limit = self.width * 2;
        let mut best: Vec<Candidate> = Vec::with_capacity(limit + 1);
        for (i, beam) in self.beams.iter().enumerate() {
            let banned = repeats(&beam.tokens);
            let count = beam.tokens.len();
            let row = |token: usize| token * model.vocab..(token + 1) * model.vocab;
            let last = &model.last[row(beam.tokens[count - 1])];
            let before = &model.before[row(beam.tokens[count - 2])];
            for (token, (last, before)) in last.iter().zip(before).enumerate() {
                let score = beam.score + 0.7 * last + 0.3 * before;
                if best.len() == limit && score <= best[limit - 1].score {
                    continue;
                }
                if banned.contains(&token) {
                    continue;
                }
                let place = best.partition_point(|candidate| candidate.score >= score);
                let beam = i;
                best.insert(place, Candidate { beam, token, score });
                best.truncate(limit);
            }
        }
        best
    }

    fn finish(&mut self, tokens: Vec<usize>, score: f64) {
        let place = self.finished.partition_point(|beam| beam.score >= score);
        self.finished.insert(place, Beam { tokens, score });
        self.finished.truncate(self.width);
    }

    /// True when no beam can still beat the worst finished answer.
    fn settled(&self) -> bool {
        let Some(best) = self.beams.first() else {
            return true;
        };
        self.finished.len() == self.width
            && best.score / length_penalty(self.longest) <= self.finished[self.width - 1].score
    }
}

fn length_penalty(length: usize) -> f64 {
    ((5.0 + length as f64) / 6.0).powf(LENGTH_POWER)
}

/// The tokens that came after an earlier copy of the last two tokens.
fn repeats(tokens: &[usize]) -> Vec<usize> {
    let ending = &tokens[tokens.len() - 2..];
    tokens
        .windows(3)
        .filter(|three| three[..2] == *ending)
        .map(|three| three[2])
        .collect()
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
    let last = make_table(vocab, 4.0, &mut rng);
    let before = make_table(vocab, 4.0, &mut rng);
    let model = Model {
        vocab,
        last,
        before,
    };
    let mut steps = 0;
    let mut answers = 0;
    let mut checksum = 0;
    let mut scores = 0.0;
    for _ in 0..prompts {
        let start = 2 + rng.next() % 6;
        let prompt = (0..start).map(|_| 1 + rng.next() % (vocab - 1)).collect();
        let mut search = Search {
            width,
            longest,
            beams: Vec::new(),
            finished: Vec::new(),
        };
        steps += search.run(&model, prompt);
        for answer in &search.finished {
            answers += answer.tokens.len() - start;
            scores += answer.score;
            for token in &answer.tokens {
                checksum = (checksum * 31 + token) % 1000000007;
            }
        }
    }
    println!(
        "beam_search prompts={prompts} vocab={vocab} beams={width} steps={steps} tokens={answers} scores={scores:.6} checksum={checksum}"
    );
}
