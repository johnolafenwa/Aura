//! The random number generator and the hash that the files and results use.

const MODULUS: u64 = 2_147_483_647;

/// The MINSTD generator. Its state is from 1 to 2147483646.
#[derive(Clone, Debug)]
pub struct Random {
    state: u64,
}

impl Random {
    pub fn new(seed: u64) -> Self {
        debug_assert!((1..MODULUS).contains(&seed));
        Self { state: seed }
    }

    /// The generator of a request, for any seed.
    pub fn for_request(seed: u64) -> Self {
        let mut random = Self::new(seed % (MODULUS - 1) + 1);
        for _ in 0..3 {
            random.next();
        }
        random
    }

    pub fn next(&mut self) -> u64 {
        self.state = self.state * 48_271 % MODULUS;
        self.state
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    /// The next number as a part of one, above 0 and below 1.
    pub fn fraction(&mut self) -> f64 {
        self.next() as f64 / MODULUS as f64
    }
}

/// The 64-bit FNV-1a hash.
pub struct Hash(u64);

impl Hash {
    pub fn new() -> Self {
        Self(14_695_981_039_346_656_037)
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1_099_511_628_211);
        }
    }

    pub fn hex(&self) -> String {
        format!("{:016x}", self.0)
    }
}

pub fn hash_hex(bytes: &[u8]) -> String {
    let mut hash = Hash::new();
    hash.update(bytes);
    hash.hex()
}
