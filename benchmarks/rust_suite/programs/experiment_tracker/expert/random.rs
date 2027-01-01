//! The random numbers of sweeps and the benchmark.

pub const MODULUS: u64 = 2_147_483_647;

pub struct Random(u64);

impl Random {
    pub fn new(seed: u64) -> Random {
        Random(seed)
    }

    pub fn draw(&mut self) -> u64 {
        // 2^31 is 1 modulo the modulus, so the high bits count as much as the low ones.
        let product = self.0 * 48271;
        let folded = (product & MODULUS) + (product >> 31);
        self.0 = if folded >= MODULUS {
            folded - MODULUS
        } else {
            folded
        };
        self.0
    }
}
