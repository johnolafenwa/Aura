//! The hash, the seeds and the random numbers.

const MODULUS: u64 = 2_147_483_647;

/// The 64-bit FNV-1a hash.
#[derive(Clone, Copy)]
pub struct Fnv(u64);

impl Fnv {
    pub fn new() -> Self {
        Fnv(14695981039346656037)
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(1099511628211);
        }
    }

    pub fn hex(self) -> String {
        format!("{:016x}", self.0)
    }
}

pub fn hash_hex(bytes: &[u8]) -> String {
    let mut hash = Fnv::new();
    hash.update(bytes);
    hash.hex()
}

pub fn seed(numbers: &[u64]) -> u64 {
    let mut hash = Fnv::new();
    for number in numbers {
        hash.update(&number.to_le_bytes());
    }
    hash.0 % (MODULUS - 1) + 1
}

/// The MINSTD generator.
#[derive(Clone, Copy)]
pub struct Rng {
    pub state: u64,
}

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng { state: seed }
    }

    pub fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % MODULUS;
        self.state
    }

    pub fn below(&mut self, count: usize) -> usize {
        (self.next() % count as u64) as usize
    }
}

pub fn crc_hex(bytes: &[u8]) -> String {
    format!("{:08x}", crc32fast::hash(bytes))
}
