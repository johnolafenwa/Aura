//! Writes values in their text forms.

use crate::date;

/// The most bytes that each form takes.
pub const INT_LEN: usize = 20;
pub const DEC_LEN: usize = 22;
pub const DATE_LEN: usize = 10;
pub const FLOAT_LEN: usize = 320;

const DIGIT_PAIRS: [u8; 200] = {
    let mut pairs = [0; 200];
    let mut n = 0;
    while n < 100 {
        pairs[2 * n] = b'0' + (n / 10) as u8;
        pairs[2 * n + 1] = b'0' + (n % 10) as u8;
        n += 1;
    }
    pairs
};

#[inline(always)]
fn pair(n: u64) -> [u8; 2] {
    let at = 2 * n as usize;
    [DIGIT_PAIRS[at], DIGIT_PAIRS[at + 1]]
}

/// The eight digits of a number below 10^8, one in each byte, the first one
/// lowest.
#[inline(always)]
fn eight_digits(n: u64) -> u64 {
    let fours = n / 10_000 | n % 10_000 << 32;
    let hundreds = fours * 10_486 >> 20 & 0x7f_0000_007f;
    let twos = hundreds + (fours - hundreds * 100 << 16);
    let tens = twos * 103 >> 10 & 0x000f_000f_000f_000f;
    tens + (twos - tens * 10 << 8)
}

const ZEROS: u64 = 0x3030_3030_3030_3030;

/// Writes a number. Below 10^8 this has no branch that depends on its length.
#[inline(always)]
pub fn push_uint(out: &mut Vec<u8>, n: u64) {
    out.reserve(INT_LEN + 8);
    if n >= 100_000_000 {
        push_large(out, n / 100_000_000);
        out.extend_from_slice(&(eight_digits(n % 100_000_000) | ZEROS).to_le_bytes());
        return;
    }
    let digits = eight_digits(n);
    let zeros = (digits | 1 << 56).trailing_zeros() as usize / 8;
    // SAFETY: there is room for 8 bytes, and all that count are written.
    unsafe {
        let end = out.as_mut_ptr().add(out.len());
        end.cast::<u64>()
            .write_unaligned(((digits | ZEROS) >> (8 * zeros)).to_le());
        out.set_len(out.len() + 8 - zeros);
    }
}

#[inline(never)]
fn push_large(out: &mut Vec<u8>, n: u64) {
    push_uint(out, n);
}

#[inline(always)]
pub fn push_int(out: &mut Vec<u8>, value: i64) {
    if value < 0 {
        out.push(b'-');
    }
    push_uint(out, value.unsigned_abs());
}

#[inline(always)]
pub fn push_dec(out: &mut Vec<u8>, value: i64) {
    if value < 0 {
        out.push(b'-');
    }
    let count = value.unsigned_abs();
    push_uint(out, count / 100);
    let [tens, ones] = pair(count % 100);
    out.extend_from_slice(&[b'.', tens, ones]);
}

#[inline(always)]
pub fn date_text(days: i64) -> [u8; DATE_LEN] {
    let (year, month, day) = date::to_civil(days);
    let [a, b] = pair(year as u64 / 100);
    let [c, d] = pair(year as u64 % 100);
    let [e, f] = pair(month as u64);
    let [g, h] = pair(day as u64);
    [a, b, c, d, b'-', e, f, b'-', g, h]
}

pub fn push_date(out: &mut Vec<u8>, days: i64) {
    out.extend_from_slice(&date_text(days));
}

/// Six digits after the point, rounded to even when the value lies in the
/// middle.
pub fn push_float(out: &mut Vec<u8>, value: f64) {
    let bits = value.to_bits();
    let exponent = (bits >> 52 & 0x7ff) as i32 - 1_075;
    if exponent >= 0 {
        // Without a fraction, up to 309 digits.
        out.extend_from_slice(format!("{value:.6}").as_bytes());
        return;
    }
    if value.is_sign_negative() {
        out.push(b'-');
    }
    // The value is `mantissa / 2^shift`, or too small to round to anything.
    let mantissa = bits & (1 << 52) - 1 | 1 << 52;
    let shift = -exponent as u32;
    let mut millionths = 0;
    if shift < 128 {
        let scaled = u128::from(mantissa) * 1_000_000;
        let rest = scaled & (1 << shift) - 1;
        let half = 1 << (shift - 1);
        millionths = scaled >> shift;
        millionths += u128::from(rest > half || rest == half && millionths & 1 == 1);
    }
    // It is below 2^53 * 10^6.
    let whole = (millionths / 1_000_000) as u64;
    let fraction = (millionths % 1_000_000) as u64;
    push_uint(out, whole);
    let [a, b] = pair(fraction / 10_000);
    let [c, d] = pair(fraction / 100 % 100);
    let [e, f] = pair(fraction % 100);
    out.extend_from_slice(&[b'.', a, b, c, d, e, f]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_the_standard_library() {
        let mut out = Vec::new();
        let mut state = 41u64;
        let mut check = |value: u64| {
            out.clear();
            push_uint(&mut out, value);
            assert_eq!(out, value.to_string().as_bytes());
            for float in [
                f64::from_bits(value),
                value as f64 / 1e6,
                (value >> 40) as f64 / 128.0,
            ] {
                if float.is_finite() {
                    out.clear();
                    push_float(&mut out, float);
                    assert_eq!(out, format!("{float:.6}").as_bytes());
                }
            }
        };
        let mut power = 1u64;
        for _ in 0..20 {
            [power - 1, power, power + 1]
                .into_iter()
                .for_each(&mut check);
            power = power.wrapping_mul(10);
        }
        [
            0.0,
            -0.0,
            5e-7,
            1.5,
            0.0078125,
            0.0234375,
            -1e-9,
            1e300,
            4503599627370497.5,
            5e-324,
        ]
        .into_iter()
        .for_each(|float: f64| check(float.to_bits()));
        for _ in 0..1_000_000 {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            check(state ^ state >> 31);
            check((state ^ state >> 31) >> (state >> 58));
        }
        [i64::MIN, i64::MAX, -1, 0].into_iter().for_each(|value| {
            let mut out = Vec::new();
            push_int(&mut out, value);
            assert_eq!(out, value.to_string().as_bytes());
        });
    }
}
