//! Sums of products over rows, for each kind of processor.
//!
//! A function with `#[multiversion]` picks a kernel with `with_kernel!` and
//! hands it to generic code, into which the kernel's functions are inlined.

/// 32 components of 16 bits. The rows of a collection and of centres are
/// made of these, filled up with zeros.
#[derive(Clone, Copy)]
#[repr(align(64))]
pub struct Narrow(pub [i16; 32]);

/// 16 components.
#[derive(Clone, Copy)]
#[repr(align(64))]
pub struct Wide(pub [i32; 16]);

/// 32 components of 8 bits.
#[derive(Clone, Copy)]
#[repr(align(32))]
pub struct Bytes(pub [i8; 32]);

/// Two slices of a call have the same length, which is not 0. No sum of narrow products leaves
/// 32 bits.
///
/// # Safety
///
/// The processor has the features of the kernel.
pub unsafe trait Kernel: Copy {
    unsafe fn narrow_dot(a: &[Narrow], b: &[Narrow]) -> i32;
    unsafe fn narrow_distance(a: &[Narrow], b: &[Narrow]) -> i32;
    /// `step * (a * b_rest + a_rest * b) + a_rest * b_rest`, where `step` is 2 to
    /// the power of `BITS`.
    unsafe fn rest_dot<const BITS: u32>(
        a: &[Narrow],
        a_rest: &[Bytes],
        b: &[Narrow],
        b_rest: &[Bytes],
    ) -> i32;
    unsafe fn wide_dot(a: &[Wide], b: &[Wide]) -> i64;
    unsafe fn wide_distance(a: &[Wide], b: &[Wide]) -> i64;
    unsafe fn bytes_dot(a: &[Bytes], b: &[Narrow]) -> i32;
    unsafe fn bytes_distance(a: &[Bytes], b: &[Narrow]) -> i32;

    /// A lane has two components of each of 16 centres. Adds the squared
    /// distances from two components of a vector, and gives the least sum.
    unsafe fn add_distances(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32;

    /// How many of some ascending keys are less than another.
    #[inline(always)]
    unsafe fn count_less(keys: &[i64], key: i64) -> usize {
        keys.partition_point(|other| *other < key)
    }
}

/// Runs code with the kernel of the version of a `#[multiversion]` function.
macro_rules! with_kernel {
    ($Kernel:ident => $body:expr) => {{
        #[cfg(target_arch = "x86_64")]
        {
            if multiversion::target::target_cfg_f!(target_feature = "avx512bw") {
                type $Kernel = $crate::simd::Avx512;
                return $body;
            }
            if multiversion::target::target_cfg_f!(target_feature = "avx2") {
                type $Kernel = $crate::simd::Avx2;
                return $body;
            }
        }
        type $Kernel = $crate::simd::Portable;
        $body
    }};
}
pub(crate) use with_kernel;

#[derive(Clone, Copy)]
pub struct Portable;

#[inline(always)]
fn sum<A, B>(a: &[A], b: &[B], lane: impl Fn(&A, &B) -> i32) -> i32 {
    a.iter().zip(b).map(|(a, b)| lane(a, b)).sum()
}

#[inline(always)]
fn sum_wide(a: &[Wide], b: &[Wide], product: impl Fn(i32, i32) -> i64) -> i64 {
    let lane = |(a, b): (&Wide, &Wide)| -> i64 {
        a.0.iter().zip(&b.0).map(|(x, y)| product(*x, *y)).sum()
    };
    a.iter().zip(b).map(lane).sum()
}

// SAFETY: needs no features.
unsafe impl Kernel for Portable {
    #[inline(always)]
    unsafe fn narrow_dot(a: &[Narrow], b: &[Narrow]) -> i32 {
        sum(a, b, |a, b| {
            a.0.iter()
                .zip(&b.0)
                .map(|(x, y)| i32::from(*x) * i32::from(*y))
                .sum()
        })
    }

    #[inline(always)]
    unsafe fn narrow_distance(a: &[Narrow], b: &[Narrow]) -> i32 {
        sum(a, b, |a, b| {
            a.0.iter()
                .zip(&b.0)
                .map(|(x, y)| (i32::from(*x) - i32::from(*y)).pow(2))
                .sum()
        })
    }

    #[inline(always)]
    unsafe fn rest_dot<const BITS: u32>(
        a: &[Narrow],
        a_rest: &[Bytes],
        b: &[Narrow],
        b_rest: &[Bytes],
    ) -> i32 {
        let cross = unsafe { Portable::bytes_dot(a_rest, b) + Portable::bytes_dot(b_rest, a) };
        let rests = sum(a_rest, b_rest, |a, b| {
            a.0.iter()
                .zip(&b.0)
                .map(|(x, y)| i32::from(*x) * i32::from(*y))
                .sum()
        });
        (cross << BITS) + rests
    }

    #[inline(always)]
    unsafe fn wide_dot(a: &[Wide], b: &[Wide]) -> i64 {
        sum_wide(a, b, |x, y| i64::from(x) * i64::from(y))
    }

    #[inline(always)]
    unsafe fn wide_distance(a: &[Wide], b: &[Wide]) -> i64 {
        sum_wide(a, b, |x, y| i64::from(x - y) * i64::from(x - y))
    }

    #[inline(always)]
    unsafe fn bytes_dot(a: &[Bytes], b: &[Narrow]) -> i32 {
        sum(a, b, |a, b| {
            a.0.iter()
                .zip(&b.0)
                .map(|(x, y)| i32::from(*x) * i32::from(*y))
                .sum()
        })
    }

    #[inline(always)]
    unsafe fn bytes_distance(a: &[Bytes], b: &[Narrow]) -> i32 {
        sum(a, b, |a, b| {
            a.0.iter()
                .zip(&b.0)
                .map(|(x, y)| (i32::from(*x) - i32::from(*y)).pow(2))
                .sum()
        })
    }

    #[inline(always)]
    unsafe fn add_distances(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32 {
        for (lane, [x, y]) in lanes.iter().zip(vector) {
            for (sum, [a, b]) in sums.0.iter_mut().zip(lane.0.as_chunks().0) {
                let (a, b) = (i32::from(*a) - i32::from(*x), i32::from(*b) - i32::from(*y));
                *sum += a * a + b * b;
            }
        }
        sums.0.iter().fold(i32::MAX, |least, sum| least.min(*sum))
    }
}

#[cfg(target_arch = "x86_64")]
pub use x86::{Avx2, Avx512};

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    use super::{Bytes, Kernel, Narrow, Wide};

    #[derive(Clone, Copy)]
    pub struct Avx2;

    #[derive(Clone, Copy)]
    pub struct Avx512;

    // The types have the alignment that the loads need, and the pointers stay
    // inside them.

    #[inline]
    #[target_feature(enable = "avx2")]
    fn halves(lane: &Narrow) -> [__m256i; 2] {
        let at: *const __m256i = lane.0.as_ptr().cast();
        // SAFETY: see above.
        unsafe { [_mm256_load_si256(at), _mm256_load_si256(at.add(1))] }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn wide_halves(lane: &Wide) -> [__m256i; 2] {
        let at: *const __m256i = lane.0.as_ptr().cast();
        // SAFETY: see above.
        unsafe { [_mm256_load_si256(at), _mm256_load_si256(at.add(1))] }
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn byte_halves(lane: &Bytes) -> [__m256i; 2] {
        let at: *const __m128i = lane.0.as_ptr().cast();
        // SAFETY: see above.
        let halves = unsafe { [_mm_load_si128(at), _mm_load_si128(at.add(1))] };
        halves.map(|half| _mm256_cvtepi8_epi16(half))
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_i32(x: __m256i) -> i32 {
        let x = _mm_add_epi32(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x));
        let x = _mm_add_epi32(x, _mm_shuffle_epi32::<0b01_00_11_10>(x));
        let x = _mm_add_epi32(x, _mm_shuffle_epi32::<0b10_11_00_01>(x));
        _mm_cvtsi128_si32(x)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_i64(x: __m256i) -> i64 {
        let x = _mm_add_epi64(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x));
        _mm_cvtsi128_si64(_mm_add_epi64(x, _mm_unpackhi_epi64(x, x)))
    }

    /// The sum of the products of 8 pairs, in 4 parts.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn products(a: __m256i, b: __m256i) -> __m256i {
        let high = _mm256_mul_epi32(_mm256_srli_epi64::<32>(a), _mm256_srli_epi64::<32>(b));
        _mm256_add_epi64(_mm256_mul_epi32(a, b), high)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_avx2<A, B>(
        a: &[A],
        b: &[B],
        load_a: impl Fn(&A) -> [__m256i; 2],
        load_b: impl Fn(&B) -> [__m256i; 2],
        distance: bool,
    ) -> i32 {
        let half = |a, b| {
            let gap = _mm256_sub_epi16(a, b);
            if distance {
                _mm256_madd_epi16(gap, gap)
            } else {
                _mm256_madd_epi16(a, b)
            }
        };
        let lane = |i: usize| {
            // SAFETY: the callers' slices have the same length.
            let (a, b) = unsafe { (load_a(a.get_unchecked(i)), load_b(b.get_unchecked(i))) };
            _mm256_add_epi32(half(a[0], b[0]), half(a[1], b[1]))
        };
        // Most rows are a single lane.
        let mut total = lane(0);
        for i in 1..a.len() {
            total = _mm256_add_epi32(total, lane(i));
        }
        sum_i32(total)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn sum_wide_avx2(a: &[Wide], b: &[Wide], distance: bool) -> i64 {
        let mut total = _mm256_setzero_si256();
        for (a, b) in a.iter().zip(b) {
            for (a, b) in wide_halves(a).into_iter().zip(wide_halves(b)) {
                let gap = _mm256_sub_epi32(a, b);
                let (a, b) = if distance { (gap, gap) } else { (a, b) };
                total = _mm256_add_epi64(total, products(a, b));
            }
        }
        sum_i64(total)
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn add_distances_avx2(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32 {
        let [mut low, mut high] = wide_halves(sums);
        for (lane, [x, y]) in lanes.iter().zip(vector) {
            let pair = _mm256_set1_epi32(i32::from(*x) & 0xFFFF | i32::from(*y) << 16);
            let [a, b] = halves(lane).map(|half| _mm256_sub_epi16(half, pair));
            low = _mm256_add_epi32(low, _mm256_madd_epi16(a, a));
            high = _mm256_add_epi32(high, _mm256_madd_epi16(b, b));
        }
        let at: *mut __m256i = sums.0.as_mut_ptr().cast();
        // SAFETY: see above.
        unsafe {
            _mm256_store_si256(at, low);
            _mm256_store_si256(at.add(1), high);
        }
        let least = _mm256_min_epi32(low, high);
        let least = _mm_min_epi32(
            _mm256_castsi256_si128(least),
            _mm256_extracti128_si256::<1>(least),
        );
        let least = _mm_min_epi32(least, _mm_shuffle_epi32::<0b01_00_11_10>(least));
        _mm_cvtsi128_si32(_mm_min_epi32(
            least,
            _mm_shuffle_epi32::<0b10_11_00_01>(least),
        ))
    }

    #[inline]
    #[target_feature(enable = "avx2")]
    fn rest_dot_avx2<const BITS: u32>(
        a: &[Narrow],
        a_rest: &[Bytes],
        b: &[Narrow],
        b_rest: &[Bytes],
    ) -> i32 {
        let mut total = _mm256_setzero_si256();
        for ((a, a_rest), (b, b_rest)) in a.iter().zip(a_rest).zip(b.iter().zip(b_rest)) {
            let (a, a_rest) = (halves(a), byte_halves(a_rest));
            let (b, b_rest) = (halves(b), byte_halves(b_rest));
            for i in 0..2 {
                let cross = _mm256_add_epi32(
                    _mm256_madd_epi16(a[i], b_rest[i]),
                    _mm256_madd_epi16(a_rest[i], b[i]),
                );
                let cross = _mm256_sll_epi32(cross, _mm_cvtsi32_si128(BITS as i32));
                total = _mm256_add_epi32(total, cross);
                total = _mm256_add_epi32(total, _mm256_madd_epi16(a_rest[i], b_rest[i]));
            }
        }
        sum_i32(total)
    }

    // SAFETY: the functions need AVX2, as the kernel does.
    unsafe impl Kernel for Avx2 {
        #[inline(always)]
        unsafe fn narrow_dot(a: &[Narrow], b: &[Narrow]) -> i32 {
            unsafe { sum_avx2(a, b, |a| halves(a), |b| halves(b), false) }
        }

        #[inline(always)]
        unsafe fn narrow_distance(a: &[Narrow], b: &[Narrow]) -> i32 {
            unsafe { sum_avx2(a, b, |a| halves(a), |b| halves(b), true) }
        }

        #[inline(always)]
        unsafe fn rest_dot<const BITS: u32>(
            a: &[Narrow],
            a_rest: &[Bytes],
            b: &[Narrow],
            b_rest: &[Bytes],
        ) -> i32 {
            unsafe { rest_dot_avx2::<BITS>(a, a_rest, b, b_rest) }
        }

        #[inline(always)]
        unsafe fn wide_dot(a: &[Wide], b: &[Wide]) -> i64 {
            unsafe { sum_wide_avx2(a, b, false) }
        }

        #[inline(always)]
        unsafe fn wide_distance(a: &[Wide], b: &[Wide]) -> i64 {
            unsafe { sum_wide_avx2(a, b, true) }
        }

        #[inline(always)]
        unsafe fn bytes_dot(a: &[Bytes], b: &[Narrow]) -> i32 {
            unsafe { sum_avx2(a, b, |a| byte_halves(a), |b| halves(b), false) }
        }

        #[inline(always)]
        unsafe fn bytes_distance(a: &[Bytes], b: &[Narrow]) -> i32 {
            unsafe { sum_avx2(a, b, |a| byte_halves(a), |b| halves(b), true) }
        }

        #[inline(always)]
        unsafe fn add_distances(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32 {
            unsafe { add_distances_avx2(sums, lanes, vector) }
        }
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn narrow_lane(lane: &Narrow) -> __m512i {
        // SAFETY: see above.
        unsafe { _mm512_load_si512(lane.0.as_ptr().cast()) }
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn wide_lane(lane: &Wide) -> __m512i {
        // SAFETY: see above.
        unsafe { _mm512_load_si512(lane.0.as_ptr().cast()) }
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn byte_lane(lane: &Bytes) -> __m512i {
        // SAFETY: see above.
        _mm512_cvtepi8_epi16(unsafe { _mm256_load_si256(lane.0.as_ptr().cast()) })
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn sum_avx512<A, B>(
        a: &[A],
        b: &[B],
        load_a: impl Fn(&A) -> __m512i,
        load_b: impl Fn(&B) -> __m512i,
        distance: bool,
    ) -> i32 {
        let lane = |i: usize| {
            // SAFETY: the callers' slices have the same length.
            let (a, b) = unsafe { (load_a(a.get_unchecked(i)), load_b(b.get_unchecked(i))) };
            let gap = _mm512_sub_epi16(a, b);
            if distance {
                _mm512_madd_epi16(gap, gap)
            } else {
                _mm512_madd_epi16(a, b)
            }
        };
        // Most rows are a single lane.
        let mut total = lane(0);
        for i in 1..a.len() {
            total = _mm512_add_epi32(total, lane(i));
        }
        _mm512_reduce_add_epi32(total)
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn rest_dot_avx512<const BITS: u32>(
        a: &[Narrow],
        a_rest: &[Bytes],
        b: &[Narrow],
        b_rest: &[Bytes],
    ) -> i32 {
        let lane = |i: usize| {
            // SAFETY: the callers' slices have the same length.
            let (a, a_rest, b, b_rest) = unsafe {
                (
                    narrow_lane(a.get_unchecked(i)),
                    byte_lane(a_rest.get_unchecked(i)),
                    narrow_lane(b.get_unchecked(i)),
                    byte_lane(b_rest.get_unchecked(i)),
                )
            };
            let cross =
                _mm512_add_epi32(_mm512_madd_epi16(a, b_rest), _mm512_madd_epi16(a_rest, b));
            _mm512_add_epi32(
                _mm512_slli_epi32::<BITS>(cross),
                _mm512_madd_epi16(a_rest, b_rest),
            )
        };
        let mut total = lane(0);
        for i in 1..a.len() {
            total = _mm512_add_epi32(total, lane(i));
        }
        _mm512_reduce_add_epi32(total)
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn sum_wide_avx512(a: &[Wide], b: &[Wide], distance: bool) -> i64 {
        let mut total = _mm512_setzero_si512();
        for (a, b) in a.iter().zip(b) {
            let (a, b) = (wide_lane(a), wide_lane(b));
            let gap = _mm512_sub_epi32(a, b);
            let (a, b) = if distance { (gap, gap) } else { (a, b) };
            let high = _mm512_mul_epi32(_mm512_srli_epi64::<32>(a), _mm512_srli_epi64::<32>(b));
            total = _mm512_add_epi64(total, _mm512_add_epi64(_mm512_mul_epi32(a, b), high));
        }
        _mm512_reduce_add_epi64(total)
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn add_distances_avx512(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32 {
        let mut total = wide_lane(sums);
        for (lane, [x, y]) in lanes.iter().zip(vector) {
            let pair = _mm512_set1_epi32(i32::from(*x) & 0xFFFF | i32::from(*y) << 16);
            let gap = _mm512_sub_epi16(narrow_lane(lane), pair);
            total = _mm512_add_epi32(total, _mm512_madd_epi16(gap, gap));
        }
        // SAFETY: see above.
        unsafe { _mm512_store_si512(sums.0.as_mut_ptr().cast(), total) };
        _mm512_reduce_min_epi32(total)
    }

    #[inline]
    #[target_feature(enable = "avx512f,avx512bw")]
    fn count_less_avx512(keys: &[i64], key: i64) -> usize {
        let wanted = _mm512_set1_epi64(key);
        let (chunks, rest) = keys.as_chunks::<8>();
        let mut count = 0;
        for chunk in chunks {
            // SAFETY: the chunk has 8 keys.
            let chunk = unsafe { _mm512_loadu_si512(chunk.as_ptr().cast()) };
            count += _mm512_cmplt_epi64_mask(chunk, wanted).count_ones();
        }
        // SAFETY: the mask leaves only the rest.
        let rest = unsafe {
            let mask = (1 << rest.len()) - 1;
            _mm512_mask_cmplt_epi64_mask(
                mask,
                _mm512_maskz_loadu_epi64(mask, rest.as_ptr()),
                wanted,
            )
        };
        (count + rest.count_ones()) as usize
    }

    // SAFETY: the functions need AVX-512 F and BW, as the kernel does.
    unsafe impl Kernel for Avx512 {
        #[inline(always)]
        unsafe fn narrow_dot(a: &[Narrow], b: &[Narrow]) -> i32 {
            unsafe { sum_avx512(a, b, |a| narrow_lane(a), |b| narrow_lane(b), false) }
        }

        #[inline(always)]
        unsafe fn narrow_distance(a: &[Narrow], b: &[Narrow]) -> i32 {
            unsafe { sum_avx512(a, b, |a| narrow_lane(a), |b| narrow_lane(b), true) }
        }

        #[inline(always)]
        unsafe fn rest_dot<const BITS: u32>(
            a: &[Narrow],
            a_rest: &[Bytes],
            b: &[Narrow],
            b_rest: &[Bytes],
        ) -> i32 {
            unsafe { rest_dot_avx512::<BITS>(a, a_rest, b, b_rest) }
        }

        #[inline(always)]
        unsafe fn wide_dot(a: &[Wide], b: &[Wide]) -> i64 {
            unsafe { sum_wide_avx512(a, b, false) }
        }

        #[inline(always)]
        unsafe fn wide_distance(a: &[Wide], b: &[Wide]) -> i64 {
            unsafe { sum_wide_avx512(a, b, true) }
        }

        #[inline(always)]
        unsafe fn bytes_dot(a: &[Bytes], b: &[Narrow]) -> i32 {
            unsafe { sum_avx512(a, b, |a| byte_lane(a), |b| narrow_lane(b), false) }
        }

        #[inline(always)]
        unsafe fn bytes_distance(a: &[Bytes], b: &[Narrow]) -> i32 {
            unsafe { sum_avx512(a, b, |a| byte_lane(a), |b| narrow_lane(b), true) }
        }

        #[inline(always)]
        unsafe fn add_distances(sums: &mut Wide, lanes: &[Narrow], vector: &[[i16; 2]]) -> i32 {
            unsafe { add_distances_avx512(sums, lanes, vector) }
        }

        #[inline(always)]
        unsafe fn count_less(keys: &[i64], key: i64) -> usize {
            unsafe { count_less_avx512(keys, key) }
        }
    }
}
