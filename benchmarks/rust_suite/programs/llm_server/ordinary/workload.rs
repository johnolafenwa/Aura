//! The requests of the benchmark.

use crate::json;
use crate::learn;
use crate::random::Random;

pub const MODEL: &str = "tiny-chat";
const CHAT: &str = "/v1/chat/completions";
const TEXT: &str = "/v1/completions";
/// After this many requests, the first ones come again.
const DIFFERENT: usize = 400;

#[derive(Clone, Debug)]
pub struct Item {
    pub method: &'static str,
    pub path: &'static str,
    pub body: Vec<u8>,
    /// If the model answers it.
    pub answered: bool,
    pub stream: bool,
}

/// The body of a request to the model, field by field.
#[derive(Clone)]
struct Body {
    chat: bool,
    model: &'static str,
    /// Messages as JSON, or the text of a prompt.
    input: String,
    max_tokens: usize,
    /// The fields `temperature`, `top_k`, `top_p` and `repetition_penalty`, by bytes.
    sampling: Vec<(&'static str, &'static str)>,
    seed: usize,
    stop: Option<[String; 3]>,
    stream: bool,
    user: usize,
    colour: bool,
}

impl Body {
    fn json(&self) -> String {
        let mut fields = vec![
            (
                if self.chat { "messages" } else { "prompt" },
                self.input.clone(),
            ),
            ("max_tokens", self.max_tokens.to_string()),
            ("model", json::quoted(self.model)),
            ("seed", self.seed.to_string()),
            ("stream", self.stream.to_string()),
            ("user", format!("\"user-{}\"", self.user)),
        ];
        fields.extend(
            self.sampling
                .iter()
                .map(|&(name, value)| (name, value.to_owned())),
        );
        if let Some(stop) = &self.stop {
            let stop = stop.each_ref().map(|text| json::quoted(text));
            fields.push(("stop", format!("[{}]", stop.join(","))));
        }
        if self.stream {
            fields.push(("stream_options", "{\"include_usage\":true}".into()));
        }
        if self.colour {
            fields.push(("colour", "true".into()));
        }
        fields.sort_unstable();
        let fields: Vec<String> = fields
            .iter()
            .map(|(name, value)| format!("\"{name}\":{value}"))
            .collect();
        format!("{{{}}}", fields.join(","))
    }

    fn item(&self) -> Item {
        Item {
            method: "POST",
            path: if self.chat { CHAT } else { TEXT },
            body: self.json().into_bytes(),
            answered: true,
            stream: self.stream,
        }
    }
}

struct Maker {
    random: Random,
    words: Vec<String>,
    systems: Vec<String>,
}

/// The first requests of the benchmark, at most as many as differ.
pub fn make(count: usize, words_seed: u64, seed: u64) -> Vec<Item> {
    let words = learn::make_words(words_seed)
        .into_iter()
        .map(|(word, _)| word)
        .collect();
    let mut maker = Maker {
        random: Random::new(seed),
        words,
        systems: Vec::new(),
    };
    maker.systems = (0..4).map(|_| maker.text(40)).collect();
    let mut items: Vec<Item> = Vec::new();
    // The bodies of the requests to the model, to turn them round later.
    let mut bodies: Vec<Option<Body>> = Vec::new();
    for place in 0..count.min(DIFFERENT) {
        let (item, body) = if place % 10 == 9 {
            match &bodies[place - 5] {
                Some(body) => {
                    let turned = Body {
                        stream: !body.stream,
                        ..body.clone()
                    };
                    (turned.item(), Some(turned))
                }
                None => (items[place - 5].clone(), None),
            }
        } else {
            maker.request()
        };
        items.push(item);
        bodies.push(body);
    }
    items
}

/// The place in the list of `make` of request `number`.
pub fn place(number: usize) -> usize {
    number % DIFFERENT
}

impl Maker {
    fn text(&mut self, words: usize) -> String {
        let words: Vec<&str> = (0..words)
            .map(|_| {
                let limit = self.random.below(learn::WORDS) + 1;
                self.words[self.random.below(limit)].as_str()
            })
            .collect();
        words.join(" ")
    }

    fn request(&mut self) -> (Item, Option<Body>) {
        match self.random.below(16) {
            0 => (plain_item("GET", "/health", Vec::new()), None),
            1 => (self.error(), None),
            kind => {
                let body = self.body(kind > 3);
                (body.item(), Some(body))
            }
        }
    }

    fn error(&mut self) -> Item {
        let kind = self.random.below(5);
        if kind == 4 {
            return plain_item("GET", CHAT, Vec::new());
        }
        let mut body = self.body(true);
        match kind {
            0 => {
                // This may cut a character in two.
                let mut text = body.json().into_bytes();
                text.truncate(text.len() / 2);
                return plain_item("POST", CHAT, text);
            }
            1 => {
                body.sampling.retain(|(name, _)| *name != "temperature");
                body.sampling.push(("temperature", "3"));
            }
            2 => body.model = "big-chat",
            _ => body.colour = true,
        }
        plain_item("POST", CHAT, body.json().into_bytes())
    }

    fn body(&mut self, chat: bool) -> Body {
        let input = if chat {
            self.messages()
        } else {
            json::quoted(&self.text_between(5, 30))
        };
        Body {
            chat,
            model: MODEL,
            input,
            max_tokens: self.random.below(32) + 8,
            sampling: match self.random.below(4) {
                0 => vec![("temperature", "0")],
                1 => vec![("temperature", "0.7"), ("top_p", "0.9")],
                2 => vec![("temperature", "1"), ("top_k", "40")],
                _ => vec![("temperature", "0"), ("repetition_penalty", "1.3")],
            },
            seed: self.random.below(1000),
            stop: (self.random.below(4) == 0).then(|| {
                let word = &self.words[self.random.below(learn::WORDS)];
                [format!(" {word}"), "ment".into(), "日".into()]
            }),
            stream: self.random.below(3) > 0,
            user: self.random.below(5),
            colour: false,
        }
    }

    /// Text of `least` words and up to `more - 1` more.
    fn text_between(&mut self, least: usize, more: usize) -> String {
        let words = self.random.below(more) + least;
        self.text(words)
    }

    fn messages(&mut self) -> String {
        let system = self.random.below(4);
        let mut messages = vec![message("system", &self.systems[system])];
        for _ in 0..self.random.below(2) {
            messages.push(message("user", &self.text_between(4, 12)));
            messages.push(message("assistant", &self.text_between(4, 12)));
        }
        messages.push(message("user", &self.text_between(5, 20)));
        format!("[{}]", messages.join(","))
    }
}

fn message(role: &str, content: &str) -> String {
    format!(
        "{{\"content\":{},\"role\":\"{role}\"}}",
        json::quoted(content)
    )
}

fn plain_item(method: &'static str, path: &'static str, body: Vec<u8>) -> Item {
    Item {
        method,
        path,
        body,
        answered: false,
        stream: false,
    }
}
