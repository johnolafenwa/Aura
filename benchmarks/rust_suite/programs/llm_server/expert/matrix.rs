//! Numbers in memory for the kernels: rows on cache lines, and matrices that are
//! cut into panels of 32 outputs.

use std::ops::{Deref, DerefMut};

use crate::simd::Simd;

/// Outputs of one panel.
const PANEL: usize = 32;

/// Rounds up to whole vectors.
pub const fn padded(size: usize) -> usize {
    size.next_multiple_of(16)
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Line([f32; 16]);

/// Numbers that start on a cache line. The length is rounded up to whole lines.
#[derive(Clone, Default)]
pub struct Numbers(Vec<Line>);

impl Numbers {
    pub fn zeros(size: usize) -> Self {
        Self(vec![Line([0.0; 16]); size.div_ceil(16)])
    }

    /// Makes room for at least this many. What is in it stays or is zero.
    pub fn reserve(&mut self, size: usize) {
        if self.0.len() < size.div_ceil(16) {
            self.0.resize(size.div_ceil(16), Line([0.0; 16]));
        }
    }
}

impl Deref for Numbers {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        // SAFETY: a line is sixteen numbers without gaps.
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), self.0.len() * 16) }
    }
}

impl DerefMut for Numbers {
    fn deref_mut(&mut self) -> &mut [f32] {
        // SAFETY: as above, and any bits are good numbers.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), self.0.len() * 16) }
    }
}

/// A matrix of the weight file. Each output is a row.
pub struct Table {
    pub width: usize,
    pub numbers: Vec<f32>,
}

/// Where the outputs or inputs of a packed matrix come from. `None` is a gap of zeros.
pub type Order = Vec<Option<usize>>;

/// The order of the file, with zeros up to a whole vector.
pub fn in_order(size: usize) -> Order {
    let mut order: Order = (0..size).map(Some).collect();
    order.resize(padded(size), None);
    order
}

/// A matrix in panels. A panel has 32 numbers for each input, one for each output.
pub struct Packed {
    pub inputs: usize,
    pub outputs: usize,
    numbers: Numbers,
}

impl Packed {
    /// Puts tables on top of each other. Each has its rows in some order, and
    /// all have their columns in the same one.
    pub fn new(parts: &[(&Table, Order, f32)], columns: &Order) -> Self {
        let outputs: usize = parts.iter().map(|(_, order, _)| order.len()).sum();
        let inputs = columns.len();
        let mut numbers = Numbers::zeros(outputs.next_multiple_of(PANEL) * inputs);
        let rows = parts
            .iter()
            .flat_map(|(table, order, scale)| order.iter().map(move |row| (table, row, scale)));
        for (output, (table, row, scale)) in rows.enumerate() {
            let Some(row) = row else { continue };
            let row = &table.numbers[row * table.width..][..table.width];
            let start = output / PANEL * PANEL * inputs + output % PANEL;
            for (input, column) in columns.iter().enumerate() {
                if let Some(column) = column {
                    numbers[start + input * PANEL] = row[*column] * scale;
                }
            }
        }
        Self {
            inputs,
            outputs,
            numbers,
        }
    }

    /// The width of a row of products, which is a whole number of panels.
    pub fn stride(&self) -> usize {
        self.outputs.next_multiple_of(PANEL)
    }

    /// Multiplies `rows` rows of `x`, which are `x_stride` apart. The products are
    /// `stride` apart.
    ///
    /// # Safety
    /// The processor must have the instructions of `S`.
    #[inline(always)]
    pub unsafe fn multiply<S: Simd>(
        &self,
        x: &[f32],
        x_stride: usize,
        rows: usize,
        out: &mut [f32],
    ) {
        if rows == 0 {
            return;
        }
        assert!(x_stride >= self.inputs && x.len() >= (rows - 1) * x_stride + self.inputs);
        assert!(out.len() >= rows * self.stride());
        for panel in 0..self.stride() / PANEL {
            let numbers = self.numbers.as_ptr().add(panel * PANEL * self.inputs);
            let mut row = 0;
            while row < rows {
                let x = x.as_ptr().add(row * x_stride);
                let out = out.as_mut_ptr().add(row * self.stride() + panel * PANEL);
                let count = (rows - row).min(S::ROWS);
                macro_rules! kernels {
                    ($($n:literal)*) => {
                        match count {
                            $($n if $n <= S::ROWS =>
                                kernel::<S, $n>(numbers, self.inputs, x, x_stride, out, self.stride()),)*
                            _ => unreachable!("there are at most ROWS"),
                        }
                    };
                }
                kernels!(1 2 3 4 5 6 7 8 9 10 11 12);
                row += count;
            }
        }
    }
}

/// One panel for `N` rows.
#[inline(always)]
unsafe fn kernel<S: Simd, const N: usize>(
    panel: *const f32,
    inputs: usize,
    x: *const f32,
    x_stride: usize,
    out: *mut f32,
    out_stride: usize,
) {
    let mut sums = [[S::splat(0.0); 2]; N];
    for input in 0..inputs {
        let left = S::load(panel.add(input * PANEL));
        let right = S::load(panel.add(input * PANEL + 16));
        let mut row = 0;
        while row < N {
            let x = S::splat(*x.add(row * x_stride + input));
            sums[row][0] = x.mul_add(left, sums[row][0]);
            sums[row][1] = x.mul_add(right, sums[row][1]);
            row += 1;
        }
    }
    for (row, sums) in sums.iter().enumerate() {
        sums[0].store(out.add(row * out_stride));
        sums[1].store(out.add(row * out_stride + 16));
    }
}
