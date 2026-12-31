//! Finds near duplicates with MinHash signatures cut into bands.

use multiversion::multiversion;

const SLOTS: usize = 32;
const BAND: usize = 4;
pub const BANDS: usize = SLOTS / BAND;
const SHINGLE_WORDS: usize = 5;
const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;
const FNV_START: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100_0000_01b3;

pub type Signature = [u64; SLOTS];

const OFFSETS: Signature = {
    let mut offsets = [0; SLOTS];
    let mut slot = 0;
    while slot < SLOTS {
        offsets[slot] = GOLDEN.wrapping_mul(slot as u64 + 1);
        slot += 1;
    }
    offsets
};

#[inline(always)]
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The least of each slot's hash over the shingles.
#[multiversion(targets("x86_64+avx512f+avx512dq+avx512vl", "x86_64+avx2"))]
fn least(hashes: &[u64]) -> Signature {
    let mut signature = [u64::MAX; SLOTS];
    for &hash in hashes {
        for (slot, offset) in signature.iter_mut().zip(&OFFSETS) {
            *slot = (*slot).min(mix(hash.wrapping_add(*offset)));
        }
    }
    signature
}

/// The FNV hashes of the shingles of a clean text.
///
/// The hashes of the five shingles that hold the current word are made side
/// by side in one pass: the one that starts at word `k` is in state `k % 5`,
/// and ends five words later.
fn shingles(text: &[u8], hashes: &mut Vec<u64>) {
    let mut states = [FNV_START; SHINGLE_WORDS];
    let mut words = 0;
    let mut in_word = false;
    let step = |states: &mut [u64; SHINGLE_WORDS], byte: u8| {
        for state in states {
            *state = (*state ^ u64::from(byte)).wrapping_mul(FNV_PRIME);
        }
    };
    // One more space ends the last word.
    for &byte in text.iter().chain(b" ") {
        if byte != b' ' && byte != b'\n' {
            if !in_word {
                in_word = true;
                step(&mut states, b' ');
                states[words % SHINGLE_WORDS] = FNV_START;
            }
            step(&mut states, byte);
        } else if in_word {
            in_word = false;
            words += 1;
            if words >= SHINGLE_WORDS {
                hashes.push(states[words % SHINGLE_WORDS]);
            }
        }
    }
    if (1..SHINGLE_WORDS).contains(&words) {
        hashes.push(states[0]);
    }
}

/// The signature of a clean text that is not empty, and so has words. `hashes`
/// is room for the hashes of its shingles.
pub fn signature(text: &[u8], hashes: &mut Vec<u64>) -> Signature {
    hashes.clear();
    shingles(text, hashes);
    least(hashes)
}

fn band(signature: &Signature, band: usize) -> &[u64] {
    &signature[band * BAND..(band + 1) * BAND]
}

/// A hash of each band.
pub fn band_keys(signature: &Signature) -> [u64; BANDS] {
    std::array::from_fn(|at| {
        band(signature, at)
            .iter()
            .fold(0, |key, slot| mix(key ^ slot))
    })
}

/// No earlier document.
const NONE: u32 = u32::MAX;

/// For each key, the place of the last equal one before it.
pub fn link(keys: impl ExactSizeIterator<Item = u64>) -> Vec<u32> {
    // The slots hold the key and the place of the last document with it.
    let mask = (2 * keys.len() + 1).next_power_of_two() - 1;
    let mut slots = vec![(0u64, NONE); mask + 1];
    keys.zip(0..)
        .map(|(key, place)| {
            let mut at = key as usize & mask;
            while slots[at].1 != NONE && slots[at].0 != key {
                at = (at + 1) & mask;
            }
            let last = slots[at].1;
            slots[at] = (key, place);
            last
        })
        .collect()
}

/// Whether the document at `place` is a near duplicate of an earlier one that
/// was kept. `links` are those of `link`, for each band.
pub fn is_near(
    signatures: &[&Signature],
    links: &mut [Vec<u32>],
    kept: &[bool],
    place: usize,
    threshold: u64,
) -> bool {
    let signature = signatures[place];
    for (at, links) in links.iter_mut().enumerate() {
        let mut from = place;
        loop {
            // Documents that were not kept are cut out of the chain.
            let mut earlier = links[from];
            while earlier != NONE && !kept[earlier as usize] {
                earlier = links[earlier as usize];
            }
            links[from] = earlier;
            if earlier == NONE {
                break;
            }
            let other = signatures[earlier as usize];
            let equal = signature.iter().zip(other).filter(|(a, b)| a == b).count() as u64;
            if 100 * equal >= threshold * SLOTS as u64 && band(signature, at) == band(other, at) {
                return true;
            }
            from = earlier as usize;
        }
    }
    false
}
