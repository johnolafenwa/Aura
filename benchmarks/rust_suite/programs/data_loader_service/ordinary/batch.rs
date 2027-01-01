//! Batches as bytes, and their line in the output of scripts.

use std::fmt::Write;

use crate::hash::crc_hex;
use crate::packer::Row;

const HEADER: usize = 20;

/// The payload of a batch frame. Its number is 0 until `set_number`.
pub fn payload(rows: &[Row], sequence: usize, worker: usize, padding: u16) -> Vec<u8> {
    let places = rows.len() * sequence;
    let mut out = Vec::with_capacity(HEADER + places * 4 + places.div_ceil(8));
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    out.extend_from_slice(&(sequence as u32).to_le_bytes());
    out.extend_from_slice(&(worker as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for row in rows {
        for piece in &row.pieces {
            for token in &piece.item.tokens[piece.start..piece.start + piece.length] {
                out.extend_from_slice(&token.to_le_bytes());
            }
        }
        for _ in row.used..sequence {
            out.extend_from_slice(&padding.to_le_bytes());
        }
    }
    for row in rows {
        for (i, piece) in row.pieces.iter().enumerate() {
            for _ in 0..piece.length {
                out.extend_from_slice(&(i as u16 + 1).to_le_bytes());
            }
        }
        out.resize(out.len() + (sequence - row.used) * 2, 0);
    }
    let bits = out.len();
    out.resize(bits + places.div_ceil(8), 0);
    for (i, row) in rows.iter().enumerate() {
        let mut place = i * sequence;
        for piece in &row.pieces {
            for token in piece.start..piece.start + piece.length {
                if token >= piece.item.prompt {
                    out[bits + place / 8] |= 1 << (place % 8);
                }
                place += 1;
            }
        }
    }
    out
}

pub fn set_number(payload: &mut [u8], number: u64) {
    payload[..8].copy_from_slice(&number.to_le_bytes());
}

fn number(payload: &[u8], at: usize, size: usize) -> usize {
    payload[at..at + size]
        .iter()
        .rev()
        .fold(0, |value, &byte| value << 8 | usize::from(byte))
}

pub fn batch_number(payload: &[u8]) -> u64 {
    number(payload, 0, 8) as u64
}

pub fn line(payload: &[u8]) -> String {
    let (rows, worker) = (number(payload, 8, 4), number(payload, 16, 2));
    format!(
        "batch {} worker {worker} rows {rows} {}",
        batch_number(payload),
        crc_hex(payload)
    )
}

/// The rows as text, one line for each.
pub fn write_rows(payload: &[u8], out: &mut String) {
    let (rows, sequence) = (number(payload, 8, 4), number(payload, 12, 4));
    let numbers = |start: usize, row: usize, out: &mut String| {
        for place in 0..sequence {
            let gap = if place == 0 { "" } else { " " };
            write!(
                out,
                "{gap}{}",
                number(payload, start + 2 * (row * sequence + place), 2)
            )
            .unwrap();
        }
    };
    let segments = HEADER + 2 * rows * sequence;
    let bits = segments + 2 * rows * sequence;
    for row in 0..rows {
        numbers(HEADER, row, out);
        out.push_str(" | ");
        numbers(segments, row, out);
        out.push_str(" | ");
        for place in row * sequence..(row + 1) * sequence {
            out.push(if payload[bits + place / 8] >> (place % 8) & 1 == 1 {
                '1'
            } else {
                '0'
            });
        }
        out.push('\n');
    }
}
