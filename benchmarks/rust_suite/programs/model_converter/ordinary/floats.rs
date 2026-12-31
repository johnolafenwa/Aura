//! Conversions between float32 and the types of tensors.

use crate::kinds::{Kind, BLOCK};

/// Why a block cannot be stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeError {
    NotFinite,
    ScaleTooLarge,
}

impl RangeError {
    pub fn reason(self) -> &'static str {
        match self {
            RangeError::NotFinite => "has a number that is not finite",
            RangeError::ScaleTooLarge => "is too large for a float16 scale",
        }
    }
}

pub fn f16_to_f32(half: u16) -> f32 {
    let sign = u32::from(half & 0x8000) << 16;
    let exponent = u32::from(half >> 10) & 0x1F;
    let fraction = u32::from(half & 0x3FF);
    match exponent {
        0 => {
            // Subnormal numbers are multiples of 2^-24.
            let size = fraction as f32 * f32::from_bits((127 - 24) << 23);
            f32::from_bits(sign | size.to_bits())
        }
        0x1F => f32::from_bits(sign | 0x7F80_0000 | fraction << 13),
        _ => f32::from_bits(sign | (exponent + 127 - 15) << 23 | fraction << 13),
    }
}

pub fn f32_to_f16(number: f32) -> u16 {
    let bits = number.to_bits();
    let sign = (bits >> 16) as u16 & 0x8000;
    let size = bits & 0x7FFF_FFFF;
    if size > 0x7F80_0000 {
        let fraction = (size >> 13) as u16 & 0x3FF;
        return sign | 0x7C00 | fraction.max(1);
    }
    if size >= 0x4780_0000 {
        return sign | 0x7C00;
    }
    if size >= 0x3880_0000 {
        // Rounding up may carry into the exponent, which gives the right number, and
        // from 65520 on infinity.
        let kept = (size - ((127 - 15) << 23)) >> 13;
        return sign | round_even(kept, size & 0x1FFF, 0x1000) as u16;
    }
    // A subnormal result: the nearest multiple of 2^-24.
    let exponent = size >> 23;
    let shift = 126 - exponent;
    if shift > 24 {
        return sign;
    }
    let fraction = size & 0x7F_FFFF | 0x80_0000;
    let half = 1 << (shift - 1);
    sign | round_even(fraction >> shift, fraction & ((1 << shift) - 1), half) as u16
}

fn round_even(kept: u32, rest: u32, half: u32) -> u32 {
    kept + u32::from(rest > half || rest == half && kept & 1 == 1)
}

pub fn bf16_to_f32(brain: u16) -> f32 {
    f32::from_bits(u32::from(brain) << 16)
}

pub fn f32_to_bf16(number: f32) -> u16 {
    let bits = number.to_bits();
    if number.is_nan() {
        return (bits >> 16) as u16 | 0x40;
    }
    round_even(bits >> 16, bits & 0xFFFF, 0x8000) as u16
}

/// The nearest integer, and 0 for a NaN.
fn f32_to_i8(number: f32) -> i8 {
    number.round_ties_even() as i8
}

/// The scale of a block, before its codes.
fn scale(block: &[u8]) -> f32 {
    f16_to_f32(u16::from_le_bytes([block[0], block[1]]))
}

/// The number at place `at` of a block of `q4_0`.
fn q4_number(block: &[u8], at: usize) -> f32 {
    let pair = block[2 + at % 16];
    let code = if at < 16 { pair & 15 } else { pair >> 4 };
    f32::from(i16::from(code) - 8) * scale(block)
}

/// The number at place `at` of the data of a tensor.
pub fn number_at(kind: Kind, data: &[u8], at: usize) -> f32 {
    let (numbers, bytes) = kind.unit();
    let unit = &data[at / numbers * bytes..][..bytes];
    match kind {
        Kind::F32 => f32::from_le_bytes([unit[0], unit[1], unit[2], unit[3]]),
        Kind::F16 => f16_to_f32(u16::from_le_bytes([unit[0], unit[1]])),
        Kind::BF16 => bf16_to_f32(u16::from_le_bytes([unit[0], unit[1]])),
        Kind::I8 => f32::from(unit[0] as i8),
        Kind::Q8_0 => f32::from(unit[2 + at % BLOCK] as i8) * scale(unit),
        Kind::Q4_0 => q4_number(unit, at % BLOCK),
    }
}

/// Decodes the data of whole blocks.
pub fn decode(kind: Kind, data: &[u8], numbers: &mut [f32]) {
    match kind {
        Kind::F32 => {
            for (number, bytes) in numbers.iter_mut().zip(data.as_chunks().0) {
                *number = f32::from_le_bytes(*bytes);
            }
        }
        Kind::F16 => {
            for (number, bytes) in numbers.iter_mut().zip(data.as_chunks().0) {
                *number = f16_to_f32(u16::from_le_bytes(*bytes));
            }
        }
        Kind::BF16 => {
            for (number, bytes) in numbers.iter_mut().zip(data.as_chunks().0) {
                *number = bf16_to_f32(u16::from_le_bytes(*bytes));
            }
        }
        Kind::I8 => {
            for (number, &byte) in numbers.iter_mut().zip(data) {
                *number = f32::from(byte as i8);
            }
        }
        Kind::Q8_0 => {
            for (numbers, block) in numbers
                .as_chunks_mut::<BLOCK>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<34>().0)
            {
                let scale = scale(block);
                for (number, &code) in numbers.iter_mut().zip(&block[2..]) {
                    *number = f32::from(code as i8) * scale;
                }
            }
        }
        Kind::Q4_0 => {
            for (numbers, block) in numbers
                .as_chunks_mut::<BLOCK>()
                .0
                .iter_mut()
                .zip(data.as_chunks::<18>().0)
            {
                let scale = scale(block);
                let (low, high) = numbers.split_at_mut(BLOCK / 2);
                for ((low, high), &pair) in low.iter_mut().zip(high).zip(&block[2..]) {
                    *low = f32::from(i16::from(pair & 15) - 8) * scale;
                    *high = f32::from(i16::from(pair >> 4) - 8) * scale;
                }
            }
        }
    }
}

/// Adds the numbers in a type to `data`, and gives back how many were clipped.
pub fn encode(kind: Kind, numbers: &[f32], data: &mut Vec<u8>) -> Result<u64, RangeError> {
    let mut clipped = 0;
    match kind {
        Kind::F32 => data.extend(numbers.iter().flat_map(|number| number.to_le_bytes())),
        Kind::F16 => data.extend(numbers.iter().flat_map(|&number| {
            let half = f32_to_f16(number);
            clipped += u64::from(number.is_finite() && half & 0x7FFF == 0x7C00);
            half.to_le_bytes()
        })),
        Kind::BF16 => data.extend(numbers.iter().flat_map(|&number| {
            let brain = f32_to_bf16(number);
            clipped += u64::from(number.is_finite() && brain & 0x7FFF == 0x7F80);
            brain.to_le_bytes()
        })),
        Kind::I8 => data.extend(numbers.iter().map(|&number| {
            clipped += u64::from(!(-128.5..127.5).contains(&number));
            f32_to_i8(number) as u8
        })),
        Kind::Q8_0 => {
            for block in numbers.as_chunks().0 {
                data.extend(q8_block(block)?);
            }
        }
        Kind::Q4_0 => {
            for block in numbers.as_chunks().0 {
                data.extend(q4_block(block)?);
            }
        }
    }
    Ok(clipped)
}

/// The stored scale and the inverse of `scale`.
fn stored_scale(scale: f32) -> Result<([u8; 2], f32), RangeError> {
    let half = f32_to_f16(scale);
    if half & 0x7FFF == 0x7C00 {
        return Err(RangeError::ScaleTooLarge);
    }
    // Up to 2^-128 the inverse is infinite.
    let smallest = f32::from_bits(1 << 21);
    let inverse = if scale.abs() <= smallest {
        0.0
    } else {
        1.0 / scale
    };
    Ok((half.to_le_bytes(), inverse))
}

fn check_finite(numbers: &[f32; BLOCK]) -> Result<(), RangeError> {
    if numbers.iter().all(|number| number.is_finite()) {
        Ok(())
    } else {
        Err(RangeError::NotFinite)
    }
}

fn q8_block(numbers: &[f32; BLOCK]) -> Result<[u8; 34], RangeError> {
    check_finite(numbers)?;
    let largest = numbers
        .iter()
        .fold(0.0, |largest: f32, number| largest.max(number.abs()));
    let (scale, inverse) = stored_scale(largest / 127.0)?;
    let mut block = [0; 34];
    block[..2].copy_from_slice(&scale);
    for (code, number) in block[2..].iter_mut().zip(numbers) {
        *code = (number * inverse).round() as i8 as u8;
    }
    Ok(block)
}

fn q4_block(numbers: &[f32; BLOCK]) -> Result<[u8; 18], RangeError> {
    check_finite(numbers)?;
    // The first one starts, so that a block of zeros keeps its sign.
    let furthest = numbers.iter().fold(numbers[0], |furthest, &number| {
        if number.abs() > furthest.abs() {
            number
        } else {
            furthest
        }
    });
    let (scale, inverse) = stored_scale(furthest / -8.0)?;
    let code = |number: f32| ((number * inverse + 8.5) as u8).min(15);
    let mut block = [0; 18];
    block[..2].copy_from_slice(&scale);
    let (low, high) = numbers.split_at(BLOCK / 2);
    for ((pair, &low), &high) in block[2..].iter_mut().zip(low).zip(high) {
        *pair = code(low) | code(high) << 4;
    }
    Ok(block)
}

/// Whether every scale of the data of a tensor is finite.
pub fn scales_are_finite(kind: Kind, data: &[u8]) -> bool {
    !kind.is_block()
        || data
            .chunks_exact(kind.unit().1)
            .all(|block| u16::from_le_bytes([block[0], block[1]]) & 0x7C00 != 0x7C00)
}
