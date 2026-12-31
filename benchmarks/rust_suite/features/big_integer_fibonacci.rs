//! Adds and multiplies integers with thousands of digits.
use num_bigint::BigInt;

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut a = BigInt::from(0);
    let mut b = BigInt::from(1);
    for _ in 0..n {
        let next = &a + &b;
        a = b;
        b = next;
    }
    let mut product = BigInt::from(1);
    for i in 1..n / 8 + 2 {
        product = &product * BigInt::from(i);
    }
    let modulus = BigInt::from(1000000007);
    println!(
        "big_integer_fibonacci n={n} bits={} tail={} product={}",
        a.bits(),
        &a % &modulus,
        (&product + &a) % &modulus
    );
}
