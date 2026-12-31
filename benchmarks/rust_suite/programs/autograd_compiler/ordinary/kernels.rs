//! The loops that compute tensors.

use crate::elements::{with_binary, with_unary, Unary};
use crate::graph::{other_axes, Operand, Reduction, Step, Window};

/// The number of elements that a fused program handles at a time.
const BLOCK: usize = 256;

/// How far apart neighbours are along each axis, in row-major order.
pub fn strides(shape: &[usize]) -> Vec<usize> {
    let mut strides = vec![1; shape.len()];
    for axis in (1..shape.len()).rev() {
        strides[axis - 1] = strides[axis] * shape[axis];
    }
    strides
}

/// Calls `row` for each index of all axes but the last, with its number and
/// its offset in a tensor with these strides.
fn for_each_row(shape: &[usize], strides: &[usize], mut row: impl FnMut(usize, usize)) {
    let outer = shape.len().saturating_sub(1);
    let rows: usize = shape[..outer].iter().product();
    let mut index = vec![0; outer];
    let mut offset = 0;
    for number in 0..rows {
        row(number, offset);
        for axis in (0..outer).rev() {
            index[axis] += 1;
            offset += strides[axis];
            if index[axis] < shape[axis] {
                break;
            }
            offset -= strides[axis] * shape[axis];
            index[axis] = 0;
        }
    }
}

/// The size and stride of the last axis. A scalar is one element.
fn last_axis(shape: &[usize], strides: &[usize]) -> (usize, usize) {
    match (shape.last(), strides.last()) {
        (Some(&size), Some(&stride)) => (size, stride),
        _ => (1, 0),
    }
}

/// Fills `out`, of the given shape, from places of `x` that `strides` give.
fn copy_strided(out: &mut [f32], shape: &[usize], x: &[f32], strides: &[usize]) {
    let (columns, stride) = last_axis(shape, strides);
    for_each_row(shape, strides, |row, offset| {
        let out = &mut out[row * columns..][..columns];
        match stride {
            0 => out.fill(x[offset]),
            1 => out.copy_from_slice(&x[offset..][..columns]),
            _ => {
                for (y, x) in out.iter_mut().zip(x[offset..].iter().step_by(stride)) {
                    *y = *x;
                }
            }
        }
    });
}

pub fn permute(out: &mut [f32], shape: &[usize], x: &[f32], x_shape: &[usize], order: &[usize]) {
    let before = strides(x_shape);
    let moved: Vec<usize> = order.iter().map(|&axis| before[axis]).collect();
    copy_strided(out, shape, x, &moved);
}

/// Strides of the full shape for a tensor that has only the axes `keep`.
fn spread(rank: usize, x_shape: &[usize], keep: &[usize]) -> Vec<usize> {
    let mut spread = vec![0; rank];
    for (&axis, stride) in keep.iter().zip(strides(x_shape)) {
        spread[axis] = stride;
    }
    spread
}

pub fn broadcast(out: &mut [f32], shape: &[usize], x: &[f32], x_shape: &[usize], keep: &[usize]) {
    copy_strided(out, shape, x, &spread(shape.len(), x_shape, keep));
}

pub fn reduce(
    reduction: Reduction,
    out: &mut [f32],
    out_shape: &[usize],
    x: &[f32],
    x_shape: &[usize],
    axes: &[usize],
) {
    let keep = other_axes(x_shape.len(), axes);
    let strides = spread(x_shape.len(), out_shape, &keep);
    match reduction {
        Reduction::Sum => reduce_with(out, x, x_shape, &strides, 0.0, |a, b| a + b),
        Reduction::Max => {
            let largest = |a: f32, b: f32| if b > a { b } else { a };
            reduce_with(out, x, x_shape, &strides, f32::NEG_INFINITY, largest);
        }
    }
}

fn reduce_with(
    out: &mut [f32],
    x: &[f32],
    x_shape: &[usize],
    strides: &[usize],
    start: f32,
    join: impl Fn(f32, f32) -> f32,
) {
    out.fill(start);
    let (columns, stride) = last_axis(x_shape, strides);
    for_each_row(x_shape, strides, |row, offset| {
        let x = &x[row * columns..][..columns];
        if stride == 0 {
            out[offset] = x.iter().fold(out[offset], |a, &b| join(a, b));
        } else {
            for (y, &x) in out[offset..][..columns].iter_mut().zip(x) {
                *y = join(*y, x);
            }
        }
    });
}

/// The blocks before an axis, and the elements in each step of it.
fn around(shape: &[usize], axis: usize) -> (usize, usize) {
    (
        shape[..axis].iter().product(),
        shape[axis + 1..].iter().product(),
    )
}

pub fn pick(out: &mut [f32], x: &[f32], x_shape: &[usize], axis: usize, at: usize) {
    let (_, inner) = around(x_shape, axis);
    let blocks = x.chunks_exact(inner * x_shape[axis]);
    for (out, x) in out.chunks_exact_mut(inner).zip(blocks) {
        out.copy_from_slice(&x[at * inner..][..inner]);
    }
}

pub fn place(out: &mut [f32], shape: &[usize], x: &[f32], axis: usize, at: usize) {
    out.fill(0.0);
    let (_, inner) = around(shape, axis);
    let blocks = out.chunks_exact_mut(inner * shape[axis]);
    for (out, x) in blocks.zip(x.chunks_exact(inner)) {
        out[at * inner..][..inner].copy_from_slice(x);
    }
}

fn dot(a: impl Iterator<Item = f32>, b: &[f32]) -> f32 {
    a.zip(b).map(|(a, b)| a * b).sum()
}

/// One product of matrices for each index of the leading axes. `rows`,
/// `inner` and `columns` are the sizes after any transposition.
#[derive(Clone, Copy)]
pub struct Product {
    pub rows: usize,
    pub inner: usize,
    pub columns: usize,
    pub left_transposed: bool,
    pub right_transposed: bool,
}

impl Product {
    pub fn run(self, out: &mut [f32], a: &[f32], b: &[f32]) {
        let batches = out
            .chunks_exact_mut(self.rows * self.columns)
            .zip(a.chunks_exact(self.rows * self.inner))
            .zip(b.chunks_exact(self.inner * self.columns));
        for ((out, a), b) in batches {
            self.one(out, a, b);
        }
    }

    fn one(self, out: &mut [f32], a: &[f32], b: &[f32]) {
        for (row, out) in out.chunks_exact_mut(self.columns).enumerate() {
            let (start, step) = if self.left_transposed {
                (row, self.rows)
            } else {
                (row * self.inner, 1)
            };
            let a = a[start..].iter().step_by(step).take(self.inner).copied();
            if self.right_transposed {
                for (y, b) in out.iter_mut().zip(b.chunks_exact(self.inner)) {
                    *y = dot(a.clone(), b);
                }
            } else {
                out.fill(0.0);
                for (factor, b) in a.zip(b.chunks_exact(self.columns)) {
                    for (y, x) in out.iter_mut().zip(b) {
                        *y += factor * x;
                    }
                }
            }
        }
    }
}

/// The row of a table that `position` names.
fn table_row(position: f32, rows: usize) -> Result<usize, f32> {
    if position >= 0.0 && position < rows as f32 && position.fract() == 0.0 {
        Ok(position as usize)
    } else {
        Err(position)
    }
}

/// Copies rows of a table. The error is the first bad position.
pub fn gather(out: &mut [f32], table: &[f32], rows: usize, positions: &[f32]) -> Result<(), f32> {
    let width = table.len() / rows;
    for (out, &position) in out.chunks_exact_mut(width).zip(positions) {
        let row = table_row(position, rows)?;
        out.copy_from_slice(&table[row * width..][..width]);
    }
    Ok(())
}

/// Adds rows to a table of zeros. The error is the first bad position.
pub fn scatter(out: &mut [f32], rows: usize, positions: &[f32], values: &[f32]) -> Result<(), f32> {
    out.fill(0.0);
    let width = out.len() / rows;
    for (values, &position) in values.chunks_exact(width).zip(positions) {
        let row = table_row(position, rows)?;
        for (y, x) in out[row * width..][..width].iter_mut().zip(values) {
            *y += x;
        }
    }
    Ok(())
}

pub fn softmax(out: &mut [f32], x: &[f32], columns: usize, log: bool) {
    for (out, x) in out.chunks_exact_mut(columns).zip(x.chunks_exact(columns)) {
        let largest = x.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
        let mut sum = 0.0;
        for (y, x) in out.iter_mut().zip(x) {
            let shifted = x - largest;
            let power = Unary::Exp.apply(shifted);
            sum += power;
            *y = if log { shifted } else { power };
        }
        if log {
            let sum = Unary::Log.apply(sum);
            out.iter_mut().for_each(|y| *y -= sum);
        } else {
            out.iter_mut().for_each(|y| *y /= sum);
        }
    }
}

/// The shapes of a convolution: images, filters, and the result's rows and columns.
#[derive(Clone, Copy)]
pub struct Convolution {
    pub window: Window,
    pub images: [usize; 4],
    pub filters: [usize; 4],
    pub places: [usize; 2],
}

impl Convolution {
    /// Calls `visit` for each run of elements that are multiplied: the offsets of
    /// the first in the images and in the filters, the length, and the element
    /// of the result.
    fn for_each_run(&self, mut visit: impl FnMut(usize, usize, usize, usize)) {
        let [batch, channels, height, width] = self.images;
        let [out, _, tall, wide] = self.filters;
        let [rows, columns] = self.places;
        let Window { stride, pad } = self.window;
        let mut result = 0;
        for image in 0..batch {
            for filter in 0..out {
                for row in 0..rows {
                    for column in 0..columns {
                        // The part of the filter that is over the image.
                        let first = pad.saturating_sub(column * stride);
                        let last = wide.min((width + pad).saturating_sub(column * stride));
                        for channel in 0..channels {
                            for u in 0..tall {
                                let y = row * stride + u;
                                if y < pad || y >= height + pad || first >= last {
                                    continue;
                                }
                                let line = (image * channels + channel) * height + y - pad;
                                let x = line * width + column * stride + first - pad;
                                let f = ((filter * channels + channel) * tall + u) * wide + first;
                                visit(x, f, last - first, result);
                            }
                        }
                        result += 1;
                    }
                }
            }
        }
    }

    pub fn result(&self, out: &mut [f32], images: &[f32], filters: &[f32]) {
        out.fill(0.0);
        self.for_each_run(|x, f, length, y| {
            out[y] += dot(
                images[x..][..length].iter().copied(),
                &filters[f..][..length],
            );
        });
    }

    pub fn images_gradient(&self, out: &mut [f32], gradient: &[f32], filters: &[f32]) {
        out.fill(0.0);
        self.for_each_run(|x, f, length, y| {
            for (out, filter) in out[x..][..length].iter_mut().zip(&filters[f..][..length]) {
                *out += gradient[y] * filter;
            }
        });
    }

    pub fn filters_gradient(&self, out: &mut [f32], images: &[f32], gradient: &[f32]) {
        out.fill(0.0);
        self.for_each_run(|x, f, length, y| {
            for (out, image) in out[f..][..length].iter_mut().zip(&images[x..][..length]) {
                *out += gradient[y] * image;
            }
        });
    }
}

/// The memory of a fused program: a block of values for each step and each
/// constant.
#[derive(Default)]
pub struct Registers {
    steps: Vec<[f32; BLOCK]>,
    constants: Vec<[f32; BLOCK]>,
}

impl Registers {
    /// Runs steps on each element of tensors of `size` elements, which start
    /// at `inputs` in the arena. The result goes to `out` and may be in the
    /// place of an input.
    pub fn run(
        &mut self,
        arena: &mut [f32],
        steps: &[Step],
        inputs: &[usize],
        out: usize,
        size: usize,
    ) {
        self.steps.resize(steps.len(), [0.0; BLOCK]);
        self.constants.clear();
        for operand in steps.iter().flat_map(Step::operands) {
            if let Operand::Constant(value) = operand {
                self.constants.push([value; BLOCK]);
            }
        }
        for start in (0..size).step_by(BLOCK) {
            let length = BLOCK.min(size - start);
            // The constants are in the order in which the steps name them.
            let mut constants = self.constants.iter();
            for (i, step) in steps.iter().enumerate() {
                let (before, rest) = self.steps.split_at_mut(i);
                let mut read = |operand| match operand {
                    Operand::Input(input) => &arena[inputs[input] + start..][..length],
                    Operand::Step(step) => &before[step][..length],
                    Operand::Constant(_) => &constants.next().expect("each has a block")[..length],
                };
                let target = &mut rest[0][..length];
                match *step {
                    Step::Unary(operation, x) => {
                        let x = read(x);
                        with_unary!(operation, f => {
                            for (y, &x) in target.iter_mut().zip(x) {
                                *y = f(x);
                            }
                        });
                    }
                    Step::Binary(operation, a, b) => {
                        let (a, b) = (read(a), read(b));
                        with_binary!(operation, f => {
                            for ((y, &a), &b) in target.iter_mut().zip(a).zip(b) {
                                *y = f(a, b);
                            }
                        });
                    }
                }
            }
            let result = &self.steps[steps.len() - 1];
            arena[out + start..][..length].copy_from_slice(&result[..length]);
        }
    }
}
