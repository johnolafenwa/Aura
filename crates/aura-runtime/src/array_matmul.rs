//! The `float32` matrix product (ADR-0370, ADR-0371).
//!
//! Each result element starts at zero and takes its products in ascending
//! order of the inner index. Every step is `sum = fused(sum + a * b)`: the
//! exact value of `sum + a * b`, rounded once to `float32`. That rule names
//! one result, so the register width, the block sizes, and the number of
//! threads never show in it.
//!
//! The kernels are generic over [`Lanes`], a vector register and its fused
//! step. Each instruction set gets one compiled copy of them in a
//! [`Kernels`] table. A CPU without a fused instruction computes the same
//! step from `float64` operations.
//!
//! Three shapes of loop cover the operands:
//!
//! - **Packed tiles** for most products. Blocks of both operands are copied
//!   into panels, and a tile of result elements stays in registers while
//!   the inner index runs over a block.
//! - **Strips** for a few rows, where copying the right operand would cost
//!   as much as the product. Rows of the right operand are scaled and added
//!   to the result directly.
//! - **Columns** for a matrix and a vector. The matrix is turned so many
//!   rows of the result advance in one register.

use crate::array_pool::{ran_alone, share, suits_short_job};
use crate::array_simd::{array_thread_limit, kernel_level, KernelLevel};
use std::cell::Cell;

/// Inner indexes a tile runs over before it stores its sums. A panel of the
/// right operand this deep fits in the first-level cache.
const INNER_BLOCK: usize = 256;
/// Tiles of rows in one packed block of the left operand, which stays in
/// the second-level cache.
const ROW_BLOCK_TILES: usize = 8;
/// Columns of the right operand packed at once, at most 2 MiB of them.
const COLUMN_BLOCK: usize = 2048;
/// Below this many rows a product runs in strips.
const PACKED_ROWS: usize = 24;
/// Result columns a strip block covers, so its rows of the right operand
/// stay in the first-level cache while each result row reads them.
const STRIP_COLUMNS: usize = 2048;
/// Inner indexes a strip block covers.
const STRIP_INNER: usize = 8;
/// Threads take strips in multiples of this many columns.
const STRIP_SHARE: usize = 64;
/// The multiply-adds that pay for one more thread.
const THREAD_WORK: usize = 1 << 18;
/// The multiply-adds that pay for waking helper threads that have gone to
/// sleep, about those of a product of 160 by 160. A smaller product runs
/// alone unless they are awake or it closely follows another.
const WAKE_WORK: usize = 1 << 22;
/// Elements [`pack_left`] may write past a panel.
const PANEL_SLACK: usize = 16;
/// The most lanes a tile has: 14 rows of 32 columns with AVX-512.
const MAX_TILE: usize = 14 * 32;

/// A vector register of `float32` lanes.
///
/// # Safety
///
/// Every method needs the CPU features of the implementing type. The
/// pointer methods read or write `COUNT` elements.
trait Lanes: Copy {
    type Register: Copy;
    const COUNT: usize;
    unsafe fn splat(value: f32) -> Self::Register;
    unsafe fn load(from: *const f32) -> Self::Register;
    unsafe fn store(to: *mut f32, value: Self::Register);
    /// `sum + a * b` in each lane, rounded once.
    unsafe fn fused(sum: Self::Register, a: Self::Register, b: Self::Register) -> Self::Register;

    /// The first `count` elements, then zeros.
    #[inline(always)]
    unsafe fn load_part(from: *const f32, count: usize) -> Self::Register {
        unsafe {
            let mut lanes = [0.0_f32; 16];
            for (lane, value) in lanes.iter_mut().enumerate().take(count) {
                *value = *from.add(lane);
            }
            Self::load(lanes.as_ptr())
        }
    }

    #[inline(always)]
    unsafe fn store_part(to: *mut f32, value: Self::Register, count: usize) {
        unsafe {
            let mut lanes = [0.0_f32; 16];
            Self::store(lanes.as_mut_ptr(), value);
            for (lane, value) in lanes.iter().enumerate().take(count) {
                *to.add(lane) = *value;
            }
        }
    }

    /// Turns the square of the first `COUNT` registers, so register `i`
    /// holds lane `i` of each.
    #[inline(always)]
    unsafe fn turn(square: &mut [Self::Register; 16]) {
        unsafe {
            let mut lanes = [[0.0_f32; 16]; 16];
            for (lanes, register) in lanes.iter_mut().zip(square.iter()).take(Self::COUNT) {
                Self::store(lanes.as_mut_ptr(), *register);
            }
            let mut turned = [[0.0_f32; 16]; 16];
            for (i, row) in lanes.iter().enumerate() {
                for (j, value) in row.iter().enumerate() {
                    turned[j][i] = *value;
                }
            }
            for (register, lanes) in square.iter_mut().zip(&turned).take(Self::COUNT) {
                *register = Self::load(lanes.as_ptr());
            }
        }
    }
}

/// `sum + a * b` rounded once to `float32`, from `float64` operations.
///
/// The product of two `float32` values is exact in `float64`. Their sum is
/// rounded to odd: when it is inexact, the neighbor whose last bit is set
/// stands for it. `float64` has more than two bits to spare over
/// `float32`, so rounding that value again gives the correctly rounded sum.
#[inline(always)]
fn fused_step(sum: f32, a: f32, b: f32) -> f32 {
    let product = f64::from(a) * f64::from(b);
    let sum = f64::from(sum);
    let total = sum + product;
    // What the addition lost, exactly (Knuth's two-sum).
    let shadow = total - sum;
    let lost = (sum - (total - shadow)) + (product - shadow);
    let bits = total.to_bits();
    let inexact = (lost > 0.0) | (lost < 0.0);
    let toward_zero = (lost < 0.0) == (total > 0.0);
    let even = bits & 1 == 0;
    // Away from zero the next value has the next bit pattern, and toward
    // zero the one before. Only an even pattern moves, so it becomes odd.
    let step = if toward_zero { u64::MAX } else { 1 };
    let step = if inexact & even { step } else { 0 };
    f64::from_bits(bits.wrapping_add(step)) as f32
}

/// Eight lanes on any CPU, with [`fused_step`] in each.
#[derive(Copy, Clone)]
struct Portable;

impl Lanes for Portable {
    type Register = [f32; 8];
    const COUNT: usize = 8;
    #[inline(always)]
    unsafe fn splat(value: f32) -> [f32; 8] {
        [value; 8]
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> [f32; 8] {
        unsafe { from.cast::<[f32; 8]>().read_unaligned() }
    }
    #[inline(always)]
    unsafe fn store(to: *mut f32, value: [f32; 8]) {
        unsafe { to.cast::<[f32; 8]>().write_unaligned(value) }
    }
    #[inline(always)]
    unsafe fn fused(sum: [f32; 8], a: [f32; 8], b: [f32; 8]) -> [f32; 8] {
        std::array::from_fn(
            #[inline(always)]
            |lane| fused_step(sum[lane], a[lane], b[lane]),
        )
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::{fused_step, Lanes};
    use std::arch::x86_64::*;

    /// 128-bit registers with SSE2, which every x86-64 CPU has. It has no
    /// fused step, so this one goes through `float64`.
    #[derive(Copy, Clone)]
    pub(super) struct Sse2;

    impl Lanes for Sse2 {
        type Register = __m128;
        const COUNT: usize = 4;
        #[inline(always)]
        unsafe fn splat(value: f32) -> __m128 {
            unsafe { _mm_set1_ps(value) }
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> __m128 {
            unsafe { _mm_loadu_ps(from) }
        }
        #[inline(always)]
        unsafe fn store(to: *mut f32, value: __m128) {
            unsafe { _mm_storeu_ps(to, value) }
        }
        #[inline(always)]
        unsafe fn turn(square: &mut [__m128; 16]) {
            let [a, b, c, d, ..] = square;
            unsafe { _MM_TRANSPOSE4_PS(a, b, c, d) }
        }
        /// The `float64` sum of the exact products rounds to the fused
        /// result unless it lies halfway between two `float32` values. Its
        /// low 29 bits show that for a normal result. Those lanes, and the
        /// ones too small to be normal, take [`fused_step`].
        #[inline(always)]
        unsafe fn fused(sum: __m128, a: __m128, b: __m128) -> __m128 {
            unsafe {
                let high = |v: __m128| _mm_cvtps_pd(_mm_movehl_ps(v, v));
                let low = _mm_add_pd(
                    _mm_cvtps_pd(sum),
                    _mm_mul_pd(_mm_cvtps_pd(a), _mm_cvtps_pd(b)),
                );
                let top = _mm_add_pd(high(sum), _mm_mul_pd(high(a), high(b)));
                let (low_words, top_words) = (_mm_castpd_ps(low), _mm_castpd_ps(top));
                let tails = _mm_castps_si128(_mm_shuffle_ps::<0b10_00_10_00>(low_words, top_words));
                let heads = _mm_castps_si128(_mm_shuffle_ps::<0b11_01_11_01>(low_words, top_words));
                let halfway = _mm_cmpeq_epi32(
                    _mm_and_si128(tails, _mm_set1_epi32(0x1fff_ffff)),
                    _mm_set1_epi32(0x1000_0000),
                );
                // The head of 2^-126, the least normal `float32`.
                let tiny = _mm_cmplt_epi32(
                    _mm_and_si128(heads, _mm_set1_epi32(0x7fff_ffff)),
                    _mm_set1_epi32(0x3810_0000),
                );
                if _mm_movemask_epi8(_mm_or_si128(halfway, tiny)) == 0 {
                    return _mm_movelh_ps(_mm_cvtpd_ps(low), _mm_cvtpd_ps(top));
                }
                let mut lanes = [[0.0_f32; 4]; 3];
                for (lanes, value) in lanes.iter_mut().zip([sum, a, b]) {
                    _mm_storeu_ps(lanes.as_mut_ptr(), value);
                }
                let [sums, a, b] = lanes;
                let exact: [f32; 4] =
                    std::array::from_fn(|lane| fused_step(sums[lane], a[lane], b[lane]));
                _mm_loadu_ps(exact.as_ptr())
            }
        }
    }

    /// 256-bit registers with AVX2 and FMA.
    #[derive(Copy, Clone)]
    pub(super) struct Avx2;

    impl Lanes for Avx2 {
        type Register = __m256;
        const COUNT: usize = 8;
        #[inline(always)]
        unsafe fn splat(value: f32) -> __m256 {
            unsafe { _mm256_set1_ps(value) }
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> __m256 {
            unsafe { _mm256_loadu_ps(from) }
        }
        #[inline(always)]
        unsafe fn store(to: *mut f32, value: __m256) {
            unsafe { _mm256_storeu_ps(to, value) }
        }
        #[inline(always)]
        unsafe fn fused(sum: __m256, a: __m256, b: __m256) -> __m256 {
            unsafe { _mm256_fmadd_ps(a, b, sum) }
        }
        #[inline(always)]
        unsafe fn load_part(from: *const f32, count: usize) -> __m256 {
            unsafe { _mm256_maskload_ps(from, first_lanes(count)) }
        }
        #[inline(always)]
        unsafe fn store_part(to: *mut f32, value: __m256, count: usize) {
            unsafe { _mm256_maskstore_ps(to, first_lanes(count), value) }
        }
        #[inline(always)]
        unsafe fn turn(square: &mut [__m256; 16]) {
            unsafe {
                let s = *square;
                // Pairs, then fours, then halves.
                let mut fours = [s[0]; 8];
                for half in [0, 4] {
                    let low = _mm256_unpacklo_ps(s[half], s[half + 1]);
                    let high = _mm256_unpackhi_ps(s[half], s[half + 1]);
                    let next_low = _mm256_unpacklo_ps(s[half + 2], s[half + 3]);
                    let next_high = _mm256_unpackhi_ps(s[half + 2], s[half + 3]);
                    fours[half] = _mm256_shuffle_ps::<0b01_00_01_00>(low, next_low);
                    fours[half + 1] = _mm256_shuffle_ps::<0b11_10_11_10>(low, next_low);
                    fours[half + 2] = _mm256_shuffle_ps::<0b01_00_01_00>(high, next_high);
                    fours[half + 3] = _mm256_shuffle_ps::<0b11_10_11_10>(high, next_high);
                }
                for i in 0..4 {
                    square[i] = _mm256_permute2f128_ps::<0x20>(fours[i], fours[i + 4]);
                    square[i + 4] = _mm256_permute2f128_ps::<0x31>(fours[i], fours[i + 4]);
                }
            }
        }
    }

    /// A mask whose first `count` of eight lanes are set.
    #[inline(always)]
    unsafe fn first_lanes(count: usize) -> __m256i {
        static MASKS: [i32; 16] = [-1, -1, -1, -1, -1, -1, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0];
        unsafe { _mm256_loadu_si256(MASKS.as_ptr().add(8 - count).cast()) }
    }

    /// 512-bit registers with AVX-512F.
    #[derive(Copy, Clone)]
    pub(super) struct Avx512;

    impl Lanes for Avx512 {
        type Register = __m512;
        const COUNT: usize = 16;
        #[inline(always)]
        unsafe fn splat(value: f32) -> __m512 {
            unsafe { _mm512_set1_ps(value) }
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> __m512 {
            unsafe { _mm512_loadu_ps(from) }
        }
        #[inline(always)]
        unsafe fn store(to: *mut f32, value: __m512) {
            unsafe { _mm512_storeu_ps(to, value) }
        }
        #[inline(always)]
        unsafe fn fused(sum: __m512, a: __m512, b: __m512) -> __m512 {
            unsafe { _mm512_fmadd_ps(a, b, sum) }
        }
        #[inline(always)]
        unsafe fn load_part(from: *const f32, count: usize) -> __m512 {
            unsafe { _mm512_maskz_loadu_ps((1_u16 << count) - 1, from) }
        }
        #[inline(always)]
        unsafe fn store_part(to: *mut f32, value: __m512, count: usize) {
            unsafe { _mm512_mask_storeu_ps(to, (1_u16 << count) - 1, value) }
        }
        #[inline(always)]
        unsafe fn turn(square: &mut [__m512; 16]) {
            unsafe {
                let s = *square;
                // Pairs, then fours inside each quarter of the registers.
                let mut fours = s;
                for i in [0, 4, 8, 12] {
                    let low = _mm512_unpacklo_ps(s[i], s[i + 1]);
                    let high = _mm512_unpackhi_ps(s[i], s[i + 1]);
                    let next_low = _mm512_unpacklo_ps(s[i + 2], s[i + 3]);
                    let next_high = _mm512_unpackhi_ps(s[i + 2], s[i + 3]);
                    fours[i] = _mm512_shuffle_ps::<0b01_00_01_00>(low, next_low);
                    fours[i + 1] = _mm512_shuffle_ps::<0b11_10_11_10>(low, next_low);
                    fours[i + 2] = _mm512_shuffle_ps::<0b01_00_01_00>(high, next_high);
                    fours[i + 3] = _mm512_shuffle_ps::<0b11_10_11_10>(high, next_high);
                }
                // Then the quarters themselves.
                for i in 0..4 {
                    let [a, b, c, d] = [fours[i], fours[i + 4], fours[i + 8], fours[i + 12]];
                    let first = _mm512_shuffle_f32x4::<0b10_00_10_00>(a, b);
                    let second = _mm512_shuffle_f32x4::<0b11_01_11_01>(a, b);
                    let third = _mm512_shuffle_f32x4::<0b10_00_10_00>(c, d);
                    let fourth = _mm512_shuffle_f32x4::<0b11_01_11_01>(c, d);
                    square[i] = _mm512_shuffle_f32x4::<0b10_00_10_00>(first, third);
                    square[i + 4] = _mm512_shuffle_f32x4::<0b10_00_10_00>(second, fourth);
                    square[i + 8] = _mm512_shuffle_f32x4::<0b11_01_11_01>(first, third);
                    square[i + 12] = _mm512_shuffle_f32x4::<0b11_01_11_01>(second, fourth);
                }
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod arm {
    use super::Lanes;
    use std::arch::aarch64::*;

    /// 128-bit NEON registers. Every arm64 CPU has the fused step.
    #[derive(Copy, Clone)]
    pub(super) struct Neon;

    impl Lanes for Neon {
        type Register = float32x4_t;
        const COUNT: usize = 4;
        #[inline(always)]
        unsafe fn splat(value: f32) -> float32x4_t {
            unsafe { vdupq_n_f32(value) }
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> float32x4_t {
            unsafe { vld1q_f32(from) }
        }
        #[inline(always)]
        unsafe fn store(to: *mut f32, value: float32x4_t) {
            unsafe { vst1q_f32(to, value) }
        }
        #[inline(always)]
        unsafe fn fused(sum: float32x4_t, a: float32x4_t, b: float32x4_t) -> float32x4_t {
            unsafe { vfmaq_f32(sum, a, b) }
        }
        #[inline(always)]
        unsafe fn turn(square: &mut [float32x4_t; 16]) {
            unsafe {
                let [a, b, c, d, ..] = *square;
                let wide = |v: float32x4_t| vreinterpretq_f64_f32(v);
                let (even, odd) = (wide(vtrn1q_f32(a, b)), wide(vtrn2q_f32(a, b)));
                let (next_even, next_odd) = (wide(vtrn1q_f32(c, d)), wide(vtrn2q_f32(c, d)));
                square[0] = vreinterpretq_f32_f64(vtrn1q_f64(even, next_even));
                square[1] = vreinterpretq_f32_f64(vtrn1q_f64(odd, next_odd));
                square[2] = vreinterpretq_f32_f64(vtrn2q_f64(even, next_even));
                square[3] = vreinterpretq_f32_f64(vtrn2q_f64(odd, next_odd));
            }
        }
    }
}

/// The operands of one product, and where its result goes. All three are
/// row-major. Tasks on several threads write separate elements of `output`.
#[derive(Copy, Clone)]
struct Product {
    left: *const f32,
    right: *const f32,
    output: *mut f32,
    rows: usize,
    inner: usize,
    columns: usize,
}

// SAFETY: the operands are only read, and `matmul_with` hands each task its
// own elements of `output`.
unsafe impl Send for Product {}
unsafe impl Sync for Product {}

/// A rectangle of the result.
#[derive(Copy, Clone, Debug)]
struct Part {
    row: usize,
    rows: usize,
    column: usize,
    columns: usize,
}

/// The kernels compiled for one instruction set.
struct Kernels {
    name: &'static str,
    /// Rows and columns of a tile.
    tile_rows: usize,
    tile_columns: usize,
    /// [`pack_right`]
    pack_right: unsafe fn(&Product, first: usize, depth: usize, part: Part, *mut f32),
    /// [`packed_block`]
    packed_block: unsafe fn(&Product, first: usize, depth: usize, part: Part, *const f32, *mut f32),
    /// [`strips`]
    strips: unsafe fn(&Product, Part),
    /// [`by_vector`]
    by_vector: unsafe fn(&Product, row: usize, rows: usize, *mut f32),
}

macro_rules! kernels {
    ($table:ident, $name:literal, $lanes:ty, $rows:literal $(, $feature:literal)?) => {
        static $table: Kernels = {
            $(#[target_feature(enable = $feature)])?
            unsafe fn pack(p: &Product, first: usize, depth: usize, part: Part, to: *mut f32) {
                unsafe { pack_right::<$lanes>(p, first, depth, part, to) }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn block(
                p: &Product,
                first: usize,
                depth: usize,
                part: Part,
                right: *const f32,
                left: *mut f32,
            ) {
                unsafe { packed_block::<$lanes, $rows>(p, first, depth, part, right, left) }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn few_rows(p: &Product, part: Part) {
                unsafe { strips::<$lanes>(p, part) }
            }
            $(#[target_feature(enable = $feature)])?
            unsafe fn vector(p: &Product, row: usize, rows: usize, scratch: *mut f32) {
                unsafe { by_vector::<$lanes>(p, row, rows, scratch) }
            }
            Kernels {
                name: $name,
                tile_rows: $rows,
                tile_columns: 2 * <$lanes as Lanes>::COUNT,
                pack_right: pack,
                packed_block: block,
                strips: few_rows,
                by_vector: vector,
            }
        };
    };
}

kernels!(PORTABLE, "portable", Portable, 4);
#[cfg(target_arch = "x86_64")]
kernels!(SSE2, "sse2", x86::Sse2, 4);
#[cfg(target_arch = "x86_64")]
kernels!(AVX2, "avx2", x86::Avx2, 6, "avx2,fma");
#[cfg(target_arch = "x86_64")]
kernels!(AVX512, "avx512", x86::Avx512, 14, "avx512f");
#[cfg(target_arch = "aarch64")]
kernels!(NEON, "neon", arm::Neon, 12, "neon");

/// The kernel tables this CPU can run, fastest first.
fn available() -> impl Iterator<Item = &'static Kernels> {
    #[cfg(target_arch = "x86_64")]
    let wide = [
        std::arch::is_x86_feature_detected!("avx512f").then_some(&AVX512),
        (std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma"))
            .then_some(&AVX2),
        Some(&SSE2),
    ];
    #[cfg(target_arch = "aarch64")]
    let wide = [Some(&NEON)];
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let wide: [Option<&'static Kernels>; 0] = [];
    wide.into_iter().flatten().chain([&PORTABLE])
}

/// The kernels a product runs. The x86-64 baseline has no fused step, so
/// `AURA_ARRAY_KERNELS=baseline` selects the SSE2 ones there, and
/// `AURA_ARRAY_KERNELS=avx2` passes over AVX-512. arm64 has one copy.
fn selected() -> &'static Kernels {
    static AVX2_AT_MOST: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("AURA_ARRAY_KERNELS").as_deref() == Ok("avx2"));
    select(kernel_level(), *AVX2_AT_MOST)
}

fn select(level: KernelLevel, avx2_at_most: bool) -> &'static Kernels {
    let baseline = cfg!(target_arch = "x86_64") && level == KernelLevel::Baseline;
    available()
        .find(|kernels| match kernels.name {
            "avx512" => !baseline && !avx2_at_most,
            "avx2" => !baseline,
            _ => true,
        })
        .unwrap_or(&PORTABLE)
}

/// How many threads a product runs on when at most `limit` are allowed: one
/// for each [`THREAD_WORK`] multiply-adds.
fn threads_for(rows: usize, inner: usize, columns: usize, limit: usize) -> usize {
    let work = rows.saturating_mul(inner).saturating_mul(columns);
    (work / THREAD_WORK).min(limit).max(1)
}

/// Writes the product of the `rows` by `inner` matrix `left` and the
/// `inner` by `columns` matrix `right` to `output`, which holds zeros.
pub(crate) fn float32_matmul(
    left: &[f32],
    right: &[f32],
    output: &mut [f32],
    rows: usize,
    inner: usize,
    columns: usize,
) {
    let shape = [rows, inner, columns];
    let threads = threads_for(rows, inner, columns, array_thread_limit());
    let short = threads > 1 && rows.saturating_mul(inner).saturating_mul(columns) < WAKE_WORK;
    if short && !suits_short_job(threads) {
        matmul_with(selected(), 1, left, right, output, shape);
        return ran_alone();
    }
    matmul_with(selected(), threads, left, right, output, shape);
}

/// [`float32_matmul`] with `kernels`, which this CPU can run, on at most
/// `threads` threads.
fn matmul_with(
    kernels: &'static Kernels,
    threads: usize,
    left: &[f32],
    right: &[f32],
    output: &mut [f32],
    [rows, inner, columns]: [usize; 3],
) {
    assert_eq!(Some(left.len()), rows.checked_mul(inner));
    assert_eq!(Some(right.len()), inner.checked_mul(columns));
    assert_eq!(Some(output.len()), rows.checked_mul(columns));
    if output.is_empty() || inner == 0 {
        return;
    }
    let product = Product {
        left: left.as_ptr(),
        right: right.as_ptr(),
        output: output.as_mut_ptr(),
        rows,
        inner,
        columns,
    };
    // SAFETY: the lengths match the shape, `output` is borrowed for the
    // whole call, and the caller picked kernels for this CPU.
    unsafe {
        if columns == 1 && rows > 1 {
            vector_product(kernels, threads, &product);
        } else if rows < PACKED_ROWS {
            strip_product(kernels, threads, &product);
        } else {
            packed_product(kernels, threads, &product);
        }
    }
}

/// Splits `0..len` into at most `parts` runs of whole `unit`s and returns
/// how long a run is.
fn run_length(len: usize, parts: usize, unit: usize) -> usize {
    len.div_ceil(parts.max(1)).next_multiple_of(unit)
}

unsafe fn vector_product(kernels: &Kernels, threads: usize, product: &Product) {
    let run = run_length(product.rows, threads, kernels.tile_columns);
    share(threads, product.rows.div_ceil(run), &|task| {
        let row = task * run;
        let rows = run.min(product.rows - row);
        let mut scratch =
            Vec::with_capacity(kernels.tile_columns * product.inner.min(INNER_BLOCK) + PANEL_SLACK);
        // SAFETY: tasks take separate rows, and `scratch` holds one block.
        unsafe { (kernels.by_vector)(product, row, rows, scratch.as_mut_ptr()) };
    });
}

unsafe fn strip_product(kernels: &Kernels, threads: usize, product: &Product) {
    // Rows are shared first, four at a time. Then a thread reads whole rows
    // of the right operand, which the CPU fetches ahead.
    let rows = run_length(product.rows, threads, 4);
    let down = product.rows.div_ceil(rows);
    let columns = run_length(product.columns, threads.div_ceil(down), STRIP_SHARE);
    let across = product.columns.div_ceil(columns);
    share(threads, across * down, &|task| {
        let (row, column) = (task / across * rows, task % across * columns);
        let part = Part {
            row,
            rows: rows.min(product.rows - row),
            column,
            columns: columns.min(product.columns - column),
        };
        // SAFETY: tasks take separate rectangles inside the result.
        unsafe { (kernels.strips)(product, part) };
    });
}

thread_local! {
    /// Room for the packed operands of this thread's tasks. It stays between
    /// products, because the system clears each page of a new buffer. It
    /// holds at most [`COLUMN_BLOCK`] columns and one block of rows, each
    /// [`INNER_BLOCK`] deep.
    static PANELS: Cell<Vec<f32>> = const { Cell::new(Vec::new()) };
}

/// Each task computes a rectangle of the result from panels it packs
/// itself. Handing packed panels from one core to another would cost more
/// than packing some of them twice.
unsafe fn packed_product(kernels: &Kernels, threads: usize, product: &Product) {
    let whole = Part {
        row: 0,
        rows: product.rows,
        column: 0,
        columns: product.columns,
    };
    if threads == 1 {
        // SAFETY: the one task writes the whole result.
        return unsafe { packed_part(kernels, product, whole) };
    }
    // Two tasks for each thread, so a thread that starts late or runs
    // slowly does not hold up the others for long.
    let tasks = 2 * threads;
    let by_columns = product.columns >= product.rows;
    let (len, unit) = if by_columns {
        (product.columns, kernels.tile_columns)
    } else {
        (product.rows, kernels.tile_rows)
    };
    let run = run_length(len, tasks, unit);
    share(threads, len.div_ceil(run), &|task| {
        let start = task * run;
        let count = run.min(len - start);
        let part = if by_columns {
            Part {
                column: start,
                columns: count,
                ..whole
            }
        } else {
            Part {
                row: start,
                rows: count,
                ..whole
            }
        };
        // SAFETY: tasks take separate runs of rows or columns.
        unsafe { packed_part(kernels, product, part) };
    });
}

unsafe fn packed_part(kernels: &Kernels, product: &Product, part: Part) {
    let depth = INNER_BLOCK.min(product.inner);
    let wide = COLUMN_BLOCK
        .min(part.columns)
        .next_multiple_of(kernels.tile_columns);
    let row_block = ROW_BLOCK_TILES * kernels.tile_rows;
    let mut panels = PANELS.take();
    panels.reserve((wide + row_block) * depth + PANEL_SLACK);
    let right = panels.as_mut_ptr();
    // SAFETY: the buffer has room for the columns, then a block of rows, and
    // every block below lies in `part`.
    unsafe {
        let left = right.add(wide * depth);
        for start in (0..part.columns).step_by(COLUMN_BLOCK) {
            let columns = Part {
                column: part.column + start,
                columns: COLUMN_BLOCK.min(part.columns - start),
                ..part
            };
            for first in (0..product.inner).step_by(INNER_BLOCK) {
                let depth = INNER_BLOCK.min(product.inner - first);
                (kernels.pack_right)(product, first, depth, columns, right);
                for start in (0..part.rows).step_by(row_block) {
                    let block = Part {
                        row: part.row + start,
                        rows: row_block.min(part.rows - start),
                        ..columns
                    };
                    (kernels.packed_block)(product, first, depth, block, right, left);
                }
            }
        }
    }
    PANELS.set(panels);
}

/// Copies `depth` rows of the right operand from `first` on, the columns of
/// `part`, into panels one tile wide. A panel holds a row of the tile's
/// columns for each inner index. The last panel is filled up with zeros.
#[inline(always)]
unsafe fn pack_right<L: Lanes>(
    product: &Product,
    first: usize,
    depth: usize,
    part: Part,
    to: *mut f32,
) {
    unsafe {
        let width = 2 * L::COUNT;
        for k in 0..depth {
            let from = product
                .right
                .add((first + k) * product.columns + part.column);
            for start in (0..part.columns).step_by(width) {
                let (from, to) = (from.add(start), to.add(start * depth + k * width));
                let left = part.columns - start;
                if left >= width {
                    L::store(to, L::load(from));
                    L::store(to.add(L::COUNT), L::load(from.add(L::COUNT)));
                } else {
                    std::ptr::copy_nonoverlapping(from, to, left);
                    std::ptr::write_bytes(to.add(left), 0, width - left);
                }
            }
        }
    }
}

/// Copies `rows` rows of the left operand from `row` on, the inner indexes
/// `first..first + depth`, into a panel `width` rows wide that holds the
/// rows' elements side by side for each inner index. Missing rows are zeros.
///
/// The copy stores whole registers in ascending order, so it may write up
/// to [`PANEL_SLACK`] elements past the panel. The next panel is copied
/// after this one.
#[inline(always)]
unsafe fn pack_left<L: Lanes>(
    product: &Product,
    first: usize,
    depth: usize,
    row: usize,
    rows: usize,
    width: usize,
    to: *mut f32,
) {
    unsafe {
        for group in (0..width).step_by(L::COUNT) {
            for start in (0..depth).step_by(L::COUNT) {
                let count = L::COUNT.min(depth - start);
                let mut square = [L::splat(0.0); 16];
                let filled = rows.saturating_sub(group).min(L::COUNT);
                for (r, register) in square.iter_mut().enumerate().take(filled) {
                    let from = product
                        .left
                        .add((row + group + r) * product.inner + first + start);
                    *register = load_up_to::<L>(from, count);
                }
                L::turn(&mut square);
                for (k, register) in square.iter().enumerate().take(count) {
                    L::store(to.add((start + k) * width + group), *register);
                }
            }
        }
    }
}

/// Adds `depth` products to a tile of `ROWS` rows by two registers of
/// result elements. `left` is a panel `ROWS` rows wide and `right` a panel
/// of the tile's columns.
#[inline(always)]
unsafe fn tile<L: Lanes, const ROWS: usize>(
    depth: usize,
    mut left: *const f32,
    mut right: *const f32,
    output: *mut f32,
    stride: usize,
) {
    unsafe {
        let mut sums = [[L::splat(0.0); 2]; ROWS];
        for (r, sums) in sums.iter_mut().enumerate() {
            let from = output.add(r * stride);
            *sums = [L::load(from), L::load(from.add(L::COUNT))];
        }
        for _ in 0..depth {
            let sources = [L::load(right), L::load(right.add(L::COUNT))];
            for (r, sums) in sums.iter_mut().enumerate() {
                let scale = L::splat(*left.add(r));
                sums[0] = L::fused(sums[0], scale, sources[0]);
                sums[1] = L::fused(sums[1], scale, sources[1]);
            }
            left = left.add(ROWS);
            right = right.add(2 * L::COUNT);
        }
        for (r, sums) in sums.iter().enumerate() {
            let to = output.add(r * stride);
            L::store(to, sums[0]);
            L::store(to.add(L::COUNT), sums[1]);
        }
    }
}

/// Adds the products of the inner indexes `first..first + depth` to `part`
/// of the result. `right` holds the packed columns of `part`, and `scratch`
/// has room for its rows of the left operand.
#[inline(always)]
unsafe fn packed_block<L: Lanes, const ROWS: usize>(
    product: &Product,
    first: usize,
    depth: usize,
    part: Part,
    right: *const f32,
    scratch: *mut f32,
) {
    unsafe {
        for start in (0..part.rows).step_by(ROWS) {
            let rows = ROWS.min(part.rows - start);
            let to = scratch.add(start * depth);
            pack_left::<L>(product, first, depth, part.row + start, rows, ROWS, to);
        }
        let width = 2 * L::COUNT;
        let stride = product.columns;
        for column in (0..part.columns).step_by(width) {
            let columns = width.min(part.columns - column);
            let right = right.add(column * depth);
            for start in (0..part.rows).step_by(ROWS) {
                let rows = ROWS.min(part.rows - start);
                let left = scratch.add(start * depth);
                let output = product
                    .output
                    .add((part.row + start) * stride + part.column + column);
                if rows == ROWS && columns == width {
                    tile::<L, ROWS>(depth, left, right, output, stride);
                    continue;
                }
                // A tile over the edge of the result runs on a copy.
                let mut edge = [0.0_f32; MAX_TILE];
                let halves = [
                    (0, columns.min(L::COUNT)),
                    (L::COUNT, columns.saturating_sub(L::COUNT)),
                ];
                for r in 0..rows {
                    for (at, count) in halves {
                        let sums = load_up_to::<L>(output.add(r * stride + at), count);
                        L::store(edge.as_mut_ptr().add(r * width + at), sums);
                    }
                }
                tile::<L, ROWS>(depth, left, right, edge.as_mut_ptr(), width);
                for r in 0..rows {
                    for (at, count) in halves {
                        let sums = L::load(edge.as_ptr().add(r * width + at));
                        store_up_to::<L>(output.add(r * stride + at), sums, count);
                    }
                }
            }
        }
    }
}

/// Computes `part` of the result from the operands where they lie.
#[inline(always)]
unsafe fn strips<L: Lanes>(product: &Product, part: Part) {
    unsafe {
        for start in (0..part.columns).step_by(STRIP_COLUMNS) {
            let column = part.column + start;
            let columns = STRIP_COLUMNS.min(part.columns - start);
            let end = part.row + part.rows;
            let mut k = 0;
            while k < product.inner {
                let step = match product.inner - k {
                    STRIP_INNER.. => STRIP_INNER,
                    4.. => 4,
                    _ => 1,
                };
                let mut row = part.row;
                while row + 4 <= end {
                    if step == 1 {
                        strip::<L, 4, 1>(product, row, k, column, columns);
                    } else {
                        for k in (k..k + step).step_by(4) {
                            strip::<L, 4, 4>(product, row, k, column, columns);
                        }
                    }
                    row += 4;
                }
                while row < end {
                    match step {
                        1 => strip::<L, 1, 1>(product, row, k, column, columns),
                        4 => strip::<L, 1, 4>(product, row, k, column, columns),
                        _ => strip::<L, 1, STRIP_INNER>(product, row, k, column, columns),
                    }
                    row += 1;
                }
                k += step;
            }
        }
    }
}

/// The first `count` elements in a register that is filled up with zeros.
#[inline(always)]
unsafe fn load_up_to<L: Lanes>(from: *const f32, count: usize) -> L::Register {
    unsafe {
        if count == L::COUNT {
            L::load(from)
        } else {
            L::load_part(from, count)
        }
    }
}

#[inline(always)]
unsafe fn store_up_to<L: Lanes>(to: *mut f32, value: L::Register, count: usize) {
    unsafe {
        if count == L::COUNT {
            L::store(to, value);
        } else {
            L::store_part(to, value, count);
        }
    }
}

/// Adds `INNER` rows of the right operand, scaled, to each of `ROWS` rows
/// of the result, over `columns` columns.
#[inline(always)]
unsafe fn strip<L: Lanes, const ROWS: usize, const INNER: usize>(
    product: &Product,
    row: usize,
    first: usize,
    column: usize,
    columns: usize,
) {
    unsafe {
        let mut scales = [[L::splat(0.0); INNER]; ROWS];
        for (r, scales) in scales.iter_mut().enumerate() {
            for (k, scale) in scales.iter_mut().enumerate() {
                *scale = L::splat(*product.left.add((row + r) * product.inner + first + k));
            }
        }
        let right = product.right.add(first * product.columns + column);
        let output = product.output.add(row * product.columns + column);
        let mut start = 0;
        while start < columns {
            let count = L::COUNT.min(columns - start);
            let mut sources = [L::splat(0.0); INNER];
            for (k, source) in sources.iter_mut().enumerate() {
                *source = load_up_to::<L>(right.add(k * product.columns + start), count);
            }
            for (r, scales) in scales.iter().enumerate() {
                let to = output.add(r * product.columns + start);
                let mut sum = load_up_to::<L>(to, count);
                for k in 0..INNER {
                    sum = L::fused(sum, scales[k], sources[k]);
                }
                store_up_to::<L>(to, sum, count);
            }
            start += count;
        }
    }
}

/// `rows` elements from `row` on of the product with a vector. `scratch`
/// has room for one tile's width of rows by [`INNER_BLOCK`].
#[inline(always)]
unsafe fn by_vector<L: Lanes>(product: &Product, row: usize, rows: usize, scratch: *mut f32) {
    unsafe {
        let width = 2 * L::COUNT;
        for start in (0..rows).step_by(width) {
            let count = width.min(rows - start);
            let mut sums = [0.0_f32; 32];
            for first in (0..product.inner).step_by(INNER_BLOCK) {
                let depth = INNER_BLOCK.min(product.inner - first);
                pack_left::<L>(product, first, depth, row + start, count, width, scratch);
                // The operands trade places: the vector scales the rows.
                let vector = product.right.add(first);
                tile::<L, 1>(depth, vector, scratch, sums.as_mut_ptr(), width);
            }
            std::ptr::copy_nonoverlapping(sums.as_ptr(), product.output.add(row + start), count);
        }
    }
}

#[cfg(test)]
#[path = "array_matmul_tests.rs"]
mod tests;
