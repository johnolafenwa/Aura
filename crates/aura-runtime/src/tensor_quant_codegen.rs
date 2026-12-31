//! CUDA C for the operations on packed matrices.
//!
//! One warp multiplies a few rows of the matrix by a few tokens. Its
//! threads read groups of 32 elements that are beside each other, so a
//! row is read as whole runs of memory. Warps that share rows are in one
//! block, so rows read for one tile of tokens are in the cache for the
//! next.
//!
//! A code becomes a `float` without a conversion: its bits are put at the
//! top of the fraction of `1.0`, which gives `1 + code / 2^bits`. The sum
//! over a group is then put right with the sum of the tokens' elements.
//! The tokens' elements stay floats. They are not rounded to 8 bits, as
//! llama.cpp does.

use super::super::tensor_quant::{Layout, PackedKind, PackedOp};
use super::BLOCK_THREADS;

/// The types and functions the kernels of packed matrices share.
pub(super) const PACKED_PREAMBLE: &str = r#"#ifdef AURA_HOST_HARNESS
struct uint2 { unsigned int x, y; };
struct uint4 { unsigned int x, y, z, w; };
AURA_INLINE float aura_as_f(unsigned int bits) { aura_word word; word.bits = bits; return word.value; }
#define AURA_UNROLL
#else
AURA_INLINE float aura_as_f(unsigned int bits) { return __uint_as_float(bits); }
#define AURA_UNROLL _Pragma("unroll")
#endif
template <bool WIDE> AURA_INLINE void aura_four(const unsigned int* from, unsigned int* to) {
    if (WIDE) {
        const uint4 v = *(const uint4*)from;
        to[0] = v.x; to[1] = v.y; to[2] = v.z; to[3] = v.w;
    } else {
        const uint2 a = ((const uint2*)from)[0], b = ((const uint2*)from)[1];
        to[0] = a.x; to[1] = a.y; to[2] = b.x; to[3] = b.y;
    }
}
template <class T> AURA_INLINE void aura_eight(const T* from, float* to) {
    AURA_UNROLL for (int i = 0; i < 8; i++) to[i] = (float)from[i];
}
AURA_INLINE void aura_eight(const float* from, float* to) {
    AURA_UNROLL for (int i = 0; i < 4; i++) {
        const uint2 v = ((const uint2*)from)[i];
        to[2 * i] = aura_as_f(v.x); to[2 * i + 1] = aura_as_f(v.y);
    }
}
AURA_INLINE void aura_eight(const aura_h* from, float* to) {
    AURA_UNROLL for (int i = 0; i < 2; i++) {
        const uint2 v = ((const uint2*)from)[i];
        to[4 * i] = aura_h2f((unsigned short)v.x); to[4 * i + 1] = aura_h2f((unsigned short)(v.x >> 16));
        to[4 * i + 2] = aura_h2f((unsigned short)v.y); to[4 * i + 3] = aura_h2f((unsigned short)(v.y >> 16));
    }
}
AURA_INLINE void aura_eight(const aura_b* from, float* to) {
    AURA_UNROLL for (int i = 0; i < 2; i++) {
        const uint2 v = ((const uint2*)from)[i];
        to[4 * i] = aura_as_f(v.x << 16); to[4 * i + 1] = aura_as_f(v.x & 0xFFFF0000u);
        to[4 * i + 2] = aura_as_f(v.y << 16); to[4 * i + 3] = aura_as_f(v.y & 0xFFFF0000u);
    }
}
AURA_INLINE unsigned int aura_moved(unsigned int word, int from, int to) {
    return from <= to ? word << (to - from) : word >> (from - to);
}
template <int FORMAT, unsigned int HIGH, unsigned int SCALES, unsigned int STEPS, bool WIDE>
struct aura_packed {
    static const int BITS = FORMAT == 8 ? 8 : FORMAT == 13 ? 5 : FORMAT == 14 ? 6 : 4;
    static const int SIDES = FORMAT == 14 ? 2 : 1;
    unsigned int low[8], high[2];
    float scale[2], offset[2];
    __device__ __forceinline__ void load(const unsigned int* w, unsigned int group) {
        if (FORMAT == 8) {
            aura_four<WIDE>(w + 8 * group, low);
            aura_four<WIDE>(w + 8 * group + 4, low + 4);
        } else {
            aura_four<WIDE>(w + 4 * group, low);
        }
        if (FORMAT == 13) high[0] = w[HIGH + group];
        if (FORMAT == 14) {
            const uint2 v = *(const uint2*)(w + HIGH + 2 * group);
            high[0] = v.x; high[1] = v.y;
        }
        const unsigned short* steps = (const unsigned short*)(w + STEPS);
        const unsigned int block = group >> 3, place = group & 7u;
        if (FORMAT == 12 || FORMAT == 13) {
            unsigned int v[4];
            aura_four<WIDE>(w + SCALES + 4 * block, v);
            const unsigned long long s = (unsigned long long)(v[3] & 0xFFFFu) << 32 | v[1];
            const unsigned long long o = (unsigned long long)(v[3] >> 16) << 32 | v[2];
            scale[0] = aura_h2f((unsigned short)v[0]) * (float)((unsigned int)(s >> (6 * place)) & 63u);
            offset[0] = aura_h2f((unsigned short)(v[0] >> 16)) * (float)((unsigned int)(o >> (6 * place)) & 63u);
        } else if (FORMAT == 14) {
            const float step = aura_h2f(steps[block]);
            const signed char* scales = (const signed char*)(w + SCALES);
            AURA_UNROLL for (int i = 0; i < 2; i++) {
                scale[i] = step * (float)scales[2 * group + i];
                offset[i] = scale[i] * 32.0f;
            }
        } else {
            scale[0] = aura_h2f(steps[group]);
            offset[0] = scale[0] * (float)(1 << (BITS - 1));
        }
    }
    __device__ __forceinline__ void codes(int k, float* f) const {
        AURA_UNROLL for (int i = 0; i < 8; i++) {
            unsigned int bits;
            if (FORMAT == 8) {
                bits = aura_moved(low[2 * k + (i >> 2)], 8 * (i & 3), 15) & 0x7F8000u;
            } else {
                bits = aura_moved(low[k], 4 * i, 23 - BITS) & (15u << (23 - BITS));
                if (FORMAT == 13) bits |= aura_moved(high[0], 8 * k + i, 22) & (1u << 22);
                if (FORMAT == 14) bits |= aura_moved(high[k >> 1], 2 * (8 * (k & 1) + i), 21) & (3u << 21);
            }
            f[i] = aura_as_f(0x3F800000u | bits);
        }
    }
    __device__ __forceinline__ void elements(int k, float* f) const {
        const int side = SIDES == 2 ? k >> 1 : 0;
        codes(k, f);
        AURA_UNROLL for (int i = 0; i < 8; i++) {
            const float code = (f[i] - 1.0f) * (float)(1 << BITS);
            if (FORMAT == 12 || FORMAT == 13) f[i] = scale[side] * code - offset[side];
            else f[i] = scale[side] * (code - (float)(1 << (BITS - 1)));
        }
    }
};
template <class P, unsigned int ROWS, unsigned int INNER, unsigned int TOKENS, int R, int T, class X>
AURA_INLINE void aura_product_part(int lane, unsigned int row, unsigned int token, const X* x, const unsigned int* w, float* sums) {
    AURA_UNROLL for (int i = 0; i < R * T; i++) sums[i] = 0.0f;
    for (unsigned int g = lane; g < INNER / 32; g += 32) {
        P q[R];
        float part[R * T], total[T];
        AURA_UNROLL for (int r = 0; r < R; r++) q[r].load(w, (row + r < ROWS ? row + r : ROWS - 1) * (INNER / 32) + g);
        AURA_UNROLL for (int k = 0; k < 4; k++) {
            const int side = P::SIDES == 2 ? k >> 1 : 0;
            if (k % (4 / P::SIDES) == 0) {
                AURA_UNROLL for (int i = 0; i < R * T; i++) part[i] = 0.0f;
                AURA_UNROLL for (int t = 0; t < T; t++) total[t] = 0.0f;
            }
            float v[T][8];
            AURA_UNROLL for (int t = 0; t < T; t++) {
                aura_eight(x + (unsigned long long)(token + t < TOKENS ? token + t : TOKENS - 1) * INNER + 32 * g + 8 * k, v[t]);
                AURA_UNROLL for (int i = 0; i < 8; i++) total[t] += v[t][i];
            }
            AURA_UNROLL for (int r = 0; r < R; r++) {
                float f[8];
                q[r].codes(k, f);
                AURA_UNROLL for (int t = 0; t < T; t++) {
                    AURA_UNROLL for (int i = 0; i < 8; i++) part[r * T + t] = fmaf(f[i], v[t][i], part[r * T + t]);
                }
            }
            if ((k + 1) % (4 / P::SIDES) == 0) {
                AURA_UNROLL for (int r = 0; r < R; r++) {
                    const float whole = q[r].scale[side] * (float)(1 << P::BITS);
                    const float less = whole + q[r].offset[side];
                    AURA_UNROLL for (int t = 0; t < T; t++)
                        sums[r * T + t] += fmaf(whole, part[r * T + t], -less * total[t]);
                }
            }
        }
    }
}
template <class P, unsigned int ROWS, unsigned int INNER, unsigned int TOKENS, int R, int T, class O, class X>
AURA_INLINE void aura_product(O* out, const X* x, const unsigned int* w) {
    const unsigned int tiles = (TOKENS + T - 1) / T;
    const unsigned int warp = blockIdx.x * 8 + (threadIdx.x >> 5), lane = threadIdx.x & 31u;
    const unsigned int row = warp / tiles * R, token = warp % tiles * T;
    if (row >= ROWS) return;
    float sums[R * T];
#ifdef AURA_HOST_HARNESS
    if (lane != 0) return;
    for (int i = 0; i < R * T; i++) sums[i] = 0.0f;
    for (int each = 0; each < 32; each++) {
        float part[R * T];
        aura_product_part<P, ROWS, INNER, TOKENS, R, T>(each, row, token, x, w, part);
        for (int i = 0; i < R * T; i++) sums[i] += part[i];
    }
#define AURA_WRITES(PLACE) true
#else
    aura_product_part<P, ROWS, INNER, TOKENS, R, T>((int)lane, row, token, x, w, sums);
    AURA_UNROLL for (int i = 0; i < R * T; i++) {
        AURA_UNROLL for (int step = 16; step > 0; step >>= 1) sums[i] += __shfl_xor_sync(0xFFFFFFFFu, sums[i], step);
    }
#define AURA_WRITES(PLACE) (lane == (unsigned int)(PLACE & 31))
#endif
    AURA_UNROLL for (int r = 0; r < R; r++) {
        AURA_UNROLL for (int t = 0; t < T; t++) {
            if (AURA_WRITES(r * T + t) && row + r < ROWS && token + t < TOKENS)
                out[(unsigned long long)(token + t) * ROWS + row + r] = (O)sums[r * T + t];
        }
    }
}
template <class P, unsigned int INNER, class O>
AURA_INLINE void aura_unpacked(O* out, const unsigned int* w, unsigned long long piece, unsigned long long row) {
    const unsigned int at = (unsigned int)(piece % (INNER / 8));
    P q;
    float f[8];
    q.load(w, (unsigned int)(row * (INNER / 32) + at / 4));
    q.elements((int)(at & 3u), f);
    AURA_UNROLL for (int i = 0; i < 8; i++) out[8 * piece + i] = (O)f[i];
}
"#;

/// A matrix of at most this many bytes may start at any multiple of
/// eight: a run copies its small operands to the device as one piece.
const ALIGNED_ABOVE: usize = 4096;

/// The elements one thread writes of a matrix it unpacks.
const PIECE: usize = 8;

/// The most tokens one warp multiplies at once.
const TILE_TOKENS: usize = 8;

/// The rows of the matrix one warp multiplies.
const TILE_ROWS: usize = 4;

/// The tokens from which a product unpacks the matrix first and leaves
/// the product to cuBLAS, which multiplies halves many times faster than
/// a kernel can, and so repays writing the matrix out.
const UNPACK_FROM: usize = 64;

/// The tokens `setting`, the value of `AURA_TENSOR_UNPACK_FROM`, asks
/// for. Zero never unpacks.
fn unpack_from_setting(setting: Option<&str>) -> usize {
    match setting.and_then(|setting| setting.parse().ok()) {
        Some(0) => usize::MAX,
        Some(tokens) => tokens,
        None => UNPACK_FROM,
    }
}

/// Whether a product of `tokens` rows unpacks the matrix first.
pub(super) fn unpacks(tokens: usize) -> bool {
    static FROM: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    tokens
        >= *FROM.get_or_init(|| {
            unpack_from_setting(std::env::var("AURA_TENSOR_UNPACK_FROM").ok().as_deref())
        })
}

/// The rows and tokens `setting`, the value of
/// `AURA_TENSOR_PACKED_TILE`, gives one warp, as `4x8`.
fn tile_setting(setting: Option<&str>) -> (usize, usize) {
    setting
        .and_then(|setting| setting.split_once('x'))
        .and_then(|(rows, tokens)| rows.parse().ok().zip(tokens.parse().ok()))
        .filter(|(rows, tokens)| (1..=32).contains(rows) && (1..=32).contains(tokens))
        .unwrap_or((TILE_ROWS, TILE_TOKENS))
}

/// The rows and tokens one warp multiplies.
fn tile() -> (usize, usize) {
    static TILE: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    *TILE.get_or_init(|| tile_setting(std::env::var("AURA_TENSOR_PACKED_TILE").ok().as_deref()))
}

/// The C type of the packed matrix of `layout`. A matrix small enough to
/// be copied with others may start at any multiple of eight bytes, so it
/// is read eight bytes at a time.
fn packed_type(layout: &Layout) -> String {
    let [_, high, scales, steps] = layout.starts();
    let wide = layout.words() * 4 > ALIGNED_ABOVE;
    format!(
        "aura_packed<{}, {high}u, {scales}u, {steps}u, {wide}>",
        layout.format as i64
    )
}

/// A kernel's source, and the threads that run it.
pub(super) struct PackedKernel {
    pub(super) source: String,
    pub(super) threads: usize,
}

/// The kernel `name` that computes `op` for a first operand of `count`
/// elements of C type `from`, into elements of C type `to`. `None` when a
/// place in the matrix does not fit the 32 bits the kernels count in.
pub(super) fn kernel(
    name: &str,
    op: &PackedOp,
    count: usize,
    from: &str,
    to: &str,
) -> Option<PackedKernel> {
    let Layout { rows, inner, .. } = op.layout;
    u32::try_from(op.layout.words()).ok()?;
    let packed = packed_type(&op.layout);
    Some(match op.kind {
        PackedKind::Product => {
            let tokens = count / inner;
            u32::try_from(tokens).ok()?;
            let (tile_rows, tile_tokens) = tile();
            let tile = tokens.min(tile_tokens);
            let warps = rows
                .div_ceil(tile_rows)
                .checked_mul(tokens.div_ceil(tile))?;
            u32::try_from(warps).ok()?;
            PackedKernel {
                source: format!(
                    "extern \"C\" __global__ void {name}({to}* out, const {from}* x, const int* w) {{\n    \
                     aura_product<{packed}, {rows}u, {inner}u, {tokens}u, {tile_rows}, {tile}>(out, x, (const unsigned int*)w);\n}}\n"
                ),
                threads: warps.checked_mul(BLOCK_THREADS / 8)?,
            }
        }
        // An index outside the matrix gives zeros. The CPU device reports
        // it.
        PackedKind::Rows => {
            let threads = count.checked_mul(inner / PIECE)?;
            PackedKernel {
                source: format!(
                    "extern \"C\" __global__ void {name}({to}* out, const {from}* picks, const int* w) {{\n    \
                     const unsigned long long j = (unsigned long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                     if (j >= {threads}ULL) return;\n    \
                     const long long row = (long long)picks[j / {pieces}ULL];\n    \
                     if (row < 0 || row >= {rows}LL) {{\n        \
                     for (int i = 0; i < 8; i++) out[8 * j + i] = ({to})0.0f;\n        \
                     return;\n    \
                     }}\n    \
                     aura_unpacked<{packed}, {inner}u>(out, (const unsigned int*)w, j, (unsigned long long)row);\n}}\n",
                    pieces = inner / PIECE,
                ),
                threads,
            }
        }
        PackedKind::Unpack => {
            let threads = rows.checked_mul(inner / PIECE)?;
            PackedKernel {
                source: format!(
                    "extern \"C\" __global__ void {name}({to}* out, const int* w) {{\n    \
                     const unsigned long long j = (unsigned long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                     if (j >= {threads}ULL) return;\n    \
                     aura_unpacked<{packed}, {inner}u>(out, (const unsigned int*)w, j, j / {pieces}ULL);\n}}\n",
                    pieces = inner / PIECE,
                ),
                threads,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::super::tensor_quant::{Format, GROUP};
    use super::*;

    #[test]
    fn a_long_product_unpacks_the_matrix_first() {
        assert_eq!(unpack_from_setting(None), UNPACK_FROM);
        assert_eq!(unpack_from_setting(Some("no number")), UNPACK_FROM);
        assert_eq!(unpack_from_setting(Some("7")), 7);
        assert_eq!(unpack_from_setting(Some("0")), usize::MAX);
    }

    #[test]
    fn a_tile_setting_gives_rows_and_tokens() {
        assert_eq!(tile_setting(Some("2x16")), (2, 16));
        for wrong in [None, Some("2"), Some("0x8"), Some("8x99"), Some("axb")] {
            assert_eq!(tile_setting(wrong), (TILE_ROWS, TILE_TOKENS));
        }
    }

    #[test]
    fn a_matrix_past_32_bit_places_has_no_kernel() {
        let layout = Layout::new(Format::Q8_0, 1 << 26, 512).unwrap();
        let op = PackedOp {
            kind: PackedKind::Unpack,
            layout,
            dtype: 2,
        };
        assert!(kernel("k", &op, 0, "int", "float").is_none());
        assert_eq!(GROUP % PIECE, 0);
    }
}
