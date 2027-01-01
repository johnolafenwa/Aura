//! The GGUF keys of a byte-pair tokenizer.

use crate::config::Config;
use crate::error::{self, Result};
use crate::json::Json;
use crate::model::{path_in, read_text, Metadata, Value};
use std::collections::HashMap;
use std::path::Path;

const LARGEST_ID: usize = 10_000_000;

/// The kinds of tokens as GGUF numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Normal = 1,
    Control = 3,
    Added = 4,
    Filler = 5,
}

struct Token {
    text: String,
    class: Class,
}

pub struct Tokenizer {
    tokens: Vec<Token>,
    merges: Vec<String>,
    settings: Option<Json>,
}

fn token_id(value: &Json) -> Option<usize> {
    let id = value.as_integer()?.try_into().ok()?;
    (id <= LARGEST_ID).then_some(id)
}

/// Puts a token at its number, and gives back whether the place was free.
fn put(tokens: &mut Vec<Option<Token>>, id: usize, token: Token) -> bool {
    if id >= tokens.len() {
        tokens.resize_with(id + 1, || None);
    }
    tokens[id].replace(token).is_none()
}

fn read_vocabulary(model: &Json) -> Option<Vec<Option<Token>>> {
    let mut tokens = Vec::new();
    for (text, id) in model.get("vocab")?.as_object()? {
        let token = Token {
            text: text.clone(),
            class: Class::Normal,
        };
        if !put(&mut tokens, token_id(id)?, token) {
            return None;
        }
    }
    Some(tokens)
}

fn add_tokens(added: &Json, tokens: &mut Vec<Option<Token>>) -> Option<()> {
    for item in added.as_list()? {
        let id = token_id(item.get("id")?)?;
        let special = item.get("special").and_then(Json::as_bool) == Some(true);
        let token = Token {
            text: item.get("content")?.as_text()?.to_owned(),
            class: if special {
                Class::Control
            } else {
                Class::Added
            },
        };
        put(tokens, id, token);
    }
    Some(())
}

fn read_merges(model: &Json) -> Option<Vec<String>> {
    let merge = |item: &Json| match item {
        Json::Text(text) => Some(text.clone()),
        Json::List(pair) => match &pair[..] {
            [Json::Text(left), Json::Text(right)] => {
                let mark = |text: &str| text.replace(' ', "Ġ");
                Some(format!("{} {}", mark(left), mark(right)))
            }
            _ => None,
        },
        _ => None,
    };
    model.get("merges")?.as_list()?.iter().map(merge).collect()
}

fn filler(id: usize) -> Token {
    Token {
        text: format!("[PAD{id}]"),
        class: Class::Filler,
    }
}

impl Tokenizer {
    pub fn read(folder: &Path, file: &str) -> Result<Tokenizer> {
        let corrupt = |reason: &str| error::corrupt(file, reason);
        let json = Json::parse(&read_text(folder, file)?).ok_or_else(|| corrupt("bad json"))?;
        let model = json.get("model").ok_or_else(|| corrupt("bad model"))?;
        let kind = model
            .get("type")
            .and_then(Json::as_text)
            .ok_or_else(|| corrupt("bad model"))?;
        if kind != "BPE" {
            return Err(error::unsupported(format!("{file}: tokenizer {kind}")));
        }
        let mut tokens = read_vocabulary(model).ok_or_else(|| corrupt("bad vocab"))?;
        if let Some(added) = json.get("added_tokens") {
            add_tokens(added, &mut tokens).ok_or_else(|| corrupt("bad added tokens"))?;
        }
        let merges = read_merges(model).ok_or_else(|| corrupt("bad merges"))?;

        let parent = &file[..file.rfind('/').map_or(0, |at| at + 1)];
        let settings_file = format!("{parent}tokenizer_config.json");
        let settings = if path_in(folder, &settings_file).exists() {
            let json = Json::parse(&read_text(folder, &settings_file)?)
                .filter(|json| json.as_object().is_some())
                .ok_or_else(|| error::corrupt(&settings_file, "bad json"))?;
            Some(json)
        } else {
            None
        };

        let tokens: Vec<Token> = tokens
            .into_iter()
            .enumerate()
            .map(|(id, token)| token.unwrap_or_else(|| filler(id)))
            .collect();
        let tokenizer = Tokenizer {
            tokens,
            merges,
            settings,
        };
        let real = tokenizer.tokens.iter().filter(|t| t.class != Class::Filler);
        if tokenizer.ids().len() != real.count() {
            return Err(corrupt("bad vocab"));
        }
        Ok(tokenizer)
    }

    /// The numbers of the tokens that are not fillers.
    fn ids(&self) -> HashMap<&str, usize> {
        self.tokens
            .iter()
            .enumerate()
            .filter(|(_, token)| token.class != Class::Filler)
            .map(|(id, token)| (token.text.as_str(), id))
            .collect()
    }

    fn setting(&self, key: &str) -> Option<&Json> {
        self.settings.as_ref()?.get(key)
    }

    /// Adds fillers up to the size of the vocabulary that the config gives.
    fn fill(&mut self, config: Option<&Config>) -> Result<()> {
        let wrong = || error::config("vocab_size");
        if let Some(config) = config.filter(|config| config.get("vocab_size").is_some()) {
            let size = config.count("vocab_size").ok_or_else(wrong)? as usize;
            if size > LARGEST_ID || size < self.tokens.len() {
                return Err(wrong());
            }
            self.tokens.extend((self.tokens.len()..size).map(filler));
        }
        if self.tokens.is_empty() {
            return Err(wrong());
        }
        Ok(())
    }

    /// The number of a special token, from the settings or the config.
    fn special_id(
        &self,
        ids: &HashMap<&str, usize>,
        config: Option<&Config>,
        word: &str,
    ) -> Result<Option<u32>> {
        let text = self.setting(&format!("{word}_token")).and_then(|setting| {
            setting
                .as_text()
                .or_else(|| setting.get("content")?.as_text())
        });
        if let Some(&id) = text.and_then(|text| ids.get(text)) {
            return Ok(Some(id as u32));
        }
        let key = format!("{word}_token_id");
        let Some(value) = config.and_then(|config| config.get(&key)) else {
            return Ok(None);
        };
        let number = match value {
            Json::List(items) => items.first(),
            value => Some(value),
        };
        number
            .and_then(Json::as_integer)
            .and_then(|number| u32::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| error::config(&key))
    }

    /// Sets the keys of the tokenizer.
    pub fn add_keys(
        mut self,
        metadata: &mut Metadata,
        config: Option<&Config>,
        splitting: Option<&str>,
    ) -> Result<()> {
        self.fill(config)?;
        let mut set = |key: &str, value| metadata.set(&format!("tokenizer.{key}"), value);
        set("ggml.model", Value::text("gpt2"));
        set("ggml.pre", Value::text(splitting.unwrap_or("default")));
        let texts = self.tokens.iter().map(|token| token.text.clone()).collect();
        set("ggml.tokens", Value::texts(texts));
        let classes = self.tokens.iter().map(|token| token.class as i64).collect();
        set("ggml.token_type", Value::i32s(classes));
        if !self.merges.is_empty() {
            set(
                "ggml.merges",
                Value::texts(std::mem::take(&mut self.merges)),
            );
        }
        let ids = self.ids();
        for (word, key) in [
            ("bos", "bos"),
            ("eos", "eos"),
            ("unk", "unknown"),
            ("pad", "padding"),
        ] {
            if let Some(id) = self.special_id(&ids, config, word)? {
                set(&format!("ggml.{key}_token_id"), Value::u32(id));
            }
        }
        for key in ["add_bos_token", "add_eos_token"] {
            if let Some(value) = self.setting(key).and_then(Json::as_bool) {
                set(&format!("ggml.{key}"), Value::bool(value));
            }
        }
        let template = self.setting("chat_template").and_then(Json::as_text);
        if let Some(template) = template.filter(|template| !template.is_empty()) {
            set("chat_template", Value::text(template));
        }
        Ok(())
    }
}
