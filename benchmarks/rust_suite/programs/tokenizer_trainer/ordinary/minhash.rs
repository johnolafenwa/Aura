//! Finds near duplicates with MinHash signatures cut into bands.

use crate::hash::fnv;
use std::collections::HashMap;

const SLOTS: usize = 32;
const BAND: usize = 4;
const BANDS: usize = SLOTS / BAND;
const SHINGLE_WORDS: usize = 5;
const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

pub type Signature = [u64; SLOTS];

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The signature of a text, or `None` when it has no words.
pub fn signature(text: &str) -> Option<Signature> {
    let words: Vec<&str> = text
        .split([' ', '\n'])
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return None;
    }
    let mut signature = [u64::MAX; SLOTS];
    for shingle in words.windows(SHINGLE_WORDS.min(words.len())) {
        let hash = fnv(shingle.join(" ").as_bytes());
        let mut offset = 0u64;
        for slot in &mut signature {
            offset = offset.wrapping_add(GOLDEN);
            *slot = (*slot).min(mix(hash.wrapping_add(offset)));
        }
    }
    Some(signature)
}

/// The signatures of the documents kept so far, found by their bands.
pub struct NearIndex {
    threshold: u64,
    signatures: Vec<Signature>,
    bands: [HashMap<[u64; BAND], Vec<usize>>; BANDS],
}

impl NearIndex {
    pub fn new(threshold: u64) -> Self {
        NearIndex {
            threshold,
            signatures: Vec::new(),
            bands: Default::default(),
        }
    }

    fn keys(signature: &Signature) -> impl Iterator<Item = [u64; BAND]> + '_ {
        signature
            .chunks_exact(BAND)
            .map(|band| band.try_into().expect("a band has BAND slots"))
    }

    pub fn is_near(&self, signature: &Signature) -> bool {
        self.bands
            .iter()
            .zip(Self::keys(signature))
            .filter_map(|(band, key)| band.get(&key))
            .flatten()
            .any(|&at| {
                let equal = signature
                    .iter()
                    .zip(&self.signatures[at])
                    .filter(|(left, right)| left == right)
                    .count();
                100 * equal as u64 >= self.threshold * SLOTS as u64
            })
    }

    pub fn insert(&mut self, signature: Signature) {
        for (band, key) in self.bands.iter_mut().zip(Self::keys(&signature)) {
            band.entry(key).or_default().push(self.signatures.len());
        }
        self.signatures.push(signature);
    }
}
