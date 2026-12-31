//! The arithmetic of the model on rows that lie one after the other. Every function is written
//! once over `Simd` and picks the fastest version for the processor.

use crate::config::Activation;
use crate::random::{power, FACTOR};
use crate::simd::{kernels, Simd};

/// A matrix that is read number by number: the distances between rows and between columns.
#[derive(Clone, Copy)]
pub struct Side<'a> {
    pub data: &'a [f32],
    pub row: usize,
    pub column: usize,
}

/// Rows that are read or written as vectors, and the distance between them.
#[derive(Clone, Copy)]
pub struct Rows<'a> {
    pub data: &'a [f32],
    pub row: usize,
}

/// What a product is added to.
#[derive(Clone, Copy)]
pub enum Base<'a> {
    Zero,
    /// This row in each row.
    Row(&'a [f32]),
    /// What stands there already.
    Old,
}

/// The size of a product: `rows x depth` times `depth x columns`.
#[derive(Clone, Copy)]
pub struct Size {
    pub rows: usize,
    pub depth: usize,
    pub columns: usize,
}

/// How many rows of a triangle are worked on together.
pub const BLOCK: usize = 8;

kernels! {
    /// `out = base + a b`, where the rows of `out` are `row` numbers apart.
    pub fn product(size: Size, a: Side, b: Rows, base: Base, out: &mut [f32], row: usize) = product_with;

    /// Gives rows a mean of 0 and a variance of 1, and then the learned scale and offset.
    /// `inverse` gets what each row was multiplied by.
    pub fn normalize(x: &[f32], scale: &[f32], offset: &[f32], normal: &mut [f32], inverse: &mut [f32], out: &mut [f32]) = normalize_with;

    /// Adds the slopes of `normalize` to those of its scale, its offset and its input.
    pub fn normalize_back(slope: &[f32], normal: &[f32], inverse: &[f32], scale: &[f32], scale_slope: &mut [f32], offset_slope: &mut [f32], x_slope: &mut [f32]) = normalize_back_with;

    /// Applies the activation, and gives its slope at each number.
    pub fn activate(kind: Activation, x: &mut [f32], slope: &mut [f32]) = activate_with;

    /// `x *= y`
    pub fn multiply(x: &mut [f32], y: &[f32]) = multiply_with;

    /// `x += y`
    pub fn add(x: &mut [f32], y: &[f32]) = add_with;

    /// `x += y * z`
    pub fn add_product(x: &mut [f32], y: &[f32], z: &[f32]) = add_product_with;

    /// `out = x * y`
    pub fn multiply_to(x: &[f32], y: &[f32], out: &mut [f32]) = multiply_to_with;

    /// Adds all rows to one.
    pub fn add_rows(rows: &[f32], into: &mut [f32]) = add_rows_with;

    /// Turns the lower triangle of a square of scores into shares, row by row. In each block of
    /// rows the columns that the block can see beside the triangle become 0.
    pub fn shares(scores: &mut [f32], size: usize, scale: f32) = shares_with;

    /// Turns scores into shares that add up to 1.
    pub fn share(scores: &mut [f32], scale: f32) = share_with;

    /// Turns the slopes of shares into those of the scores before `shares`.
    pub fn shares_back(slope: &mut [f32], shares: &[f32], size: usize, scale: f32) = shares_back_with;

    /// The sum of the losses of rows of scores, which become their slopes times `factor`.
    pub fn losses(scores: &mut [f32], width: usize, targets: &[u16], factor: f32) -> f64 = losses_with;

    /// Weights for dropout, made from the numbers that follow a state of the generator.
    pub fn dropout(state: u64, limit: u32, kept: f32, out: &mut [f32]) = dropout_with;

    /// The transpose of `columns` columns of rows that are `from_row` numbers apart.
    pub fn turn(from: &[f32], from_row: usize, columns: usize, to: &mut [f32]) = turn_with;

    /// The sum of the squares in float64.
    pub fn squares(x: &[f32]) -> f64 = squares_with;

    /// One step of AdamW. Returns whether all weights and second moments are finite.
    pub fn adam(rule: &Rule, weights: &mut [f32], first: &mut [f32], second: &mut [f32], slope: &[f32]) -> bool = adam_with;
}

/// The numbers of one AdamW step.
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    /// Multiplies the gradients, which clips them.
    pub clip: f32,
    pub beta1: f32,
    pub beta2: f32,
    pub rest1: f32,
    pub rest2: f32,
    /// What is left of a weight after its decay.
    pub kept: f32,
    /// The rate over what the first moments have grown to.
    pub rate: f32,
    /// One over the root of what the second moments have grown to.
    pub spread: f32,
    pub epsilon: f32,
}

#[inline(always)]
unsafe fn product_with<S: Simd>(
    size: Size,
    a: Side,
    b: Rows,
    base: Base,
    out: &mut [f32],
    row: usize,
) {
    let Size {
        rows,
        depth,
        columns,
    } = size;
    if rows == 0 || depth == 0 || columns == 0 {
        return;
    }
    assert!((rows - 1) * a.row + (depth - 1) * a.column < a.data.len());
    assert!((depth - 1) * b.row + columns <= b.data.len());
    assert!((rows - 1) * row + columns <= out.len());
    if let Base::Row(numbers) = base {
        assert!(columns <= numbers.len());
    }
    let mut column = 0;
    while column < columns {
        let left = columns - column;
        let count = left.min(3 * S::WIDTH);
        let mut at = 0;
        while at < rows {
            // AVX2 has registers for four rows of three vectors, and AVX-512 for eight.
            let most = if S::WIDTH == 16 { 8 } else { 4 };
            let taken = most.min(rows - at);
            let taken = if taken >= 8 {
                8
            } else if taken >= 4 {
                4
            } else {
                1
            };
            let tile = Tile {
                depth,
                count,
                a: a.data.as_ptr().add(at * a.row),
                a_row: a.row,
                a_column: a.column,
                b: b.data.as_ptr().add(column),
                b_row: b.row,
                out: out.as_mut_ptr().add(at * row + column),
                row,
                base: match base {
                    Base::Zero => std::ptr::null(),
                    Base::Row(numbers) => numbers.as_ptr().add(column),
                    Base::Old => out.as_ptr().add(at * row + column),
                },
                base_row: if matches!(base, Base::Old) { row } else { 0 },
            };
            match (taken, count.div_ceil(S::WIDTH)) {
                (8, 3) => tile.run::<S, 8, 3>(),
                (8, 2) => tile.run::<S, 8, 2>(),
                (8, _) => tile.run::<S, 8, 1>(),
                (4, 3) => tile.run::<S, 4, 3>(),
                (4, 2) => tile.run::<S, 4, 2>(),
                (4, _) => tile.run::<S, 4, 1>(),
                (_, 3) => tile.run::<S, 1, 3>(),
                (_, 2) => tile.run::<S, 1, 2>(),
                _ => tile.run::<S, 1, 1>(),
            }
            at += taken;
        }
        column += count;
    }
}

/// A part of a product whose results fit in the registers.
struct Tile {
    depth: usize,
    /// How many columns there are.
    count: usize,
    a: *const f32,
    a_row: usize,
    a_column: usize,
    b: *const f32,
    b_row: usize,
    out: *mut f32,
    row: usize,
    base: *const f32,
    base_row: usize,
}

impl Tile {
    #[inline(always)]
    unsafe fn run<S: Simd, const ROWS: usize, const VECTORS: usize>(&self) {
        if self.count == VECTORS * S::WIDTH {
            self.fill::<S, ROWS, VECTORS, false>();
        } else {
            self.fill::<S, ROWS, VECTORS, true>();
        }
    }

    #[inline(always)]
    unsafe fn fill<S: Simd, const ROWS: usize, const VECTORS: usize, const PART: bool>(&self) {
        let last = self.count - (VECTORS - 1) * S::WIDTH;
        let is_part = |v: usize| PART && v == VECTORS - 1;
        let load = |from: *const f32, v: usize| {
            let from = from.add(v * S::WIDTH);
            if is_part(v) {
                S::load_part(from, last)
            } else {
                S::load(from)
            }
        };
        let mut sums = [[S::splat(0.0); VECTORS]; ROWS];
        let (mut a, mut b) = (self.a, self.b);
        for _ in 0..self.depth {
            let mut line = [S::splat(0.0); VECTORS];
            for v in 0..VECTORS {
                line[v] = load(b, v);
            }
            for r in 0..ROWS {
                let x = S::splat(*a.add(r * self.a_row));
                for v in 0..VECTORS {
                    sums[r][v] = x.mul_add(line[v], sums[r][v]);
                }
            }
            a = a.wrapping_add(self.a_column);
            b = b.wrapping_add(self.b_row);
        }
        for r in 0..ROWS {
            for v in 0..VECTORS {
                let mut sum = sums[r][v];
                if !self.base.is_null() {
                    sum = sum.add(load(self.base.add(r * self.base_row), v));
                }
                let to = self.out.add(r * self.row + v * S::WIDTH);
                if is_part(v) {
                    sum.store_part(to, last);
                } else {
                    sum.store(to);
                }
            }
        }
    }
}

#[inline(always)]
unsafe fn normalize_with<S: Simd>(
    x: &[f32],
    scale: &[f32],
    offset: &[f32],
    normal: &mut [f32],
    inverse: &mut [f32],
    out: &mut [f32],
) {
    let width = scale.len();
    assert!(offset.len() == width && x.len() == normal.len() && x.len() == out.len());
    assert!(x.len() == inverse.len() * width);
    let part = 1.0 / width as f32;
    for (row, inverse) in inverse.iter_mut().enumerate() {
        let x = x.as_ptr().add(row * width);
        let normal = normal.as_mut_ptr().add(row * width);
        let out = out.as_mut_ptr().add(row * width);
        let mut sum = S::splat(0.0);
        for i in (0..width).step_by(S::WIDTH) {
            sum = sum.add(S::load_some(x.add(i), width - i));
        }
        let mean = S::splat(sum.sum() * part);
        let mut squares = S::splat(0.0);
        for i in (0..width).step_by(S::WIDTH) {
            let d = S::load_some(x.add(i), width - i).sub(mean).some(width - i);
            d.store_some(normal.add(i), width - i);
            squares = d.mul_add(d, squares);
        }
        *inverse = 1.0 / (squares.sum() * part + 0.00001).sqrt();
        let factor = S::splat(*inverse);
        for i in (0..width).step_by(S::WIDTH) {
            let n = S::load_some(normal.add(i), width - i).mul(factor);
            n.store_some(normal.add(i), width - i);
            let scale = S::load_some(scale.as_ptr().add(i), width - i);
            let offset = S::load_some(offset.as_ptr().add(i), width - i);
            n.mul_add(scale, offset).store_some(out.add(i), width - i);
        }
    }
}

#[inline(always)]
unsafe fn normalize_back_with<S: Simd>(
    slope: &[f32],
    normal: &[f32],
    inverse: &[f32],
    scale: &[f32],
    scale_slope: &mut [f32],
    offset_slope: &mut [f32],
    x_slope: &mut [f32],
) {
    let width = scale.len();
    assert!(scale_slope.len() == width && offset_slope.len() == width);
    assert!(slope.len() == normal.len() && slope.len() == x_slope.len());
    assert!(slope.len() == inverse.len() * width);
    let part = 1.0 / width as f32;
    for (row, &inverse) in inverse.iter().enumerate() {
        let slope = slope.as_ptr().add(row * width);
        let normal = normal.as_ptr().add(row * width);
        let x_slope = x_slope.as_mut_ptr().add(row * width);
        let (mut sum, mut along) = (S::splat(0.0), S::splat(0.0));
        for i in (0..width).step_by(S::WIDTH) {
            let left = width - i;
            let s = S::load_some(slope.add(i), left);
            let n = S::load_some(normal.add(i), left);
            let old = S::load_some(scale_slope.as_ptr().add(i), left);
            s.mul_add(n, old)
                .store_some(scale_slope.as_mut_ptr().add(i), left);
            let old = S::load_some(offset_slope.as_ptr().add(i), left);
            s.add(old)
                .store_some(offset_slope.as_mut_ptr().add(i), left);
            let s = s.mul(S::load_some(scale.as_ptr().add(i), left));
            sum = sum.add(s);
            along = s.mul_add(n, along);
        }
        let mean = S::splat(sum.sum() * part);
        let along = S::splat(-along.sum() * part);
        let factor = S::splat(inverse);
        for i in (0..width).step_by(S::WIDTH) {
            let left = width - i;
            let s = S::load_some(slope.add(i), left).mul(S::load_some(scale.as_ptr().add(i), left));
            let s = S::load_some(normal.add(i), left).mul_add(along, s.sub(mean));
            let old = S::load_some(x_slope.add(i), left);
            s.mul_add(factor, old).store_some(x_slope.add(i), left);
        }
    }
}

#[inline(always)]
unsafe fn activate_with<S: Simd>(kind: Activation, x: &mut [f32], slope: &mut [f32]) {
    assert!(x.len() == slope.len());
    let (x, count, slope) = (x.as_mut_ptr(), x.len(), slope.as_mut_ptr());
    let one = S::splat(1.0);
    for i in (0..count).step_by(S::WIDTH) {
        let left = count - i;
        let number = S::load_some(x.add(i), left);
        let (value, steep) = match kind {
            Activation::Relu => {
                let steep = number.is_positive();
                // NaN stays, as it is the second one.
                (S::splat(0.0).max(number), steep)
            }
            Activation::Silu => {
                let open = one.div(S::splat(0.0).sub(number).exp().add(one));
                // The limits keep a huge number from bringing back what `open` has lost.
                let low = S::splat(-88.0).max(number);
                let steep = open.mul(one.sub(open)).mul(S::splat(88.0).min(low));
                (low.mul(open), open.add(steep))
            }
            Activation::Gelu => {
                // (1 + tanh(y)) / 2 is 1 / (1 + e^-2y). Beyond 8 it is 0 or 1, and the limit
                // keeps the cube finite.
                const TWICE: f32 = -1.595_769;
                let near = S::splat(-9.0).max(S::splat(9.0).min(number));
                let square = near.mul(near);
                let inner = square.mul_add(S::splat(0.044715), one).mul(near);
                let open = one.div(inner.mul(S::splat(TWICE)).exp().add(one));
                let growth = square.mul_add(S::splat(0.134145 * -TWICE), S::splat(-TWICE));
                let steep = open.mul(one.sub(open)).mul(near).mul(growth);
                (S::splat(-9.0).max(number).mul(open), open.add(steep))
            }
        };
        value.store_some(x.add(i), left);
        steep.store_some(slope.add(i), left);
    }
}

#[inline(always)]
unsafe fn multiply_with<S: Simd>(x: &mut [f32], y: &[f32]) {
    assert!(x.len() == y.len());
    for i in (0..y.len()).step_by(S::WIDTH) {
        let left = y.len() - i;
        let product =
            S::load_some(x.as_ptr().add(i), left).mul(S::load_some(y.as_ptr().add(i), left));
        product.store_some(x.as_mut_ptr().add(i), left);
    }
}

#[inline(always)]
unsafe fn multiply_to_with<S: Simd>(x: &[f32], y: &[f32], out: &mut [f32]) {
    assert!(x.len() == y.len() && x.len() == out.len());
    for i in (0..x.len()).step_by(S::WIDTH) {
        let left = x.len() - i;
        let product =
            S::load_some(x.as_ptr().add(i), left).mul(S::load_some(y.as_ptr().add(i), left));
        product.store_some(out.as_mut_ptr().add(i), left);
    }
}

#[inline(always)]
unsafe fn add_with<S: Simd>(x: &mut [f32], y: &[f32]) {
    assert!(x.len() == y.len());
    for i in (0..y.len()).step_by(S::WIDTH) {
        let left = y.len() - i;
        let sum = S::load_some(x.as_ptr().add(i), left).add(S::load_some(y.as_ptr().add(i), left));
        sum.store_some(x.as_mut_ptr().add(i), left);
    }
}

#[inline(always)]
unsafe fn add_product_with<S: Simd>(x: &mut [f32], y: &[f32], z: &[f32]) {
    assert!(x.len() == y.len() && x.len() == z.len());
    for i in (0..y.len()).step_by(S::WIDTH) {
        let left = y.len() - i;
        let (y, z) = (
            S::load_some(y.as_ptr().add(i), left),
            S::load_some(z.as_ptr().add(i), left),
        );
        let sum = y.mul_add(z, S::load_some(x.as_ptr().add(i), left));
        sum.store_some(x.as_mut_ptr().add(i), left);
    }
}

#[inline(always)]
unsafe fn add_rows_with<S: Simd>(rows: &[f32], into: &mut [f32]) {
    let width = into.len();
    assert!(rows.len().is_multiple_of(width));
    for i in (0..width).step_by(S::WIDTH) {
        let left = width - i;
        let mut sum = S::load_some(into.as_ptr().add(i), left);
        for row in (0..rows.len()).step_by(width) {
            sum = sum.add(S::load_some(rows.as_ptr().add(row + i), left));
        }
        sum.store_some(into.as_mut_ptr().add(i), left);
    }
}

#[inline(always)]
unsafe fn shares_with<S: Simd>(scores: &mut [f32], size: usize, scale: f32) {
    assert!(scores.len() == size * size);
    for (place, row) in scores.chunks_exact_mut(size).enumerate() {
        let count = place + 1;
        let end = size.min(place / BLOCK * BLOCK + BLOCK);
        fill_shares::<S>(row, count, scale);
        if count.next_multiple_of(S::WIDTH) < end {
            row[count..end].fill(0.0);
        }
    }
}

#[inline(always)]
unsafe fn share_with<S: Simd>(scores: &mut [f32], scale: f32) {
    let count = scores.len();
    fill_shares::<S>(scores, count, scale);
}

#[inline(always)]
unsafe fn highest_with<S: Simd>(row: *const f32, count: usize) -> f32 {
    let lowest = S::splat(f32::NEG_INFINITY);
    let mut highest = lowest;
    for i in (0..count).step_by(S::WIDTH) {
        highest = highest.max(S::load_or(row.add(i), S::WIDTH.min(count - i), lowest));
    }
    highest.highest()
}

/// Turns the first `count` numbers of a row into shares, and those after them in the last
/// vector into 0.
#[inline(always)]
unsafe fn fill_shares<S: Simd>(row: &mut [f32], count: usize, scale: f32) {
    assert!(count <= row.len());
    let (row, room) = (row.as_mut_ptr(), row.len());
    let scale = S::splat(scale);
    let highest = S::splat(highest_with::<S>(row, count));
    let mut sum = S::splat(0.0);
    for i in (0..count).step_by(S::WIDTH) {
        let share = S::load_some(row.add(i), room - i)
            .sub(highest)
            .mul(scale)
            .exp()
            .some(count - i);
        share.store_some(row.add(i), room - i);
        sum = sum.add(share);
    }
    let factor = S::splat(1.0 / sum.sum());
    for i in (0..count).step_by(S::WIDTH) {
        S::load_some(row.add(i), room - i)
            .mul(factor)
            .store_some(row.add(i), room - i);
    }
}

#[inline(always)]
unsafe fn shares_back_with<S: Simd>(slope: &mut [f32], shares: &[f32], size: usize, scale: f32) {
    assert!(slope.len() == size * size && shares.len() == size * size);
    let scale = S::splat(scale);
    for (place, (slope, shares)) in slope
        .chunks_exact_mut(size)
        .zip(shares.chunks_exact(size))
        .enumerate()
    {
        // Beyond the triangle the shares of a block are 0, and so are the products with them.
        let end = size.min(place / BLOCK * BLOCK + BLOCK);
        let (slope, shares) = (slope.as_mut_ptr(), shares.as_ptr());
        let mut mean = S::splat(0.0);
        for i in (0..end).step_by(S::WIDTH) {
            let share = S::load_some(shares.add(i), end - i);
            mean = share.mul_add(S::load_some(slope.add(i), end - i), mean);
        }
        let mean = S::splat(mean.sum());
        for i in (0..end).step_by(S::WIDTH) {
            let share = S::load_some(shares.add(i), end - i).mul(scale);
            let change = S::load_some(slope.add(i), end - i).sub(mean).mul(share);
            change.store_some(slope.add(i), end - i);
        }
    }
}

#[inline(always)]
unsafe fn losses_with<S: Simd>(
    scores: &mut [f32],
    width: usize,
    targets: &[u16],
    factor: f32,
) -> f64 {
    assert!(scores.len() == targets.len() * width);
    let mut losses = 0.0;
    for (row, &target) in scores.chunks_exact_mut(width).zip(targets) {
        let highest = highest_with::<S>(row.as_ptr(), width);
        let below = f64::from(highest - row[usize::from(target)]);
        let numbers = row.as_mut_ptr();
        let mut sum = S::splat(0.0);
        for i in (0..width).step_by(S::WIDTH) {
            let share = S::load_some(numbers.add(i), width - i)
                .sub(S::splat(highest))
                .exp();
            let share = share.some(width - i);
            share.store_some(numbers.add(i), width - i);
            sum = sum.add(share);
        }
        let sum = sum.sum();
        losses += f64::from(sum).ln() + below;
        let share = S::splat(factor / sum);
        for i in (0..width).step_by(S::WIDTH) {
            let slope = S::load_some(numbers.add(i), width - i).mul(share);
            slope.store_some(numbers.add(i), width - i);
        }
        row[usize::from(target)] -= factor;
    }
    losses
}

#[inline(always)]
unsafe fn dropout_with<S: Simd>(state: u64, limit: u32, kept: f32, out: &mut [f32]) {
    // Each lane goes on by as many steps as there are lanes.
    let mut first = [0u32; 16];
    let mut next = state;
    for lane in &mut first[..S::WIDTH] {
        next = next * FACTOR % crate::random::MODULUS;
        *lane = next as u32;
    }
    let factor = power(S::WIDTH as u64) as u32;
    let kept = S::splat(kept);
    let mut states = S::states(first.as_ptr());
    for i in (0..out.len()).step_by(S::WIDTH) {
        S::weights(states, limit, kept).store_some(out.as_mut_ptr().add(i), out.len() - i);
        states = S::advance(states, factor);
    }
}

#[inline(always)]
unsafe fn turn_with<S: Simd>(from: &[f32], from_row: usize, columns: usize, to: &mut [f32]) {
    let rows = to.len() / columns;
    assert!(
        to.len() == rows * columns && (rows == 0 || (rows - 1) * from_row + columns <= from.len())
    );
    let (from, to) = (from.as_ptr(), to.as_mut_ptr());
    let (whole_rows, whole_columns) = (rows / S::WIDTH * S::WIDTH, columns / S::WIDTH * S::WIDTH);
    for row in (0..whole_rows).step_by(S::WIDTH) {
        for column in (0..whole_columns).step_by(S::WIDTH) {
            S::turn(
                from.add(row * from_row + column),
                from_row,
                to.add(column * rows + row),
                rows,
            );
        }
    }
    for row in 0..rows {
        let start = if row < whole_rows { whole_columns } else { 0 };
        for column in start..columns {
            *to.add(column * rows + row) = *from.add(row * from_row + column);
        }
    }
}

#[inline(always)]
unsafe fn squares_with<S: Simd>(x: &[f32]) -> f64 {
    let mut sums = [0.0f64; 16];
    let chunks = x.chunks_exact(16);
    let rest: f64 = chunks
        .remainder()
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum();
    for chunk in chunks {
        for (sum, &x) in sums.iter_mut().zip(chunk) {
            *sum += f64::from(x) * f64::from(x);
        }
    }
    sums.iter().sum::<f64>() + rest
}

#[inline(always)]
unsafe fn adam_with<S: Simd>(
    rule: &Rule,
    weights: &mut [f32],
    first: &mut [f32],
    second: &mut [f32],
    slope: &[f32],
) -> bool {
    let count = weights.len();
    assert!(first.len() == count && second.len() == count && slope.len() == count);
    let [clip, beta1, beta2, rest1, rest2] =
        [rule.clip, rule.beta1, rule.beta2, rule.rest1, rule.rest2].map(|x| S::splat(x));
    let [kept, rate, spread, epsilon] =
        [rule.kept, rule.rate, rule.spread, rule.epsilon].map(|x| S::splat(x));
    let mut nothing = S::splat(0.0);
    for i in (0..count).step_by(S::WIDTH) {
        let left = count - i;
        let g = S::load_some(slope.as_ptr().add(i), left).mul(clip);
        let m = S::load_some(first.as_ptr().add(i), left).mul(beta1);
        let m = g.mul_add(rest1, m);
        let v = S::load_some(second.as_ptr().add(i), left).mul(beta2);
        let v = g.mul(g).mul_add(rest2, v);
        let change = m.mul(rate).div(v.sqrt().mul_add(spread, epsilon));
        let w = S::load_some(weights.as_ptr().add(i), left)
            .mul(kept)
            .sub(change);
        m.store_some(first.as_mut_ptr().add(i), left);
        v.store_some(second.as_mut_ptr().add(i), left);
        w.store_some(weights.as_mut_ptr().add(i), left);
        // The difference of a number that is not finite with itself is NaN.
        nothing = nothing.add(w.sub(w)).add(v.sub(v));
    }
    nothing.sum() == 0.0
}
