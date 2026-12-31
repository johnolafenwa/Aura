//! Packs samples into rows.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::settings::Settings;
use crate::source::Item;

/// A range of the tokens of a sample.
pub struct Piece {
    pub item: Arc<Item>,
    pub start: usize,
    pub length: usize,
}

#[derive(Default)]
pub struct Row {
    pub pieces: Vec<Piece>,
    pub used: usize,
}

impl Row {
    pub fn add(&mut self, piece: Piece) {
        self.used += piece.length;
        self.pieces.push(piece);
    }
}

pub struct Packer {
    sequence: usize,
    fit: bool,
    open_rows: usize,
    pub open: Vec<Row>,
    pub done: VecDeque<Row>,
    pub truncated: i64,
}

impl Packer {
    pub fn new(settings: &Settings, open: Vec<Row>, done: VecDeque<Row>, truncated: i64) -> Packer {
        Packer {
            sequence: settings.sequence,
            fit: settings.fit,
            open_rows: settings.open_rows,
            open,
            done,
            truncated,
        }
    }

    pub fn add(&mut self, item: Arc<Item>) {
        if self.fit {
            self.add_whole(item);
        } else {
            self.add_split(item);
        }
    }

    /// All open rows are done.
    pub fn finish(&mut self) {
        self.done.extend(self.open.drain(..));
    }

    fn add_split(&mut self, item: Arc<Item>) {
        let mut start = 0;
        while start < item.tokens.len() {
            if self.open.is_empty() {
                self.open.push(Row::default());
            }
            let length = (item.tokens.len() - start).min(self.sequence - self.open[0].used);
            self.put(
                0,
                Piece {
                    item: item.clone(),
                    start,
                    length,
                },
            );
            start += length;
        }
    }

    fn add_whole(&mut self, item: Arc<Item>) {
        let length = item.tokens.len().min(self.sequence);
        if length < item.tokens.len() {
            self.truncated += 1;
        }
        let place = self
            .open
            .iter()
            .position(|row| row.used + length <= self.sequence);
        let place = place.unwrap_or_else(|| {
            if self.open.len() >= self.open_rows {
                let row = self.open.remove(self.fullest());
                self.done.push_back(row);
            }
            self.open.push(Row::default());
            self.open.len() - 1
        });
        self.put(
            place,
            Piece {
                item,
                start: 0,
                length,
            },
        );
    }

    /// The place of the fullest open row, the first on a tie.
    fn fullest(&self) -> usize {
        let mut best = 0;
        for (i, row) in self.open.iter().enumerate() {
            if row.used > self.open[best].used {
                best = i;
            }
        }
        best
    }

    fn put(&mut self, place: usize, piece: Piece) {
        self.open[place].add(piece);
        if self.open[place].used == self.sequence {
            let row = self.open.remove(place);
            self.done.push_back(row);
        }
    }
}
