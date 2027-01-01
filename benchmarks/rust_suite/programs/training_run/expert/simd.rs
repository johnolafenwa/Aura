//! Vectors of float32 numbers: AVX-512, AVX2 with FMA, or plain arrays on every other
//! machine. The kernels are written once over the trait and compiled for each of them.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// What the processor can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    #[cfg(target_arch = "x86_64")]
    Avx512,
    #[cfg(target_arch = "x86_64")]
    Avx2,
    Plain,
}

pub fn level() -> Level {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx512f") {
            return Level::Avx512;
        }
        if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
            return Level::Avx2;
        }
    }
    Level::Plain
}

/// `WIDTH` numbers.
///
/// # Safety
/// The methods may only run where the processor has the instructions of the type. Pointers must
/// be good for `WIDTH` numbers, or for `count` of them in the methods that take a count, which
/// is between 1 and `WIDTH`.
pub unsafe trait Simd: Copy {
    const WIDTH: usize;
    /// As many states of the random number generator.
    type States: Copy;

    unsafe fn splat(x: f32) -> Self;
    unsafe fn load(from: *const f32) -> Self;
    /// The first `count` numbers, and zeros.
    unsafe fn load_part(from: *const f32, count: usize) -> Self;
    /// The first `count` numbers, and those of `other` in the other places.
    unsafe fn load_or(from: *const f32, count: usize, other: Self) -> Self;
    /// The first `count` numbers of the vector, and zeros.
    unsafe fn part(self, count: usize) -> Self;
    unsafe fn store(self, to: *mut f32);
    unsafe fn store_part(self, to: *mut f32, count: usize);
    unsafe fn add(self, other: Self) -> Self;
    unsafe fn sub(self, other: Self) -> Self;
    unsafe fn mul(self, other: Self) -> Self;
    unsafe fn div(self, other: Self) -> Self;
    unsafe fn sqrt(self) -> Self;
    /// The larger numbers. Where one is NaN, it is that of `other`.
    unsafe fn max(self, other: Self) -> Self;
    /// The smaller numbers. Where one is NaN, it is that of `other`.
    unsafe fn min(self, other: Self) -> Self;
    /// `self * a + b`
    unsafe fn mul_add(self, a: Self, b: Self) -> Self;
    unsafe fn round(self) -> Self;
    /// `self * 2^n` for whole numbers from -126 to 127.
    unsafe fn scale(self, n: Self) -> Self;
    /// 1 where the number is above 0, else 0.
    unsafe fn is_positive(self) -> Self;
    unsafe fn sum(self) -> f32;
    /// The highest number. NaN may count or not.
    unsafe fn highest(self) -> f32;
    /// The transpose of a square with sides of `WIDTH`, whose rows are `row` numbers apart,
    /// written to rows that are `to_row` numbers apart.
    unsafe fn turn(from: *const f32, row: usize, to: *mut f32, to_row: usize);

    unsafe fn states(from: *const u32) -> Self::States;
    /// Each state times `factor`, modulo 2^31 - 1.
    unsafe fn advance(states: Self::States, factor: u32) -> Self::States;
    /// 0 where the state is below `limit`, else `kept`.
    unsafe fn weights(states: Self::States, limit: u32, kept: Self) -> Self;

    #[inline(always)]
    unsafe fn load_some(from: *const f32, count: usize) -> Self {
        if count >= Self::WIDTH {
            Self::load(from)
        } else {
            Self::load_part(from, count)
        }
    }

    #[inline(always)]
    unsafe fn some(self, count: usize) -> Self {
        if count >= Self::WIDTH {
            self
        } else {
            self.part(count)
        }
    }

    #[inline(always)]
    unsafe fn store_some(self, to: *mut f32, count: usize) {
        if count >= Self::WIDTH {
            self.store(to)
        } else {
            self.store_part(to, count)
        }
    }

    /// `e^self`, off by about one part in 10^7. Beyond -87 and 88 it stays the same.
    #[inline(always)]
    unsafe fn exp(self) -> Self {
        let x = Self::splat(-87.0).max(Self::splat(88.0).min(self));
        let n = x.mul(Self::splat(std::f32::consts::LOG2_E)).round();
        // ln 2 in two parts, so that the first product is exact.
        let r = n.mul_add(Self::splat(-0.693_359_4), x);
        let r = n.mul_add(Self::splat(2.121_944_4e-4), r);
        let p = Self::splat(1.987_569_1e-4);
        let p = p.mul_add(r, Self::splat(1.398_2e-3));
        let p = p.mul_add(r, Self::splat(8.333_452e-3));
        let p = p.mul_add(r, Self::splat(4.166_579_6e-2));
        let p = p.mul_add(r, Self::splat(1.666_666_5e-1));
        let p = p.mul_add(r, Self::splat(0.5));
        let p = p.mul_add(r.mul(r), r.add(Self::splat(1.0)));
        p.scale(n)
    }
}

#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub struct Avx512(__m512);

#[cfg(target_arch = "x86_64")]
unsafe impl Simd for Avx512 {
    const WIDTH: usize = 16;
    type States = __m512i;

    #[inline(always)]
    unsafe fn splat(x: f32) -> Self {
        Self(_mm512_set1_ps(x))
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> Self {
        Self(_mm512_loadu_ps(from))
    }
    #[inline(always)]
    unsafe fn load_part(from: *const f32, count: usize) -> Self {
        Self(_mm512_maskz_loadu_ps(((1u32 << count) - 1) as u16, from))
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut f32) {
        _mm512_storeu_ps(to, self.0)
    }
    #[inline(always)]
    unsafe fn store_part(self, to: *mut f32, count: usize) {
        _mm512_mask_storeu_ps(to, ((1u32 << count) - 1) as u16, self.0)
    }
    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        Self(_mm512_add_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        Self(_mm512_sub_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn mul(self, other: Self) -> Self {
        Self(_mm512_mul_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn div(self, other: Self) -> Self {
        Self(_mm512_div_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn sqrt(self) -> Self {
        Self(_mm512_sqrt_ps(self.0))
    }
    #[inline(always)]
    unsafe fn max(self, other: Self) -> Self {
        Self(_mm512_max_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn min(self, other: Self) -> Self {
        Self(_mm512_min_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn mul_add(self, a: Self, b: Self) -> Self {
        Self(_mm512_fmadd_ps(self.0, a.0, b.0))
    }
    #[inline(always)]
    unsafe fn round(self) -> Self {
        Self(_mm512_roundscale_ps::<0>(self.0))
    }
    #[inline(always)]
    unsafe fn scale(self, n: Self) -> Self {
        Self(_mm512_scalef_ps(self.0, n.0))
    }
    #[inline(always)]
    unsafe fn is_positive(self) -> Self {
        let mask = _mm512_cmp_ps_mask::<_CMP_GT_OQ>(self.0, _mm512_setzero_ps());
        Self(_mm512_maskz_mov_ps(mask, _mm512_set1_ps(1.0)))
    }
    #[inline(always)]
    unsafe fn sum(self) -> f32 {
        _mm512_reduce_add_ps(self.0)
    }
    #[inline(always)]
    unsafe fn part(self, count: usize) -> Self {
        Self(_mm512_maskz_mov_ps(((1u32 << count) - 1) as u16, self.0))
    }
    #[inline(always)]
    unsafe fn load_or(from: *const f32, count: usize, other: Self) -> Self {
        Self(_mm512_mask_loadu_ps(
            other.0,
            ((1u32 << count) - 1) as u16,
            from,
        ))
    }
    #[inline(always)]
    unsafe fn highest(self) -> f32 {
        _mm512_reduce_max_ps(self.0)
    }
    #[inline(always)]
    unsafe fn turn(from: *const f32, row: usize, to: *mut f32, to_row: usize) {
        let zero = _mm512_setzero_ps();
        let (mut a, mut b) = ([zero; 16], [zero; 16]);
        for i in 0..16 {
            a[i] = _mm512_loadu_ps(from.add(i * row));
        }
        // Pairs of numbers, then fours, then the four parts of each vector.
        for i in 0..8 {
            b[2 * i] = _mm512_unpacklo_ps(a[2 * i], a[2 * i + 1]);
            b[2 * i + 1] = _mm512_unpackhi_ps(a[2 * i], a[2 * i + 1]);
        }
        for i in 0..4 {
            let j = 4 * i;
            a[j] = _mm512_shuffle_ps::<0x44>(b[j], b[j + 2]);
            a[j + 1] = _mm512_shuffle_ps::<0xee>(b[j], b[j + 2]);
            a[j + 2] = _mm512_shuffle_ps::<0x44>(b[j + 1], b[j + 3]);
            a[j + 3] = _mm512_shuffle_ps::<0xee>(b[j + 1], b[j + 3]);
        }
        for i in 0..4 {
            let low = _mm512_shuffle_f32x4::<0x88>(a[i], a[i + 4]);
            let high = _mm512_shuffle_f32x4::<0xdd>(a[i], a[i + 4]);
            let low2 = _mm512_shuffle_f32x4::<0x88>(a[i + 8], a[i + 12]);
            let high2 = _mm512_shuffle_f32x4::<0xdd>(a[i + 8], a[i + 12]);
            _mm512_storeu_ps(to.add(i * to_row), _mm512_shuffle_f32x4::<0x88>(low, low2));
            _mm512_storeu_ps(
                to.add((i + 4) * to_row),
                _mm512_shuffle_f32x4::<0x88>(high, high2),
            );
            _mm512_storeu_ps(
                to.add((i + 8) * to_row),
                _mm512_shuffle_f32x4::<0xdd>(low, low2),
            );
            _mm512_storeu_ps(
                to.add((i + 12) * to_row),
                _mm512_shuffle_f32x4::<0xdd>(high, high2),
            );
        }
    }
    #[inline(always)]
    unsafe fn states(from: *const u32) -> __m512i {
        _mm512_loadu_si512(from.cast())
    }
    #[inline(always)]
    unsafe fn advance(states: __m512i, factor: u32) -> __m512i {
        let factor = _mm512_set1_epi64(i64::from(factor));
        let modulus = _mm512_set1_epi32(0x7fff_ffff);
        let even = _mm512_mul_epu32(states, factor);
        let odd = _mm512_mul_epu32(_mm512_srli_epi64::<32>(states), factor);
        // The low 31 bits and the rest of each product, which add up to the same remainder.
        let low = _mm512_mask_blend_epi32(0xaaaa, even, _mm512_slli_epi64::<32>(odd));
        let high = _mm512_mask_blend_epi32(
            0xaaaa,
            _mm512_srli_epi64::<31>(even),
            _mm512_slli_epi64::<1>(odd),
        );
        let sum = _mm512_add_epi32(_mm512_and_si512(low, modulus), high);
        _mm512_min_epu32(sum, _mm512_sub_epi32(sum, modulus))
    }
    #[inline(always)]
    unsafe fn weights(states: __m512i, limit: u32, kept: Self) -> Self {
        let mask = _mm512_cmpge_epu32_mask(states, _mm512_set1_epi32(limit as i32));
        Self(_mm512_maskz_mov_ps(mask, kept.0))
    }
}

#[cfg(target_arch = "x86_64")]
#[derive(Clone, Copy)]
pub struct Avx2(__m256);

#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn part_mask(count: usize) -> __m256i {
    const MASKS: [i32; 16] = [-1, -1, -1, -1, -1, -1, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0];
    _mm256_loadu_si256(MASKS.as_ptr().add(8 - count).cast())
}

#[cfg(target_arch = "x86_64")]
unsafe impl Simd for Avx2 {
    const WIDTH: usize = 8;
    type States = __m256i;

    #[inline(always)]
    unsafe fn splat(x: f32) -> Self {
        Self(_mm256_set1_ps(x))
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> Self {
        Self(_mm256_loadu_ps(from))
    }
    #[inline(always)]
    unsafe fn load_part(from: *const f32, count: usize) -> Self {
        Self(_mm256_maskload_ps(from, part_mask(count)))
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut f32) {
        _mm256_storeu_ps(to, self.0)
    }
    #[inline(always)]
    unsafe fn store_part(self, to: *mut f32, count: usize) {
        _mm256_maskstore_ps(to, part_mask(count), self.0)
    }
    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        Self(_mm256_add_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        Self(_mm256_sub_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn mul(self, other: Self) -> Self {
        Self(_mm256_mul_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn div(self, other: Self) -> Self {
        Self(_mm256_div_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn sqrt(self) -> Self {
        Self(_mm256_sqrt_ps(self.0))
    }
    #[inline(always)]
    unsafe fn max(self, other: Self) -> Self {
        Self(_mm256_max_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn min(self, other: Self) -> Self {
        Self(_mm256_min_ps(self.0, other.0))
    }
    #[inline(always)]
    unsafe fn mul_add(self, a: Self, b: Self) -> Self {
        Self(_mm256_fmadd_ps(self.0, a.0, b.0))
    }
    #[inline(always)]
    unsafe fn round(self) -> Self {
        Self(_mm256_round_ps::<0x08>(self.0))
    }
    #[inline(always)]
    unsafe fn scale(self, n: Self) -> Self {
        let bits = _mm256_add_epi32(_mm256_cvtps_epi32(n.0), _mm256_set1_epi32(127));
        Self(_mm256_mul_ps(
            self.0,
            _mm256_castsi256_ps(_mm256_slli_epi32::<23>(bits)),
        ))
    }
    #[inline(always)]
    unsafe fn is_positive(self) -> Self {
        let mask = _mm256_cmp_ps::<_CMP_GT_OQ>(self.0, _mm256_setzero_ps());
        Self(_mm256_and_ps(mask, _mm256_set1_ps(1.0)))
    }
    #[inline(always)]
    unsafe fn sum(self) -> f32 {
        let four = _mm_add_ps(
            _mm256_castps256_ps128(self.0),
            _mm256_extractf128_ps::<1>(self.0),
        );
        let two = _mm_add_ps(four, _mm_movehl_ps(four, four));
        _mm_cvtss_f32(_mm_add_ss(two, _mm_movehdup_ps(two)))
    }
    #[inline(always)]
    unsafe fn part(self, count: usize) -> Self {
        Self(_mm256_and_ps(self.0, _mm256_castsi256_ps(part_mask(count))))
    }
    #[inline(always)]
    unsafe fn load_or(from: *const f32, count: usize, other: Self) -> Self {
        let mask = part_mask(count);
        Self(_mm256_blendv_ps(
            other.0,
            _mm256_maskload_ps(from, mask),
            _mm256_castsi256_ps(mask),
        ))
    }
    #[inline(always)]
    unsafe fn highest(self) -> f32 {
        let four = _mm_max_ps(
            _mm256_castps256_ps128(self.0),
            _mm256_extractf128_ps::<1>(self.0),
        );
        let two = _mm_max_ps(four, _mm_movehl_ps(four, four));
        _mm_cvtss_f32(_mm_max_ss(two, _mm_movehdup_ps(two)))
    }
    #[inline(always)]
    unsafe fn turn(from: *const f32, row: usize, to: *mut f32, to_row: usize) {
        let zero = _mm256_setzero_ps();
        let (mut a, mut b) = ([zero; 8], [zero; 8]);
        for i in 0..8 {
            a[i] = _mm256_loadu_ps(from.add(i * row));
        }
        // Pairs of numbers, then fours, then the two halves of each vector.
        for i in 0..4 {
            b[2 * i] = _mm256_unpacklo_ps(a[2 * i], a[2 * i + 1]);
            b[2 * i + 1] = _mm256_unpackhi_ps(a[2 * i], a[2 * i + 1]);
        }
        for i in 0..2 {
            let j = 4 * i;
            a[j] = _mm256_shuffle_ps::<0x44>(b[j], b[j + 2]);
            a[j + 1] = _mm256_shuffle_ps::<0xee>(b[j], b[j + 2]);
            a[j + 2] = _mm256_shuffle_ps::<0x44>(b[j + 1], b[j + 3]);
            a[j + 3] = _mm256_shuffle_ps::<0xee>(b[j + 1], b[j + 3]);
        }
        for i in 0..4 {
            _mm256_storeu_ps(
                to.add(i * to_row),
                _mm256_permute2f128_ps::<0x20>(a[i], a[i + 4]),
            );
            _mm256_storeu_ps(
                to.add((i + 4) * to_row),
                _mm256_permute2f128_ps::<0x31>(a[i], a[i + 4]),
            );
        }
    }
    #[inline(always)]
    unsafe fn states(from: *const u32) -> __m256i {
        _mm256_loadu_si256(from.cast())
    }
    #[inline(always)]
    unsafe fn advance(states: __m256i, factor: u32) -> __m256i {
        let factor = _mm256_set1_epi64x(i64::from(factor));
        let modulus = _mm256_set1_epi32(0x7fff_ffff);
        let even = _mm256_mul_epu32(states, factor);
        let odd = _mm256_mul_epu32(_mm256_srli_epi64::<32>(states), factor);
        let low = _mm256_blend_epi32::<0xaa>(even, _mm256_slli_epi64::<32>(odd));
        let high =
            _mm256_blend_epi32::<0xaa>(_mm256_srli_epi64::<31>(even), _mm256_slli_epi64::<1>(odd));
        let sum = _mm256_add_epi32(_mm256_and_si256(low, modulus), high);
        _mm256_min_epu32(sum, _mm256_sub_epi32(sum, modulus))
    }
    #[inline(always)]
    unsafe fn weights(states: __m256i, limit: u32, kept: Self) -> Self {
        // States are below 2^31, so signed numbers do.
        let dropped = _mm256_cmpgt_epi32(_mm256_set1_epi32(limit as i32), states);
        Self(_mm256_andnot_ps(_mm256_castsi256_ps(dropped), kept.0))
    }
}

/// Arrays that every compiler can turn into the vectors of its machine.
#[derive(Clone, Copy)]
pub struct Plain([f32; 4]);

impl Plain {
    #[inline(always)]
    fn with(self, other: Self, f: impl Fn(f32, f32) -> f32) -> Self {
        Self(std::array::from_fn(|i| f(self.0[i], other.0[i])))
    }
}

unsafe impl Simd for Plain {
    const WIDTH: usize = 4;
    type States = [u32; 4];

    #[inline(always)]
    unsafe fn splat(x: f32) -> Self {
        Self([x; 4])
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> Self {
        Self(from.cast::<[f32; 4]>().read_unaligned())
    }
    #[inline(always)]
    unsafe fn load_part(from: *const f32, count: usize) -> Self {
        Self(std::array::from_fn(|i| {
            if i < count {
                *from.add(i)
            } else {
                0.0
            }
        }))
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut f32) {
        to.cast::<[f32; 4]>().write_unaligned(self.0)
    }
    #[inline(always)]
    unsafe fn store_part(self, to: *mut f32, count: usize) {
        for i in 0..count.min(4) {
            *to.add(i) = self.0[i];
        }
    }
    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        self.with(other, |a, b| a + b)
    }
    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        self.with(other, |a, b| a - b)
    }
    #[inline(always)]
    unsafe fn mul(self, other: Self) -> Self {
        self.with(other, |a, b| a * b)
    }
    #[inline(always)]
    unsafe fn div(self, other: Self) -> Self {
        self.with(other, |a, b| a / b)
    }
    #[inline(always)]
    unsafe fn sqrt(self) -> Self {
        Self(self.0.map(f32::sqrt))
    }
    #[inline(always)]
    unsafe fn max(self, other: Self) -> Self {
        self.with(other, |a, b| if a > b { a } else { b })
    }
    #[inline(always)]
    unsafe fn min(self, other: Self) -> Self {
        self.with(other, |a, b| if a < b { a } else { b })
    }
    #[inline(always)]
    unsafe fn mul_add(self, a: Self, b: Self) -> Self {
        self.mul(a).add(b)
    }
    #[inline(always)]
    unsafe fn round(self) -> Self {
        // Numbers below 2^22 lose their fraction in the sum.
        const SHIFT: f32 = 12_582_912.0;
        Self(self.0.map(|x| (x + SHIFT) - SHIFT))
    }
    #[inline(always)]
    unsafe fn scale(self, n: Self) -> Self {
        self.with(n, |x, n| {
            x * f32::from_bits(((n as i32 + 127) << 23) as u32)
        })
    }
    #[inline(always)]
    unsafe fn is_positive(self) -> Self {
        Self(self.0.map(|x| if x > 0.0 { 1.0 } else { 0.0 }))
    }
    #[inline(always)]
    unsafe fn sum(self) -> f32 {
        (self.0[0] + self.0[2]) + (self.0[1] + self.0[3])
    }
    #[inline(always)]
    unsafe fn part(self, count: usize) -> Self {
        Self(std::array::from_fn(
            |i| if i < count { self.0[i] } else { 0.0 },
        ))
    }
    #[inline(always)]
    unsafe fn load_or(from: *const f32, count: usize, other: Self) -> Self {
        Self(std::array::from_fn(|i| {
            if i < count {
                *from.add(i)
            } else {
                other.0[i]
            }
        }))
    }
    #[inline(always)]
    unsafe fn highest(self) -> f32 {
        self.0
            .iter()
            .fold(f32::NEG_INFINITY, |a, &b| if b > a { b } else { a })
    }
    #[inline(always)]
    unsafe fn turn(from: *const f32, row: usize, to: *mut f32, to_row: usize) {
        for i in 0..4 {
            for j in 0..4 {
                *to.add(j * to_row + i) = *from.add(i * row + j);
            }
        }
    }
    #[inline(always)]
    unsafe fn states(from: *const u32) -> [u32; 4] {
        from.cast::<[u32; 4]>().read_unaligned()
    }
    #[inline(always)]
    unsafe fn advance(states: [u32; 4], factor: u32) -> [u32; 4] {
        states.map(|state| {
            let product = u64::from(state) * u64::from(factor);
            let sum = (product & 0x7fff_ffff) as u32 + (product >> 31) as u32;
            sum.min(sum.wrapping_sub(0x7fff_ffff))
        })
    }
    #[inline(always)]
    unsafe fn weights(states: [u32; 4], limit: u32, kept: Self) -> Self {
        Self(std::array::from_fn(|i| {
            if states[i] < limit {
                0.0
            } else {
                kept.0[i]
            }
        }))
    }
}

/// Defines a function that picks the version of a kernel for this processor.
///
/// `kernels! { name(a: A) -> R }` needs a generic `unsafe fn name_with<S: Simd>(a: A) -> R`
/// that is always inlined and safe to call where the instructions of `S` are there.
macro_rules! kernels {
    ($($(#[$note:meta])* $public:vis fn $name:ident($($argument:ident: $kind:ty),* $(,)?) $(-> $result:ty)? = $kernel:ident;)*) => {$(
        $(#[$note])*
        #[allow(clippy::too_many_arguments)]
        $public fn $name(level: $crate::simd::Level, $($argument: $kind),*) $(-> $result)? {
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "avx512f")]
            #[allow(clippy::too_many_arguments)]
            unsafe fn avx512($($argument: $kind),*) $(-> $result)? {
                $kernel::<$crate::simd::Avx512>($($argument),*)
            }
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "avx2,fma")]
            #[allow(clippy::too_many_arguments)]
            unsafe fn avx2($($argument: $kind),*) $(-> $result)? {
                $kernel::<$crate::simd::Avx2>($($argument),*)
            }
            // SAFETY: a level is only made where the processor has its instructions.
            unsafe {
                match level {
                    #[cfg(target_arch = "x86_64")]
                    $crate::simd::Level::Avx512 => avx512($($argument),*),
                    #[cfg(target_arch = "x86_64")]
                    $crate::simd::Level::Avx2 => avx2($($argument),*),
                    $crate::simd::Level::Plain => $kernel::<$crate::simd::Plain>($($argument),*),
                }
            }
        }
    )*};
}
pub(crate) use kernels;
