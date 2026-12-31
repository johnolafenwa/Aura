//! Sets of slots, a bit for each.

#[derive(Clone, Default)]
pub struct Mask {
    pub words: Vec<u64>,
    len: usize,
}

impl Mask {
    pub fn from_flags(flags: &[bool]) -> Mask {
        let mut mask = Mask::default();
        flags.iter().for_each(|flag| mask.push(*flag));
        mask
    }

    pub fn empty(len: usize) -> Mask {
        Mask {
            words: vec![0; len.div_ceil(64)],
            len,
        }
    }

    /// The slots whose item passes the test.
    #[inline(always)]
    pub fn of<T: Copy>(items: &[T], test: impl Fn(T) -> bool) -> Mask {
        let mut words = Vec::with_capacity(items.len().div_ceil(64));
        let (chunks, rest) = items.as_chunks::<64>();
        for chunk in chunks {
            let mut flags = [0_u8; 64];
            for (flag, item) in flags.iter_mut().zip(chunk) {
                *flag = u8::from(test(*item));
            }
            words.push(pack(&flags));
        }
        if !rest.is_empty() {
            let mut flags = [0_u8; 64];
            for (flag, item) in flags.iter_mut().zip(rest) {
                *flag = u8::from(test(*item));
            }
            words.push(pack(&flags));
        }
        Mask {
            words,
            len: items.len(),
        }
    }

    pub fn push(&mut self, flag: bool) {
        if self.len.is_multiple_of(64) {
            self.words.push(0);
        }
        self.words[self.len / 64] |= u64::from(flag) << (self.len % 64);
        self.len += 1;
    }

    pub fn set(&mut self, slot: u32, flag: bool) {
        let word = &mut self.words[slot as usize / 64];
        *word = *word & !(1 << (slot % 64)) | u64::from(flag) << (slot % 64);
    }

    #[inline(always)]
    pub fn contains(&self, slot: u32) -> bool {
        self.words[slot as usize / 64] >> (slot % 64) & 1 == 1
    }

    /// The number of slots that are in the set or not.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn count(&self) -> usize {
        self.words
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    /// The slots in the set, ascending.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.words.iter().enumerate().flat_map(|(i, word)| {
            let mut word = *word;
            std::iter::from_fn(move || {
                if word == 0 {
                    return None;
                }
                let bit = word.trailing_zeros();
                word &= word - 1;
                Some(i as u32 * 64 + bit)
            })
        })
    }

    pub fn and(mut self, other: &Mask) -> Mask {
        self.words
            .iter_mut()
            .zip(&other.words)
            .for_each(|(a, b)| *a &= b);
        self
    }

    pub fn or(mut self, other: &Mask) -> Mask {
        self.words
            .iter_mut()
            .zip(&other.words)
            .for_each(|(a, b)| *a |= b);
        self
    }

    /// Bits above the length are set.
    pub fn not(mut self) -> Mask {
        self.words.iter_mut().for_each(|word| *word = !*word);
        self
    }

    /// The bits as bytes, as the files keep them.
    pub fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        // Files have zeros above the last bit.
        let last = self.len / 64;
        let words = self.words.iter().enumerate().map(move |(i, word)| {
            if i == last {
                word & ((1 << (self.len % 64)) - 1)
            } else {
                *word
            }
        });
        words.flat_map(u64::to_le_bytes).take(self.len.div_ceil(8))
    }
}

/// Bit `i` is byte `i`, which is 0 or 1.
#[inline(always)]
fn pack(flags: &[u8; 64]) -> u64 {
    let mut word = 0;
    for (i, eight) in flags.as_chunks().0.iter().enumerate() {
        let bits = u64::from_le_bytes(*eight).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        word |= bits << (8 * i);
    }
    word
}
