//! Grades the answers of two models on the same questions and writes a report that compares them.
//!
//! Answers are found by reading each reply from its end, without patterns. The random
//! numbers of a round are made eight at a time and then used in a separate loop.
use memchr::memmem::FinderRev;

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
    markers: [FinderRev<'static>; 2],
    /// The answer in lower case, and where its words are.
    lower: Vec<u8>,
    words: Vec<(u32, u32)>,
    gold: Vec<u8>,
    gold_words: Vec<(u32, u32)>,
}

/// Fills `out` with the text in lower case and `words` with its words, without articles.
fn plain_words(text: &str, out: &mut Vec<u8>, words: &mut Vec<(u32, u32)>) {
    out.clear();
    out.extend(text.bytes().map(|byte| byte.to_ascii_lowercase()));
    words.clear();
    let mut start = 0;
    for end in 0..=out.len() {
        if end < out.len() && out[end].is_ascii_alphanumeric() {
            continue;
        }
        if end > start && !matches!(&out[start..end], b"a" | b"an" | b"the") {
            words.push((start as u32, end as u32));
        }
        start = end + 1;
    }
}

fn is_word(byte: Option<&u8>) -> bool {
    byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// The last capital from A to E that stands alone.
fn last_choice(text: &[u8]) -> Option<u8> {
    (0..text.len()).rev().find_map(|at| {
        let alone = matches!(text[at], b'A'..=b'E')
            && !is_word(text.get(at + 1))
            && (at == 0 || !is_word(text.get(at - 1)));
        alone.then_some(text[at])
    })
}

/// The last number, such as -12, 1,234 or $5.50.
fn last_number(text: &[u8]) -> Option<f64> {
    let last = text.iter().rposition(u8::is_ascii_digit)?;
    let is_part = |byte: &u8| matches!(byte, b'0'..=b'9' | b',' | b'.' | b'$' | b'-');
    let mut at = text[..last]
        .iter()
        .rposition(|b| !is_part(b))
        .map_or(0, |b| b + 1);
    let mut value = 0.0;
    while at <= last {
        if !text[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let before = &text[..at];
        let minus = before.ends_with(b"-") || before.ends_with(b"-$");
        let (mut digits, mut scale) = (0u64, 1u64);
        while at <= last && (text[at].is_ascii_digit() || text[at] == b',') {
            if text[at] != b',' {
                digits = digits * 10 + u64::from(text[at] - b'0');
            }
            at += 1;
        }
        if at < last && text[at] == b'.' && text[at + 1].is_ascii_digit() {
            at += 1;
            while at <= last && text[at].is_ascii_digit() {
                digits = digits * 10 + u64::from(text[at] - b'0');
                scale *= 10;
                at += 1;
            }
        }
        value = digits as f64 / scale as f64;
        if minus {
            value = -value;
        }
    }
    Some(value)
}

impl Grader {
    fn new() -> Grader {
        Grader {
            markers: [FinderRev::new("answer is"), FinderRev::new("Answer:")],
            lower: Vec::new(),
            words: Vec::new(),
            gold: Vec::new(),
            gold_words: Vec::new(),
        }
    }

    /// Twice the shared words over all words, in thousandths.
    fn overlap(&mut self, gold: &str) -> i32 {
        plain_words(gold, &mut self.gold, &mut self.gold_words);
        let total = self.words.len() + self.gold_words.len();
        let mut shared = 0;
        for &(start, end) in &self.words {
            let word = &self.lower[start as usize..end as usize];
            let same =
                |&(start, end): &(u32, u32)| &self.gold[start as usize..end as usize] == word;
            if let Some(at) = self.gold_words.iter().position(same) {
                self.gold_words.swap_remove(at);
                shared += 1;
            }
        }
        (2000 * shared / total) as i32
    }

    /// The score in thousandths, or None if the reply holds no answer.
    fn score(&mut self, gold: &Gold, reply: &str) -> Option<i32> {
        // What follows the last "answer is" or "Answer:", or the whole reply.
        let mut answer = reply;
        for marker in &self.markers {
            if let Some(at) = marker.rfind(answer) {
                answer = &answer[at + marker.needle().len()..];
            }
        }
        let right = match gold {
            Gold::Choice(letter) => last_choice(answer.as_bytes())? == *letter as u8,
            Gold::Number(value) => (last_number(answer.as_bytes())? - value).abs() < 0.000001,
            Gold::Texts(golds) => {
                plain_words(answer, &mut self.lower, &mut self.words);
                if self.words.is_empty() {
                    return None;
                }
                return golds.iter().map(|gold| self.overlap(gold)).max();
            }
        };
        Some(if right { 1000 } else { 0 })
    }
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

const LANES: usize = 8;
const MODULUS: u64 = 2147483647;
/// 48271 to the power of LANES.
const SKIP: u64 = {
    let mut power = 1;
    let mut i = 0;
    while i < LANES {
        power = power * 48271 % MODULUS;
        i += 1;
    }
    power
};

/// Writes the next numbers of the generator.
fn fill(numbers: &mut [u32], rng: &mut Rng) {
    let mut states: [u64; LANES] = [0; LANES];
    let first = numbers.len().min(LANES);
    for i in 0..first {
        states[i] = rng.next() as u64;
        numbers[i] = states[i] as u32;
    }
    for chunk in numbers[first..].chunks_mut(LANES) {
        for state in &mut states {
            let product = *state * SKIP;
            // A state is never 0, so the sum can't end up as MODULUS.
            let folded = (product & MODULUS) + (product >> 31);
            *state = (folded & MODULUS) + (folded >> 31);
        }
        for (number, state) in chunk.iter_mut().zip(&states) {
            *number = *state as u32;
        }
    }
    rng.0 = u64::from(numbers[numbers.len() - 1]);
}

/// The middle 95 percent of the total difference over questions drawn at random.
fn difference_interval(
    changes: &[i32],
    numbers: &mut [u32],
    rounds: usize,
    rng: &mut Rng,
) -> (i64, i64) {
    // 2^64 / questions, rounded up, to find remainders without a division.
    let inverse = u64::MAX / changes.len() as u64 + 1;
    let mut totals = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        fill(numbers, rng);
        let mut total = 0;
        for &number in numbers.iter() {
            let part = inverse.wrapping_mul(u64::from(number));
            let at = (u128::from(part) * changes.len() as u128) >> 64;
            total += i64::from(changes[at as usize]);
        }
        totals.push(total);
    }
    totals.sort_unstable();
    let cut = rounds * 25 / 1000;
    (totals[cut], totals[rounds - 1 - cut])
}

/// How often a random swap of the two models gives at least as big a difference.
fn swap_test(changes: &[i32], numbers: &mut [u32], rounds: usize, rng: &mut Rng) -> f64 {
    let seen = changes.iter().map(|&c| i64::from(c)).sum::<i64>().abs();
    let mut as_big = 1;
    for _ in 0..rounds {
        fill(numbers, rng);
        let mut total = 0;
        // A part of a million questions can't overflow the sum.
        for (changes, numbers) in changes.chunks(1 << 20).zip(numbers.chunks(1 << 20)) {
            let mut part = 0;
            for (change, number) in changes.iter().zip(numbers) {
                let sign = -((number & 1) as i32);
                part += (change ^ sign) - sign;
            }
            total += i64::from(part);
        }
        if total.abs() >= seen {
            as_big += 1;
        }
    }
    f64::from(as_big) / (rounds + 1) as f64
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (count, rounds) = (args[0], args[1]);
    let mut rng = Rng(401);
    let questions: Vec<Question> = (0..count).map(|_| make_question(&mut rng)).collect();
    let mut grader = Grader::new();
    let mut tallies = [Tally::default(); 9];
    let mut changes: Vec<i32> = Vec::with_capacity(count);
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
                tally.points[model] += i64::from(score);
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
    let mut numbers = vec![0; count];
    let (low, high) = difference_interval(&changes, &mut numbers, rounds, &mut rng);
    let chance = swap_test(&changes, &mut numbers, rounds, &mut rng);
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
    let change = changes.iter().map(|&c| i64::from(c)).sum::<i64>() as f64 / scale;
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
