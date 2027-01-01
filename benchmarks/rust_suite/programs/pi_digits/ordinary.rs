//! Works out digits of pi with the Chudnovsky series, splitting the sum in halves.
use num_bigint::BigInt;

/// The product, the denominator and the sum of the terms from `low` up to `high`.
fn split(low: i64, high: i64) -> (BigInt, BigInt, BigInt) {
    if high - low == 1 {
        if low == 0 {
            return (BigInt::from(1), BigInt::from(1), BigInt::from(13591409));
        }
        let p = BigInt::from((6 * low - 5) * (2 * low - 1)) * (6 * low - 1);
        let q = BigInt::from(low * low) * low * 10939058860032000i64;
        let t = &p * (13591409 + 545140134 * low);
        return (p, q, if low % 2 == 1 { -t } else { t });
    }
    let middle = (low + high) / 2;
    let (left_p, left_q, left_t) = split(low, middle);
    let (right_p, right_q, right_t) = split(middle, high);
    let t = left_t * &right_q + &left_p * right_t;
    (left_p * right_p, left_q * right_q, t)
}

fn pi_text(digits: usize) -> String {
    let (_, q, t) = split(0, digits as i64 / 14 + 2);
    // Ten more digits than asked for take up the rounding.
    let one = BigInt::from(10).pow(digits as u32 + 10);
    let root = (BigInt::from(10005) * &one * &one).sqrt();
    (q * 426880i64 * root / t).to_string()
}

fn main() {
    let digits: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let text = pi_text(digits);
    let text = &text[..digits];
    let mut counts = [0u32; 10];
    for digit in text.bytes() {
        counts[(digit - b'0') as usize] += 1;
    }
    let counts: Vec<String> = counts.iter().map(|count| count.to_string()).collect();
    println!(
        "pi_digits digits={digits} last={} counts={}",
        &text[digits - 10..],
        counts.join(",")
    );
}
