//! Conversions between float32 and the types of tensors.

use crate::kernels;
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

pub fn bf16_to_f32(brain: u16) -> f32 {
    f32::from_bits(u32::from(brain) << 16)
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
        Kind::F16 => kernels::decode_f16(data.as_chunks().0, numbers),
        Kind::BF16 => kernels::decode_bf16(data.as_chunks().0, numbers),
        Kind::I8 => kernels::decode_i8(data, numbers),
        Kind::Q8_0 => kernels::decode_q8(data.as_chunks().0, numbers.as_chunks_mut().0),
        Kind::Q4_0 => kernels::decode_q4(data.as_chunks().0, numbers.as_chunks_mut().0),
    }
}

/// Stores the numbers in a type, in as many bytes as they need, and gives back how
/// many were clipped.
pub fn encode(kind: Kind, numbers: &[f32], data: &mut [u8]) -> Result<u64, RangeError> {
    let clipped = match kind {
        Kind::F32 => {
            for (bytes, number) in data.as_chunks_mut().0.iter_mut().zip(numbers) {
                *bytes = number.to_le_bytes();
            }
            0
        }
        Kind::F16 => kernels::encode_f16(numbers, data.as_chunks_mut().0),
        Kind::BF16 => kernels::encode_bf16(numbers, data.as_chunks_mut().0),
        Kind::I8 => kernels::encode_i8(numbers, data),
        Kind::Q8_0 => {
            kernels::encode_q8(numbers.as_chunks().0, data.as_chunks_mut().0)?;
            0
        }
        Kind::Q4_0 => {
            kernels::encode_q4(numbers.as_chunks().0, data.as_chunks_mut().0)?;
            0
        }
    };
    Ok(clipped.into())
}

/// Whether every scale of the data of a tensor is finite.
pub fn scales_are_finite(kind: Kind, data: &[u8]) -> bool {
    match kind {
        Kind::Q8_0 => kernels::scales_are_finite::<34>(data.as_chunks().0),
        Kind::Q4_0 => kernels::scales_are_finite::<18>(data.as_chunks().0),
        _ => true,
    }
}
