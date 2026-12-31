//! Makes a language model write valid JSON by masking the tokens that would break it.
//!
//! The mask depends only on what the grammar expects, the depth, and the few containers a
//! token can close. Each such mask is worked out once and then reused, and the highest score
//! is found eight tokens at a time.
use hashbrown::HashMap;
use wide::i32x8;

const STARTS: [&str; 16] = [
    "b", "br", "c", "d", "f", "gl", "h", "k", "l", "m", "n", "p", "s", "st", "t", "w",
];
const MIDDLES: [&str; 8] = ["a", "e", "i", "o", "u", "ai", "ee", "ou"];
/// Closing tokens come first. A long document is ended with the first token that fits.
const MARKS: [&str; 60] = [
    "\"", "}", "]", ":", "{", "[", ",", "{\"", "[\"", "\":", "\": ", "\": \"", "\":\"", "\",",
    "\", ", "\", \"", "\",\"", "\"}", "\"]", "\"}}", "\"]}", "\"},", "\"},{\"", "}}", "]}", "}]",
    "},", "],", "}, {", "[]", "{}", "[{\"", ": ", ": [", ": {", ": {\"", ": [\"", ", ", ", \"",
    "\n", "\n  ", ",\n  \"", "\n}", "\n]", "true", "false", "null", " true", " null", "\\n",
    "\\\"", "\\u", "\\u00e9", "é", "1", " 1", "-", ".5", "e3", "0.",
];
const WORDS: [&[u8]; 3] = [b"true", b"false", b"null"];
const MOST_STEPS: usize = 60;
const MOST_DEPTH: usize = 6;
const SCORES: usize = 4096;

struct Rng {
    state: usize,
}

impl Rng {
    fn next(&mut self) -> usize {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn make_word(rng: &mut Rng) -> String {
    let mut word = String::new();
    for _ in 0..1 + rng.next() % 3 {
        let r = rng.next();
        word += STARTS[r % 16];
        word += MIDDLES[r / 16 % 8];
    }
    word
}

fn make_vocabulary(rng: &mut Rng) -> Vec<String> {
    let mut tokens: Vec<String> = MARKS.map(String::from).into();
    tokens.extend((' '..='~').map(String::from));
    tokens.extend((10..100).map(|number| number.to_string()));
    for i in 0..1800 {
        let word = make_word(rng);
        tokens.push(match i % 9 {
            0..4 => word,
            4..7 => format!(" {word}"),
            7 => format!("\"{word}"),
            _ => format!("\"{word}\""),
        });
    }
    tokens
}

/// What the text is inside of. `Top` is outside every object and array.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Container {
    Top,
    Object,
    Array,
}

/// What the grammar expects next.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Mode {
    Start,
    Value,
    FirstValue,
    FirstKey,
    NextKey,
    Text { in_key: bool },
    Escape { in_key: bool },
    Hex { in_key: bool, left: u8 },
    Colon,
    After,
    Minus,
    Zero,
    Digits,
    Point,
    Fraction,
    Exponent,
    ExponentSign,
    ExponentDigits,
    Word { word: u8, at: u8 },
}

enum Action {
    Refuse,
    Go(Mode),
    Open(Container),
    Close,
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\n' | b'\r' | b'\t')
}

fn go_if(allowed: bool, mode: Mode) -> Action {
    if allowed {
        Action::Go(mode)
    } else {
        Action::Refuse
    }
}

/// A comma, a closing bracket or a space after a value.
fn after_value(inside: Container, byte: u8) -> Action {
    match (inside, byte) {
        (_, b' ' | b'\n' | b'\r' | b'\t') => Action::Go(Mode::After),
        (Container::Object, b',') => Action::Go(Mode::NextKey),
        (Container::Array, b',') => Action::Go(Mode::Value),
        (Container::Object, b'}') | (Container::Array, b']') => Action::Close,
        _ => Action::Refuse,
    }
}

fn start_value(byte: u8) -> Action {
    Action::Go(match byte {
        b'"' => Mode::Text { in_key: false },
        b'{' => return Action::Open(Container::Object),
        b'[' => return Action::Open(Container::Array),
        b'-' => Mode::Minus,
        b'0' => Mode::Zero,
        b'1'..=b'9' => Mode::Digits,
        b't' => Mode::Word { word: 0, at: 1 },
        b'f' => Mode::Word { word: 1, at: 1 },
        b'n' => Mode::Word { word: 2, at: 1 },
        _ => return Action::Refuse,
    })
}

fn after_number(inside: Container, byte: u8, in_fraction: bool) -> Action {
    match byte {
        b'.' if !in_fraction => Action::Go(Mode::Point),
        b'e' | b'E' => Action::Go(Mode::Exponent),
        _ => after_value(inside, byte),
    }
}

fn step(mode: Mode, inside: Container, byte: u8) -> Action {
    match mode {
        Mode::Start if byte == b'{' => Action::Open(Container::Object),
        Mode::FirstValue if byte == b']' => Action::Close,
        Mode::FirstKey if byte == b'}' => Action::Close,
        Mode::FirstKey | Mode::NextKey if byte == b'"' => Action::Go(Mode::Text { in_key: true }),
        Mode::Colon if byte == b':' => Action::Go(Mode::Value),
        Mode::Value | Mode::FirstValue if !is_space(byte) => start_value(byte),
        Mode::Start
        | Mode::Value
        | Mode::FirstValue
        | Mode::FirstKey
        | Mode::NextKey
        | Mode::Colon => go_if(is_space(byte), mode),
        Mode::Text { in_key } => match byte {
            b'"' if in_key => Action::Go(Mode::Colon),
            b'"' => Action::Go(Mode::After),
            b'\\' => Action::Go(Mode::Escape { in_key }),
            _ => go_if(byte >= b' ', mode),
        },
        Mode::Escape { in_key } => match byte {
            b'u' => Action::Go(Mode::Hex { in_key, left: 4 }),
            _ => go_if(b"\"\\/bfnrt".contains(&byte), Mode::Text { in_key }),
        },
        Mode::Hex { in_key, left } => {
            let next = if left == 1 {
                Mode::Text { in_key }
            } else {
                Mode::Hex {
                    in_key,
                    left: left - 1,
                }
            };
            go_if(byte.is_ascii_hexdigit(), next)
        }
        Mode::After => after_value(inside, byte),
        Mode::Minus if byte == b'0' => Action::Go(Mode::Zero),
        Mode::Minus => go_if(byte.is_ascii_digit(), Mode::Digits),
        Mode::Digits | Mode::Fraction | Mode::ExponentDigits if byte.is_ascii_digit() => {
            Action::Go(mode)
        }
        Mode::Zero | Mode::Digits => after_number(inside, byte, false),
        Mode::Fraction => after_number(inside, byte, true),
        Mode::ExponentDigits => after_value(inside, byte),
        Mode::Point => go_if(byte.is_ascii_digit(), Mode::Fraction),
        Mode::Exponent if byte == b'+' || byte == b'-' => Action::Go(Mode::ExponentSign),
        Mode::Exponent | Mode::ExponentSign => go_if(byte.is_ascii_digit(), Mode::ExponentDigits),
        Mode::Word { word, at } => {
            let text = WORDS[word as usize];
            let next = if at as usize + 1 == text.len() {
                Mode::After
            } else {
                Mode::Word { word, at: at + 1 }
            };
            go_if(byte == text[at as usize], next)
        }
    }
}

fn first_mode(container: Container) -> Mode {
    match container {
        Container::Object => Mode::FirstKey,
        _ => Mode::FirstValue,
    }
}

struct Grammar {
    mode: Mode,
    stack: Vec<Container>,
}

impl Grammar {
    fn is_done(&self) -> bool {
        self.mode == Mode::After && self.stack.is_empty()
    }

    /// Whether the text stays valid with this token added.
    fn allows(&self, token: &[u8]) -> bool {
        let mut mode = self.mode;
        // How much of the stack is left, and what the token itself opened.
        let mut left = &self.stack[..];
        let mut opened: Vec<Container> = Vec::new();
        for &byte in token {
            let inside = *opened.last().or(left.last()).unwrap_or(&Container::Top);
            match step(mode, inside, byte) {
                Action::Refuse => return false,
                Action::Go(next) => mode = next,
                Action::Open(container) => {
                    if left.len() + opened.len() == MOST_DEPTH {
                        return false;
                    }
                    mode = first_mode(container);
                    opened.push(container);
                }
                Action::Close => {
                    if opened.pop().is_none() {
                        left = &left[..left.len() - 1];
                    }
                    mode = Mode::After;
                }
            }
        }
        true
    }

    fn write(&mut self, token: &[u8]) {
        for &byte in token {
            let inside = *self.stack.last().unwrap_or(&Container::Top);
            match step(self.mode, inside, byte) {
                Action::Refuse => {}
                Action::Go(next) => self.mode = next,
                Action::Open(container) => {
                    self.mode = first_mode(container);
                    self.stack.push(container);
                }
                Action::Close => {
                    self.stack.pop();
                    self.mode = Mode::After;
                }
            }
        }
    }
}

/// No token closes more containers than this.
const MOST_CLOSED: usize = 3;
const LOWEST: i32 = i32::MIN / 2;

type State = (Mode, usize, [Container; MOST_CLOSED]);

/// For each token, what is added to its score. Tokens that don't fit get a very low number.
struct Mask {
    extra: Vec<i32x8>,
    allowed: usize,
    first: usize,
}

fn state_of(grammar: &Grammar) -> State {
    let mut top = [Container::Top; MOST_CLOSED];
    for (slot, container) in top.iter_mut().zip(grammar.stack.iter().rev()) {
        *slot = *container;
    }
    (grammar.mode, grammar.stack.len(), top)
}

fn make_mask(grammar: &Grammar, vocabulary: &[String]) -> Mask {
    let mut extra = vec![LOWEST; vocabulary.len().next_multiple_of(8)];
    let mut allowed = 0;
    for (id, token) in vocabulary.iter().enumerate() {
        if grammar.allows(token.as_bytes()) {
            extra[id] = if id < MARKS.len() { 20000 } else { 0 };
            allowed += 1;
        }
    }
    Mask {
        first: extra.iter().position(|extra| *extra >= 0).unwrap(),
        extra: extra
            .as_chunks::<8>()
            .0
            .iter()
            .map(|e| i32x8::from(*e))
            .collect(),
        allowed,
    }
}

/// The first token with the highest score. `scores` has one score for each token.
fn best_token(mask: &Mask, scores: &[i32]) -> usize {
    let scores = scores.as_chunks::<8>().0;
    let mut most = i32x8::splat(i32::MIN);
    for (extra, scores) in mask.extra.iter().zip(scores) {
        most = most.max(*extra + i32x8::from(*scores));
    }
    let top = i32x8::splat(most.to_array().into_iter().max().unwrap());
    for (block, (extra, scores)) in mask.extra.iter().zip(scores).enumerate() {
        let found = (*extra + i32x8::from(*scores)).simd_eq(top).to_bitmask();
        if found != 0 {
            return block * 8 + found.trailing_zeros() as usize;
        }
    }
    0
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 367 };
    let vocabulary = make_vocabulary(&mut rng);
    let mut scores: Vec<i32> = (0..SCORES).map(|_| (rng.next() % 1000000) as i32).collect();
    // Written twice, so that a run of scores from any place is in one piece.
    scores.extend_from_within(..);
    let mut masks: HashMap<State, Mask> = HashMap::new();
    let (mut steps, mut allowed, mut size, mut checksum) = (0, 0, 0, 0);
    for _ in 0..count {
        let mut grammar = Grammar {
            mode: Mode::Start,
            stack: Vec::new(),
        };
        let mut written = 0;
        while !grammar.is_done() {
            let mask = (masks.entry(state_of(&grammar)))
                .or_insert_with(|| make_mask(&grammar, &vocabulary));
            allowed += mask.allowed;
            let offset = rng.next() % SCORES;
            let id = if written < MOST_STEPS {
                best_token(mask, &scores[offset..])
            } else {
                mask.first
            };
            grammar.write(vocabulary[id].as_bytes());
            size += vocabulary[id].len();
            checksum = (checksum * 31 + id) % 1000000007;
            written += 1;
        }
        steps += written;
    }
    println!(
        "json_grammar_mask documents={count} vocabulary={} steps={steps} allowed={allowed} bytes={size} checksum={checksum}",
        vocabulary.len()
    );
}
