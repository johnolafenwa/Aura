//! The loops that compute tensors, compiled for AVX-512, for AVX2 and for
//! plain x86-64, and chosen at run time.
//!
//! Every tensor starts at a multiple of 16 elements and owns the rest of its
//! last 16, so work on each element goes over whole lanes.

// Loops over lanes and rows read best with an index.
#![allow(clippy::needless_range_loop)]

use multiversion::multiversion;
use multiversion::target::{match_target, target_cfg_f};

use crate::elements::{Binary, Unary};

pub const LANES: usize = 16;
pub type Lanes = [f32; LANES];

/// The lanes that a fused program handles at a time.
pub const BLOCK: usize = 16;

#[inline(always)]
fn fused_add<const FMA: bool>(a: f64, b: f64, c: f64) -> f64 {
    if FMA {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}

/// `p` and `s` with `exp(x) = p * s + s`, for `x` from -110 to 100. `p` keeps
/// its precision when `x` is near 0.
#[inline(always)]
fn exp_parts<const FMA: bool>(x: f64) -> (f64, f64) {
    // Adding this leaves the nearest whole number in the low bits.
    const ROUND: f64 = 6_755_399_441_055_744.0;
    const LN_2_HIGH: f64 = 6.931_471_803_691_238e-1;
    const LN_2_LOW: f64 = 1.908_214_929_270_587_7e-10;
    const SERIES: [f64; 10] = [
        1.0 / 3_628_800.0,
        1.0 / 362_880.0,
        1.0 / 40_320.0,
        1.0 / 5_040.0,
        1.0 / 720.0,
        1.0 / 120.0,
        1.0 / 24.0,
        1.0 / 6.0,
        0.5,
        1.0,
    ];
    let shifted = x * std::f64::consts::LOG2_E + ROUND;
    let k = shifted - ROUND;
    let r = fused_add::<FMA>(k, -LN_2_HIGH, x);
    let r = fused_add::<FMA>(k, -LN_2_LOW, r);
    let scale = f64::from_bits((shifted.to_bits() << 52).wrapping_add(1023 << 52));
    let mut p = 1.0 / 39_916_800.0;
    for c in SERIES {
        p = fused_add::<FMA>(p, r, c);
    }
    (p * r, scale)
}

#[inline(always)]
fn exp<const FMA: bool>(x: f32) -> f32 {
    let x = f64::from(x);
    // Comparisons keep a NaN, unlike `clamp` in vector code.
    let x = if x < -110.0 { -110.0 } else { x };
    let x = if x > 100.0 { 100.0 } else { x };
    let (p, scale) = exp_parts::<FMA>(x);
    fused_add::<FMA>(p, scale, scale) as f32
}

#[inline(always)]
fn tanh<const FMA: bool>(x: f32) -> f32 {
    let y = f64::from(x.abs()) * 2.0;
    let y = if y > 44.0 { 44.0 } else { y };
    let (p, scale) = exp_parts::<FMA>(y);
    let less_one = fused_add::<FMA>(p, scale, scale - 1.0);
    ((less_one / (less_one + 2.0)) as f32).copysign(x)
}

#[inline(always)]
fn log<const FMA: bool>(x: f32) -> f32 {
    const ROUND: f64 = 6_755_399_441_055_744.0;
    const SQRT_HALF: u64 = 0x3fe6_a09e_667f_3bcd;
    const SERIES: [f64; 8] = [
        2.0 / 17.0,
        2.0 / 15.0,
        2.0 / 13.0,
        2.0 / 11.0,
        2.0 / 9.0,
        2.0 / 7.0,
        2.0 / 5.0,
        2.0 / 3.0,
    ];
    let bits = f64::from(x).to_bits();
    let exponent = (bits.wrapping_sub(SQRT_HALF) as i64) >> 52;
    // From the root of a half to the root of 2.
    let m = f64::from_bits(bits.wrapping_sub((exponent as u64) << 52));
    let k = f64::from_bits(exponent.wrapping_add(ROUND.to_bits() as i64) as u64) - ROUND;
    let s = (m - 1.0) / (m + 1.0);
    let z = s * s;
    let mut p = 2.0 / 19.0;
    for c in SERIES {
        p = fused_add::<FMA>(p, z, c);
    }
    let r = fused_add::<FMA>(s * z, p, 2.0 * s);
    let r = fused_add::<FMA>(k, std::f64::consts::LN_2, r) as f32;
    let r = if x == 0.0 { f32::NEG_INFINITY } else { r };
    let r = if x < 0.0 { f32::NAN } else { r };
    if x == f32::INFINITY || x.is_nan() {
        x
    } else {
        r
    }
}

#[inline(always)]
unsafe fn load(x: *const f32) -> Lanes {
    x.cast::<Lanes>().read_unaligned()
}

#[inline(always)]
unsafe fn store(y: *mut f32, lanes: Lanes) {
    y.cast::<Lanes>().write_unaligned(lanes);
}

#[inline(always)]
unsafe fn map(y: *mut f32, x: *const f32, count: usize, f: impl Fn(f32) -> f32) {
    for i in 0..count {
        let x = load(x.add(i * LANES));
        let mut out = [0.0; LANES];
        for lane in 0..LANES {
            out[lane] = f(x[lane]);
        }
        store(y.add(i * LANES), out);
    }
}

#[inline(always)]
unsafe fn zip(
    y: *mut f32,
    a: *const f32,
    b: *const f32,
    count: usize,
    f: impl Fn(f32, f32) -> f32,
) {
    for i in 0..count {
        let a = load(a.add(i * LANES));
        let b = load(b.add(i * LANES));
        let mut out = [0.0; LANES];
        for lane in 0..LANES {
            out[lane] = f(a[lane], b[lane]);
        }
        store(y.add(i * LANES), out);
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Element {
    Unary(Unary),
    Binary(Binary),
}

/// Where an operand of a step is: an offset in the memory, and whether it moves
/// along with the block.
#[derive(Clone, Copy, Debug)]
pub struct Operand {
    pub offset: u32,
    pub moves: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct MicroStep {
    pub element: Element,
    pub to: Operand,
    pub a: Operand,
    pub b: Operand,
}

/// Runs steps on each of `count` lanes, block by block.
///
/// # Safety
/// All operands must lie in `memory`. A result may only overlap an operand of
/// its step if both start at the same place.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn run_steps(memory: *mut f32, steps: &[MicroStep], count: usize) {
    const FMA: bool = target_cfg_f!(target_feature = "fma");
    let mut start = 0;
    while start < count {
        let n = BLOCK.min(count - start);
        let at = |operand: Operand| {
            let block = if operand.moves { start * LANES } else { 0 };
            memory.add(operand.offset as usize + block)
        };
        for step in steps {
            let y = at(step.to);
            let a = at(step.a).cast_const();
            match step.element {
                Element::Unary(operation) => match operation {
                    Unary::Neg => map(y, a, n, |x| -x),
                    Unary::Exp => map(y, a, n, exp::<FMA>),
                    Unary::Log => map(y, a, n, log::<FMA>),
                    Unary::Sqrt => map(y, a, n, f32::sqrt),
                    Unary::Tanh => map(y, a, n, tanh::<FMA>),
                    Unary::Relu => map(y, a, n, |x| if x > 0.0 { x } else { 0.0 }),
                    Unary::Abs => map(y, a, n, f32::abs),
                },
                Element::Binary(operation) => {
                    let b = at(step.b).cast_const();
                    match operation {
                        Binary::Add => zip(y, a, b, n, |a, b| a + b),
                        Binary::Sub => zip(y, a, b, n, |a, b| a - b),
                        Binary::Mul => zip(y, a, b, n, |a, b| a * b),
                        Binary::Div => zip(y, a, b, n, |a, b| a / b),
                        Binary::Max => zip(y, a, b, n, |a, b| if a > b { a } else { b }),
                        Binary::Min => zip(y, a, b, n, |a, b| if a < b { a } else { b }),
                        Binary::Greater => {
                            zip(y, a, b, n, |a, b| if a > b { 1.0 } else { 0.0 });
                        }
                        Binary::Equal => {
                            zip(y, a, b, n, |a, b| if a == b { 1.0 } else { 0.0 });
                        }
                    }
                }
            }
        }
        start += BLOCK;
    }
}

/// One loop over two tensors: its count, and the steps in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loop {
    pub count: usize,
    pub from: usize,
    pub to: usize,
}

/// A tensor has at most 2^24 elements, so not more loops do anything.
const MOST_LOOPS: usize = 24;

/// Calls `line` for each position of the loops but the last.
#[inline(always)]
unsafe fn each_line(
    loops: &[Loop],
    from: *const f32,
    to: *mut f32,
    line: impl Fn(Loop, *const f32, *mut f32),
) {
    let (&last, outer) = loops.split_last().expect("there is a last loop");
    match *outer {
        [] => line(last, from, to),
        [outer] => {
            for i in 0..outer.count {
                line(last, from.add(i * outer.from), to.add(i * outer.to));
            }
        }
        _ => {
            let mut index = [0; MOST_LOOPS];
            let (mut x, mut y) = (0, 0);
            'positions: loop {
                line(last, from.add(x), to.add(y));
                let mut axis = outer.len();
                loop {
                    if axis == 0 {
                        break 'positions;
                    }
                    axis -= 1;
                    let Loop { count, from, to } = outer[axis];
                    index[axis] += 1;
                    x += from;
                    y += to;
                    if index[axis] < count {
                        break;
                    }
                    x -= count * from;
                    y -= count * to;
                    index[axis] = 0;
                }
            }
        }
    }
}

/// Copies elements from one tensor to another.
///
/// # Safety
/// All positions of the loops must lie in both tensors, which must not overlap.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn copy(loops: &[Loop], from: *const f32, to: *mut f32) {
    each_line(loops, from, to, |line, x, y| {
        let count = line.count;
        match (line.from, line.to) {
            (1, 1) => {
                let lanes = count / LANES;
                for i in 0..lanes {
                    store(y.add(i * LANES), load(x.add(i * LANES)));
                }
                for i in lanes * LANES..count {
                    *y.add(i) = *x.add(i);
                }
            }
            (0, 1) => {
                let value = *x;
                let lanes = count / LANES;
                for i in 0..lanes {
                    store(y.add(i * LANES), [value; LANES]);
                }
                for i in lanes * LANES..count {
                    *y.add(i) = value;
                }
            }
            (from, to) => {
                for i in 0..count {
                    *y.add(i * to) = *x.add(i * from);
                }
            }
        }
    });
}

/// The larger of two numbers, or their sum.
#[inline(always)]
fn join<const LARGEST: bool>(a: f32, b: f32) -> f32 {
    if !LARGEST {
        a + b
    } else if b > a {
        b
    } else {
        a
    }
}

/// Joins all elements of a line and `start`.
#[inline(always)]
fn gather_line<const LARGEST: bool>(x: &[f32], start: f32) -> f32 {
    let zero = if LARGEST { f32::NEG_INFINITY } else { 0.0 };
    let mut result = start;
    let (lanes, rest) = x.as_chunks::<LANES>();
    if !lanes.is_empty() {
        // Four sums at a time do not wait for each other.
        let mut wide = [zero; 4 * LANES];
        let (wide_lanes, lanes) = lanes.as_chunks::<4>();
        for x in wide_lanes {
            for (all, x) in wide.iter_mut().zip(x.as_flattened()) {
                *all = join::<LARGEST>(*all, *x);
            }
        }
        let mut all = [zero; LANES];
        if !wide_lanes.is_empty() {
            for part in wide.as_chunks::<LANES>().0 {
                for lane in 0..LANES {
                    all[lane] = join::<LARGEST>(all[lane], part[lane]);
                }
            }
        }
        for x in lanes {
            for lane in 0..LANES {
                all[lane] = join::<LARGEST>(all[lane], x[lane]);
            }
        }
        let mut half = [zero; LANES / 2];
        for lane in 0..LANES / 2 {
            half[lane] = join::<LARGEST>(all[lane], all[lane + LANES / 2]);
        }
        for x in half {
            result = join::<LARGEST>(result, x);
        }
    }
    for &x in rest {
        result = join::<LARGEST>(result, x);
    }
    result
}

#[inline(always)]
unsafe fn reduce<const LARGEST: bool>(loops: &[Loop], from: *const f32, to: *mut f32) {
    each_line(loops, from, to, |line, x, y| {
        let count = line.count;
        match (line.from, line.to) {
            (1, 0) => *y = gather_line::<LARGEST>(std::slice::from_raw_parts(x, count), *y),
            (1, 1) => {
                let x = std::slice::from_raw_parts(x, count);
                let y = std::slice::from_raw_parts_mut(y, count);
                for (y, x) in y.iter_mut().zip(x) {
                    *y = join::<LARGEST>(*y, *x);
                }
            }
            (from, to) => {
                for i in 0..count {
                    *y.add(i * to) = join::<LARGEST>(*y.add(i * to), *x.add(i * from));
                }
            }
        }
    });
}

/// Adds elements to those of another tensor.
///
/// # Safety
/// As for `copy`.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn add_up(loops: &[Loop], from: *const f32, to: *mut f32) {
    reduce::<false>(loops, from, to);
}

/// Keeps the larger of the elements of two tensors.
///
/// # Safety
/// As for `copy`.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn keep_largest(loops: &[Loop], from: *const f32, to: *mut f32) {
    reduce::<true>(loops, from, to);
}

/// `target -= rate * slope` for whole lanes.
///
/// # Safety
/// Both must have `count` lanes and not overlap.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn descend(target: *mut f32, slope: *const f32, rate: f32, count: usize) {
    zip(target, target, slope, count, |x, slope| x - rate * slope);
}

/// The sum of a line, added in `f64`.
#[inline(always)]
fn precise_sum(x: &[f32]) -> f32 {
    let mut sums = [0.0f64; LANES];
    let (lanes, rest) = x.as_chunks::<LANES>();
    for x in lanes {
        for lane in 0..LANES {
            sums[lane] += f64::from(x[lane]);
        }
    }
    let rest: f64 = rest.iter().map(|&x| f64::from(x)).sum();
    (sums.iter().sum::<f64>() + rest) as f32
}

/// Softmax or its logarithm of each row.
///
/// # Safety
/// Both must have `rows` rows of `width` elements and not overlap.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn softmax(from: *const f32, to: *mut f32, rows: usize, width: usize, log_too: bool) {
    const FMA: bool = target_cfg_f!(target_feature = "fma");
    for row in 0..rows {
        let x = std::slice::from_raw_parts(from.add(row * width), width);
        let y = std::slice::from_raw_parts_mut(to.add(row * width), width);
        let largest = gather_line::<true>(x, f32::NEG_INFINITY);
        let (x_lanes, x_rest) = x.as_chunks::<LANES>();
        let (y_lanes, y_rest) = y.as_chunks_mut::<LANES>();
        for (y, x) in y_lanes.iter_mut().zip(x_lanes) {
            let mut powers = [0.0; LANES];
            for lane in 0..LANES {
                powers[lane] = exp::<FMA>(x[lane] - largest);
            }
            *y = powers;
        }
        if !x_rest.is_empty() {
            let mut lanes = [0.0; LANES];
            lanes[..x_rest.len()].copy_from_slice(x_rest);
            for x in &mut lanes {
                *x = exp::<FMA>(*x - largest);
            }
            y_rest.copy_from_slice(&lanes[..x_rest.len()]);
        }
        let sum = precise_sum(y);
        if log_too {
            let sum = log::<FMA>(sum);
            for (y, x) in y.iter_mut().zip(x) {
                *y = x - largest - sum;
            }
        } else {
            for y in y {
                *y /= sum;
            }
        }
    }
}

/// A matrix in memory: the distance of its rows and of its columns.
#[derive(Clone, Copy, Debug)]
pub struct Matrix {
    pub start: *const f32,
    pub row: usize,
    pub column: usize,
}

/// Where a tile of a product goes: the first `width` of `LANES` columns, and
/// whether it is added to what is there.
#[derive(Clone, Copy)]
struct Target {
    out: *mut f32,
    row: usize,
    width: usize,
    keep: bool,
}

/// Multiplies `ROWS` rows of `a` with one panel of `b`, which has `LANES`
/// columns and rows that are `b_row` apart.
#[inline(always)]
unsafe fn tile<const ROWS: usize>(
    inner: usize,
    a: Matrix,
    b: *const f32,
    b_row: usize,
    target: Target,
) {
    let mut sums = [[0.0f32; LANES]; ROWS];
    for k in 0..inner {
        let b = load(b.add(k * b_row));
        for (row, sums) in sums.iter_mut().enumerate() {
            let scale = *a.start.add(row * a.row + k * a.column);
            for lane in 0..LANES {
                sums[lane] += scale * b[lane];
            }
        }
    }
    for (row, sums) in sums.iter().enumerate() {
        put(target, row, *sums);
    }
}

/// Writes one row of a tile.
#[inline(always)]
unsafe fn put(target: Target, row: usize, sums: Lanes) {
    let out = target.out.add(row * target.row);
    for lane in 0..target.width {
        let old = if target.keep { *out.add(lane) } else { 0.0 };
        *out.add(lane) = old + sums[lane];
    }
}

/// `tile` with the registers of AVX-512, for `PANELS` panels next to each other,
/// of which the last may be narrow. Compilers do not always keep the sums of
/// `tile` in registers, so this and the next function name them.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[inline]
unsafe fn tile_512<const ROWS: usize, const PANELS: usize>(
    inner: usize,
    a: Matrix,
    b: *const f32,
    b_row: usize,
    target: Target,
) {
    use std::arch::x86_64::*;
    let mut sums = [[_mm512_setzero_ps(); PANELS]; ROWS];
    for k in 0..inner {
        let b = b.add(k * b_row);
        let mut parts = [_mm512_setzero_ps(); PANELS];
        for panel in 0..PANELS {
            parts[panel] = _mm512_loadu_ps(b.add(panel * LANES));
        }
        for row in 0..ROWS {
            let scale = _mm512_set1_ps(*a.start.add(row * a.row + k * a.column));
            for panel in 0..PANELS {
                sums[row][panel] = _mm512_fmadd_ps(scale, parts[panel], sums[row][panel]);
            }
        }
    }
    let narrow = target.width - (PANELS - 1) * LANES;
    let narrow = (0xffff_u32 >> (LANES - narrow)) as __mmask16;
    for row in 0..ROWS {
        for panel in 0..PANELS {
            let mask = if panel + 1 == PANELS { narrow } else { 0xffff };
            let out = target.out.add(row * target.row + panel * LANES);
            let mut sum = sums[row][panel];
            if target.keep {
                sum = _mm512_add_ps(sum, _mm512_maskz_loadu_ps(mask, out));
            }
            _mm512_mask_storeu_ps(out, mask, sum);
        }
    }
}

/// `tile` with the registers of AVX2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn tile_256<const ROWS: usize>(
    inner: usize,
    a: Matrix,
    b: *const f32,
    b_row: usize,
    target: Target,
) {
    use std::arch::x86_64::*;
    let mut low = [_mm256_setzero_ps(); ROWS];
    let mut high = [_mm256_setzero_ps(); ROWS];
    for k in 0..inner {
        let b = b.add(k * b_row);
        let (b_low, b_high) = (_mm256_loadu_ps(b), _mm256_loadu_ps(b.add(8)));
        for row in 0..ROWS {
            let scale = _mm256_set1_ps(*a.start.add(row * a.row + k * a.column));
            low[row] = _mm256_fmadd_ps(scale, b_low, low[row]);
            high[row] = _mm256_fmadd_ps(scale, b_high, high[row]);
        }
    }
    for row in 0..ROWS {
        let mut sums = [0.0; LANES];
        _mm256_storeu_ps(sums.as_mut_ptr(), low[row]);
        _mm256_storeu_ps(sums.as_mut_ptr().add(8), high[row]);
        put(target, row, sums);
    }
}

/// Transposes 8 rows of 8 elements.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx")]
#[inline]
unsafe fn transpose_8(x: *const f32, row: usize, out: *mut f32, out_row: usize) {
    use std::arch::x86_64::*;
    // Four elements of the rows `i` and `i + 4`.
    let pair = |i: usize, column: usize| {
        let low = _mm_loadu_ps(x.add(i * row + column));
        let high = _mm_loadu_ps(x.add((i + 4) * row + column));
        _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(low), high)
    };
    for column in [0, 4] {
        let [a, b, c, d] = [0, 1, 2, 3].map(|i| pair(i, column));
        let (ab, cd) = (_mm256_unpacklo_ps(a, b), _mm256_unpacklo_ps(c, d));
        let (ef, gh) = (_mm256_unpackhi_ps(a, b), _mm256_unpackhi_ps(c, d));
        let out = out.add(column * out_row);
        _mm256_storeu_ps(out, _mm256_shuffle_ps::<0x44>(ab, cd));
        _mm256_storeu_ps(out.add(out_row), _mm256_shuffle_ps::<0xee>(ab, cd));
        _mm256_storeu_ps(out.add(2 * out_row), _mm256_shuffle_ps::<0x44>(ef, gh));
        _mm256_storeu_ps(out.add(3 * out_row), _mm256_shuffle_ps::<0xee>(ef, gh));
    }
}

/// Copies `width` columns of `b` to a panel, whose rows are `panel_row` apart, and
/// zeros after them.
#[inline(always)]
unsafe fn pack<const AVX: bool>(
    inner: usize,
    b: Matrix,
    width: usize,
    panel: *mut f32,
    panel_row: usize,
) {
    let mut k = 0;
    #[cfg(target_arch = "x86_64")]
    if AVX && b.row == 1 && width >= 8 {
        while k + 8 <= inner {
            let x = b.start.add(k);
            let out = panel.add(k * panel_row);
            transpose_8(x, b.column, out, panel_row);
            if width == LANES {
                transpose_8(x.add(8 * b.column), b.column, out.add(8), panel_row);
            } else {
                for row in 0..8 {
                    let out = out.add(row * panel_row);
                    for lane in 8..LANES {
                        *out.add(lane) = if lane < width {
                            *x.add(row + lane * b.column)
                        } else {
                            0.0
                        };
                    }
                }
            }
            k += 8;
        }
    }
    while k < inner {
        let mut lanes = [0.0; LANES];
        for lane in 0..width {
            lanes[lane] = *b.start.add(k * b.row + lane * b.column);
        }
        store(panel.add(k * panel_row), lanes);
        k += 1;
    }
}

/// The sizes of a product of matrices.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub rows: usize,
    pub inner: usize,
    pub columns: usize,
}

/// Writes `a * b` to `out`, or adds it if `keep` is set.
///
/// # Safety
/// The matrices must have these sizes, the rows of `out` must be `out_row` apart,
/// and `panel` must have room for `inner` pairs of lanes. None may overlap `out`.
/// `LANES` more elements after `b` must be readable.
#[multiversion(targets(
    "x86_64+avx512f+avx512vl+avx512dq+avx512bw+avx2+fma",
    "x86_64+avx2+fma"
))]
pub unsafe fn multiply(
    sizes: Sizes,
    a: Matrix,
    b: Matrix,
    out: *mut f32,
    out_row: usize,
    keep: bool,
    panel: *mut f32,
) {
    const AVX: bool = target_cfg_f!(target_feature = "avx2");
    const PANELS: usize = if target_cfg_f!(target_feature = "avx512f") {
        2
    } else {
        1
    };
    let Sizes {
        rows,
        inner,
        columns,
    } = sizes;
    let mut first = 0;
    while first < columns {
        let width = (PANELS * LANES).min(columns - first);
        let part = Matrix {
            start: b.start.add(first * b.column),
            ..b
        };
        // Columns after a narrow panel are multiplied too, but not written.
        let (b, b_row) = if b.column == 1 {
            (part.start, b.row)
        } else {
            for i in 0..width.div_ceil(LANES) {
                let part = Matrix {
                    start: part.start.add(i * LANES * b.column),
                    ..part
                };
                let width = LANES.min(width - i * LANES);
                pack::<AVX>(inner, part, width, panel.add(i * LANES), PANELS * LANES);
            }
            (panel.cast_const(), PANELS * LANES)
        };
        let mut row = 0;
        macro_rules! tiles {
            ($($tile:path, $count:literal;)*) => {{
                $(while rows - row >= $count {
                    let a = Matrix {
                        start: a.start.add(row * a.row),
                        ..a
                    };
                    let target = Target {
                        out: out.add(row * out_row + first),
                        row: out_row,
                        width,
                        keep,
                    };
                    $tile(inner, a, b, b_row, target);
                    row += $count;
                })*
            }};
        }
        // As many rows as there are registers for.
        match_target! {
            "x86_64+avx512f+avx2+fma" => if width > LANES {
                tiles!(
                    tile_512::<12, 2>, 12;
                    tile_512::<8, 2>, 8;
                    tile_512::<4, 2>, 4;
                    tile_512::<2, 2>, 2;
                    tile_512::<1, 2>, 1;
                );
            } else {
                tiles!(
                    tile_512::<12, 1>, 12;
                    tile_512::<8, 1>, 8;
                    tile_512::<4, 1>, 4;
                    tile_512::<2, 1>, 2;
                    tile_512::<1, 1>, 1;
                );
            },
            "x86_64+avx2+fma" => tiles!(
                tile_256::<6>, 6;
                tile_256::<2>, 2;
                tile_256::<1>, 1;
            ),
            _ => tiles!(tile::<2>, 2; tile::<1>, 1;),
        }
        first += width;
    }
}
