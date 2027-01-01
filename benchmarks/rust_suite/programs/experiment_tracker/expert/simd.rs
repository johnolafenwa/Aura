//! The loops over columns of numbers, which the compiler vectorizes.
//!
//! They are always inlined, into functions that `fast!` compiles for several processors. The one
//! that fits is picked at run time.

/// Compiles a function also for processors with AVX2 and with AVX-512.
macro_rules! fast {
    ($(#[$meta:meta])* $vis:vis fn $($rest:tt)*) => {
        $(#[$meta])*
        #[multiversion::multiversion(targets(
            "x86_64+avx512f+avx512bw+avx512dq+avx512vl+avx2+bmi1+bmi2+lzcnt+popcnt+fma",
            "x86_64+avx2+bmi1+bmi2+lzcnt+popcnt+fma",
        ))]
        $vis fn $($rest)*
    };
}
pub(crate) use fast;

/// The bits that one of the numbers has.
#[inline(always)]
pub fn any_bits(numbers: &[u64]) -> u64 {
    numbers.iter().fold(0, |all, n| all | n)
}

/// The same for numbers with a sign.
#[inline(always)]
pub fn any_bits_signed(numbers: &[i64]) -> i64 {
    numbers.iter().fold(0, |all, n| all | n)
}

/// The smallest and the largest number.
#[inline(always)]
pub fn limits(numbers: &[i64]) -> (i64, i64) {
    let (mut min, mut max) = (i64::MAX, i64::MIN);
    for number in numbers {
        min = min.min(*number);
        max = max.max(*number);
    }
    (min, max)
}

/// The sum, which has to fit.
#[inline(always)]
pub fn sum(numbers: &[i64]) -> i64 {
    numbers.iter().fold(0, |sum, n| sum.wrapping_add(*n))
}

/// Whether each step is `gap` after the one before it.
#[inline(always)]
pub fn is_even(steps: &[u64], gap: u64) -> bool {
    let first = steps[0];
    let mut different = 0;
    for (i, step) in steps.iter().enumerate() {
        different |= first.wrapping_add(gap.wrapping_mul(i as u64)) ^ step;
    }
    different == 0
}

/// Whether an odd number divides all of these: `inverse` is its inverse modulo 2^64, and
/// `largest` the largest quotient.
#[inline(always)]
pub fn divides(numbers: &[i64], inverse: u64, largest: u64) -> bool {
    let mut beyond = 0u64;
    for number in numbers {
        let quotient = number.unsigned_abs().wrapping_mul(inverse);
        beyond |= u64::from(quotient > largest);
    }
    beyond == 0
}

/// Exact division by an odd number with this inverse and by a power of two.
#[inline(always)]
pub fn divide(numbers: &mut [i64], inverse: u64, power: u32) {
    for number in numbers {
        *number = number.wrapping_mul(inverse as i64) >> power;
    }
}

#[inline(always)]
pub fn multiply(numbers: &mut [i64], factor: i64) {
    for number in numbers {
        *number = number.wrapping_mul(factor);
    }
}

/// The differences of numbers and those of the differences, both zigzag. Gives how many
/// numbers are not equal to the one before.
#[inline(always)]
pub fn differences(numbers: &[i64], changes: &mut [u64], turns: &mut [u64]) -> usize {
    let count = numbers.len() - 1;
    let (before, after) = (&numbers[..count], &numbers[1..]);
    let (changes, turns) = (&mut changes[..count], &mut turns[..count]);
    let mut changed = 0;
    for i in 0..count {
        let change = after[i] - before[i];
        changed += u64::from(change != 0);
        changes[i] = ((change << 1) ^ (change >> 63)) as u64;
    }
    turns[0] = changes[0];
    let (earlier, turns) = (&numbers[..count - 1], &mut turns[1..]);
    let (before, after) = (&numbers[1..count], &numbers[2..]);
    for i in 0..count - 1 {
        let turn = (after[i] - before[i]) - (before[i] - earlier[i]);
        turns[i] = ((turn << 1) ^ (turn >> 63)) as u64;
    }
    changed as usize
}

/// How far the numbers are above the smallest one.
#[inline(always)]
pub fn above(numbers: &[i64], min: i64, out: &mut [u64]) {
    for (number, out) in numbers.iter().zip(out) {
        *out = (number - min) as u64;
    }
}

/// Reads up to 64 numbers of `width` bits, 1 to 64, from the bits of `bytes`.
#[inline(always)]
pub fn unpack(bytes: &[u8; 520], width: usize, out: &mut [u64]) {
    let mask = u64::MAX >> (64 - width);
    // A number of up to 56 bits lies within eight bytes, wherever it starts.
    if width <= 56 {
        for (i, out) in out.iter_mut().enumerate().take(64) {
            let bit = i * width;
            let at = (bit >> 3).min(512);
            let word = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]));
            *out = word >> (bit & 7) & mask;
        }
    } else {
        for (i, out) in out.iter_mut().enumerate().take(64) {
            let bit = i * width;
            let at = (bit >> 3).min(504);
            let low = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]));
            let high = u64::from(bytes[at + 8]);
            let word = u128::from(high) << 64 | u128::from(low);
            *out = (word >> (bit & 7)) as u64 & mask;
        }
    }
}

/// The values as reals.
#[inline(always)]
pub fn to_reals(units: &[i64], out: &mut Vec<f64>) {
    out.extend(units.iter().map(|units| *units as f64 / 1e9));
}
