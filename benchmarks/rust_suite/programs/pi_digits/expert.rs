//! Works out digits of pi with the Chudnovsky series on dashu's integers.
use dashu_int::{ops::SquareRoot, IBig, UBig};

fn split(low: i64, high: i64) -> (IBig, IBig, IBig) {
    if high - low == 1 {
        if low == 0 {
            return (IBig::ONE, IBig::ONE, IBig::from(13591409));
        }
        let p = IBig::from((6 * low - 5) as i128 * ((2 * low - 1) * (6 * low - 1)) as i128);
        let q = IBig::from((low * low) as i128 * (low * 10939058860032000) as i128);
        let t = &p * (13591409 + 545140134 * low);
        return (p, q, if low % 2 == 1 { -t } else { t });
    }
    let middle = (low + high) / 2;
    let (left_p, left_q, left_t) = split(low, middle);
    let (right_p, right_q, right_t) = split(middle, high);
    let t = left_t * &right_q + &left_p * right_t;
    (left_p * right_p, left_q * right_q, t)
}

fn main() {
    let digits: usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let (_, q, t) = split(0, digits as i64 / 14 + 2);
    let square = UBig::from(10u8).pow(2 * (digits + 10)) * 10005u32;
    let root: UBig = square.sqrt();
    let text = (q * 426880i64 * IBig::from(root) / t).to_string();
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
