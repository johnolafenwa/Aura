//! A tokenizer's tokens and merges.

use std::collections::HashMap;

pub type Id = u32;
pub type Pair = (Id, Id);

/// A pair's place in the list of merges and the token it becomes.
#[derive(Clone, Copy)]
pub struct Merge {
    pub rank: u32,
    pub token: Id,
}

pub struct Vocabulary {
    /// The bytes of each token. A special token's are its name.
    pub tokens: Vec<Vec<u8>>,
    pub specials: Vec<(String, Id)>,
    pub byte_ids: [Id; 256],
    pub merges: HashMap<Pair, Merge>,
}

impl Vocabulary {
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_special(&self, id: Id) -> bool {
        self.specials.iter().any(|&(_, special)| special == id)
    }

    /// The text of a list of ids, with ill-formed UTF-8 replaced.
    pub fn decode(&self, ids: &[Id], skip_special: bool) -> String {
        let mut bytes = Vec::new();
        for &id in ids {
            if !(skip_special && self.is_special(id)) {
                bytes.extend_from_slice(&self.tokens[id as usize]);
            }
        }
        String::from_utf8(bytes)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
    }
}
