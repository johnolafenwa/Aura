//! The random number generator, its streams, and the hash of files.

pub const MODULUS: u64 = 2147483647;
pub const FACTOR: u64 = 48271;

/// `FACTOR` to the power of `steps`: what so many steps multiply a state by.
pub fn power(mut steps: u64) -> u64 {
    let (mut result, mut square) = (1, FACTOR);
    while steps > 0 {
        if steps % 2 == 1 {
            result = result * square % MODULUS;
        }
        square = square * square % MODULUS;
        steps /= 2;
    }
    result
}

#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// A generator that goes on from a state between 1 and `MODULUS - 1`.
    pub fn from_state(state: u64) -> Self {
        Rng { state }
    }

    pub fn stream(seed: u64, kind: u64, index: u64) -> Self {
        // The index is reduced first, because a damaged file may have a huge one.
        let index = index % (MODULUS - 1);
        let mut rng = Rng::from_state((seed + kind * 1000003 + index * 7919) % (MODULUS - 1) + 1);
        for _ in 0..3 {
            rng.next();
        }
        rng
    }

    pub fn state(&self) -> u64 {
        self.state
    }

    pub fn next(&mut self) -> u64 {
        self.state = self.state * FACTOR % MODULUS;
        self.state
    }

    /// The state after some more numbers.
    pub fn state_after(&self, numbers: usize) -> u64 {
        self.state * power(numbers as u64) % MODULUS
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.next() as usize % limit
    }

    pub fn unit(&mut self) -> f64 {
        self.next() as f64 / MODULUS as f64
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

/// The 64-bit FNV-1a hash.
pub struct Fnv(u64);

impl Fnv {
    pub fn new() -> Self {
        Fnv(14695981039346656037)
    }

    pub fn update(&mut self, data: &[u8]) {
        for &byte in data {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }

    pub fn value(&self) -> u64 {
        self.0
    }
}

pub fn fnv(data: &[u8]) -> u64 {
    let mut hash = Fnv::new();
    hash.update(data);
    hash.value()
}

pub fn hex(hash: u64) -> String {
    format!("{hash:016x}")
}
