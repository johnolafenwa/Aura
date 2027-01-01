//! Tests large numbers for being prime with the Miller-Rabin method in Montgomery form,
//! with the seven witnesses that are enough for 64 bits (Jim Sinclair's set).
const SMALL: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];
const WITNESSES: [u64; 7] = [2, 325, 9375, 28178, 450775, 9780504, 1795265022];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Montgomery {
    n: u64,
    inverse: u64,
    one: u64,
    square: u64,
}

impl Montgomery {
    fn new(n: u64) -> Self {
        let mut inverse = n;
        for _ in 0..5 {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(n.wrapping_mul(inverse)));
        }
        let one = n.wrapping_neg() % n;
        let square = (one as u128 * one as u128 % n as u128) as u64;
        Self {
            n,
            inverse,
            one,
            square,
        }
    }

    fn multiply(&self, a: u64, b: u64) -> u64 {
        let product = a as u128 * b as u128;
        let factor = (product as u64).wrapping_mul(self.inverse);
        let high = ((factor as u128 * self.n as u128) >> 64) as u64;
        let (value, borrow) = ((product >> 64) as u64).overflowing_sub(high);
        if borrow {
            value.wrapping_add(self.n)
        } else {
            value
        }
    }

    fn power(&self, base: u64, exponent: u64) -> u64 {
        let mut result = base;
        for bit in (0..63 - exponent.leading_zeros()).rev() {
            result = self.multiply(result, result);
            if exponent >> bit & 1 == 1 {
                result = self.multiply(result, base);
            }
        }
        result
    }
}

fn is_prime(n: u64) -> bool {
    for small in SMALL {
        if n % small == 0 {
            return n == small;
        }
    }
    let field = Montgomery::new(n);
    let minus_one = n - field.one;
    let twos = (n - 1).trailing_zeros();
    let odd = (n - 1) >> twos;
    'witness: for witness in WITNESSES {
        if witness % n == 0 {
            continue;
        }
        let mut x = field.power(field.multiply(witness % n, field.square), odd);
        if x == field.one || x == minus_one {
            continue;
        }
        for _ in 1..twos {
            x = field.multiply(x, x);
            if x == minus_one {
                continue 'witness;
            }
        }
        return false;
    }
    true
}

fn main() {
    let count: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let mut rng = Rng { state: 127 };
    let mut primes = 0;
    let mut largest = 0;
    let mut digits = 0;
    for _ in 0..count {
        let n = (rng.next() << 32 | rng.next() << 1 | 1) as u64;
        if is_prime(n) {
            primes += 1;
            largest = largest.max(n);
            digits += n % 10;
        }
    }
    println!("miller_rabin count={count} primes={primes} largest={largest} digits={digits}");
}
