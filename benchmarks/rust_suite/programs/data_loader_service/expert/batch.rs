//! Batches as frames, and their line in the output of scripts.

use std::fmt::Write;

use crate::frame;
use crate::hash::crc_hex;
use crate::packer::Row;

const HEADER: usize = 20;

/// A whole batch frame. `finish` puts in its number and checksum.
pub fn frame(rows: &[Row], sequence: usize, worker: usize, padding: u16) -> Vec<u8> {
    let places = rows.len() * sequence;
    let size = HEADER + places * 4 + places.div_ceil(8);
    let mut out = Vec::with_capacity(frame::HEADER + size);
    frame::write_header(frame::BATCH, size, 0, &mut out);
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
    out.extend_from_slice(&(sequence as u32).to_le_bytes());
    out.extend_from_slice(&(worker as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for row in rows {
        for piece in &row.pieces {
            let start = piece.item.entry.start + piece.start;
            push_numbers(
                &piece.item.chunk.tokens[start..start + piece.length],
                &mut out,
            );
        }
        repeat(padding, sequence - row.used, &mut out);
    }
    for row in rows {
        for (i, piece) in row.pieces.iter().enumerate() {
            repeat(i as u16 + 1, piece.length, &mut out);
        }
        repeat(0, sequence - row.used, &mut out);
    }
    let bits = out.len();
    out.resize(bits + places.div_ceil(8), 0);
    let bits = &mut out[bits..];
    for (i, row) in rows.iter().enumerate() {
        let mut place = i * sequence;
        for piece in &row.pieces {
            let end = place + piece.length;
            let prompt = (piece.item.entry.prompt as usize).saturating_sub(piece.start);
            set_bits(bits, place + prompt.min(piece.length), end);
            place = end;
        }
    }
    out
}

fn push_numbers(numbers: &[u16], out: &mut Vec<u8>) {
    let at = out.len();
    out.resize(at + numbers.len() * 2, 0);
    for (place, number) in out[at..].as_chunks_mut::<2>().0.iter_mut().zip(numbers) {
        *place = number.to_le_bytes();
    }
}

fn repeat(number: u16, count: usize, out: &mut Vec<u8>) {
    let at = out.len();
    out.resize(at + count * 2, 0);
    if number != 0 {
        out[at..].as_chunks_mut::<2>().0.fill(number.to_le_bytes());
    }
}

/// Sets the bits from `start` up to `end`, the lowest of each byte first.
fn set_bits(bits: &mut [u8], start: usize, end: usize) {
    if start >= end {
        return;
    }
    let (first, last) = (start / 8, (end - 1) / 8);
    let (head, tail) = (0xff << (start % 8), 0xff >> (7 - (end - 1) % 8));
    if first == last {
        bits[first] |= head & tail;
    } else {
        bits[first] |= head;
        bits[first + 1..last].fill(0xff);
        bits[last] |= tail;
    }
}

pub fn finish(frame: &mut [u8], number: u64) {
    frame[frame::HEADER..frame::HEADER + 8].copy_from_slice(&number.to_le_bytes());
    frame::set_checksum(frame);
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
