//! Integer arithmetic of the specification, and numbers as text.

/// `a / b` rounded to the nearest integer, halves away from zero.
pub fn rounded_div(a: i64, b: i64) -> i64 {
    let size = (2 * a.abs() + b) / (2 * b);
    if a < 0 {
        -size
    } else {
        size
    }
}

/// Appends the digits of a number, at least `least` of them.
fn write_digits(mut number: u64, least: usize, out: &mut Vec<u8>) {
    let mut digits = [b'0'; 20];
    let mut start = digits.len();
    while number > 0 {
        start -= 1;
        digits[start] += (number % 10) as u8;
        number /= 10;
    }
    out.extend_from_slice(&digits[start.min(digits.len() - least)..]);
}

pub fn write_int(number: i64, out: &mut Vec<u8>) {
    if number < 0 {
        out.push(b'-');
    }
    write_digits(number.unsigned_abs(), 1, out);
}

/// An integer that prints with its last `places` digits after a point.
pub struct Fixed {
    pub value: i64,
    pub places: usize,
}

impl Fixed {
    pub fn write(&self, out: &mut Vec<u8>) {
        let unit = 10_u64.pow(self.places as u32);
        let size = self.value.unsigned_abs();
        if self.value < 0 {
            out.push(b'-');
        }
        write_digits(size / unit, 1, out);
        out.push(b'.');
        write_digits(size % unit, self.places, out);
    }
}
