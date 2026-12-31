//! Learns a vector for every word of a text, so that words used together get vectors that
//! point the same way. This is skip-gram with negative sampling, as in word2vec.
use std::cmp::Reverse;
use std::collections::HashMap;
use std::time::Instant;

const SENTENCE: usize = 12;
const TOPIC_WORDS: usize = 20;
const WINDOW: usize = 3;
const NEGATIVES: usize = 5;
const LEAST_COUNT: usize = 3;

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

struct Corpus {
    sentences: Vec<String>,
    /// The topic every word was made for.
    topics: HashMap<String, usize>,
}

/// Most words of a sentence come from one topic. In a topic, some words are more common.
fn make_corpus(count: usize, words: usize, rng: &mut Rng) -> Corpus {
    let topics = words / TOPIC_WORDS;
    let names: Vec<String> = (0..words).map(|number| format!("word{number}")).collect();
    let mut sentences = Vec::with_capacity(count);
    for _ in 0..count {
        let topic = rng.next() as usize % topics;
        let mut sentence = Vec::with_capacity(SENTENCE);
        for _ in 0..SENTENCE {
            let chosen = if rng.next() % 5 > 0 {
                topic
            } else {
                rng.next() as usize % topics
            };
            let limit = 1 + rng.next() as usize % TOPIC_WORDS;
            sentence.push(names[chosen * TOPIC_WORDS + rng.next() as usize % limit].as_str());
        }
        sentences.push(sentence.join(" "));
    }
    let topics = names.into_iter().enumerate();
    Corpus {
        sentences,
        topics: topics
            .map(|(number, name)| (name, number / TOPIC_WORDS))
            .collect(),
    }
}

/// The words worth learning, the most common first.
struct Vocabulary {
    words: Vec<String>,
    counts: Vec<usize>,
    numbers: HashMap<String, usize>,
}

fn count_words(sentences: &[String]) -> Vocabulary {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for sentence in sentences {
        for word in sentence.split(' ') {
            *counts.entry(word).or_insert(0) += 1;
        }
    }
    let mut ordered: Vec<(&str, usize)> = counts
        .into_iter()
        .filter(|&(_, count)| count >= LEAST_COUNT)
        .collect();
    ordered.sort_by_key(|&(word, count)| (Reverse(count), word));
    Vocabulary {
        words: ordered.iter().map(|(word, _)| word.to_string()).collect(),
        counts: ordered.iter().map(|&(_, count)| count).collect(),
        numbers: ordered
            .iter()
            .enumerate()
            .map(|(number, (word, _))| (word.to_string(), number))
            .collect(),
    }
}

/// Every word appears in proportion to its count to the power of 0.75.
fn make_noise(counts: &[usize]) -> Vec<usize> {
    let weights: Vec<f64> = counts
        .iter()
        .map(|&count| (count as f64).powf(0.75))
        .collect();
    let total: f64 = weights.iter().sum();
    let mut noise = Vec::new();
    for (word, weight) in weights.iter().enumerate() {
        let places = 1 + (weight / total * 50000.0) as usize;
        noise.extend(std::iter::repeat_n(word, places));
    }
    noise
}

struct Model {
    size: usize,
    /// One row for each word: its own vector, and its vector as a neighbour.
    inputs: Vec<f32>,
    outputs: Vec<f32>,
    noise: Vec<usize>,
    loss: f64,
    pairs: usize,
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

impl Model {
    /// Pulls `word` towards `neighbour` and away from random words.
    fn learn_pair(&mut self, word: usize, neighbour: usize, speed: f64, rng: &mut Rng) {
        let size = self.size;
        let vector = &mut self.inputs[word * size..(word + 1) * size];
        let mut change = vec![0.0; size];
        for attempt in 0..1 + NEGATIVES {
            let mut target = neighbour;
            if attempt > 0 {
                target = self.noise[rng.next() as usize % self.noise.len()];
                if target == neighbour {
                    continue;
                }
            }
            let output = &mut self.outputs[target * size..(target + 1) * size];
            let chance = 1.0 / (1.0 + (-dot(vector, output) as f64).exp());
            let wanted = if attempt == 0 { 1.0 } else { 0.0 };
            self.loss -= if attempt == 0 { chance } else { 1.0 - chance }.ln();
            let step = (speed * (wanted - chance)) as f32;
            for ((change, output), value) in change.iter_mut().zip(output).zip(vector.iter()) {
                *change += *output * step;
                *output += value * step;
            }
        }
        for (value, change) in vector.iter_mut().zip(&change) {
            *value += change;
        }
        self.pairs += 1;
    }

    fn learn_sentence(&mut self, sentence: &[usize], speed: f64, rng: &mut Rng) {
        for (place, &word) in sentence.iter().enumerate() {
            let reach = 1 + rng.next() as usize % WINDOW;
            let start = place.saturating_sub(reach);
            let end = sentence.len().min(place + reach + 1);
            for (other, &neighbour) in sentence[start..end].iter().enumerate() {
                if start + other != place {
                    self.learn_pair(word, neighbour, speed, rng);
                }
            }
        }
    }
}

/// How many words have a word of the same topic as the closest one.
fn count_alike(model: &Model, vocabulary: &Vocabulary, topics: &HashMap<String, usize>) -> usize {
    let mut straight = model.inputs.clone();
    for row in straight.chunks_exact_mut(model.size) {
        let length = dot(row, row).sqrt();
        row.iter_mut().for_each(|value| *value /= length);
    }
    let rows: Vec<&[f32]> = straight.chunks_exact(model.size).collect();
    let mut alike = 0;
    for (word, row) in rows.iter().enumerate() {
        let mut best = 0;
        let mut closest = f32::MIN;
        for (other, other_row) in rows.iter().enumerate() {
            let closeness = dot(row, other_row);
            if other != word && closeness > closest {
                best = other;
                closest = closeness;
            }
        }
        alike += (topics[&vocabulary.words[word]] == topics[&vocabulary.words[best]]) as usize;
    }
    alike
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|arg| arg.parse().unwrap())
        .collect();
    let (count, words, size, epochs) = (args[0], args[1], args[2], args[3]);
    let mut rng = Rng { state: 24019 };
    let corpus = make_corpus(count, words, &mut rng);
    let started = Instant::now();
    let vocabulary = count_words(&corpus.sentences);
    let sentences: Vec<Vec<usize>> = corpus
        .sentences
        .iter()
        .map(|sentence| {
            sentence
                .split(' ')
                .filter_map(|word| vocabulary.numbers.get(word).copied())
                .collect()
        })
        .collect();
    let known = vocabulary.words.len();
    let mut model = Model {
        size,
        inputs: numbers(known * size, 1.0 / size as f64, &mut rng),
        outputs: vec![0.0; known * size],
        noise: make_noise(&vocabulary.counts),
        loss: 0.0,
        pairs: 0,
    };
    let steps = (epochs * count) as f64;
    let mut first = 0.0;
    for epoch in 0..epochs {
        model.loss = 0.0;
        model.pairs = 0;
        for (number, sentence) in sentences.iter().enumerate() {
            let done = (epoch * count + number) as f64 / steps;
            model.learn_sentence(sentence, 0.05 * (1.0 - done), &mut rng);
        }
        if epoch == 0 {
            first = model.loss / model.pairs as f64;
        }
    }
    let last = model.loss / model.pairs as f64;
    let alike = count_alike(&model, &vocabulary, &corpus.topics);
    eprintln!("work_s {:.6}", started.elapsed().as_secs_f64());
    println!(
        "word_vectors sentences={count} words={known} size={size} epochs={epochs} pairs={} first={first:.4} last={last:.4} alike={alike}",
        model.pairs
    );
}
