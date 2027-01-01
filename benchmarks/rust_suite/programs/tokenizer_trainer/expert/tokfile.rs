//! Writes a trained vocabulary as a Hugging Face `tokenizer.json`.

use crate::bytelevel::byte_char;
use crate::json::write_string;
use crate::trainer::Trained;

/// How text is cut into pre-tokens, as the file states it.
pub const PATTERN: &str = r"'(?:s|t|re|ve|m|ll|d)| ?[A-Za-z\x{80}-\x{10FFFF}]+| ?[0-9]+| ?[^ \nA-Za-z0-9\x{80}-\x{10FFFF}]+|[ \n]+(?![^ \n])|[ \n]+";

fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_string(&mut out, text);
    out
}

/// The tokens as JSON strings, one after the other.
struct Names {
    text: String,
    ends: Vec<usize>,
}

impl Names {
    fn new(trained: &Trained) -> Self {
        let bytes: Vec<String> = (0..=255).map(|byte| byte_char(byte).to_string()).collect();
        let mut names = Names {
            text: String::new(),
            ends: vec![0],
        };
        let mut name = String::new();
        for (id, token) in trained.tokens.iter().enumerate() {
            match trained.special.get(id) {
                Some(special) => write_string(&mut names.text, special),
                None => {
                    name.clear();
                    for &byte in token {
                        name.push_str(&bytes[usize::from(byte)]);
                    }
                    write_string(&mut names.text, &name);
                }
            }
            names.ends.push(names.text.len());
        }
        names
    }

    fn get(&self, id: usize) -> &str {
        &self.text[self.ends[id]..self.ends[id + 1]]
    }
}

/// `count` items one to a line between brackets, or just the brackets.
fn block(
    count: usize,
    brackets: [&str; 2],
    indent: &str,
    mut write: impl FnMut(&mut String, usize),
) -> String {
    let [open, close] = brackets;
    let mut out = open.to_string();
    for index in 0..count {
        out.push_str(if index == 0 { "\n" } else { ",\n" });
        out.push_str(indent);
        out.push_str("  ");
        write(&mut out, index);
    }
    if count > 0 {
        out.push('\n');
        out.push_str(indent);
    }
    out.push_str(close);
    out
}

pub fn write(trained: &Trained) -> String {
    let names = Names::new(trained);
    let added = block(trained.special.len(), ["[", "]"], "  ", |out, id| {
        out.push_str(&format!(
            "{{\"id\": {id}, \"content\": {}, \"single_word\": false, \"lstrip\": false, \
             \"rstrip\": false, \"normalized\": false, \"special\": true}}",
            names.get(id)
        ));
    });
    let mut digits = itoa::Buffer::new();
    let vocab = block(trained.tokens.len(), ["{", "}"], "    ", |out, id| {
        out.push_str(names.get(id));
        out.push_str(": ");
        out.push_str(digits.format(id));
    });
    let merges = block(trained.merges.len(), ["[", "]"], "    ", |out, rank| {
        let (left, right) = trained.merges[rank];
        out.push('[');
        out.push_str(names.get(left as usize));
        out.push_str(", ");
        out.push_str(names.get(right as usize));
        out.push(']');
    });
    format!(
        r#"{{
  "version": "1.0",
  "truncation": null,
  "padding": null,
  "added_tokens": {added},
  "normalizer": null,
  "pre_tokenizer": {{"type": "Sequence", "pretokenizers": [{{"type": "Split", "pattern": {{"Regex": {pattern}}}, "behavior": "Isolated", "invert": false}}, {{"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false}}]}},
  "post_processor": null,
  "decoder": {{"type": "ByteLevel", "add_prefix_space": false, "trim_offsets": false, "use_regex": false}},
  "model": {{
    "type": "BPE",
    "dropout": null,
    "unk_token": null,
    "continuing_subword_prefix": null,
    "end_of_word_suffix": null,
    "fuse_unk": false,
    "byte_fallback": false,
    "ignore_merges": false,
    "vocab": {vocab},
    "merges": {merges}
  }}
}}
"#,
        pattern = quoted(PATTERN),
    )
}
