//! Writes a trained vocabulary as a Hugging Face `tokenizer.json`.

use crate::bytelevel::to_text;
use crate::json::write_string;
use crate::trainer::Trained;

/// How text is cut into pre-tokens, as the file states it.
pub const PATTERN: &str = r"'(?:s|t|re|ve|m|ll|d)| ?[A-Za-z\x{80}-\x{10FFFF}]+| ?[0-9]+| ?[^ \nA-Za-z0-9\x{80}-\x{10FFFF}]+|[ \n]+(?![^ \n])|[ \n]+";

fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_string(&mut out, text);
    out
}

/// `items` one to a line between brackets, or just the brackets.
fn block(items: impl Iterator<Item = String>, brackets: [&str; 2], indent: &str) -> String {
    let lines: Vec<String> = items.map(|item| format!("{indent}  {item}")).collect();
    let [open, close] = brackets;
    if lines.is_empty() {
        format!("{open}{close}")
    } else {
        format!("{open}\n{}\n{indent}{close}", lines.join(",\n"))
    }
}

pub fn write(trained: &Trained) -> String {
    let names: Vec<String> = trained
        .tokens
        .iter()
        .enumerate()
        .map(|(id, bytes)| match trained.special.get(id) {
            Some(name) => quoted(name),
            None => quoted(&to_text(bytes)),
        })
        .collect();
    let added = trained.special.iter().enumerate().map(|(id, name)| {
        format!(
            "{{\"id\": {id}, \"content\": {}, \"single_word\": false, \"lstrip\": false, \
             \"rstrip\": false, \"normalized\": false, \"special\": true}}",
            quoted(name)
        )
    });
    let vocab = names
        .iter()
        .enumerate()
        .map(|(id, name)| format!("{name}: {id}"));
    let merges = trained
        .merges
        .iter()
        .map(|&(left, right)| format!("[{}, {}]", names[left as usize], names[right as usize]));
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
        added = block(added, ["[", "]"], "  "),
        pattern = quoted(PATTERN),
        vocab = block(vocab, ["{", "}"], "    "),
        merges = block(merges, ["[", "]"], "    "),
    )
}
