//! Grades the answers of two models on the same questions and writes a report that compares them.
//!
//! Each answer is first dug out of the model's reply. Choices and numbers must match, and
//! free text is scored by the words it shares with an accepted answer. The report has a
//! table by task, and tests whether the difference between the models could be luck.
use regex::Regex;
use std::collections::HashMap;

const TASKS: [&str; 8] = [
    "algebra",
    "biology",
    "coding",
    "geography",
    "history",
    "law",
    "medicine",
    "trivia",
];
const WORDS: [&str; 16] = [
    "red", "river", "old", "bridge", "north", "city", "silver", "king", "first", "garden", "iron",
    "tower", "small", "island", "white", "horse",
];
const FILLER: [&str; 16] = [
    "we", "know", "that", "this", "gives", "so", "then", "because", "of", "it", "must", "be",
    "adding", "both", "sides", "first",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 = self.0 * 48271 % 2147483647;
        self.0 as usize
    }
}

enum Gold {
    Choice(char),
    Number(f64),
    Texts(Vec<String>),
}

struct Question {
    task: usize,
    gold: Gold,
    /// What each of the two models replied.
    replies: Vec<String>,
}

fn make_words(count: usize, rng: &mut Rng) -> String {
    let words: Vec<&str> = (0..count).map(|_| WORDS[rng.next() % 16]).collect();
    words.join(" ")
}

fn write_number(value: usize, rng: &mut Rng) -> String {
    match rng.next() % 3 {
        0 => format!("{value}"),
        1 if value >= 1000 => format!("{},{:03}", value / 1000, value % 1000),
        1 => format!("{value}.0"),
        _ => format!("${value}.00"),
    }
}

fn write_reply(answer: &str, rng: &mut Rng) -> String {
    let mut thought = Vec::new();
    for _ in 0..5 + rng.next() % 40 {
        if rng.next().is_multiple_of(8) {
            thought.push((rng.next() % 500).to_string());
        } else {
            thought.push(FILLER[rng.next() % 16].to_string());
        }
    }
    let reasoning = thought.join(" ");
    match rng.next() % 12 {
        0 => "I am not sure.".to_string(),
        1 | 2 => answer.to_string(),
        3 | 4 => format!("{reasoning}. So we get {answer}."),
        5..=7 => format!("{reasoning}.\n\nAnswer: {answer}"),
        _ => format!("{reasoning}. The answer is {answer}."),
    }
}

fn make_question(rng: &mut Rng) -> Question {
    let task = rng.next() % 8;
    let kind = rng.next() % 3;
    let value = rng.next() % if kind == 0 { 5 } else { 20000 };
    let golds = vec![make_words(1 + value % 4, rng), make_words(2, rng)];
    let letter = |place: usize| char::from(b'A' + place as u8);
    let mut replies = Vec::new();
    for model in 0..2 {
        let right = rng.next() % 100 < 45 + task * 4 + model * 3;
        let answer = if kind == 0 {
            let letter = letter(if right { value } else { rng.next() % 5 });
            match rng.next() % 3 {
                0 => letter.to_string(),
                1 => format!("({letter})"),
                _ => format!("{letter})"),
            }
        } else if kind == 1 {
            let wrong = if right { 0 } else { rng.next() % 9 };
            write_number(value + wrong, rng)
        } else {
            let mut words: Vec<&str> = golds[rng.next() % 2].split(' ').collect();
            if !right {
                words[0] = WORDS[rng.next() % 16];
                words.push(WORDS[rng.next() % 16]);
            }
            ["", "the ", "The "][rng.next() % 3].to_string() + &words.join(" ")
        };
        replies.push(write_reply(&answer, rng));
    }
    let gold = match kind {
        0 => Gold::Choice(letter(value)),
        1 => Gold::Number(value as f64),
        _ => Gold::Texts(golds),
    };
    Question {
        task,
        gold,
        replies,
    }
}

struct Grader {
    choice: Regex,
    number: Regex,
    punctuation: Regex,
}

impl Grader {
    fn new() -> Result<Grader, regex::Error> {
        Ok(Grader {
            choice: Regex::new(r"\b[A-E]\b")?,
            number: Regex::new(r"-?\$?[0-9][0-9,]*(?:\.[0-9]+)?")?,
            punctuation: Regex::new(r"[^a-z0-9 ]")?,
        })
    }

    /// Lower case, without punctuation and articles.
    fn plain_words(&self, text: &str) -> Vec<String> {
        let lower = text.to_lowercase();
        self.punctuation
            .replace_all(&lower, " ")
            .split_whitespace()
            .filter(|word| !["a", "an", "the"].contains(word))
            .map(str::to_string)
            .collect()
    }

    /// Twice the shared words over all words, in thousandths.
    fn overlap(&self, answer: &[String], gold: &str) -> i64 {
        let gold_words = self.plain_words(gold);
        let mut left: HashMap<&str, usize> = HashMap::new();
        for word in &gold_words {
            *left.entry(word).or_insert(0) += 1;
        }
        let mut shared = 0;
        for word in answer {
            if let Some(count) = left.get_mut(word.as_str()) {
                if *count > 0 {
                    *count -= 1;
                    shared += 1;
                }
            }
        }
        (2000 * shared / (answer.len() + gold_words.len())) as i64
    }

    /// The score in thousandths, or None if the reply holds no answer.
    fn score(&self, gold: &Gold, reply: &str) -> Option<i64> {
        let answer = final_part(reply);
        match gold {
            Gold::Choice(letter) => {
                let found = self.choice.find_iter(answer).last()?;
                Some(if found.as_str().starts_with(*letter) {
                    1000
                } else {
                    0
                })
            }
            Gold::Number(value) => {
                let found = self.number.find_iter(answer).last()?;
                let number: f64 = found.as_str().replace(['$', ','], "").parse().ok()?;
                Some(if (number - value).abs() < 0.000001 {
                    1000
                } else {
                    0
                })
            }
            Gold::Texts(golds) => {
                let words = self.plain_words(answer);
                if words.is_empty() {
                    return None;
                }
                golds.iter().map(|gold| self.overlap(&words, gold)).max()
            }
        }
    }
}

/// What follows the last "answer is" or "Answer:", or the whole reply.
fn final_part(reply: &str) -> &str {
    let mut rest = reply;
    for marker in ["answer is", "Answer:"] {
        if let Some((_, after)) = rest.rsplit_once(marker) {
            rest = after;
        }
    }
    rest
}

#[derive(Clone, Copy, Default)]
struct Tally {
    questions: i64,
    /// For each model.
    right: [i64; 2],
    points: [i64; 2],
    unanswered: [i64; 2],
}

/// The 95 percent interval of Wilson for a share of right answers, in percent.
fn share_interval(right: i64, questions: i64) -> (f64, f64) {
    let z = 1.96;
    let n = questions as f64;
    let share = right as f64 / n;
    let middle = share + z * z / (2.0 * n);
    let spread = z * (share * (1.0 - share) / n + z * z / (4.0 * n * n)).sqrt();
    let scale = 100.0 / (1.0 + z * z / n);
    ((middle - spread) * scale, (middle + spread) * scale)
}

fn task_line(name: &str, tally: &Tally) -> String {
    let mut line = format!("| {name} | {} |", tally.questions);
    for model in 0..2 {
        let (low, high) = share_interval(tally.right[model], tally.questions);
        let mean = tally.points[model] as f64 / tally.questions as f64 / 10.0;
        let unanswered = tally.unanswered[model];
        line += &format!(" {mean:.1} | {low:.1} to {high:.1} | {unanswered} |");
    }
    line
}

/// The middle 95 percent of the total difference over questions drawn at random.
fn difference_interval(changes: &[i64], rounds: usize, rng: &mut Rng) -> (i64, i64) {
    let mut totals: Vec<i64> = (0..rounds)
        .map(|_| {
            changes
                .iter()
                .map(|_| changes[rng.next() % changes.len()])
                .sum()
        })
        .collect();
    totals.sort();
    let cut = rounds * 25 / 1000;
    (totals[cut], totals[rounds - 1 - cut])
}

/// How often a random swap of the two models gives at least as big a difference.
fn swap_test(changes: &[i64], rounds: usize, rng: &mut Rng) -> f64 {
    let seen = changes.iter().sum::<i64>().abs();
    let mut as_big = 1;
    for _ in 0..rounds {
        let mut total = 0;
        for change in changes {
            if rng.next().is_multiple_of(2) {
                total += change;
            } else {
                total -= change;
            }
        }
        if total.abs() >= seen {
            as_big += 1;
        }
    }
    as_big as f64 / (rounds + 1) as f64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (count, rounds) = (args[0], args[1]);
    let mut rng = Rng(401);
    let questions: Vec<Question> = (0..count).map(|_| make_question(&mut rng)).collect();
    let grader = Grader::new().unwrap();
    let mut tallies = [Tally::default(); 9];
    let mut changes: Vec<i64> = Vec::with_capacity(count);
    let mut lost = Vec::new();
    let (mut only_first, mut only_second, mut checksum) = (0, 0, 0u64);
    for (number, question) in questions.iter().enumerate() {
        let mut scores = [0; 2];
        for (model, reply) in question.replies.iter().enumerate() {
            let found = grader.score(&question.gold, reply);
            match found {
                Some(score) => scores[model] = score,
                None => {
                    tallies[question.task].unanswered[model] += 1;
                    tallies[8].unanswered[model] += 1;
                }
            }
            checksum = (checksum * 31 + scores[model] as u64) % 1000000007;
        }
        for place in [question.task, 8] {
            let tally = &mut tallies[place];
            tally.questions += 1;
            for (model, &score) in scores.iter().enumerate() {
                tally.points[model] += score;
                tally.right[model] += i64::from(score == 1000);
            }
        }
        if scores[0] == 1000 && scores[1] < 1000 {
            only_first += 1;
            if lost.len() < 10 {
                lost.push(format!("{}-{number}", TASKS[question.task]));
            }
        } else if scores[1] == 1000 && scores[0] < 1000 {
            only_second += 1;
        }
        changes.push(scores[1] - scores[0]);
    }
    let (low, high) = difference_interval(&changes, rounds, &mut rng);
    let chance = swap_test(&changes, rounds, &mut rng);
    let scale = 10.0 * count as f64;
    let mut lines = vec![
        "| task | questions | first | 95% | none | second | 95% | none |".to_string(),
        "|---|---|---|---|---|---|---|---|".to_string(),
    ];
    for (name, tally) in TASKS.iter().zip(&tallies) {
        if tally.questions > 0 {
            lines.push(task_line(name, tally));
        }
    }
    lines.push(task_line("all", &tallies[8]));
    let change = changes.iter().sum::<i64>() as f64 / scale;
    lines.push(format!(
        "The second model gains {change:.2} points, from {:.2} to {:.2}.",
        low as f64 / scale,
        high as f64 / scale
    ));
    lines.push(format!(
        "A swap at random does as much with a chance of {chance:.4}."
    ));
    lines.push(format!("Only the first is right on: {}", lost.join(", ")));
    let report = lines.join("\n");
    for byte in report.bytes() {
        checksum = (checksum * 31 + u64::from(byte)) % 1000000007;
    }
    let [first, second] = tallies[8].right;
    println!(
        "eval_report questions={count} rounds={rounds} right={first},{second} only={only_first},{only_second} change={change:.2} chance={chance:.4} report={} checksum={checksum}",
        report.len()
    );
}
