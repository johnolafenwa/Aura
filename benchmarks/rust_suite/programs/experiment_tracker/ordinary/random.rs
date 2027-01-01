//! The random numbers of sweeps and the benchmark.

pub const MODULUS: u64 = 2_147_483_647;

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        Random(seed)
    }

    pub fn draw(&mut self) -> u64 {
        self.0 = self.0 * 48271 % MODULUS;
        self.0
    }
}
