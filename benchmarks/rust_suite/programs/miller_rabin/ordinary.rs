//! Tests large numbers for being prime with the Miller-Rabin method, in 128-bit steps.
const WITNESSES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

fn multiply(a: u64, b: u64, modulus: u64) -> u64 {
    (a as u128 * b as u128 % modulus as u128) as u64
}

fn power(base: u64, exponent: u64, modulus: u64) -> u64 {
    let mut result = 1;
    let mut square = base % modulus;
    let mut left = exponent;
    while left > 0 {
        if left & 1 == 1 {
            result = multiply(result, square, modulus);
        }
        square = multiply(square, square, modulus);
        left >>= 1;
    }
    result
}

fn is_prime(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    for small in WITNESSES {
        if n % small == 0 {
            return n == small;
        }
    }
    let twos = (n - 1).trailing_zeros();
    let odd = (n - 1) >> twos;
    'witness: for witness in WITNESSES {
        let mut x = power(witness, odd, n);
        if x == 1 || x == n - 1 {
            continue;
        }
        for _ in 1..twos {
            x = multiply(x, x, n);
            if x == n - 1 {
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
