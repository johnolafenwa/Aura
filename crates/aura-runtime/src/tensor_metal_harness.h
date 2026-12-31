// Runs Metal kernels on the CPU for the tests: the words of the Metal
// shading language that `tensor_metal_helpers.metal` and the generated
// kernels use, as C++.
//
// Each thread of a group is a coroutine, so a barrier is a real one and a
// sum over a SIMD group reads what 32 threads wrote. A group whose threads
// do not all reach the same barrier stops the test.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <ucontext.h>
#include <utility>

typedef unsigned char uchar;
typedef unsigned short ushort;
typedef unsigned int uint;
typedef unsigned long ulong;
#define device
#define threadgroup
#define constant static const
#define thread
#define AURA_INLINE static inline
#define AURA_KERNEL static
#define AURA_MEMORY
#define AURA_LOCAL
#define AURA_SHARED static
#define AURA_PLACE
#define AURA_UNROLL
#define log1pf aura_log1p
#define erff aura_erf

template <class To, class From> static inline To as_type(From from) {
    static_assert(sizeof(To) == sizeof(From), "as_type keeps the size");
    To to;
    memcpy(&to, &from, sizeof(To));
    return to;
}
static inline float half_to_float(ushort h) {
    const uint sign = (uint)(h & 0x8000u) << 16, exponent = (h >> 10) & 0x1Fu, fraction = h & 0x3FFu;
    if (exponent == 0) {
        const float small = (float)fraction * 5.9604644775390625e-8f;
        return sign ? -small : small;
    }
    if (exponent == 31) return as_type<float>(sign | 0x7F800000u | fraction << 13);
    return as_type<float>(sign | (exponent + 112) << 23 | fraction << 13);
}
static inline ushort float_to_half(float f) {
    const uint bits = as_type<uint>(f), sign = (bits >> 16) & 0x8000u, fraction = bits & 0x7FFFFFu;
    const int exponent = (int)((bits >> 23) & 0xFF), half = exponent - 112;
    if (exponent == 255) return (ushort)(sign | 0x7C00u | (fraction ? 0x200u | fraction >> 13 : 0));
    if (half >= 31) return (ushort)(sign | 0x7C00u);
    if (half < -10) return (ushort)sign;
    const uint whole = half <= 0 ? fraction | 0x800000u : (uint)half << 23 | fraction;
    const uint shift = half <= 0 ? (uint)(14 - half) : 13;
    const uint kept = whole >> shift, rest = whole & ((1u << shift) - 1), middle = 1u << (shift - 1);
    return (ushort)(sign | (kept + (rest > middle || (rest == middle && (kept & 1)) ? 1 : 0)));
}
struct half {
    ushort bits;
    half() = default;
    explicit half(float value) : bits(float_to_half(value)) {}
    operator float() const { return half_to_float(bits); }
};
struct aura_h {
    ushort bits;
    aura_h() = default;
    aura_h(float value) : bits(float_to_half(value)) {}
    operator float() const { return half_to_float(bits); }
};
struct aura_b {
    ushort bits;
    aura_b() = default;
    aura_b(float value) {
        const uint word = as_type<uint>(value);
        bits = value != value ? (ushort)(word >> 16 | 0x40u) : (ushort)((word + 0x7FFFu + (word >> 16 & 1u)) >> 16);
    }
    operator float() const { return as_type<float>((uint)bits << 16); }
};

struct uint3 {
    uint x, y, z;
    uint3() = default;
    uint3(uint x, uint y, uint z) : x(x), y(y), z(z) {}
};
template <class T> struct aura_vector {
    T x, y, z, w;
    aura_vector() = default;
    explicit aura_vector(T all) : x(all), y(all), z(all), w(all) {}
    aura_vector(T x, T y, T z, T w) : x(x), y(y), z(z), w(w) {}
    template <class U>
    explicit aura_vector(const aura_vector<U>& from) : x((T)from.x), y((T)from.y), z((T)from.z), w((T)from.w) {}
    T operator[](int at) const { return at == 0 ? x : at == 1 ? y : at == 2 ? z : w; }
};
typedef aura_vector<float> float4;
typedef aura_vector<half> half4;
typedef aura_vector<uint> uint4;
typedef aura_vector<ushort> ushort4;
typedef aura_vector<uchar> uchar4;
static inline float4 operator+(float4 a, float4 b) { return float4(a.x + b.x, a.y + b.y, a.z + b.z, a.w + b.w); }
static inline float4 operator*(float4 a, float s) { return float4(a.x * s, a.y * s, a.z * s, a.w * s); }
static inline float4 operator-(float4 a, float s) { return float4(a.x - s, a.y - s, a.z - s, a.w - s); }
static inline uint4 operator<<(uint4 a, int s) { return uint4(a.x << s, a.y << s, a.z << s, a.w << s); }
static inline float aura_fma(float a, float b, float c) { return fmaf(a, b, c); }
static inline float4 aura_fma(float4 a, float4 b, float4 c) {
    return float4(fmaf(a.x, b.x, c.x), fmaf(a.y, b.y, c.y), fmaf(a.z, b.z, c.z), fmaf(a.w, b.w, c.w));
}
static inline float dot(float4 a, float4 b) { return a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w; }
static inline uint min(uint a, uint b) { return a < b ? a : b; }
static inline ulong clz(ulong value) { return value == 0 ? 64 : (ulong)__builtin_clzl(value); }
static inline ulong mulhi(ulong a, ulong b) { return (ulong)((unsigned __int128)a * b >> 64); }
#define fma aura_fma
#define exp expf
#define log logf
#define cos cosf
#define sqrt sqrtf
#define fabs fabsf
#define copysign copysignf

typedef uint atomic_uint;
enum { memory_order_relaxed };
static inline uint atomic_load_explicit(const uint* at, int) { return *at; }
static inline void atomic_store_explicit(uint* at, uint value, int) { *at = value; }
static inline uint atomic_fetch_add_explicit(uint* at, uint value, int) {
    const uint old = *at;
    *at += value;
    return old;
}
static inline bool atomic_compare_exchange_weak_explicit(uint* at, uint* old, uint value, int, int) {
    if (*at != *old) {
        *old = *at;
        return false;
    }
    *at = value;
    return true;
}

// The group being run, and its threads.
enum { AURA_THREADS = 256, AURA_STACK = 1 << 17 };
enum aura_state { AURA_GOES, AURA_WAITS_32, AURA_WAITS_ALL, AURA_ENDED };
static uint3 blockIdx;
static uint aura_lane, aura_warp;
static int aura_now;
static ucontext_t aura_main, aura_places[AURA_THREADS];
static char* aura_stacks;
static aura_state aura_states[AURA_THREADS];
static void (*aura_kernel)(void**);
static void** aura_buffers;

static inline void aura_yield(aura_state state) {
    const int self = aura_now;
    aura_states[self] = state;
    swapcontext(&aura_places[self], &aura_main);
}
enum class mem_flags { mem_none, mem_threadgroup };
static inline void threadgroup_barrier(mem_flags) { aura_yield(AURA_WAITS_ALL); }
static inline void simdgroup_barrier(mem_flags) { aura_yield(AURA_WAITS_32); }
// A thread writes its number into one of two places in turn, since the
// first threads go on to the next sum before the last ones read this one.
static float aura_slots[2][AURA_THREADS];
static uchar aura_turns[AURA_THREADS];
static inline float simd_sum(float value) {
    const int self = aura_now, first = self / 32 * 32, turn = aura_turns[self] ^= 1;
    aura_slots[turn][self] = value;
    simdgroup_barrier(mem_flags::mem_none);
    float sum = 0.0f;
    for (int lane = 0; lane < 32; lane++) sum += aura_slots[turn][first + lane];
    return sum;
}

// The matrices a SIMD group shares. Lane zero does the work of all.
struct simdgroup_float8x8 {
    float at[8][8];
};
template <class T, int N> static inline simdgroup_float8x8 make_filled_simdgroup_matrix(T value) {
    simdgroup_float8x8 made;
    for (int i = 0; i < 64; i++) made.at[i / 8][i % 8] = value;
    return made;
}
static inline void simdgroup_load(simdgroup_float8x8& to, const float* from, ulong row) {
    if (aura_lane != 0) return;
    for (int r = 0; r < 8; r++)
        for (int c = 0; c < 8; c++) to.at[r][c] = from[r * row + c];
}
static inline void simdgroup_store(const simdgroup_float8x8& from, float* to, ulong row) {
    if (aura_lane != 0) return;
    for (int r = 0; r < 8; r++)
        for (int c = 0; c < 8; c++) to[r * row + c] = from.at[r][c];
}
static inline void simdgroup_multiply_accumulate(simdgroup_float8x8& to, const simdgroup_float8x8& a,
                                                 const simdgroup_float8x8& b, const simdgroup_float8x8& c) {
    if (aura_lane != 0) return;
    simdgroup_float8x8 made = c;
    for (int r = 0; r < 8; r++)
        for (int k = 0; k < 8; k++)
            for (int i = 0; i < 8; i++) made.at[r][i] += a.at[r][k] * b.at[k][i];
    to = made;
}

static void aura_enter() {
    aura_kernel(aura_buffers);
    aura_yield(AURA_ENDED);
}
// Runs `groups` groups of 256 threads.
static void aura_run(void (*kernel)(void**), void** buffers, uint groups) {
    aura_kernel = kernel;
    aura_buffers = buffers;
    if (!aura_stacks) aura_stacks = (char*)malloc((size_t)AURA_THREADS * AURA_STACK);
    for (uint group = 0; group < groups; group++) {
        blockIdx = uint3(group, 0, 0);
        for (int t = 0; t < AURA_THREADS; t++) {
            getcontext(&aura_places[t]);
            aura_places[t].uc_stack.ss_sp = aura_stacks + (size_t)t * AURA_STACK;
            aura_places[t].uc_stack.ss_size = AURA_STACK;
            aura_places[t].uc_link = &aura_main;
            makecontext(&aura_places[t], aura_enter, 0);
            aura_states[t] = AURA_GOES;
        }
        for (;;) {
            int ended = 0, waiting = 0;
            bool moved = false;
            for (int first = 0; first < AURA_THREADS; first += 32) {
                int together = 0;
                for (int t = first; t < first + 32; t++) {
                    if (aura_states[t] == AURA_GOES) {
                        moved = true;
                        aura_now = t;
                        aura_lane = (uint)t % 32;
                        aura_warp = (uint)t / 32;
                        swapcontext(&aura_main, &aura_places[t]);
                    }
                    together += aura_states[t] == AURA_WAITS_32;
                    waiting += aura_states[t] == AURA_WAITS_ALL;
                    ended += aura_states[t] == AURA_ENDED;
                }
                if (together == 32) {
                    for (int t = first; t < first + 32; t++) aura_states[t] = AURA_GOES;
                } else if (together != 0) {
                    fprintf(stderr, "%d of the 32 threads of a SIMD group reached a barrier\n", together);
                    abort();
                }
            }
            if (ended == AURA_THREADS) break;
            if (waiting == AURA_THREADS) {
                for (int t = 0; t < AURA_THREADS; t++) aura_states[t] = AURA_GOES;
            } else if (!moved) {
                fprintf(stderr, "%d threads of a group reached a barrier and %d ended\n", waiting, ended);
                abort();
            }
        }
    }
}
template <class... Args, size_t... Places>
static void aura_call(void (*kernel)(Args...), void** buffers, std::index_sequence<Places...>) {
    kernel(static_cast<Args>(buffers[Places])...);
}
template <class... Args> static void aura_call(void (*kernel)(Args...), void** buffers) {
    aura_call(kernel, buffers, std::index_sequence_for<Args...>());
}
// What a test calls to run the kernel `NAME`.
#define AURA_ENTRY(NAME) \
    static void NAME##_call(void** buffers) { aura_call(NAME, buffers); } \
    extern "C" void NAME##_run(void** buffers, uint groups) { aura_run(NAME##_call, buffers, groups); }
