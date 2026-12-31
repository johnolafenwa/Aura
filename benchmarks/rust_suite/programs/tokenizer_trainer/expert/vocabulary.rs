//! A tokenizer's tokens and merges.

use crate::texts::Block;

pub type Id = u32;
pub type Pair = (Id, Id);

/// A pair's place in the list of merges and the token it becomes.
#[derive(Clone, Copy)]
pub struct Merge {
    pub rank: u32,
    pub token: Id,
}

pub struct Vocabulary {
    /// The bytes of all tokens. A special token's are its name.
    pub bytes: Vec<u8>,
    /// Where each token's bytes end, after a 0.
    pub ends: Vec<u32>,
    pub specials: Vec<(String, Id)>,
    pub byte_ids: [Id; 256],
    pub merges: Merges,
}

/// The merges by their pair, in a table of a power of two slots, at most half
/// of them full.
pub struct Merges {
    slots: Vec<(Pair, Merge)>,
    used: usize,
}

const NO_PAIR: Pair = (Id::MAX, Id::MAX);

impl Merges {
    pub fn with_capacity(count: usize) -> Self {
        let slot = (NO_PAIR, Merge { rank: 0, token: 0 });
        Merges {
            slots: vec![slot; (2 * count + 1).next_power_of_two()],
            used: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.used
    }

    /// The place of a pair, or the empty slot where it belongs.
    #[inline(always)]
    fn find(&self, pair: Pair) -> usize {
        let mask = self.slots.len() - 1;
        let key = (u64::from(pair.0) << 32) | u64::from(pair.1);
        let hash = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut at = (hash ^ (hash >> 32)) as usize & mask;
        while self.slots[at].0 != pair && self.slots[at].0 != NO_PAIR {
            at = (at + 1) & mask;
        }
        at
    }

    #[inline(always)]
    pub fn get(&self, left: Id, right: Id) -> Option<Merge> {
        let (pair, merge) = self.slots[self.find((left, right))];
        (pair != NO_PAIR).then_some(merge)
    }

    /// Adds a merge, of which there is room for as many as were asked for.
    /// Says whether the pair is new.
    pub fn insert(&mut self, pair: Pair, merge: Merge) -> bool {
        let at = self.find(pair);
        if self.slots[at].0 != NO_PAIR {
            return false;
        }
        self.slots[at] = (pair, merge);
        self.used += 1;
        true
    }
}

/// Tokens of up to this many bytes are copied as a whole block of them.
const COPIED: usize = 16;

impl Vocabulary {
    pub fn len(&self) -> usize {
        self.ends.len() - 1
    }

    pub fn is_special(&self, id: Id) -> bool {
        self.specials.iter().any(|&(_, special)| special == id)
    }

    /// The bytes of a token, or `None` when there is no such id.
    #[inline(always)]
    pub fn token(&self, id: Id) -> Option<&[u8]> {
        let id = id as usize;
        let end = *self.ends.get(id + 1)?;
        self.bytes.get(self.ends[id] as usize..end as usize)
    }

    /// Appends the bytes of the ids to `out`, or gives `None` when one is not
    /// a token.
    fn append_tokens(&self, ids: impl Iterator<Item = Id>, out: &mut Vec<u8>) -> Option<()> {
        for id in ids {
            let token = self.token(id)?;
            // Most tokens are short, and a copy of a fixed size is fast.
            let start = token.as_ptr() as usize - self.bytes.as_ptr() as usize;
            match self.bytes.get(start..start + COPIED) {
                Some(block) if token.len() <= COPIED => {
                    let end = out.len() + token.len();
                    out.extend_from_slice(block);
                    out.truncate(end);
                }
                _ => out.extend_from_slice(token),
            }
        }
        Some(())
    }

    /// Appends the text of the ids, with ill-formed UTF-8 replaced, or gives
    /// `None` when one of them is not a token. `room` is used on the way.
    pub fn decode_into(
        &self,
        ids: impl Iterator<Item = Id>,
        out: &mut Block,
        room: &mut Vec<u8>,
    ) -> Option<()> {
        room.clear();
        self.append_tokens(ids, room)?;
        match simdutf8::basic::from_utf8(room) {
            Ok(text) => out.text.push_str(text),
            Err(_) => out.text.push_str(&String::from_utf8_lossy(room)),
        }
        out.ends.push(out.text.len());
        Some(())
    }
}
