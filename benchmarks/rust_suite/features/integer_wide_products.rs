//! Multiplies large numbers through 128-bit values.
fn mul_mod(a: i64, b: i64, modulus: i64) -> i64 {
    (a as i128 * b as i128 % modulus as i128) as i64
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let modulus = 1000000000000000003;
    let mut value = 123456789;
    let mut big: u128 = 1;
    for i in 0..n {
        value = mul_mod(value, value + i, modulus);
        big = big.wrapping_mul(value as u128 + 3) ^ (big >> 64);
    }
    println!("integer_wide_products n={n} value={value} big={big}");
}
