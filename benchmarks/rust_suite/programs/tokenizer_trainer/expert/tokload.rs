//! Reads a Hugging Face `tokenizer.json` of the kind that `tokfile` writes.

use crate::bytelevel::{append_bytes, byte_char};
use crate::error::{Error, Result};
use crate::json::{self, Value};
use crate::specials::{is_special_name, MAX_SPECIALS};
use crate::tokfile::PATTERN;
use crate::vocabulary::{Id, Merge, Merges, Vocabulary};
use hashbrown::HashMap;

fn require(holds: bool, error: Error) -> Result<()> {
    if holds {
        Ok(())
    } else {
        Err(error)
    }
}

fn is_absent(object: &Value, key: &str) -> bool {
    matches!(object.get(key), None | Some(Value::Null))
}

fn is_empty_text(object: &Value, key: &str) -> bool {
    is_absent(object, key) || object.get(key).and_then(Value::as_str) == Some("")
}

fn is_off(object: &Value, key: &str) -> bool {
    matches!(object.get(key), None | Some(Value::Bool(false)))
}

fn is_on(object: &Value, key: &str) -> bool {
    matches!(object.get(key), Some(Value::Bool(true)))
}

fn has_type(object: &Value, name: &str) -> bool {
    object.get("type").and_then(Value::as_str) == Some(name)
}

pub fn load(bytes: &[u8]) -> Result<Vocabulary> {
    let root = json::parse(bytes)
        .filter(|root| root.as_object().is_some())
        .ok_or(Error::Format)?;
    let model = root.get("model").ok_or(Error::Format)?;
    let kind = model
        .get("type")
        .and_then(Value::as_str)
        .ok_or(Error::Format)?;
    let supported = kind == "BPE"
        && is_absent(model, "dropout")
        && is_absent(model, "unk_token")
        && is_empty_text(model, "continuing_subword_prefix")
        && is_empty_text(model, "end_of_word_suffix")
        && is_off(model, "byte_fallback")
        && is_off(model, "ignore_merges")
        && is_absent(&root, "normalizer")
        && is_absent(&root, "post_processor")
        && cuts_as_we_do(&root, model)
        && root
            .get("decoder")
            .is_some_and(|decoder| has_type(decoder, "ByteLevel"));
    require(supported, Error::Unsupported)?;

    let ids = read_vocab(model)?;
    let specials = read_added_tokens(&root, &ids)?;
    let (bytes, ends) = read_tokens(&ids, &specials)?;
    let byte_ids = read_byte_ids(&ids)?;
    let merges = read_merges(model, &ids, &specials)?;
    Ok(Vocabulary {
        bytes,
        ends,
        specials,
        byte_ids,
        merges,
    })
}

fn cuts_as_we_do(root: &Value, model: &Value) -> bool {
    let Some(sequence) = root
        .get("pre_tokenizer")
        .filter(|value| has_type(value, "Sequence"))
        .and_then(|value| value.get("pretokenizers"))
        .and_then(Value::as_array)
    else {
        return false;
    };
    match sequence {
        [split] => is_split(split) && is_on(model, "byte_level"),
        [split, byte_level] => is_split(split) && is_byte_level(byte_level),
        _ => false,
    }
}

fn is_split(value: &Value) -> bool {
    let regex = value
        .get("pattern")
        .and_then(|pattern| pattern.get("Regex"));
    let pattern = regex.and_then(|regex| regex.as_str().or_else(|| regex.get("pattern")?.as_str()));
    has_type(value, "Split")
        && value.get("behavior").and_then(Value::as_str) == Some("Isolated")
        && is_off(value, "invert")
        && pattern == Some(PATTERN)
}

fn is_byte_level(value: &Value) -> bool {
    has_type(value, "ByteLevel")
        && is_off(value, "add_prefix_space")
        && matches!(value.get("use_regex"), Some(Value::Bool(false)))
}

/// The ids of the vocabulary: each number below its size once.
fn read_vocab<'a>(model: &'a Value) -> Result<HashMap<&'a str, Id>> {
    let members = model
        .get("vocab")
        .and_then(Value::as_object)
        .ok_or(Error::Format)?;
    // A key that comes twice keeps its last value.
    let mut ids = HashMap::with_capacity(members.len());
    for (key, value) in members {
        let id = value.as_integer().and_then(|id| Id::try_from(id).ok());
        ids.insert(&**key, id.unwrap_or(Id::MAX));
    }
    let mut used = vec![false; ids.len()];
    for &id in ids.values() {
        let slot = used.get_mut(id as usize).ok_or(Error::Format)?;
        require(!std::mem::replace(slot, true), Error::Format)?;
    }
    Ok(ids)
}

fn read_added_tokens(root: &Value, ids: &HashMap<&str, Id>) -> Result<Vec<(String, Id)>> {
    let mut specials: Vec<(String, Id)> = Vec::new();
    let Some(added) = root.get("added_tokens") else {
        return Ok(specials);
    };
    for token in added.as_array().ok_or(Error::Format)? {
        let id = token
            .get("id")
            .and_then(Value::as_integer)
            .ok_or(Error::Format)?;
        let content = token
            .get("content")
            .and_then(Value::as_str)
            .ok_or(Error::Format)?;
        let supported = is_on(token, "special")
            && is_special_name(content)
            && ["single_word", "lstrip", "rstrip", "normalized"]
                .iter()
                .all(|key| is_off(token, key));
        require(supported, Error::Unsupported)?;
        let known = *ids.get(content).ok_or(Error::Format)?;
        let twice = specials.iter().any(|(name, _)| name == content);
        require(i64::from(known) == id && !twice, Error::Format)?;
        specials.push((content.to_string(), known));
    }
    require(specials.len() <= MAX_SPECIALS, Error::Unsupported)?;
    Ok(specials)
}

/// The bytes of all tokens in the order of their ids, and where each ends.
fn read_tokens(ids: &HashMap<&str, Id>, specials: &[(String, Id)]) -> Result<(Vec<u8>, Vec<u32>)> {
    let mut names = vec![""; ids.len()];
    for (name, &id) in ids {
        names[id as usize] = name;
    }
    let mut bytes = Vec::new();
    let mut ends = Vec::with_capacity(ids.len() + 1);
    ends.push(0);
    for (id, name) in (0..).zip(names) {
        if specials.iter().any(|&(_, special)| special == id) {
            bytes.extend_from_slice(name.as_bytes());
        } else {
            require(!name.is_empty(), Error::Format)?;
            append_bytes(name, &mut bytes).ok_or(Error::Format)?;
        }
        ends.push(bytes.len() as u32);
    }
    Ok((bytes, ends))
}

/// The ids of the single bytes.
fn read_byte_ids(ids: &HashMap<&str, Id>) -> Result<[Id; 256]> {
    let mut byte_ids = [0; 256];
    for (byte, id) in (0..=255).zip(&mut byte_ids) {
        let mut name = [0; 4];
        *id = *ids
            .get(&*byte_char(byte).encode_utf8(&mut name))
            .ok_or(Error::Format)?;
    }
    Ok(byte_ids)
}

fn read_merges(
    model: &Value,
    ids: &HashMap<&str, Id>,
    specials: &[(String, Id)],
) -> Result<Merges> {
    let list = model
        .get("merges")
        .and_then(Value::as_array)
        .ok_or(Error::Format)?;
    let plain = |name: &str| {
        let id = *ids.get(name)?;
        specials
            .iter()
            .all(|&(_, special)| special != id)
            .then_some(id)
    };
    let mut merges = Merges::with_capacity(list.len());
    let mut joined = String::new();
    for (rank, merge) in list.iter().enumerate() {
        let (left, right) = merge_names(merge).ok_or(Error::Format)?;
        let pair = plain(left).zip(plain(right)).ok_or(Error::Format)?;
        joined.clear();
        joined.push_str(left);
        joined.push_str(right);
        let token = *ids.get(joined.as_str()).ok_or(Error::Format)?;
        let merge = Merge {
            rank: rank as u32,
            token,
        };
        require(merges.insert(pair, merge), Error::Format)?;
    }
    Ok(merges)
}

fn merge_names<'a>(merge: &'a Value) -> Option<(&'a str, &'a str)> {
    match merge {
        Value::String(text) => text
            .split_once(' ')
            .filter(|(_, right)| !right.contains(' ')),
        Value::Array(items) => match items.as_slice() {
            [Value::String(left), Value::String(right)] => Some((left, right)),
            _ => None,
        },
        _ => None,
    }
}
