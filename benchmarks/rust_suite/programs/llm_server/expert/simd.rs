//! Sixteen numbers at a time: AVX-512, AVX2 with FMA, or plain arrays on every
//! other machine. The kernels are written once over the trait and compiled for each.

/// Sixteen float32 numbers.
///
/// # Safety
/// The methods may only run where the processor has the instructions of the
/// type, and the pointers must be good for sixteen numbers.
pub unsafe trait Simd: Copy {
    /// How many rows the matrix kernel takes at once.
    const ROWS: usize;
    /// How many queries the attention kernels take at once.
    const QUERIES: usize;

    unsafe fn splat(x: f32) -> Self;
    unsafe fn load(from: *const f32) -> Self;
    unsafe fn store(self, to: *mut f32);
    unsafe fn add(self, other: Self) -> Self;
    unsafe fn sub(self, other: Self) -> Self;
    unsafe fn mul(self, other: Self) -> Self;
    unsafe fn div(self, other: Self) -> Self;
    unsafe fn max(self, other: Self) -> Self;
    unsafe fn min(self, other: Self) -> Self;
    /// `self * a + b`
    unsafe fn mul_add(self, a: Self, b: Self) -> Self;
    /// The nearest whole numbers, and two to their power.
    unsafe fn round_power(self) -> (Self, Self);

    #[inline(always)]
    unsafe fn array(self) -> [f32; 16] {
        let mut out = [0.0; 16];
        self.store(out.as_mut_ptr());
        out
    }

    #[inline(always)]
    unsafe fn sum(self) -> f32 {
        let x = self.array();
        let mut four = [0.0; 4];
        for i in 0..16 {
            four[i % 4] += x[i];
        }
        (four[0] + four[2]) + (four[1] + four[3])
    }

    #[inline(always)]
    unsafe fn highest(self) -> f32 {
        let x = self.array();
        let mut four = [f32::MIN; 4];
        for i in 0..16 {
            four[i % 4] = if x[i] > four[i % 4] {
                x[i]
            } else {
                four[i % 4]
            };
        }
        four[0].max(four[1]).max(four[2]).max(four[3])
    }

    /// `e^self`, off by about one part in 10^7.
    #[inline(always)]
    unsafe fn exp(self) -> Self {
        self.min(Self::splat(88.0)).exp_low()
    }

    /// The same for numbers below 88. Very low ones give almost zero.
    #[inline(always)]
    unsafe fn exp_low(self) -> Self {
        let x = self.max(Self::splat(-87.0));
        let (n, power) = x.mul(Self::splat(std::f32::consts::LOG2_E)).round_power();
        // ln 2 in two parts, so that the first product is exact.
        let r = n.mul_add(Self::splat(-0.693_359_4), x);
        let r = n.mul_add(Self::splat(2.121_944_4e-4), r);
        r.exp_part().mul(power)
    }

    /// `e^self` for numbers from -0.35 to 0.35.
    #[inline(always)]
    unsafe fn exp_part(self) -> Self {
        let p = Self::splat(1.987_569_1e-4);
        let p = p.mul_add(self, Self::splat(1.398_2e-3));
        let p = p.mul_add(self, Self::splat(8.333_452e-3));
        let p = p.mul_add(self, Self::splat(4.166_579_6e-2));
        let p = p.mul_add(self, Self::splat(1.666_666_6e-1));
        let p = p.mul_add(self, Self::splat(0.5));
        let p = p.mul_add(self, Self::splat(1.0));
        p.mul_add(self, Self::splat(1.0))
    }
}

/// Plain arrays, which the compiler puts in the registers that every machine has.
#[derive(Clone, Copy)]
pub struct Plain([f32; 16]);

macro_rules! each {
    ($i:ident => $value:expr) => {{
        let mut out = [0.0; 16];
        let mut $i = 0;
        while $i < 16 {
            out[$i] = $value;
            $i += 1;
        }
        Plain(out)
    }};
}

unsafe impl Simd for Plain {
    const ROWS: usize = 2;
    const QUERIES: usize = 2;

    #[inline(always)]
    unsafe fn splat(x: f32) -> Self {
        Self([x; 16])
    }
    #[inline(always)]
    unsafe fn load(from: *const f32) -> Self {
        Self(from.cast::<[f32; 16]>().read())
    }
    #[inline(always)]
    unsafe fn store(self, to: *mut f32) {
        to.cast::<[f32; 16]>().write(self.0);
    }
    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        each!(i => self.0[i] + other.0[i])
    }
    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        each!(i => self.0[i] - other.0[i])
    }
    #[inline(always)]
    unsafe fn mul(self, other: Self) -> Self {
        each!(i => self.0[i] * other.0[i])
    }
    #[inline(always)]
    unsafe fn div(self, other: Self) -> Self {
        each!(i => self.0[i] / other.0[i])
    }
    #[inline(always)]
    unsafe fn max(self, other: Self) -> Self {
        each!(i => if self.0[i] > other.0[i] { self.0[i] } else { other.0[i] })
    }
    #[inline(always)]
    unsafe fn min(self, other: Self) -> Self {
        each!(i => if self.0[i] < other.0[i] { self.0[i] } else { other.0[i] })
    }
    #[inline(always)]
    unsafe fn mul_add(self, a: Self, b: Self) -> Self {
        each!(i => self.0[i] * a.0[i] + b.0[i])
    }
    #[inline(always)]
    unsafe fn round_power(self) -> (Self, Self) {
        // Adding this number moves the whole part to the lowest bits.
        const SHIFT: f32 = 12_582_912.0;
        let moved = self.add(Self::splat(SHIFT));
        let whole = moved.sub(Self::splat(SHIFT));
        let power = each!(i => {
            let n = moved.0[i].to_bits().wrapping_sub(SHIFT.to_bits());
            f32::from_bits(n.wrapping_add(127) << 23)
        });
        (whole, power)
    }
}

#[cfg(target_arch = "x86_64")]
pub use x86::{Avx2, Avx512};

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    use super::Simd;

    #[derive(Clone, Copy)]
    pub struct Avx512(__m512);

    unsafe impl Simd for Avx512 {
        const ROWS: usize = 12;
        const QUERIES: usize = 12;

        #[inline(always)]
        unsafe fn splat(x: f32) -> Self {
            Self(_mm512_set1_ps(x))
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> Self {
            Self(_mm512_loadu_ps(from))
        }
        #[inline(always)]
        unsafe fn store(self, to: *mut f32) {
            _mm512_storeu_ps(to, self.0);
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
        unsafe fn round_power(self) -> (Self, Self) {
            let n = _mm512_cvtps_epi32(self.0);
            let power = _mm512_slli_epi32::<23>(_mm512_add_epi32(n, _mm512_set1_epi32(127)));
            (
                Self(_mm512_cvtepi32_ps(n)),
                Self(_mm512_castsi512_ps(power)),
            )
        }
        #[inline(always)]
        unsafe fn exp_low(self) -> Self {
            // Without a rounding in between, one product with ln 2 is exact enough.
            let x = _mm512_max_ps(self.0, _mm512_set1_ps(-87.0));
            let n = _mm512_mul_ps(x, _mm512_set1_ps(std::f32::consts::LOG2_E));
            let n = _mm512_roundscale_ps::<0>(n);
            let r = _mm512_fnmadd_ps(n, _mm512_set1_ps(std::f32::consts::LN_2), x);
            Self(_mm512_scalef_ps(Self(r).exp_part().0, n))
        }
        #[inline(always)]
        unsafe fn sum(self) -> f32 {
            _mm512_reduce_add_ps(self.0)
        }
        #[inline(always)]
        unsafe fn highest(self) -> f32 {
            _mm512_reduce_max_ps(self.0)
        }
    }

    #[derive(Clone, Copy)]
    pub struct Avx2(__m256, __m256);

    unsafe impl Simd for Avx2 {
        const ROWS: usize = 3;
        const QUERIES: usize = 4;

        #[inline(always)]
        unsafe fn splat(x: f32) -> Self {
            Self(_mm256_set1_ps(x), _mm256_set1_ps(x))
        }
        #[inline(always)]
        unsafe fn load(from: *const f32) -> Self {
            Self(_mm256_loadu_ps(from), _mm256_loadu_ps(from.add(8)))
        }
        #[inline(always)]
        unsafe fn store(self, to: *mut f32) {
            _mm256_storeu_ps(to, self.0);
            _mm256_storeu_ps(to.add(8), self.1);
        }
        #[inline(always)]
        unsafe fn add(self, other: Self) -> Self {
            Self(
                _mm256_add_ps(self.0, other.0),
                _mm256_add_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn sub(self, other: Self) -> Self {
            Self(
                _mm256_sub_ps(self.0, other.0),
                _mm256_sub_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn mul(self, other: Self) -> Self {
            Self(
                _mm256_mul_ps(self.0, other.0),
                _mm256_mul_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn div(self, other: Self) -> Self {
            Self(
                _mm256_div_ps(self.0, other.0),
                _mm256_div_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn max(self, other: Self) -> Self {
            Self(
                _mm256_max_ps(self.0, other.0),
                _mm256_max_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn min(self, other: Self) -> Self {
            Self(
                _mm256_min_ps(self.0, other.0),
                _mm256_min_ps(self.1, other.1),
            )
        }
        #[inline(always)]
        unsafe fn mul_add(self, a: Self, b: Self) -> Self {
            Self(
                _mm256_fmadd_ps(self.0, a.0, b.0),
                _mm256_fmadd_ps(self.1, a.1, b.1),
            )
        }
        #[inline(always)]
        unsafe fn round_power(self) -> (Self, Self) {
            let (a, b) = (_mm256_cvtps_epi32(self.0), _mm256_cvtps_epi32(self.1));
            let bias = _mm256_set1_epi32(127);
            let power = |n| _mm256_castsi256_ps(_mm256_slli_epi32::<23>(_mm256_add_epi32(n, bias)));
            (
                Self(_mm256_cvtepi32_ps(a), _mm256_cvtepi32_ps(b)),
                Self(power(a), power(b)),
            )
        }
    }
}
