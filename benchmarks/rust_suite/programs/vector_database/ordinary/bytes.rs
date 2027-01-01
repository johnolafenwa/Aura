//! Writing and reading the integers, strings and bits of the file formats.

use crate::error::{ensure, Fault, Result};

#[derive(Default)]
pub struct Encoder {
    pub data: Vec<u8>,
}

impl Encoder {
    pub fn u8(&mut self, value: u8) {
        self.data.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    pub fn varint(&mut self, mut value: u64) {
        while value >= 128 {
            self.data.push(value as u8 | 128);
            value >>= 7;
        }
        self.data.push(value as u8);
    }

    pub fn zigzag(&mut self, value: i64) {
        self.varint(((value << 1) ^ (value >> 63)) as u64);
    }

    pub fn string(&mut self, text: &str) {
        self.varint(text.len() as u64);
        self.data.extend_from_slice(text.as_bytes());
    }

    pub fn vector(&mut self, vector: &[i32]) {
        for component in vector {
            self.data.extend_from_slice(&component.to_le_bytes());
        }
    }

    pub fn bits(&mut self, flags: impl Iterator<Item = bool>) {
        let (mut byte, mut used) = (0, 0);
        for flag in flags {
            byte |= u8::from(flag) << used;
            used += 1;
            if used == 8 {
                self.data.push(byte);
                (byte, used) = (0, 0);
            }
        }
        if used > 0 {
            self.data.push(byte);
        }
    }

    /// The count, then each number's difference from the one before it.
    pub fn ascending(&mut self, numbers: impl ExactSizeIterator<Item = u64>) {
        self.varint(numbers.len() as u64);
        let mut before = 0;
        for number in numbers {
            self.varint(number - before);
            before = number;
        }
    }

    /// The length of the body, its CRC-32 and the body.
    pub fn framed(&mut self, body: &[u8]) -> Result<()> {
        self.u32(u32::try_from(body.len()).map_err(|_| Fault::Range)?);
        self.u32(crc32fast::hash(body));
        self.data.extend_from_slice(body);
        Ok(())
    }
}

/// Reads what an `Encoder` wrote. Anything unreadable is `Fault::Corrupt`.
pub struct Decoder<'a> {
    rest: &'a [u8],
}

impl<'a> Decoder<'a> {
    pub fn new(data: &'a [u8]) -> Decoder<'a> {
        Decoder { rest: data }
    }

    pub fn remaining(&self) -> usize {
        self.rest.len()
    }

    pub fn finish(&self) -> Result<()> {
        ensure(self.rest.is_empty(), Fault::Corrupt)
    }

    pub fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self.rest.split_at_checked(size).ok_or(Fault::Corrupt)?;
        self.rest = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (taken, rest) = self.rest.split_first_chunk().ok_or(Fault::Corrupt)?;
        self.rest = rest;
        Ok(*taken)
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// A byte that is 0 or 1.
    pub fn flag(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Fault::Corrupt),
        }
    }

    pub fn varint(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            let bits = u64::from(byte & 127);
            ensure(bits << shift >> shift == bits, Fault::Corrupt)?;
            value |= bits << shift;
            if byte < 128 {
                return Ok(value);
            }
        }
        Err(Fault::Corrupt)
    }

    pub fn zigzag(&mut self) -> Result<i64> {
        let value = self.varint()?;
        Ok((value >> 1) as i64 ^ -((value & 1) as i64))
    }

    /// The number of items that follow, each of at least one byte.
    pub fn count(&mut self) -> Result<usize> {
        let count = self.varint()?;
        ensure(count <= self.rest.len() as u64, Fault::Corrupt)?;
        Ok(count as usize)
    }

    pub fn string(&mut self) -> Result<&'a str> {
        let size = self.count()?;
        std::str::from_utf8(self.take(size)?).map_err(|_| Fault::Corrupt)
    }

    /// Appends the components of a vector to `out`.
    pub fn vector_into(&mut self, dim: usize, out: &mut Vec<i32>) -> Result<()> {
        let bytes = self.take(dim.checked_mul(4).ok_or(Fault::Corrupt)?)?;
        let start = out.len();
        out.extend(
            bytes
                .as_chunks()
                .0
                .iter()
                .map(|chunk| i32::from_le_bytes(*chunk)),
        );
        let fits = out[start..].iter().all(|x| x.abs_diff(0) <= 1_000_000);
        ensure(fits, Fault::Corrupt)
    }

    pub fn bits(&mut self, count: usize) -> Result<Vec<bool>> {
        let bytes = self.take(count.div_ceil(8))?;
        Ok((0..count)
            .map(|i| bytes[i / 8] >> (i % 8) & 1 == 1)
            .collect())
    }

    /// Strictly ascending numbers, all below `limit`.
    pub fn ascending(&mut self, limit: u64) -> Result<Vec<u64>> {
        let count = self.count()?;
        let mut numbers = Vec::with_capacity(count);
        let mut before = 0_u64;
        for i in 0..count {
            let step = self.varint()?;
            ensure(i == 0 || step > 0, Fault::Corrupt)?;
            before = before
                .checked_add(step)
                .filter(|n| *n < limit)
                .ok_or(Fault::Corrupt)?;
            numbers.push(before);
        }
        Ok(numbers)
    }
}
