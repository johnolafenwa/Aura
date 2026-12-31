// The functions the Metal kernels of a plan call. `tensor_metal_codegen.rs`
// puts them before the kernels it writes. The tests compile the same text
// as C++ and run it on the CPU, so it names no Metal function that the
// harness of `tensor_metal_harness.h` does not have.

// The words the generators shared with CUDA use. A launch is groups of
// 256 threads, which are eight SIMD groups of 32: a block of eight warps.
#define blockDim uint3(256, 1, 1)
#define threadIdx uint3(aura_warp * 32 + aura_lane, 0, 0)
#define atomicAdd aura_add
#define AURA_WAIT threadgroup_barrier(mem_flags::mem_threadgroup);
#define AURA_LANE const int t = (int)(aura_warp * 32 + aura_lane);
#define AURA_PHASE(CALL) CALL; AURA_WAIT
#define AURA_LAST(CALL) CALL;
#define AURA_WARP_LANE(LANES) const int t = (int)aura_lane; \
    const long lane = (long)blockIdx.x * 8 + aura_warp; \
    if (lane >= LANES) return;
#define AURA_WARP_PHASE(CALL) CALL; simdgroup_barrier(mem_flags::mem_threadgroup);
#define AURA_LANES(T, NAME, COUNT) T NAME[COUNT]
#define AURA_OWN(NAME) NAME
#define AURA_SAME(NAME) NAME
#define AURA_EACH
#define AURA_WARP const int t = (int)aura_lane; const int warp = (int)aura_warp;
#define AURA_SUM(NAME, COUNT) AURA_UNROLL for (int i = 0; i < COUNT; i++) NAME[i] = simd_sum(NAME[i]);

// Aura's `minimum` and `maximum` give a NaN when either operand is one and
// order `-0.0` below `0.0`.
AURA_INLINE float aura_min_f(float a, float b) {
    if (a != a) return a;
    if (b != b) return b;
    if (a == b) return as_type<uint>(a) >> 31 ? a : b;
    return a < b ? a : b;
}
AURA_INLINE float aura_max_f(float a, float b) {
    if (a != a) return a;
    if (b != b) return b;
    if (a == b) return as_type<uint>(a) >> 31 ? b : a;
    return a > b ? a : b;
}
AURA_INLINE ulong aura_bits(long seed, ulong index) {
    ulong bits = (ulong)seed * 0x9E3779B97F4A7C15UL + index * 0xD1B54A32D192ED03UL + 0x9E3779B97F4A7C15UL;
    bits = (bits ^ (bits >> 30)) * 0xBF58476D1CE4E5B9UL;
    bits = (bits ^ (bits >> 27)) * 0x94D049BB133111EBUL;
    return bits ^ (bits >> 31);
}
AURA_INLINE float aura_unit_f(long seed, ulong index) {
    return (float)(uint)(aura_bits(seed, index) >> 40) * 5.9604644775390625e-8f;
}
// The cosine of an angle from 0 to 2 pi, within about one unit in the last
// place of 1. Metal's own may be four away, which a normal then doubles.
AURA_INLINE float aura_cos(float angle) {
    const float quarters = floor(angle * 0.636619772367581f + 0.5f);
    const float rest = fma(-quarters, -4.371139000186241e-8f, fma(-quarters, 1.5707963705062866f, angle));
    const float s = rest * rest;
    const float sine = fma(rest * s, fma(fma(-1.9515295891e-4f, s, 8.3321608736e-3f), s, -1.6666654611e-1f), rest);
    const float cosine = fma(s * s, fma(fma(2.443315711809948e-5f, s, -1.388731625493765e-3f), s, 4.166664568298827e-2f),
                             fma(-0.5f, s, 1.0f));
    const int turn = (int)quarters & 3;
    const float value = (turn & 1) ? sine : cosine;
    return (turn == 1 || turn == 2) ? -value : value;
}
AURA_INLINE float aura_normal_f(long seed, ulong index) {
    const float first = aura_unit_f(seed, 2 * index), second = aura_unit_f(seed, 2 * index + 1);
    return sqrt(-2.0f * log(1.0f - first)) * aura_cos(6.283185307179586f * second);
}
// The error function, within about one unit in the last place.
AURA_INLINE float aura_erf(float x) {
    const float t = fabs(x), s = x * x;
    if (t > 0.927734375f) {
        float r = fma(-1.72853470e-5f, t, 3.83197126e-4f);
        const float u = fma(-3.88396438e-3f, t, 2.42546219e-2f);
        r = fma(r, s, u);
        r = fma(r, t, -1.06777877e-1f);
        r = fma(r, t, -6.34846687e-1f);
        r = fma(r, t, -1.28717512e-1f);
        r = fma(r, t, -t);
        return copysign(1.0f - exp(r), x);
    }
    float r = -5.96761703e-4f;
    r = fma(r, s, 4.99119423e-3f);
    r = fma(r, s, -2.67681349e-2f);
    r = fma(r, s, 1.12819925e-1f);
    r = fma(r, s, -3.76125336e-1f);
    r = fma(r, s, 1.28379166e-1f);
    return x != x ? x : fma(r, x, x);
}
// The logarithm of `1 + x`, by Kahan's correction.
AURA_INLINE float aura_log1p(float x) {
    const float u = 1.0f + x;
    return u == 1.0f ? x : log(u) * (x / (u - 1.0f));
}

// Adds into memory other threads add into. A GPU of Apple adds 32-bit
// words in one step. A float is added by trying until no other thread
// changed it, and a 64-bit word as two halves with the carry between.
AURA_INLINE void aura_add(device float* to, float value) {
    device atomic_uint* at = (device atomic_uint*)to;
    uint old = atomic_load_explicit(at, memory_order_relaxed);
    while (!atomic_compare_exchange_weak_explicit(at, &old, as_type<uint>(as_type<float>(old) + value),
                                                  memory_order_relaxed, memory_order_relaxed)) {
    }
}
AURA_INLINE void aura_add(device int* to, int value) {
    atomic_fetch_add_explicit((device atomic_uint*)to, (uint)value, memory_order_relaxed);
}
AURA_INLINE void aura_add(device long* to, long value) {
    device atomic_uint* at = (device atomic_uint*)to;
    const uint low = (uint)(ulong)value, high = (uint)((ulong)value >> 32);
    const uint old = atomic_fetch_add_explicit(at, low, memory_order_relaxed);
    atomic_fetch_add_explicit(at + 1, high + (old + low < old ? 1u : 0u), memory_order_relaxed);
}

// Four elements that are beside each other, at a place that is a multiple
// of four.
AURA_INLINE float4 aura_four(const device float* from) { return *(const device float4*)from; }
AURA_INLINE float4 aura_four(const device aura_h* from) {
    return float4(as_type<half4>(*(const device ushort4*)from));
}
AURA_INLINE float4 aura_four(const device aura_b* from) {
    return as_type<float4>(uint4(*(const device ushort4*)from) << 16);
}

// A few rows of a dense matrix by a few rows of `x`, in one group of 32
// threads. Each thread reads eight elements that are beside each other,
// so a row is read as whole runs of memory.
template <uint ROWS, uint TOKENS, uint INNER, uint XLINE, uint WLINE, int R, int N, class X, class W>
AURA_INLINE void aura_lines(const device X* x, const device W* w, uint row, uint token, uint lane,
                            thread float* sums) {
    float4 parts[R * N];
    AURA_UNROLL for (int i = 0; i < R * N; i++) parts[i] = float4(0.0f);
    for (uint k = lane * 8; k < INNER; k += 256) {
        AURA_UNROLL for (int half_of = 0; half_of < 2; half_of++) {
            const uint at = k + 4 * half_of;
            float4 v[N];
            AURA_UNROLL for (int t = 0; t < N; t++) v[t] = aura_four(x + min(token + t, TOKENS - 1) * XLINE + at);
            AURA_UNROLL for (int r = 0; r < R; r++) {
                const float4 f = aura_four(w + min(row + r, ROWS - 1) * WLINE + at);
                AURA_UNROLL for (int t = 0; t < N; t++) parts[r * N + t] = fma(f, v[t], parts[r * N + t]);
            }
        }
    }
    AURA_UNROLL for (int i = 0; i < R * N; i++) sums[i] = dot(parts[i], float4(1.0f));
}
// Writes the sums of the threads of a group: thread `i` writes product `i`.
template <uint ROWS, uint TOKENS, uint OSTEP, int R, int N, class O>
AURA_INLINE void aura_write_lines(device O* out, uint row, uint token, uint lane, thread float* sums) {
    AURA_UNROLL for (int i = 0; i < R * N; i++) sums[i] = simd_sum(sums[i]);
    AURA_UNROLL for (int r = 0; r < R; r++) {
        AURA_UNROLL for (int t = 0; t < N; t++) {
            if (lane == (uint)((r * N + t) & 31) && row + r < ROWS && token + t < TOKENS)
                out[(token + t) * OSTEP + row + r] = (O)sums[r * N + t];
        }
    }
}

// The tiles of a matrix product. `aura_plain` reads a matrix whose
// elements lie at `line * LINE + k * STEP`, and `aura_coded` a packed one.
// `read` gives the `N` elements of a line from place `k`, with zeros past
// the end of either axis.
template <class T, uint LINES, uint INNER, uint LINE, uint STEP> struct aura_plain {
    typedef T element;
    template <int N> static void read(const device T* from, uint line, uint k, thread float* to) {
        AURA_UNROLL for (int i = 0; i < N; i++)
            to[i] = line < LINES && k + i < INNER ? (float)from[line * LINE + (k + i) * STEP] : 0.0f;
    }
};
// A product of `a`, `ROWS` lines of `INNER`, and `b`, `COLUMNS` lines of
// `INNER`: element (row, column) is the sum over `k` of `a[row][k]` times
// `b[column][k]`. A group of 256 threads makes a tile of `TALL` rows and
// `WIDE` columns. In turn for each 32 places of `k`, the threads read both
// tiles into the memory they share, and each of the eight groups of 32
// multiplies its part of them with the matrix instructions of the GPU.
template <class A, class B, uint ROWS, uint COLUMNS, uint INNER, uint OSTEP, int TALL, int WIDE, class O>
AURA_INLINE void aura_tiles(device O* out, const device typename A::element* a, const device typename B::element* b,
                            uint row, uint column, uint lane, uint warp, threadgroup float* at,
                            threadgroup float* bt, threadgroup float* ct) {
    enum { AN = TALL / 8, BN = WIDE / 8, SR = TALL == 8 ? 1 : 2, SC = 2, ACROSS = WIDE / 16 };
    const uint t = warp * 32 + lane;
    const uint down = warp / ACROSS * SR, across = warp % ACROSS * SC;
    simdgroup_float8x8 sums[SR * SC];
    AURA_UNROLL for (int i = 0; i < SR * SC; i++) sums[i] = make_filled_simdgroup_matrix<float, 8>(0.0f);
    for (uint k = 0; k < INNER; k += 32) {
        const uint aline = t / (32 / AN), aplace = t % (32 / AN) * AN;
        const uint bline = t / (32 / BN), bplace = t % (32 / BN) * BN;
        float af[AN], bf[BN];
        A::template read<AN>(a, row + aline, k + aplace, af);
        B::template read<BN>(b, column + bline, k + bplace, bf);
        threadgroup_barrier(mem_flags::mem_threadgroup);
        AURA_UNROLL for (int i = 0; i < AN; i++) at[aline * 32 + aplace + i] = af[i];
        AURA_UNROLL for (int i = 0; i < BN; i++) bt[(bplace + i) * WIDE + bline] = bf[i];
        threadgroup_barrier(mem_flags::mem_threadgroup);
        AURA_UNROLL for (int part = 0; part < 4; part++) {
            simdgroup_float8x8 am[SR], bm[SC];
            AURA_UNROLL for (int r = 0; r < SR; r++) simdgroup_load(am[r], at + (down + r) * 256 + part * 8, 32);
            AURA_UNROLL for (int c = 0; c < SC; c++) simdgroup_load(bm[c], bt + part * 8 * WIDE + (across + c) * 8, WIDE);
            AURA_UNROLL for (int r = 0; r < SR; r++) {
                AURA_UNROLL for (int c = 0; c < SC; c++)
                    simdgroup_multiply_accumulate(sums[r * SC + c], am[r], bm[c], sums[r * SC + c]);
            }
        }
    }
    AURA_UNROLL for (int r = 0; r < SR; r++) {
        AURA_UNROLL for (int c = 0; c < SC; c++)
            simdgroup_store(sums[r * SC + c], ct + (down + r) * 8 * WIDE + (across + c) * 8, WIDE);
    }
    threadgroup_barrier(mem_flags::mem_threadgroup);
    AURA_UNROLL for (uint i = t; i < TALL * WIDE; i += 256) {
        const uint r = row + i / WIDE, c = column + i % WIDE;
        if (r < ROWS && c < COLUMNS) out[r * OSTEP + c] = (O)ct[i];
    }
}

// One group of 32 elements of a packed matrix. `FORMAT` is the number of
// `tensor_quant.rs`, and the others are the words at which the high bits
// of the codes, the scales and the steps start. An element is its code
// times a scale less an offset.
AURA_INLINE float aura_half(uint bits) { return (float)as_type<half>((ushort)bits); }
template <int FORMAT, uint LINES, uint INNER, uint HIGH, uint SCALES, uint STEPS> struct aura_coded {
    typedef int element;
    enum { BITS = FORMAT == 8 ? 8 : FORMAT == 13 ? 5 : FORMAT == 14 ? 6 : 4, SIDES = FORMAT == 14 ? 2 : 1 };
    uint low[FORMAT == 8 ? 8 : 4], high[2];
    float scale[2], offset[2];
    void load(const device uint* w, uint group) {
        if (FORMAT == 8) {
            const uint4 a = *(const device uint4*)(w + 8 * group), b = *(const device uint4*)(w + 8 * group + 4);
            AURA_UNROLL for (int i = 0; i < 4; i++) { low[i] = a[i]; low[BITS / 8 * 4 + i] = b[i]; }
        } else {
            const uint4 a = *(const device uint4*)(w + 4 * group);
            AURA_UNROLL for (int i = 0; i < 4; i++) low[i] = a[i];
        }
        if (FORMAT == 13) high[0] = w[HIGH + group];
        if (FORMAT == 14) { high[0] = w[HIGH + 2 * group]; high[1] = w[HIGH + 2 * group + 1]; }
        const device ushort* steps = (const device ushort*)(w + STEPS);
        const uint block = group >> 3, place = group & 7;
        if (FORMAT == 12 || FORMAT == 13) {
            const uint4 v = *(const device uint4*)(w + SCALES + 4 * block);
            const ulong s = (ulong)(v.w & 0xFFFFu) << 32 | v.y, o = (ulong)(v.w >> 16) << 32 | v.z;
            scale[0] = aura_half(v.x & 0xFFFFu) * (float)((uint)(s >> (6 * place)) & 63u);
            offset[0] = aura_half(v.x >> 16) * (float)((uint)(o >> (6 * place)) & 63u);
        } else if (FORMAT == 14) {
            const float step = aura_half(steps[block]);
            const device char* scales = (const device char*)(w + SCALES);
            AURA_UNROLL for (int i = 0; i < 2; i++) {
                scale[i] = step * (float)scales[2 * group + i];
                offset[i] = scale[i] * 32.0f;
            }
        } else {
            scale[0] = aura_half(steps[group]);
            offset[0] = scale[0] * (float)(1 << (BITS - 1));
        }
    }
    // The codes of the eight elements from place `8 * k`, as two sets of
    // four: the first four and the last four of an 8-bit matrix, and the
    // even and the odd ones of the others.
    void codes(int k, thread float4& first, thread float4& second) const {
        if (FORMAT == 8) {
            first = float4(as_type<uchar4>(low[2 * k]));
            second = float4(as_type<uchar4>(low[(2 * k + 1) & 7]));
            return;
        }
        uint a = low[k] & 0x0F0F0F0Fu, b = (low[k] >> 4) & 0x0F0F0F0Fu;
        if (FORMAT == 13) {
            const uint bits = high[0] >> (8 * k);
            a |= spread_one(bits) << 4;
            b |= spread_one(bits >> 1) << 4;
        }
        if (FORMAT == 14) {
            const uint bits = high[k >> 1] >> (16 * (k & 1));
            a |= spread_two(bits) << 4;
            b |= spread_two(bits >> 2) << 4;
        }
        first = float4(as_type<uchar4>(a));
        second = float4(as_type<uchar4>(b));
    }
    // Moves bits 0, 2, 4 and 6 to the lowest bit of a byte each.
    static uint spread_one(uint bits) {
        bits &= 0x55u;
        bits = (bits | bits << 12) & 0x00050005u;
        return (bits | bits << 6) & 0x01010101u;
    }
    // Moves the pairs of bits at 0, 4, 8 and 12 to the bottom of a byte each.
    static uint spread_two(uint bits) {
        bits &= 0x3333u;
        bits = (bits | bits << 8) & 0x00330033u;
        return (bits | bits << 4) & 0x03030303u;
    }
    // Four elements of `x` twice, in the order of `codes`.
    static void deal(float4 a, float4 b, thread float4& first, thread float4& second) {
        first = FORMAT == 8 ? a : float4(a.x, a.z, b.x, b.z);
        second = FORMAT == 8 ? b : float4(a.y, a.w, b.y, b.w);
    }
    void elements(int k, thread float* to) const {
        const int side = SIDES == 2 ? k >> 1 : 0;
        float4 first, second;
        codes(k, first, second);
        first = first * scale[side] - offset[side];
        second = second * scale[side] - offset[side];
        AURA_UNROLL for (int i = 0; i < 4; i++) {
            to[FORMAT == 8 ? i : 2 * i] = first[i];
            to[FORMAT == 8 ? 4 + i : 2 * i + 1] = second[i];
        }
    }
    template <int N> static void read(const device int* from, uint line, uint k, thread float* to) {
        AURA_UNROLL for (int i = 0; i < N; i++) to[i] = 0.0f;
        if (line >= LINES) return;
        aura_coded group;
        group.load((const device uint*)from, line * (INNER / 32) + k / 32);
        AURA_UNROLL for (int i = 0; i < N / 8; i++) group.elements((int)(k % 32) / 8 + i, to + 8 * i);
    }
};
// A few rows of the packed matrix `P` by a few rows of `x`, in one group
// of 32 threads. Each thread reads groups of 32 elements.
template <class P, uint ROWS, uint TOKENS, uint INNER, int R, int N, class X>
AURA_INLINE void aura_coded_lines(const device X* x, const device uint* w, uint row, uint token, uint lane,
                                  thread float* sums) {
    AURA_UNROLL for (int i = 0; i < R * N; i++) sums[i] = 0.0f;
    for (uint g = lane; g < INNER / 32; g += 32) {
        P q[R];
        AURA_UNROLL for (int r = 0; r < R; r++) q[r].load(w, min(row + r, ROWS - 1) * (INNER / 32) + g);
        AURA_UNROLL for (int side = 0; side < P::SIDES; side++) {
            float parts[R * N], total[N];
            AURA_UNROLL for (int i = 0; i < R * N; i++) parts[i] = 0.0f;
            AURA_UNROLL for (int t = 0; t < N; t++) total[t] = 0.0f;
            AURA_UNROLL for (int e = 0; e < 4 / P::SIDES; e++) {
                const int k = side * (4 / P::SIDES) + e;
                float4 first[N], second[N];
                AURA_UNROLL for (int t = 0; t < N; t++) {
                    const device X* from = x + min(token + t, TOKENS - 1) * INNER + 32 * g + 8 * k;
                    P::deal(aura_four(from), aura_four(from + 4), first[t], second[t]);
                    total[t] += dot(first[t] + second[t], float4(1.0f));
                }
                AURA_UNROLL for (int r = 0; r < R; r++) {
                    float4 a, b;
                    q[r].codes(k, a, b);
                    AURA_UNROLL for (int t = 0; t < N; t++)
                        parts[r * N + t] += dot(a, first[t]) + dot(b, second[t]);
                }
            }
            AURA_UNROLL for (int r = 0; r < R; r++) {
                AURA_UNROLL for (int t = 0; t < N; t++)
                    sums[r * N + t] += q[r].scale[side] * parts[r * N + t] - q[r].offset[side] * total[t];
            }
        }
    }
}
// Eight elements of the packed matrix `P`, from place `8 * piece` of `row`.
template <class P, class O>
AURA_INLINE void aura_unpacked(device O* out, const device uint* w, uint row, uint piece, uint inner) {
    P q;
    float f[8];
    q.load(w, row * (inner / 32) + piece / 4);
    q.elements((int)(piece & 3), f);
    AURA_UNROLL for (int i = 0; i < 8; i++) out[i] = (O)f[i];
}

// What the attention kernel calls. See `tensor_paged_codegen.rs`.
template <int N, class T> AURA_INLINE void aura_read(const device T* from, thread float* to) {
    AURA_UNROLL for (int i = 0; i < N; i++) to[i] = (float)from[i];
}

// What the kernel that picks tokens calls. The odds of a token are an
// integer of up to 41 bits, and the GPU adds words of 32 bits between
// threads, so they are added in three parts of 14 bits.
struct aura_pick {
    float height;
    int token, step, cut;
    ulong total;
};
AURA_INLINE void aura_best(threadgroup aura_pick* pick, const threadgroup float* heights, const threadgroup int* tokens) {
    int at = -1;
    for (int t = 0; t < 256; t++) {
        if (tokens[t] < 0) continue;
        if (at < 0 || heights[t] > heights[at] || (heights[t] == heights[at] && tokens[t] < tokens[at])) at = t;
    }
    pick->height = at < 0 ? 0.0f : heights[at];
    pick->token = at < 0 ? 0 : tokens[at];
    pick->cut = 1048575;
}
AURA_INLINE int aura_far(float best, float score, float temperature) {
    const float steps = (best - score) / temperature * 32768.0f;
    return steps < 1048575.0f ? (int)steps : 1048575;
}
AURA_INLINE ulong aura_odds(float best, float score, float temperature) {
    const float odds = exp(-((best - score) / temperature)) * 1099511627776.0f;
    return odds == odds ? (ulong)odds : 0UL;
}
AURA_INLINE void aura_count(threadgroup atomic_uint* counts, threadgroup atomic_uint* parts, int step, ulong odds) {
    atomic_fetch_add_explicit(counts + step, 1u, memory_order_relaxed);
    atomic_fetch_add_explicit(parts + 3 * step, (uint)odds & 0x3FFFu, memory_order_relaxed);
    atomic_fetch_add_explicit(parts + 3 * step + 1, (uint)(odds >> 14) & 0x3FFFu, memory_order_relaxed);
    atomic_fetch_add_explicit(parts + 3 * step + 2, (uint)(odds >> 28), memory_order_relaxed);
}
AURA_INLINE ulong aura_counted(threadgroup atomic_uint* parts, int step) {
    return (ulong)atomic_load_explicit(parts + 3 * step, memory_order_relaxed)
        + ((ulong)atomic_load_explicit(parts + 3 * step + 1, memory_order_relaxed) << 14)
        + ((ulong)atomic_load_explicit(parts + 3 * step + 2, memory_order_relaxed) << 28);
}
AURA_INLINE void aura_clear(threadgroup atomic_uint* counts, threadgroup atomic_uint* parts, int t) {
    for (int b = t; b < 1024; b += 256) atomic_store_explicit(counts + b, 0u, memory_order_relaxed);
    for (int b = t; b < 3072; b += 256) atomic_store_explicit(parts + b, 0u, memory_order_relaxed);
}
AURA_INLINE void aura_by_count(threadgroup aura_pick* pick, threadgroup atomic_uint* counts, ulong most) {
    ulong sum = 0;
    int step = 0;
    while (step < 1023) {
        const uint here = atomic_load_explicit(counts + step, memory_order_relaxed);
        if (sum + here >= most) break;
        sum += here;
        step++;
    }
    pick->step = step;
    pick->total = sum;
}
AURA_INLINE void aura_cut_count(threadgroup aura_pick* pick, threadgroup atomic_uint* counts,
                                threadgroup atomic_uint* parts, threadgroup ulong* odds, ulong most) {
    ulong sum = pick->total, kept = 0;
    int part = 0;
    while (part < 1023) {
        const uint here = atomic_load_explicit(counts + part, memory_order_relaxed);
        if (sum + here >= most) break;
        sum += here;
        part++;
    }
    pick->cut = pick->step * 1024 + part;
    for (int b = 0; b <= part; b++) kept += aura_counted(parts, b);
    odds[pick->step] = kept;
    for (int b = pick->step + 1; b < 1024; b++) odds[b] = 0;
}
AURA_INLINE int aura_width(ulong value) { return 64 - (int)clz(value); }
// `high:low` moved right by `count` places and rounded to the nearest
// integer with ties to even, for a result of 64 bits.
AURA_INLINE ulong aura_rounded(ulong high, ulong low, int count) {
    if (count == 0) return low;
    ulong kept, rest, middle;
    if (count < 64) {
        kept = (high << (64 - count)) | (low >> count);
        rest = low << (64 - count);
        middle = 0;
    } else {
        kept = count == 64 ? high : high >> (count - 64);
        rest = count == 64 ? low : (high << (128 - count)) | (low >> (count - 64));
        middle = count == 64 ? 0 : low << (128 - count);
    }
    const ulong tie = 1UL << 63;
    return kept + (rest > tie || (rest == tie && (middle != 0 || (kept & 1))) ? 1 : 0);
}
// The integer part of `total` times `share`, with the roundings of 64-bit
// floats, which Metal does not have. `share` is at least 0 and below 1.
AURA_INLINE ulong aura_share(ulong total, float share) {
    const uint bits = as_type<uint>(share);
    if ((bits >> 23) == 0 || total == 0) return 0;
    const ulong fraction = (bits & 0x7FFFFFu) | 0x800000u;
    int power = (int)(bits >> 23) - 150;
    const int wide = aura_width(total) - 53;
    ulong whole = total;
    if (wide > 0) {
        whole = aura_rounded(0, total, wide);
        power += wide;
    }
    const ulong low = whole * fraction, high = mulhi(whole, fraction);
    const int more = (high != 0 ? 64 + aura_width(high) : aura_width(low)) - 53;
    ulong product = low;
    if (more > 0) {
        product = aura_rounded(high, low, more);
        power += more;
    }
    return power >= 0 ? product << power : power > -64 ? product >> -power : 0;
}
AURA_INLINE void aura_by_odds(threadgroup aura_pick* pick, const threadgroup ulong* odds, float share) {
    ulong total = 0, sum = 0;
    for (int b = 0; b < 1024; b++) total += odds[b];
    const ulong wanted = aura_share(total, share);
    int step = 0;
    while (step < 1023 && sum + odds[step] < wanted) sum += odds[step++];
    pick->step = step;
    pick->total = wanted - (sum < wanted ? sum : wanted);
}
AURA_INLINE void aura_cut_odds(threadgroup aura_pick* pick, threadgroup atomic_uint* parts) {
    ulong sum = 0;
    int part = 0;
    while (part < 1023) {
        sum += aura_counted(parts, part);
        if (sum >= pick->total) break;
        part++;
    }
    const int cut = pick->step * 1024 + part;
    if (cut < pick->cut) pick->cut = cut;
}
// The float nearest to `(bits + 0.5) / 2^53`, as a 64-bit float rounds the
// sum and a 32-bit one the result.
AURA_INLINE float aura_part(ulong bits) {
    const ulong twice = bits >> 52 ? 2 * (bits + (bits & 1)) : 2 * bits + 1;
    const int more = aura_width(twice) - 24;
    if (more <= 0) return (float)(uint)twice * 5.5511151231257827e-17f;
    // Two powers of two, each a float.
    return (float)(uint)aura_rounded(0, twice, more) * as_type<float>((uint)(127 + more) << 23) * 5.5511151231257827e-17f;
}
