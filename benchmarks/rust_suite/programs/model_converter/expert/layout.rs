//! Where the numbers of a rearranged tensor are in the tensors it is made of.
//!
//! A layout is a list of boxes. In a box the place of a number in the source is the sum
//! of one offset for each axis, so every rearrangement works on one axis at a time.

use crate::floats;
use crate::kernels::{self, Grid};
use crate::kinds::Kind;
use crate::model::{Model, Tensor};

/// The offsets in the source of the positions along an axis of a box.
#[derive(Debug, Clone)]
enum Offsets {
    Even { count: u64, step: u64 },
    Listed(Vec<u64>),
}

impl Offsets {
    fn count(&self) -> u64 {
        match self {
            Offsets::Even { count, .. } => *count,
            Offsets::Listed(offsets) => offsets.len() as u64,
        }
    }

    fn at(&self, position: u64) -> u64 {
        match self {
            Offsets::Even { step, .. } => position * step,
            Offsets::Listed(offsets) => offsets[position as usize],
        }
    }
}

/// An axis of a box: its first position in the tensor, and the offsets.
#[derive(Debug, Clone)]
struct Axis {
    start: u64,
    offsets: Offsets,
}

impl Axis {
    fn end(&self) -> u64 {
        self.start + self.offsets.count()
    }

    /// The offset of a position in the tensor, if the box has it.
    fn offset(&self, position: u64) -> Option<u64> {
        (self.start..self.end())
            .contains(&position)
            .then(|| self.offsets.at(position - self.start))
    }
}

#[derive(Debug, Clone)]
struct Part {
    /// The place of the source in the model that was opened.
    source: usize,
    /// The place in the source of the number that all offsets start from.
    first: u64,
    axes: Vec<Axis>,
}

#[derive(Debug, Clone)]
pub struct Layout {
    parts: Vec<Part>,
}

impl Layout {
    /// A whole tensor as it is.
    pub fn whole(source: usize, shape: &[u64]) -> Layout {
        let mut step = 1;
        let mut axes: Vec<Axis> = shape
            .iter()
            .rev()
            .map(|&count| {
                let offsets = Offsets::Even { count, step };
                step *= count;
                Axis { start: 0, offsets }
            })
            .collect();
        axes.reverse();
        Layout {
            parts: vec![Part {
                source,
                first: 0,
                axes,
            }],
        }
    }

    /// The tensors that hold the numbers, in the order of the parts.
    pub fn sources(&self) -> impl Iterator<Item = usize> + '_ {
        self.parts.iter().map(|part| part.source)
    }

    /// Axis `i` of the result is axis `order[i]`.
    pub fn transpose(&mut self, order: &[usize]) {
        for part in &mut self.parts {
            part.axes = order.iter().map(|&axis| part.axes[axis].clone()).collect();
        }
    }

    /// Keeps the positions from `start` up to `end` of an axis.
    pub fn slice(&mut self, axis: usize, start: u64, end: u64) {
        for part in &mut self.parts {
            let cut = &mut part.axes[axis];
            let from = cut.start.max(start);
            let to = cut.end().min(end).max(from);
            let skipped = (from - cut.start).min(cut.offsets.count());
            match &mut cut.offsets {
                Offsets::Even { count, step } => {
                    part.first += skipped * *step;
                    *count = to - from;
                }
                Offsets::Listed(offsets) => {
                    *offsets = offsets[skipped as usize..][..(to - from) as usize].to_vec();
                }
            }
            cut.start = from - start;
        }
        // Without any number left, the parts still name the sources.
        if self
            .parts
            .iter()
            .any(|part| part.axes[axis].offsets.count() > 0)
        {
            self.parts
                .retain(|part| part.axes[axis].offsets.count() > 0);
        }
    }

    /// Adds another tensor behind the first `size` positions of an axis.
    pub fn append(&mut self, axis: usize, size: u64, other: &Layout) {
        self.parts
            .extend(other.parts.iter().cloned().map(|mut part| {
                part.axes[axis].start += size;
                part
            }));
    }

    /// Adds a first axis on which the tensor is at one position.
    pub fn raise(&mut self, position: u64) {
        for part in &mut self.parts {
            // With one position any step does.
            let offsets = Offsets::Even { count: 1, step: 1 };
            let start = position;
            part.axes.insert(0, Axis { start, offsets });
        }
    }

    /// The part at a position of the first axis, without that axis.
    pub fn pick(&self, position: u64) -> Layout {
        let parts = self.parts.iter().filter_map(|part| {
            let offset = part.axes[0].offset(position)?;
            Some(Part {
                source: part.source,
                first: part.first + offset,
                axes: part.axes[1..].to_vec(),
            })
        });
        Layout {
            parts: parts.collect(),
        }
    }

    /// Reorders the first axis, of `size` rows, for rotary positions.
    pub fn rotate(&mut self, size: u64, heads: u64, undo: bool) {
        let half = size / (2 * heads);
        // The row of the source for a row of the result.
        let source_row = |row: u64| {
            let start = row - row % (2 * half);
            let place = row - start;
            start
                + if undo {
                    2 * (place % half) + place / half
                } else {
                    place % 2 * half + place / 2
                }
        };
        // The rows of a box can be apart after this, so that each run of rows that the box
        // still has becomes a box.
        let mut parts = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let mut run: Option<(u64, Vec<u64>)> = None;
            let mut finish = |run: Option<(u64, Vec<u64>)>| {
                if let Some((start, offsets)) = run {
                    let mut axes = part.axes.clone();
                    axes[0] = Axis {
                        start,
                        offsets: Offsets::Listed(offsets),
                    };
                    parts.push(Part { axes, ..*part });
                }
            };
            for row in 0..size {
                match (part.axes[0].offset(source_row(row)), &mut run) {
                    (Some(offset), Some((_, offsets))) => offsets.push(offset),
                    (Some(offset), None) => run = Some((row, vec![offset])),
                    (None, _) => finish(run.take()),
                }
            }
            finish(run);
        }
        self.parts = parts;
    }

    /// Reads the numbers from place `at` of a tensor with this shape and layout.
    pub fn read(&self, model: &Model, shape: &[u64], mut at: u64, mut numbers: &mut [f32]) {
        let width = shape.last().copied().unwrap_or(1);
        if at.is_multiple_of(width) && (numbers.len() as u64).is_multiple_of(width) {
            for part in &self.parts {
                part.read_rows(model, shape, at / width, numbers);
            }
            return;
        }
        while !numbers.is_empty() {
            let column = at % width;
            let count = numbers.len().min((width - column) as usize);
            let (row, rest) = numbers.split_at_mut(count);
            for part in &self.parts {
                part.read_row(model, shape, at / width, column, row);
            }
            numbers = rest;
            at += count as u64;
        }
    }
}

impl Part {
    /// Reads what this box has of whole rows from `row` on.
    fn read_rows(&self, model: &Model, shape: &[u64], row: u64, numbers: &mut [f32]) {
        let width = shape.last().map_or(1, |&width| width as usize);
        let rows = numbers.len() / width;
        let tensor = &model.tensors[self.source];
        if tensor.kind == Kind::F32 && rows > 1 {
            if let [Axis {
                start: 0,
                offsets: Offsets::Even { count, step: down },
            }, Axis {
                start,
                offsets:
                    Offsets::Even {
                        count: columns,
                        step: across,
                    },
            }] = &self.axes[..]
            {
                if *columns > 0 && *across > 1 && row + rows as u64 <= *count {
                    let first = (self.first + row * down) as usize;
                    let grid = Grid {
                        width,
                        rows,
                        columns: *columns as usize,
                    };
                    let numbers = &mut numbers[*start as usize..];
                    let values = &model.data(tensor).as_chunks().0[first..];
                    kernels::gather(values, (*down as usize, *across as usize), numbers, grid);
                    return;
                }
            }
        }
        for (line, numbers) in numbers.chunks_exact_mut(width).enumerate() {
            self.read_row(model, shape, row + line as u64, 0, numbers);
        }
    }

    /// Reads what this box has of a row, where `row` counts all axes but the last.
    fn read_row(
        &self,
        model: &Model,
        shape: &[u64],
        mut row: u64,
        column: u64,
        numbers: &mut [f32],
    ) {
        let tensor = &model.tensors[self.source];
        let data = model.data(tensor);
        let Some((last, outer)) = self.axes.split_last() else {
            numbers[0] = floats::number_at(tensor.kind, data, self.first as usize);
            return;
        };
        let mut first = self.first;
        for (axis, size) in outer.iter().zip(shape).rev() {
            let Some(offset) = axis.offset(row % size) else {
                return;
            };
            first += offset;
            row /= size;
        }
        let from = last.start.max(column);
        let to = last.end().min(column + numbers.len() as u64);
        if from >= to {
            return;
        }
        let numbers = &mut numbers[(from - column) as usize..(to - column) as usize];
        let skipped = from - last.start;
        match &last.offsets {
            Offsets::Even { step, .. } => {
                read_run(tensor, data, first + skipped * step, *step, numbers);
            }
            Offsets::Listed(offsets) => {
                for (number, offset) in numbers.iter_mut().zip(&offsets[skipped as usize..]) {
                    *number = floats::number_at(tensor.kind, data, (first + offset) as usize);
                }
            }
        }
    }
}

/// Reads numbers that are the same distance apart.
fn read_run(tensor: &Tensor, data: &[u8], first: u64, step: u64, numbers: &mut [f32]) {
    let (first, step) = (first as usize, step as usize);
    let (unit, bytes) = tensor.kind.unit();
    if step == 1 && first % unit == 0 && numbers.len().is_multiple_of(unit) {
        let data = &data[first / unit * bytes..][..numbers.len() / unit * bytes];
        floats::decode(tensor.kind, data, numbers);
        return;
    }
    if tensor.kind == Kind::F32 {
        let (values, _) = data.as_chunks();
        for (number, value) in numbers.iter_mut().zip(values[first..].iter().step_by(step)) {
            *number = f32::from_le_bytes(*value);
        }
        return;
    }
    for (place, number) in numbers.iter_mut().enumerate() {
        *number = floats::number_at(tensor.kind, data, first + place * step);
    }
}
