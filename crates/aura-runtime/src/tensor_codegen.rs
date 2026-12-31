//! Turns a tensor [`Plan`] into CUDA C, or into the Metal shading
//! language.
//!
//! The CUDA libraries have no general elementwise operations, so the CUDA
//! device compiles each plan itself. Elementwise steps, with reshapes and
//! permutes, fuse: a chain of them becomes one kernel that reads the
//! leaves and writes one result, with no buffer in between. A reduction
//! fuses the expression it reduces. `matmul` is a call to cuBLAS.
//!
//! A plan holds every shape, so the source has them as constants and the
//! compiled plan is reused for every run of the same expression over the
//! same shapes.
//!
//! Nothing here calls CUDA. `tensor_cuda.rs` compiles the source with
//! NVRTC and runs the actions.
//!
//! The kernels of elementwise steps and reductions are the same text on
//! both devices: the words that differ are macros. The kernels made for
//! one device are in `tensor_metal_codegen.rs` for Metal, and in the
//! `*_codegen.rs` files beside it for CUDA.

use super::tensor_paged::Paged;
use super::tensor_quant::{PackedKind, PackedOp};
use super::{
    tensor_paged_codegen, Narrow, Operation, Plan, Slot, ERF_OPERATION, NEGATE_OPERATION,
    PAIR_OPERATION_BASE, SIGMOID_OPERATION, TANH_OPERATION,
};
use crate::diag::{Diagnostic, Result};
use crate::runtime_value::ArrayDType;
use std::fmt::Write;

#[path = "tensor_quant_codegen.rs"]
mod tensor_quant_codegen;

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[path = "tensor_metal_codegen.rs"]
pub(crate) mod tensor_metal_codegen;

/// One step of running a compiled plan. A buffer number below the plan's
/// slot count is that slot's memory. Higher numbers are scratch.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    /// Launches kernel `name` over `threads` threads. Its first argument is
    /// a new buffer of `bytes` bytes, numbered `output`, and the rest are
    /// the `inputs` buffers in order. `clear` asks for the new buffer to
    /// hold zeros, for a kernel that adds into it.
    Kernel {
        name: String,
        output: usize,
        bytes: usize,
        threads: usize,
        inputs: Vec<usize>,
        clear: bool,
        /// More buffers the kernel writes, each a buffer number and its
        /// bytes. Their pointers follow the first argument.
        more: Vec<(usize, usize)>,
        /// The buffer whose elements the output starts from, for a
        /// kernel that writes some elements and leaves the rest.
        onto: Option<Onto>,
    },
    /// A row-major matrix product of `rows` by `inner` and `inner` by
    /// `columns` matrices into a new buffer numbered `output`. Each pair
    /// is the element offsets of one product's operands, and product `n`
    /// is written at element `n * rows * columns`.
    Matmul {
        left: usize,
        right: usize,
        output: usize,
        bytes: usize,
        double: bool,
        /// The 16-bit float dtype of the matrices, if they have one.
        narrow: Option<Narrow>,
        rows: usize,
        inner: usize,
        columns: usize,
        pairs: Vec<(usize, usize)>,
        /// Whether the left and the right buffer hold each matrix with
        /// its rows and columns swapped, so no kernel copies a transpose.
        swapped: (bool, bool),
        /// When the readers of the products want them beside each other
        /// in wider rows, as the heads of an attention are merged: the
        /// elements from one row of a product to the next, and the
        /// element each product starts at. No kernel then moves them.
        spread: Option<(usize, Vec<usize>)>,
        /// For the left and the right buffer, when its matrices are
        /// parts of wider rows, as the heads of an attention are before
        /// they are split: the elements from one row to the next. The
        /// product reads them where they are.
        wide: (Option<usize>, Option<usize>),
    },
    /// Buffer `output` is buffer `input`: a reshape of memory that
    /// exists moves no element.
    Alias { output: usize, input: usize },
}

/// Memory a kernel's output starts from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Onto {
    pub(crate) buffer: usize,
    /// Whether nothing in the plan reads the buffer but this action. When
    /// no tensor holds it either, the output is the same memory and
    /// nothing is copied.
    pub(crate) taken: bool,
}

impl Action {
    /// The buffers the action reads.
    pub(crate) fn reads(&self) -> Vec<usize> {
        match self {
            Self::Kernel { inputs, onto, .. } => inputs
                .iter()
                .copied()
                .chain(onto.map(|onto| onto.buffer))
                .collect(),
            Self::Matmul { left, right, .. } => vec![*left, *right],
            Self::Alias { input, .. } => vec![*input],
        }
    }

    /// Whether this product's matrices are not one after another, so the
    /// device is given the address of each: the kernel named
    /// [`ADDRESSES_KERNEL`] writes them.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub(crate) fn is_tabled(&self) -> bool {
        matches!(self, Self::Matmul { spread, wide, .. }
            if spread.is_some() || wide.0.is_some() || wide.1.is_some())
    }
}

/// A plan as CUDA C and the actions that run it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Program {
    pub(crate) source: String,
    pub(crate) actions: Vec<Action>,
    /// How many buffer numbers the actions use.
    pub(crate) buffers: usize,
}

/// The helpers every kernel may call. Aura's `minimum` and `maximum` give
/// a NaN when either operand is one and order `-0.0` below `0.0`.
const PREAMBLE: &str = r#"#define AURA_INLINE static __device__ __forceinline__
#define AURA_KERNEL extern "C" __global__
#define AURA_PLACE
#define AURA_MEMORY
#define AURA_LOCAL
#define AURA_MINMAX(NAME, T, ONE, BEFORE) \
    AURA_INLINE T NAME(T a, T b) { \
        if (a != a) return a; \
        if (b != b) return b; \
        bool first = a BEFORE b; \
        if (a == b) first = copysign(ONE, a) BEFORE copysign(ONE, b); \
        return first ? a : b; \
    }
AURA_MINMAX(aura_min_f, float, 1.0f, <)
AURA_MINMAX(aura_min_d, double, 1.0, <)
AURA_MINMAX(aura_max_f, float, 1.0f, >)
AURA_MINMAX(aura_max_d, double, 1.0, >)
AURA_INLINE unsigned long long aura_bits(long long seed, unsigned long long index) {
    unsigned long long bits = (unsigned long long)seed * 0x9E3779B97F4A7C15ULL
        + index * 0xD1B54A32D192ED03ULL + 0x9E3779B97F4A7C15ULL;
    bits = (bits ^ (bits >> 30)) * 0xBF58476D1CE4E5B9ULL;
    bits = (bits ^ (bits >> 27)) * 0x94D049BB133111EBULL;
    return bits ^ (bits >> 31);
}
AURA_INLINE float aura_unit_f(long long seed, unsigned long long index) {
    return (float)(aura_bits(seed, index) >> 40) * 5.9604644775390625e-8f;
}
AURA_INLINE double aura_unit_d(long long seed, unsigned long long index) {
    return (double)(aura_bits(seed, index) >> 11) * 1.1102230246251565e-16;
}
#ifdef AURA_HOST_HARNESS
#define AURA_SHARED
#define AURA_LANE if (threadIdx.x != 0) return;
#define AURA_PHASE(CALL) for (int t = 0; t < 256; t++) { CALL; }
#define AURA_LAST(CALL) for (int t = 0; t < 256; t++) { CALL; }
#define AURA_WARP_LANE(LANES) if (threadIdx.x & 31) return; \
    const long long lane = (long long)blockIdx.x * 8 + (threadIdx.x >> 5); \
    if (lane >= LANES) return;
#define AURA_WARP_PHASE(CALL) for (int t = 0; t < 32; t++) { CALL; }
#else
#define AURA_SHARED __shared__
#define AURA_LANE const int t = threadIdx.x;
#define AURA_PHASE(CALL) CALL; __syncthreads();
#define AURA_LAST(CALL) CALL;
#define AURA_WARP_LANE(LANES) const int t = threadIdx.x & 31; \
    const long long lane = (long long)blockIdx.x * 8 + (threadIdx.x >> 5); \
    if (lane >= LANES) return;
#define AURA_WARP_PHASE(CALL) CALL; __syncwarp();
#endif
AURA_INLINE float aura_normal_f(long long seed, unsigned long long index) {
    float first = aura_unit_f(seed, 2 * index), second = aura_unit_f(seed, 2 * index + 1);
    return sqrtf(-2.0f * logf(1.0f - first)) * cosf(6.283185307179586f * second);
}
AURA_INLINE double aura_normal_d(long long seed, unsigned long long index) {
    double first = aura_unit_d(seed, 2 * index), second = aura_unit_d(seed, 2 * index + 1);
    return sqrt(-2.0 * log(1.0 - first)) * cos(6.283185307179586 * second);
}
"#;

/// The `float16` element, for a plan that has one. A kernel reads it as
/// a `float` and stores a `float` rounded to the nearest half. The GPU
/// converts with one instruction each way. `AURA_SOFT_HALF` asks for the
/// conversion in C that the host tests run.
const HALF_PREAMBLE: &str = r#"#if defined(AURA_HOST_HARNESS) || defined(AURA_SOFT_HALF)
union aura_word { unsigned int bits; float value; };
AURA_INLINE float aura_h2f(unsigned short h) {
    unsigned int sign = (unsigned int)(h & 0x8000u) << 16;
    unsigned int exponent = (h >> 10) & 0x1Fu, fraction = h & 0x3FFu;
    aura_word word;
    if (exponent == 0u) {
        if (fraction == 0u) {
            word.bits = sign;
        } else {
            unsigned int shift = 0u;
            while (!(fraction & 0x400u)) { fraction <<= 1; shift++; }
            word.bits = sign | ((113u - shift) << 23) | ((fraction & 0x3FFu) << 13);
        }
    } else if (exponent == 0x1Fu) {
        word.bits = sign | 0x7F800000u | (fraction << 13);
    } else {
        word.bits = sign | ((exponent + 112u) << 23) | (fraction << 13);
    }
    return word.value;
}
AURA_INLINE unsigned short aura_f2h(float f) {
    aura_word word;
    word.value = f;
    unsigned int sign = (word.bits >> 16) & 0x8000u, fraction = word.bits & 0x007FFFFFu;
    int exponent = (int)((word.bits >> 23) & 0xFFu);
    if (exponent == 0xFF) return (unsigned short)(sign | 0x7C00u | (fraction ? 0x200u | (fraction >> 13) : 0u));
    int half = exponent - 112;
    if (half >= 0x1F) return (unsigned short)(sign | 0x7C00u);
    if (half <= 0) {
        if (half < -10) return (unsigned short)sign;
        unsigned int whole = fraction | 0x00800000u, shift = (unsigned int)(14 - half);
        unsigned int kept = whole >> shift, rest = whole & ((1u << shift) - 1u), middle = 1u << (shift - 1u);
        return (unsigned short)(sign | (kept + ((rest > middle || (rest == middle && (kept & 1u))) ? 1u : 0u)));
    }
    unsigned int kept = ((unsigned int)half << 10) | (fraction >> 13), rest = fraction & 0x1FFFu;
    return (unsigned short)(sign | (kept + ((rest > 0x1000u || (rest == 0x1000u && (kept & 1u))) ? 1u : 0u)));
}
#else
AURA_INLINE float aura_h2f(unsigned short h) {
    float f;
    asm("{  cvt.f32.f16 %0, %1;}\n" : "=f"(f) : "h"(h));
    return f;
}
AURA_INLINE unsigned short aura_f2h(float f) {
    unsigned short h;
    asm("{  cvt.rn.f16.f32 %0, %1;}\n" : "=h"(h) : "f"(f));
    return h;
}
#endif
struct aura_h {
    unsigned short bits;
    aura_h() = default;
    __device__ __forceinline__ aura_h(float value) : bits(aura_f2h(value)) {}
    __device__ __forceinline__ operator float() const { return aura_h2f(bits); }
};
"#;

/// The `bfloat16` element, for a plan that has one: the top half of a
/// `float`, rounded to the nearest with ties to even.
const BRAIN_PREAMBLE: &str = r#"union aura_brain_word { unsigned int bits; float value; };
struct aura_b {
    unsigned short bits;
    aura_b() = default;
    __device__ __forceinline__ aura_b(float value) {
        aura_brain_word word;
        word.value = value;
        bits = value != value ? (unsigned short)((word.bits >> 16) | 0x40u)
            : (unsigned short)((word.bits + 0x7FFFu + ((word.bits >> 16) & 1u)) >> 16);
    }
    __device__ __forceinline__ operator float() const {
        aura_brain_word word;
        word.bits = (unsigned int)bits << 16;
        return word.value;
    }
};
"#;

/// The elements one thread reduces in a stage of a whole reduction.
const STAGE_RUN: usize = 64;

/// The most elements the single thread of a last stage reduces.
const LAST_STAGE: usize = 128;

/// The shortest lane of a last axis that a group of threads reduces.
const SPLIT_LANE: usize = 32;

/// The shortest lane of another axis that a group of threads reduces.
/// Threads beside each other already read memory beside each other
/// there, so a group only pays for a lane long enough to keep one thread
/// busy.
const SPLIT_STRIDED_LANE: usize = 512;

/// The threads that share a lane of `length` elements `inner` apart, or
/// `None` when one thread reduces the lane. On a last axis, threads
/// beside each other then read memory beside each other, which one thread
/// per lane does not do when a lane is a long run of memory.
fn lane_parts(inner: usize, length: usize) -> Option<usize> {
    let shortest = if inner == 1 {
        SPLIT_LANE
    } else {
        SPLIT_STRIDED_LANE
    };
    if length < shortest {
        return None;
    }
    let mut parts = 8_usize;
    while parts
        .checked_mul(parts)
        .is_some_and(|square| square < length)
    {
        let Some(next) = parts.checked_mul(2) else {
            break;
        };
        parts = next;
    }
    Some(parts)
}

/// The shortest lane that one block of threads computes whole: its
/// reductions and the arithmetic that reads them.
const BLOCK_LANE: usize = 64;

/// The partial results one thread folds in the second stage of a
/// reduction inside a block.
const BLOCK_FOLD: usize = 16;

/// The most threads of an elementwise kernel that shares its launch.
const GROUPED_THREADS: usize = 1 << 20;

/// The most buffers the kernels of one launch name. A CUDA launch passes
/// at most 4,096 bytes of arguments.
const GROUPED_POINTERS: usize = 256;

/// The most buffers a host test passes to a kernel one by one.
pub(crate) const HARNESS_POINTERS: usize = 7;

/// Threads in one block of a kernel launch.
pub(crate) const BLOCK_THREADS: usize = 256;
/// The kernel that writes the address of every matrix of a batched
/// product: three tables of `count` byte offsets, each added to the
/// start of its buffer. The device makes the table, since a copy from
/// the host would wait for the kernels already launched.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) const ADDRESSES_KERNEL: &str = "aura_addresses";
const ADDRESSES: &str = "extern \"C\" __global__ void aura_addresses(unsigned long long* out, \
const unsigned long long* offsets, unsigned long long a, unsigned long long b, \
unsigned long long c, unsigned long long count) {
    unsigned long long j = (unsigned long long)blockIdx.x * blockDim.x + threadIdx.x;
    if (j >= 3 * count) return;
    out[j] = (j < count ? a : j < 2 * count ? b : c) + offsets[j];
}
";

/// The threads of a warp, which takes a lane of at most `WARP_LANE`
/// elements.
const WARP_THREADS: usize = 32;
const WARP_LANE: usize = 256;

fn size_overflow(context: &str) -> Diagnostic {
    Diagnostic::coded("AU4005", format!("tensor {context} overflows size limits"))
}

pub(crate) fn checked_mul(left: usize, right: usize, context: &str) -> Result<usize> {
    left.checked_mul(right)
        .ok_or_else(|| size_overflow(context))
}

pub(crate) fn checked_byte_len(count: usize, width: usize, context: &str) -> Result<usize> {
    count
        .checked_mul(width)
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or_else(|| size_overflow(context))
}

/// The C expressions that split the linear index `j` around an axis whose
/// lanes have `length` elements `inner` apart: the lane number before the
/// axis, the place on the axis, and the place after it.
fn split(inner: usize, length: usize) -> Result<(String, String, String)> {
    if inner == 0 || length == 0 {
        return Err(Diagnostic::coded(
            "AU4007",
            "tensor GPU codegen cannot split an empty axis",
        ));
    }
    let span = checked_mul(inner, length, "lane span")?;
    Ok((
        format!("(j / {span}LL)"),
        format!("((j / {inner}LL) % {length}LL)"),
        format!("(j % {inner}LL)"),
    ))
}

/// The C expression for the linear index of the element at `at` on an
/// axis of `length` elements `inner` apart, in the lane `split` names.
fn join(inner: usize, length: usize, lane: &(String, String, String), at: &str) -> String {
    format!(
        "(({} * {length}LL + {at}) * {inner}LL + {})",
        lane.0, lane.2
    )
}

fn inner_of(shape: &[usize], axis: usize) -> Result<usize> {
    shape[axis + 1..]
        .iter()
        .try_fold(1_usize, |product, &dimension| {
            checked_mul(product, dimension, "lane stride")
        })
}

/// The dtype of a plan's value: an `Array` dtype, or `float16`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    Int32,
    Int64,
    Float16,
    Bfloat16,
    Float32,
    Float64,
    Bool,
}

pub(crate) fn dtype_of(code: i64) -> Kind {
    match Narrow::from_code(code) {
        Some(Narrow::Half) => return Kind::Float16,
        Some(Narrow::Brain) => return Kind::Bfloat16,
        None => {}
    }
    match ArrayDType::from_code(code).expect("a plan holds known dtypes") {
        ArrayDType::Int32 => Kind::Int32,
        ArrayDType::Int64 => Kind::Int64,
        ArrayDType::Float32 => Kind::Float32,
        ArrayDType::Float64 => Kind::Float64,
        ArrayDType::Bool => Kind::Bool,
    }
}

/// The bytes of one element of an `Array` dtype on the device.
pub(crate) fn element_bytes(dtype: ArrayDType) -> usize {
    kind_bytes(dtype_of(dtype as i64))
}

pub(crate) fn kind_bytes(kind: Kind) -> usize {
    match kind {
        Kind::Bool => 1,
        Kind::Float16 | Kind::Bfloat16 => 2,
        Kind::Int32 | Kind::Float32 => 4,
        Kind::Int64 | Kind::Float64 => 8,
    }
}

/// The C type of an element in device memory.
pub(crate) fn c_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Int32 => "int",
        Kind::Int64 => "long long",
        Kind::Float16 => "aura_h",
        Kind::Bfloat16 => "aura_b",
        Kind::Float32 => "float",
        Kind::Float64 => "double",
        Kind::Bool => "unsigned char",
    }
}

/// The C type a kernel computes in. A `float16` element is read as a
/// `float`, and a sum of them is kept as one until it is stored.
fn value_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Float16 | Kind::Bfloat16 => "float",
        kind => c_type(kind),
    }
}

/// The bytes of one element of the type a kernel computes in.
fn value_bytes(kind: Kind) -> usize {
    match kind {
        Kind::Float16 | Kind::Bfloat16 => 4,
        kind => kind_bytes(kind),
    }
}

/// The C expression for `value` as an element of `kind`, in the type a
/// kernel computes in: a 16-bit float is rounded to its dtype.
fn stored(kind: Kind, value: &str) -> String {
    match kind {
        Kind::Float16 | Kind::Bfloat16 => format!("(float)({})({value})", c_type(kind)),
        _ => value.to_string(),
    }
}

fn is_float(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Float16 | Kind::Bfloat16 | Kind::Float32 | Kind::Float64
    )
}

/// The row-major stride of each axis of `shape`.
fn strides(shape: &[usize]) -> Result<Vec<usize>> {
    let mut strides = vec![1; shape.len()];
    for axis in (0..shape.len().saturating_sub(1)).rev() {
        strides[axis] = checked_mul(strides[axis + 1], shape[axis + 1], "stride")?;
    }
    Ok(strides)
}

pub(crate) fn len(shape: &[usize]) -> Result<usize> {
    shape.iter().try_fold(1_usize, |product, &dimension| {
        checked_mul(product, dimension, "element count")
    })
}

/// The C expression for coordinate `axis` of the element at linear index
/// `j` of `shape`.
fn coordinate(shape: &[usize], axis: usize) -> Result<String> {
    let stride = strides(shape)?[axis];
    if stride == 0 || shape[axis] == 0 {
        return Err(Diagnostic::coded(
            "AU4007",
            "tensor GPU codegen cannot index an empty axis",
        ));
    }
    // A GPU divides 32-bit integers several times faster than 64-bit
    // ones, and the index of a tensor of fewer than 2^32 elements fits.
    if len(shape)? <= u32::MAX as usize {
        return Ok(match (stride, axis) {
            (1, 0) => "j".to_string(),
            (1, _) => format!("((unsigned)j % {}u)", shape[axis]),
            (_, 0) => format!("((unsigned)j / {stride}u)"),
            _ => format!("(((unsigned)j / {stride}u) % {}u)", shape[axis]),
        });
    }
    Ok(match (stride, axis) {
        (1, 0) => "j".to_string(),
        (1, _) => format!("(j % {}LL)", shape[axis]),
        (_, 0) => format!("(j / {stride}LL)"),
        _ => format!("((j / {stride}LL) % {}LL)", shape[axis]),
    })
}

/// The C expression for the linear index in an operand of shape `from`
/// of the element that broadcasts to linear index `j` of shape `to`.
fn broadcast_index(to: &[usize], from: &[usize]) -> Result<String> {
    if to == from {
        return Ok("j".to_string());
    }
    if len(from)? == 1 {
        return Ok("0".to_string());
    }
    let from_strides = strides(from)?;
    let lead = to.len() - from.len();
    let mut terms = Vec::new();
    for axis in 0..from.len() {
        if from[axis] != 1 {
            terms.push(format!(
                "{} * {}LL",
                coordinate(to, lead + axis)?,
                from_strides[axis]
            ));
        }
    }
    Ok(format!("({})", terms.join(" + ")))
}

/// The linear index in an operand of shape `from` of the element that
/// broadcasts to linear index `index` of shape `to`.
pub(crate) fn broadcast_offset(to: &[usize], from: &[usize], index: usize) -> usize {
    let (to_strides, from_strides) = (
        strides(to).expect("validated shape strides"),
        strides(from).expect("validated shape strides"),
    );
    let lead = to.len() - from.len();
    (0..from.len())
        .filter(|&axis| from[axis] != 1)
        .map(|axis| (index / to_strides[lead + axis]) % to[lead + axis] * from_strides[axis])
        .sum()
}

/// The language the kernels are written in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    Cuda,
    Metal,
}

impl Target {
    /// The most buffers the elementwise kernels of one launch name.
    const fn grouped_pointers(self) -> usize {
        match self {
            Self::Cuda => GROUPED_POINTERS,
            Self::Metal => tensor_metal_codegen::MOST_POINTERS,
        }
    }
}

type LaneKernels = (Vec<Vec<(usize, usize)>>, Vec<bool>);

pub(super) struct Generator<'a> {
    pub(super) plan: &'a Plan,
    pub(super) target: Target,
    /// Whether each slot has a buffer when the steps after it run.
    materialized: Vec<bool>,
    /// The results each kernel writes beside its own: steps only that
    /// kernel reads, which the program keeps.
    beside: Vec<Vec<usize>>,
    /// For an elementwise step whose kernel also reduces its lanes, the
    /// reductions in plan order: each the reduction and the slot the
    /// kernel reads it through.
    lanes: Vec<Vec<(usize, usize)>>,
    /// Whether a slot lives only inside a kernel of `lanes`.
    in_lane: Vec<bool>,
    /// For a reshape that merges the heads of stacked products, the
    /// product that writes it in place.
    spread: Vec<Option<usize>>,
    /// The slots the kernel being emitted holds as one value for a lane.
    held: Vec<usize>,
    /// The places in `actions` of the elementwise kernels, whose launch
    /// kernels are emitted last.
    maps: Vec<usize>,
    pub(super) source: String,
    pub(super) actions: Vec<Action>,
    buffers: usize,
}

fn slot_shape(slot: &Slot) -> &[usize] {
    match slot {
        Slot::Leaf { shape, .. } | Slot::Step { shape, .. } => shape,
    }
}

fn slot_dtype(slot: &Slot) -> Kind {
    match slot {
        Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. } => dtype_of(*dtype),
    }
}

/// The fewest elements of a step that its readers compute again in place
/// of reading it from memory.
const RECOMPUTED_ELEMENTS: usize = 1 << 16;

/// The most steps of arithmetic a reader computes again.
const RECOMPUTED_STEPS: usize = 16;

/// The most readers that compute a step again.
const RECOMPUTED_USES: usize = 3;

/// Whether a step computes each element from the operand elements at one
/// position, so it can be part of a larger kernel.
fn fuses(operation: &Operation) -> bool {
    !matches!(
        operation,
        Operation::Reduce { .. }
            | Operation::Matmul
            | Operation::IndexAdd { .. }
            | Operation::ArgReduce { .. }
            | Operation::Packed(_)
            | Operation::Paged(_)
            | Operation::Sample
    )
}

/// Whether `operation` over an operand of `rank` axes swaps the last two
/// axes and keeps the rest.
pub(crate) fn swaps_matrix(operation: &Operation, rank: usize) -> bool {
    let Operation::Permute(axes) = operation else {
        return false;
    };
    if axes.is_empty() {
        return rank == 2;
    }
    rank >= 2
        && axes.len() == rank
        && axes.iter().enumerate().all(|(place, &axis)| {
            let wanted = match place {
                place if place == rank - 2 => rank - 1,
                place if place == rank - 1 => rank - 2,
                place => place,
            };
            axis as usize == wanted
        })
}

/// Whether `operation` over an operand of `rank` axes splits the heads of
/// an attention: it moves the axis of the heads before the axis of the
/// rows.
pub(crate) fn splits_heads(operation: &Operation, rank: usize) -> bool {
    matches!(operation, Operation::Permute(axes)
        if rank == 4 && axes.iter().map(|&axis| axis as usize).eq([0, 2, 1, 3]))
}

/// Whether `setting`, the value of `AURA_TENSOR_HEADS_IN_PLACE`, leaves
/// on the reading of an attention's heads in place. `0` turns it off.
fn heads_in_place_from(setting: Option<&str>) -> bool {
    setting != Some("0")
}

/// Whether a product reads the heads of an attention where the layer
/// before wrote them, in rows that hold every head, and no kernel writes
/// them apart first.
pub(crate) fn heads_in_place() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        heads_in_place_from(std::env::var("AURA_TENSOR_HEADS_IN_PLACE").ok().as_deref())
    })
}

/// Memory a product reads a matrix operand from, when it is not the
/// operand's own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stored {
    /// The slot whose memory holds the matrices.
    slot: usize,
    /// Whether each matrix is there with its rows and columns swapped.
    swapped: bool,
    /// Whether each matrix is one head of rows that hold every head.
    heads: bool,
}

impl<'a> Generator<'a> {
    /// The memory a product reads the operand `slot` from in place: the
    /// operand of a transpose, of a split of heads, or of both.
    fn stored(plan: &Plan, materialized: &[bool], slot: usize) -> Option<Stored> {
        let step = |slot: usize| match &plan.slots[slot] {
            Slot::Step {
                operation, inputs, ..
            } => Some((
                operation,
                inputs[0],
                slot_shape(&plan.slots[inputs[0]]).len(),
            )),
            Slot::Leaf { .. } => None,
        };
        if materialized[slot] {
            return None;
        }
        let (operation, operand, rank) = step(slot)?;
        if splits_heads(operation, rank) {
            return materialized[operand].then_some(Stored {
                slot: operand,
                swapped: false,
                heads: true,
            });
        }
        if !swaps_matrix(operation, rank) {
            return None;
        }
        if materialized[operand] {
            return Some(Stored {
                slot: operand,
                swapped: true,
                heads: false,
            });
        }
        let (operation, base, rank) = step(operand)?;
        (splits_heads(operation, rank) && materialized[base]).then_some(Stored {
            slot: base,
            swapped: true,
            heads: true,
        })
    }

    /// Finds the splits of heads that only products read, straight or
    /// through a transpose, and makes the memory under each exist, so
    /// the products read the heads from it in place. Without this a
    /// kernel writes each split as a copy with the heads apart.
    fn read_heads_in_place(plan: &Plan, uses: &[usize], materialized: &mut [bool]) {
        let count = plan.slots.len();
        let mut users = vec![Vec::new(); count];
        for (index, slot) in plan.slots.iter().enumerate() {
            if let Slot::Step { inputs, .. } = slot {
                for &input in inputs {
                    users[input].push(index);
                }
            }
        }
        let product = |slot: usize| {
            matches!(
                &plan.slots[slot],
                Slot::Step {
                    operation: Operation::Matmul,
                    ..
                }
            )
        };
        for index in 0..count {
            let Slot::Step {
                operation, inputs, ..
            } = &plan.slots[index]
            else {
                continue;
            };
            let rank = slot_shape(&plan.slots[inputs[0]]).len();
            if !splits_heads(operation, rank)
                || plan.outputs.contains(&index)
                || users[index].is_empty()
            {
                continue;
            }
            // The transposes of the split that only products read.
            let mut transposes = Vec::new();
            let read_by_products = users[index].iter().all(|&user| {
                if product(user) {
                    return true;
                }
                let swaps = matches!(&plan.slots[user], Slot::Step { operation, .. }
                    if swaps_matrix(operation, 4));
                let fits = swaps
                    && !plan.outputs.contains(&user)
                    && !users[user].is_empty()
                    && users[user].iter().all(|&reader| product(reader));
                if fits {
                    transposes.push(user);
                }
                fits
            });
            if !read_by_products {
                continue;
            }
            // The memory under the split: the reshapes that only it
            // reads lead down to memory that exists, or to arithmetic
            // that a kernel then writes there.
            let mut chain = Vec::new();
            let mut root = inputs[0];
            while !materialized[root] {
                let Slot::Step {
                    operation: Operation::Reshape(_),
                    inputs,
                    ..
                } = &plan.slots[root]
                else {
                    break;
                };
                chain.push(root);
                root = inputs[0];
            }
            let writes = matches!(&plan.slots[root], Slot::Step { operation, .. }
                if fuses(operation) && !matches!(operation, Operation::Reshape(_)));
            if !(materialized[root] || writes && uses[root] == 1) {
                continue;
            }
            materialized[root] = true;
            for reshape in chain {
                materialized[reshape] = true;
            }
            materialized[index] = false;
            for transpose in transposes {
                materialized[transpose] = false;
            }
        }
    }

    fn new(plan: &'a Plan, target: Target) -> Result<Self> {
        for slot in plan.slots.iter() {
            let (dtype, shape) = match slot {
                Slot::Leaf { dtype, shape } | Slot::Step { dtype, shape, .. } => (*dtype, shape),
            };
            if Narrow::from_code(dtype).is_none() && ArrayDType::from_code(dtype).is_none() {
                return Err(Diagnostic::coded(
                    "AU4007",
                    "tensor plan has an unknown dtype",
                ));
            }
            checked_byte_len(len(shape)?, kind_bytes(dtype_of(dtype)), "buffer size")?;
            if shape.is_empty() || shape.contains(&0) {
                return Err(Diagnostic::coded(
                    "AU4007",
                    "tensor GPU codegen requires non-empty shapes with at least one axis",
                ));
            }
        }
        let count = plan.slots.len();
        let mut uses = vec![0_usize; count];
        let mut feeds_matmul = vec![false; count];
        let mut reshaped = vec![false; count];
        for slot in plan.slots.iter() {
            if let Slot::Step {
                operation, inputs, ..
            } = slot
            {
                // The queries and the entries of a paged operation are
                // read once, by one kernel, which can compute them.
                let whole = |place: usize| match operation {
                    Operation::Matmul | Operation::Sample | Operation::Packed(_) => true,
                    Operation::Paged(Paged::Write(_)) => place != 1,
                    Operation::Paged(Paged::Attend(_)) => place != 0,
                    _ => false,
                };
                for (place, &input) in inputs.iter().enumerate() {
                    uses[input] += 1;
                    feeds_matmul[input] |= whole(place);
                    reshaped[input] |= matches!(operation, Operation::Reshape(_));
                }
            }
        }
        let mut materialized: Vec<bool> = plan
            .slots
            .iter()
            .enumerate()
            .map(|(index, slot)| match slot {
                Slot::Leaf { .. } => true,
                // A step read more than once is computed once.
                Slot::Step { operation, .. } => {
                    !fuses(operation)
                        || plan.outputs.contains(&index)
                        || uses[index] > 1
                        || feeds_matmul[index]
                }
            })
            .collect();
        // A large, short piece of arithmetic that two or three steps read
        // is computed again by each of them. Writing it and reading it
        // back costs more than the arithmetic: a softmax reads its
        // operand three times and writes once, where it wrote three
        // times and read five.
        for index in 0..count {
            let Slot::Step { operation, .. } = &plan.slots[index] else {
                continue;
            };
            let size = len(slot_shape(&plan.slots[index]))?;
            if !matches!(
                operation,
                Operation::Binary(_)
                    | Operation::Unary(_)
                    | Operation::Compare(_)
                    | Operation::Where
                    | Operation::Cast(_)
                    | Operation::Reshape(_)
            ) || !(2..=RECOMPUTED_USES).contains(&uses[index])
                || feeds_matmul[index]
                // A reader that only reshapes the step would write a
                // copy of it, where a reshape of memory is free.
                || reshaped[index]
                || plan.outputs.contains(&index)
                || size < RECOMPUTED_ELEMENTS
            {
                continue;
            }
            // The steps a reader would run, and the buffers of this size
            // it would read.
            let (mut steps, mut large) = (0, Vec::new());
            let mut waiting = vec![index];
            while let Some(at) = waiting.pop() {
                if at != index && materialized[at] {
                    if len(slot_shape(&plan.slots[at]))? >= size && !large.contains(&at) {
                        large.push(at);
                    }
                    continue;
                }
                steps += 1;
                if let Slot::Step { inputs, .. } = &plan.slots[at] {
                    waiting.extend(inputs);
                }
            }
            if steps <= RECOMPUTED_STEPS && large.len() <= 1 {
                materialized[index] = false;
            }
        }
        // A reshape of memory that exists is that memory, at no cost.
        for index in 0..count {
            if let Slot::Step {
                operation: Operation::Reshape(_),
                inputs,
                ..
            } = &plan.slots[index]
            {
                materialized[index] |= materialized[inputs[0]];
            }
        }
        if heads_in_place() {
            Self::read_heads_in_place(plan, &uses, &mut materialized);
        }
        // A product reads a transpose of memory that exists in place, so
        // a transpose only products read is never written.
        let mut matmul_uses = vec![0_usize; count];
        for slot in plan.slots.iter() {
            if let Slot::Step {
                operation: Operation::Matmul,
                inputs,
                ..
            } = slot
            {
                for &input in inputs {
                    matmul_uses[input] += 1;
                }
            }
        }
        for index in 0..count {
            if Self::transpose_of(plan, &materialized, index).is_some()
                && uses[index] == matmul_uses[index]
                && !plan.outputs.contains(&index)
            {
                materialized[index] = false;
            }
        }
        // A result the program keeps that only one elementwise kernel
        // reads is written by that kernel, as the moving averages of an
        // optimizer are by the kernel of the new weight.
        let mut user = vec![usize::MAX; count];
        for (index, slot) in plan.slots.iter().enumerate() {
            if let Slot::Step { inputs, .. } = slot {
                for &input in inputs {
                    user[input] = index;
                }
            }
        }
        let elementwise = |index: usize| {
            matches!(&plan.slots[index], Slot::Step { operation, .. }
                if fuses(operation) && !matches!(operation, Operation::Reshape(_)))
        };
        let mut beside = vec![Vec::new(); count];
        for index in (0..count).rev() {
            if !(materialized[index]
                && elementwise(index)
                && uses[index] == 1
                && !feeds_matmul[index]
                && plan.outputs.contains(&index))
            {
                continue;
            }
            let mut owner = user[index];
            while !materialized[owner] {
                owner = user[owner];
            }
            if elementwise(owner)
                && slot_shape(&plan.slots[owner]) == slot_shape(&plan.slots[index])
            {
                materialized[index] = false;
                beside[owner].push(index);
            }
        }
        // Products whose only reader swaps the two middle axes and
        // reshapes, as an attention merges its heads, write the merged
        // rows themselves.
        let mut spread = vec![None; count];
        for index in 0..count {
            let Slot::Step {
                operation: Operation::Permute(axes),
                inputs,
                ..
            } = &plan.slots[index]
            else {
                continue;
            };
            let product = inputs[0];
            let stacked = matches!(&plan.slots[product], Slot::Step { operation: Operation::Matmul, shape, .. }
                if shape.len() == 4);
            if !(stacked
                && axes.iter().map(|&axis| axis as usize).eq([0, 2, 1, 3])
                && uses[product] == 1
                && uses[index] == 1
                && !materialized[index]
                && !plan.outputs.contains(&product)
                && !plan.outputs.contains(&index))
            {
                continue;
            }
            let mut reader = user[index];
            loop {
                if !matches!(
                    &plan.slots[reader],
                    Slot::Step {
                        operation: Operation::Reshape(_),
                        ..
                    }
                ) {
                    break;
                }
                if materialized[reader] {
                    spread[reader] = Some(product);
                    materialized[product] = false;
                    break;
                }
                if uses[reader] != 1 || plan.outputs.contains(&reader) {
                    break;
                }
                reader = user[reader];
            }
        }
        let (lanes, in_lane) = Self::lane_kernels(plan, &materialized, &beside)?;
        Ok(Self {
            spread,
            plan,
            target,
            materialized,
            beside,
            lanes,
            in_lane,
            held: Vec::new(),
            maps: Vec::new(),
            source: match target {
                Target::Cuda => Self::preamble(plan),
                // The program adds the helpers once for all its kernels.
                Target::Metal => String::new(),
            },
            actions: Vec::new(),
            buffers: count,
        })
    }

    /// The helpers the kernels of `plan` may call.
    fn preamble(plan: &Plan) -> String {
        let packed = plan.slots.iter().any(|slot| {
            matches!(
                slot,
                Slot::Step {
                    operation: Operation::Packed(_),
                    ..
                }
            )
        });
        let mut source = PREAMBLE.to_string();
        let has = |kind| plan.slots.iter().any(|slot| slot_dtype(slot) == kind);
        // The scales of a packed matrix are halves, and its functions
        // read every dtype.
        if packed || has(Kind::Float16) {
            source.push_str(HALF_PREAMBLE);
        }
        if packed || has(Kind::Bfloat16) {
            source.push_str(BRAIN_PREAMBLE);
        }
        source.push_str(&tensor_paged_codegen::preamble(&plan.slots));
        if packed {
            source.push_str(tensor_quant_codegen::PACKED_PREAMBLE);
        }
        source
    }

    /// Finds the elementwise steps that read reductions of their own
    /// lanes, as a layer norm reads the mean and the spread of a lane and
    /// a softmax its largest element and its sum. One kernel computes
    /// such a step: a block of threads takes a lane, reduces it, and
    /// writes the result, with no memory for the reductions in between.
    fn lane_kernels(
        plan: &Plan,
        materialized: &[bool],
        beside: &[Vec<usize>],
    ) -> Result<LaneKernels> {
        let count = plan.slots.len();
        let mut users = vec![Vec::new(); count];
        for (index, slot) in plan.slots.iter().enumerate() {
            if let Slot::Step { inputs, .. } = slot {
                for &input in inputs {
                    if !users[input].contains(&index) {
                        users[input].push(index);
                    }
                }
            }
        }
        let mut lanes = vec![Vec::new(); count];
        let mut in_lane = vec![false; count];
        for index in 0..count {
            let Slot::Step {
                operation,
                inputs,
                shape,
                ..
            } = &plan.slots[index]
            else {
                continue;
            };
            let Some(&length) = shape.last() else {
                continue;
            };
            let reshapes_memory =
                matches!(operation, Operation::Reshape(_)) && materialized[inputs[0]];
            if !materialized[index]
                || !fuses(operation)
                || reshapes_memory
                || !beside[index].is_empty()
                || length < BLOCK_LANE
            {
                continue;
            }
            let size = len(shape)?;
            let lanes_here = size / length;
            // Whether `slot` has the lanes of `index`: the same elements
            // in the same order with the same last axis, or one element
            // for each lane.
            let whole = |slot: usize| {
                let shape = slot_shape(&plan.slots[slot]);
                len(shape).ok() == Some(size) && shape.last() == Some(&length)
            };
            let one_each = |slot: usize| {
                let shape = slot_shape(&plan.slots[slot]);
                len(shape).ok() == Some(lanes_here) && shape.last() == Some(&1)
            };
            // The reduction a kernel of `index` can hold, read through
            // `slot`: one of the last axis of a tensor with these lanes,
            // kept as an axis of length one, with the reshapes between.
            let held = |slot: usize| {
                let mut between = Vec::new();
                let mut at = slot;
                loop {
                    let Slot::Step {
                        operation, inputs, ..
                    } = &plan.slots[at]
                    else {
                        return None;
                    };
                    let alone = users[at].len() == 1 || at == slot;
                    if !one_each(at) && !matches!(operation, Operation::Reduce { .. })
                        || plan.outputs.contains(&at)
                        || !alone
                    {
                        return None;
                    }
                    match operation {
                        Operation::Reshape(_) => {
                            between.push(at);
                            at = inputs[0];
                        }
                        Operation::Reduce {
                            reduction,
                            axis: Some(axis),
                        } => {
                            let operand = slot_shape(&plan.slots[inputs[0]]);
                            let last = *axis == -1 || *axis == operand.len() as i64 - 1;
                            let fits = last
                                && (0..=3).contains(reduction)
                                && is_float(slot_dtype(&plan.slots[at]))
                                && whole(inputs[0])
                                && !between.is_empty();
                            return fits.then_some((at, between));
                        }
                        _ => return None,
                    }
                }
            };
            // The steps between this one and a held reduction keep the
            // lanes: arithmetic and reshapes over whole lanes or over
            // one element for each.
            let keeps_lanes = |slot: usize| {
                matches!(
                    &plan.slots[slot],
                    Slot::Step { operation, .. } if matches!(
                        operation,
                        Operation::Binary(_)
                            | Operation::Unary(_)
                            | Operation::Compare(_)
                            | Operation::Where
                            | Operation::Cast(_)
                            | Operation::Reshape(_)
                    )
                ) && (whole(slot) || one_each(slot))
            };
            let mut found: Vec<(usize, usize)> = Vec::new();
            let mut aliases: Vec<usize> = Vec::new();
            let mut seen = vec![index];
            let mut waiting: Vec<usize> = inputs.clone();
            while let Some(at) = waiting.pop() {
                if seen.contains(&at) {
                    continue;
                }
                let Slot::Step { inputs, .. } = &plan.slots[at] else {
                    continue;
                };
                if !materialized[at] {
                    if keeps_lanes(at) {
                        seen.push(at);
                        waiting.extend(inputs);
                    }
                } else if let Some((reduction, between)) = held(at) {
                    seen.push(at);
                    found.push((reduction, at));
                    aliases.extend(between);
                    let Slot::Step { inputs, .. } = &plan.slots[reduction] else {
                        unreachable!("a reduction is a step")
                    };
                    waiting.push(inputs[0]);
                }
            }
            // Every kernel that reads a held reduction is this one.
            let inside = |slot: usize| slot == index || found.iter().any(|&(r, _)| r == slot);
            let only_here = found.iter().all(|&(_, through)| {
                let mut waiting = users[through].clone();
                let mut walked = Vec::new();
                while let Some(at) = waiting.pop() {
                    if walked.contains(&at) {
                        continue;
                    }
                    walked.push(at);
                    if inside(at) {
                        continue;
                    }
                    // A reader outside this kernel, or one that moves
                    // elements between lanes, needs the reduction in
                    // memory.
                    if materialized[at] || !seen.contains(&at) {
                        return false;
                    }
                    waiting.extend(&users[at]);
                }
                true
            });
            if found.is_empty() || !only_here {
                continue;
            }
            found.sort_unstable();
            for &(reduction, _) in &found {
                in_lane[reduction] = true;
            }
            for &alias in &aliases {
                in_lane[alias] = true;
            }
            lanes[index] = found;
        }
        Ok((lanes, in_lane))
    }

    pub(super) fn shape(&self, slot: usize) -> &'a [usize] {
        slot_shape(&self.plan.slots[slot])
    }

    pub(super) fn dtype(&self, slot: usize) -> Kind {
        slot_dtype(&self.plan.slots[slot])
    }

    /// The buffers a kernel that computes `slot` reads, in ascending
    /// order.
    fn kernel_leaves(&self, slot: usize, leaves: &mut Vec<usize>) {
        if let Slot::Step { inputs, .. } = &self.plan.slots[slot] {
            for &input in inputs {
                if self.materialized[input] {
                    if !leaves.contains(&input) {
                        leaves.push(input);
                    }
                } else {
                    self.kernel_leaves(input, leaves);
                }
            }
        }
        leaves.sort_unstable();
    }

    /// The buffers the operand `slot` of a kernel reads.
    fn operand_leaves(&self, slot: usize) -> Vec<usize> {
        let mut leaves = Vec::new();
        if self.materialized[slot] {
            leaves.push(slot);
        } else {
            self.kernel_leaves(slot, &mut leaves);
        }
        leaves
    }

    /// The parameters after the output, and the same names as arguments.
    pub(super) fn signature(&self, leaves: &[usize]) -> (String, String) {
        let parameters = leaves
            .iter()
            .map(|&leaf| {
                // What a lane keeps of a reduction is in the type the
                // threads add in.
                let ty = if self.in_lane[leaf] {
                    value_type(self.dtype(leaf))
                } else {
                    c_type(self.dtype(leaf))
                };
                {
                    let space = if self.in_lane[leaf] {
                        "AURA_LOCAL"
                    } else {
                        "AURA_MEMORY"
                    };
                    format!(", const {space} {ty}* p{leaf}")
                }
            })
            .collect();
        let arguments = leaves.iter().map(|leaf| format!(", p{leaf}")).collect();
        (parameters, arguments)
    }

    /// The C expression for the element of `slot` at the linear index the
    /// expression `index` gives, inside kernel `kernel`.
    pub(super) fn element(
        &self,
        kernel: usize,
        slot: usize,
        index: &str,
        arguments: &str,
    ) -> String {
        if self.held.contains(&slot) {
            format!("p{slot}[0]")
        } else if self.materialized[slot] {
            format!("p{slot}[{index}]")
        } else {
            format!("v{kernel}_{slot}({index}{arguments})")
        }
    }

    /// Emits the function that computes one element of the fused step
    /// `slot`, after the functions of its fused operands.
    fn emit_value(
        &mut self,
        kernel: usize,
        slot: usize,
        leaves: &[usize],
        done: &mut Vec<usize>,
    ) -> Result<()> {
        if done.contains(&slot) {
            return Ok(());
        }
        done.push(slot);
        let Slot::Step {
            operation, inputs, ..
        } = &self.plan.slots[slot]
        else {
            unreachable!("a leaf is always materialized")
        };
        for &input in inputs {
            if !self.materialized[input] {
                self.emit_value(kernel, input, leaves, done)?;
            }
        }
        let (parameters, arguments) = self.signature(leaves);
        let shape = self.shape(slot);
        let operand = |position: usize| -> Result<String> {
            let input = inputs[position];
            let index = match operation {
                Operation::Reshape(_) => "j".to_string(),
                Operation::Permute(axes) => {
                    let source = self.shape(input);
                    let rank = source.len();
                    let source_strides = strides(source)?;
                    let mut terms = Vec::with_capacity(rank);
                    for axis in 0..rank {
                        let from = if axes.is_empty() {
                            rank - 1 - axis
                        } else if axes[axis] < 0 {
                            (axes[axis] + rank as i64) as usize
                        } else {
                            axes[axis] as usize
                        };
                        terms.push(format!(
                            "{} * {}LL",
                            coordinate(shape, axis)?,
                            source_strides[from]
                        ));
                    }
                    format!("({})", terms.join(" + "))
                }
                _ => broadcast_index(shape, self.shape(input))?,
            };
            Ok(self.element(kernel, input, &index, &arguments))
        };
        let operand_dtype = self.dtype(inputs[0]);
        let result = c_type(self.dtype(slot));
        // The element of operand `position` at the linear index `index`.
        let at = |position: usize, index: &str| {
            self.element(kernel, inputs[position], index, &arguments)
        };
        let source = self.shape(inputs[0]);
        let body = match operation {
            Operation::Binary(code) => binary(*code, operand_dtype, &operand(0)?, &operand(1)?),
            Operation::Unary(code) => unary(*code, operand_dtype, &operand(0)?),
            Operation::Compare(code) => {
                let symbol = ["<", "<=", ">", ">=", "==", "!="][*code as usize];
                format!("(unsigned char)({} {symbol} {})", operand(0)?, operand(1)?)
            }
            Operation::Where => format!("({} ? {} : {})", operand(0)?, operand(1)?, operand(2)?),
            Operation::Reshape(_) | Operation::Permute(_) | Operation::Expand(_) => operand(0)?,
            Operation::Cast(_) => format!("({result})({})", operand(0)?),
            Operation::Slice { axis, step, .. } => {
                let inner = inner_of(shape, *axis)?;
                let lane = split(inner, shape[*axis])?;
                let place = format!("({} * {step}LL + (long long){})", lane.1, at(1, "0"));
                at(0, &join(inner, source[*axis], &lane, &place))
            }
            Operation::Unslice { axis, step, .. } => {
                let inner = inner_of(shape, *axis)?;
                let lane = split(inner, shape[*axis])?;
                let length = source[*axis];
                let element = at(0, &join(inner, length, &lane, &format!("(c / {step}LL)")));
                format!(
                    "0; long long c = {} - (long long){}; \
                     if (c >= 0 && c % {step}LL == 0 && c / {step}LL < {length}LL) return {element}; \
                     return 0",
                    lane.1,
                    at(1, "0"),
                )
            }
            Operation::Concat { axis } => {
                let inner = inner_of(shape, *axis)?;
                let lane = split(inner, shape[*axis])?;
                let (first, second) = (source[*axis], self.shape(inputs[1])[*axis]);
                format!(
                    "({} < {first}LL ? {} : {})",
                    lane.1,
                    at(0, &join(inner, first, &lane, &lane.1)),
                    at(
                        1,
                        &join(inner, second, &lane, &format!("({} - {first}LL)", lane.1))
                    ),
                )
            }
            Operation::Take { axis } => {
                // An index outside the axis reads as zero. The CPU device
                // reports it.
                let inner = inner_of(source, *axis)?;
                let lane = split(inner, len(self.shape(inputs[1]))?)?;
                let length = source[*axis];
                format!(
                    "0; long long i = (long long){}; \
                     if (i >= 0 && i < {length}LL) return {}; \
                     return 0",
                    at(1, &lane.1),
                    at(0, &join(inner, length, &lane, "i")),
                )
            }
            Operation::Random { fill, dtype, .. } => format!(
                "aura_{}_{}({}, (unsigned long long)j)",
                if *fill == 0 { "unit" } else { "normal" },
                if dtype_of(*dtype) == Kind::Float64 {
                    "d"
                } else {
                    "f"
                },
                at(0, "0"),
            ),
            Operation::Reduce { .. }
            | Operation::Matmul
            | Operation::IndexAdd { .. }
            | Operation::ArgReduce { .. }
            | Operation::Packed(_)
            | Operation::Paged(_)
            | Operation::Sample => {
                unreachable!("a reduction, a product and an indexed sum are never fused")
            }
        };
        // A body that begins `0;` is statements that return on their own.
        let body = match body.strip_prefix("0; ") {
            Some(statements) => format!("{statements};"),
            None => format!("return {body};"),
        };
        writeln!(
            self.source,
            "AURA_INLINE {result} v{kernel}_{slot}(long long j{parameters}) {{ {body} }}"
        )
        .expect("writing to a string cannot fail");
        Ok(())
    }

    /// Emits the functions that compute an element of operand `slot`.
    fn emit_operand(&mut self, kernel: usize, slot: usize, leaves: &[usize]) -> Result<()> {
        if !self.materialized[slot] {
            self.emit_value(kernel, slot, leaves, &mut Vec::new())?;
        }
        Ok(())
    }

    /// The slot `slot` is the matrix transpose of, when that slot's
    /// memory exists in a run.
    fn transpose_of(plan: &Plan, materialized: &[bool], slot: usize) -> Option<usize> {
        let Slot::Step {
            operation, inputs, ..
        } = &plan.slots[slot]
        else {
            return None;
        };
        let rank = match &plan.slots[inputs[0]] {
            Slot::Leaf { shape, .. } | Slot::Step { shape, .. } => shape.len(),
        };
        (swaps_matrix(operation, rank) && materialized[inputs[0]]).then_some(inputs[0])
    }

    pub(super) fn scratch(&mut self) -> usize {
        self.buffers += 1;
        self.buffers - 1
    }

    /// A kernel that writes every element of the fused step `slot`.
    fn map(&mut self, slot: usize) -> Result<()> {
        let mut leaves = Vec::new();
        self.kernel_leaves(slot, &mut leaves);
        // The step itself is materialized, so emit its function directly.
        self.materialized[slot] = false;
        let emitted = self.emit_value(slot, slot, &leaves, &mut Vec::new());
        self.materialized[slot] = true;
        emitted?;
        let (parameters, arguments) = self.signature(&leaves);
        let count = len(self.shape(slot))?;
        let result = c_type(self.dtype(slot));
        // The results written beside this one have its shape, and their
        // functions are already emitted as parts of this kernel.
        let beside = self.beside[slot].clone();
        let (mut outputs, mut writes) = (String::new(), String::new());
        for &other in &beside {
            write!(
                outputs,
                ", AURA_MEMORY {}* out{other}",
                c_type(self.dtype(other))
            )
            .expect("writing to a string cannot fail");
            write!(writes, " out{other}[j] = v{slot}_{other}(j{arguments});")
                .expect("writing to a string cannot fail");
        }
        // The body is a function of its own, so that one launch can run
        // the bodies of several small kernels.
        writeln!(
            self.source,
            "AURA_INLINE void b{slot}(long long j, AURA_MEMORY {result}* out{outputs}{parameters}) {{\n    \
             out[j] = v{slot}_{slot}(j{arguments});{writes}\n}}"
        )
        .expect("writing to a string cannot fail");
        let mut more = Vec::with_capacity(beside.len());
        for &other in &beside {
            more.push((
                other,
                checked_byte_len(count, kind_bytes(self.dtype(other)), "buffer size")?,
            ));
        }
        let bytes = checked_byte_len(count, kind_bytes(self.dtype(slot)), "buffer size")?;
        self.maps.push(self.actions.len());
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes,
            threads: count,
            inputs: leaves,
            clear: false,
            more,
            onto: None,
        });
        Ok(())
    }

    /// Emits `{name}_all`, which a test on the host calls with one array
    /// of buffers when a kernel takes many.
    fn all_buffers(&mut self, name: &str, types: &[&str]) {
        if types.len() <= HARNESS_POINTERS || self.target == Target::Metal {
            return;
        }
        let passed: Vec<String> = types
            .iter()
            .enumerate()
            .map(|(place, ty)| format!("({ty}*)buffers[{place}]"))
            .collect();
        writeln!(
            self.source,
            "#ifdef AURA_HOST_HARNESS\nextern \"C\" void {name}_all(void** buffers) {{ {name}({}); }}\n#endif",
            passed.join(", ")
        )
        .expect("writing to a string cannot fail");
    }

    /// One kernel for the elementwise step `slot` and the reductions of
    /// its lanes in `self.lanes[slot]`. A block of threads takes one lane.
    /// For each reduction in turn, every thread reduces the elements a
    /// block apart from its own, a few threads fold what the block wrote,
    /// and thread zero keeps the result for the block. Then the threads
    /// write the lane of the result.
    fn lane(&mut self, slot: usize) -> Result<()> {
        let reductions = self.lanes[slot].clone();
        let operand_of = |generator: &Self, reduction: usize| match &generator.plan.slots[reduction]
        {
            Slot::Step { inputs, .. } => inputs[0],
            Slot::Leaf { .. } => unreachable!("a reduction is a step"),
        };
        let mut leaves = Vec::new();
        self.kernel_leaves(slot, &mut leaves);
        for &(reduction, _) in &reductions {
            for leaf in self.operand_leaves(operand_of(self, reduction)) {
                if !leaves.contains(&leaf) {
                    leaves.push(leaf);
                }
            }
        }
        leaves.sort_unstable();
        self.held = reductions.iter().map(|&(_, through)| through).collect();
        let mut done = Vec::new();
        for &(reduction, _) in &reductions {
            let operand = operand_of(self, reduction);
            if !self.materialized[operand] {
                self.emit_value(slot, operand, &leaves, &mut done)?;
            }
        }
        self.materialized[slot] = false;
        let emitted = self.emit_value(slot, slot, &leaves, &mut done);
        self.materialized[slot] = true;
        emitted?;
        let (parameters, arguments) = self.signature(&leaves);
        let shape = self.shape(slot);
        let length = shape[shape.len() - 1];
        let count = len(shape)?;
        let lanes = count / length;
        // A short lane takes one warp, and a block holds eight lanes:
        // the threads of a warp wait for each other at no cost, where
        // a block of threads pays for each wait.
        let warp = length <= WARP_LANE;
        let width = if warp { WARP_THREADS } else { BLOCK_THREADS };
        let active = length.min(width);
        let folded = active.min(BLOCK_FOLD);
        let result = c_type(self.dtype(slot));
        // A result that divides the operand of the last reduction by
        // that reduction, as a softmax does, is computed once: the
        // threads write the operand into the result as they reduce it,
        // and the last phase divides it in place.
        let in_place = reductions.last().and_then(|&(reduction, through)| {
            let operand = operand_of(self, reduction);
            match &self.plan.slots[slot] {
                Slot::Step {
                    operation: Operation::Binary(code),
                    inputs,
                    ..
                } if inputs[..] == [operand, through]
                    && !self.materialized[operand]
                    && self.dtype(slot) == self.dtype(reduction)
                    // The value of an assignment to a 16-bit element in
                    // device memory is not a float in Metal.
                    && (self.target == Target::Cuda || self.dtype(slot) == Kind::Float32)
                    && self.shape(slot) == self.shape(operand) =>
                {
                    Some(*code)
                }
                _ => None,
            }
        });
        let (mut shared, mut body) = (String::new(), String::new());
        for (place, &(reduction, through)) in reductions.iter().enumerate() {
            let Slot::Step {
                operation:
                    Operation::Reduce {
                        reduction: code, ..
                    },
                ..
            } = &self.plan.slots[reduction]
            else {
                unreachable!("a lane holds reductions")
            };
            let dtype = self.dtype(reduction);
            let ty = value_type(dtype);
            let suffix = if dtype == Kind::Float64 { "d" } else { "f" };
            let combine = |value: &str| match code {
                1 => format!("aura_min_{suffix}(acc, {value})"),
                2 => format!("aura_max_{suffix}(acc, {value})"),
                _ => format!("acc + {value}"),
            };
            let finish = stored(
                dtype,
                &if *code == 3 {
                    format!("acc / ({ty}){length}")
                } else {
                    "acc".to_string()
                },
            );
            let operand = operand_of(self, reduction);
            let mut first = self.element(slot, operand, "(start + t)", &arguments);
            let mut next = self.element(slot, operand, "(start + k)", &arguments);
            let kept = in_place.is_some() && place + 1 == reductions.len();
            let (written, passed) = if kept {
                first = format!("(out[start + t] = {first})");
                next = format!("(out[start + k] = {next})");
                (format!(", AURA_MEMORY {}* out", c_type(dtype)), ", out")
            } else {
                (String::new(), "")
            };
            writeln!(
                self.source,
                "AURA_INLINE void l{slot}_{place}a(int t, long long lane, AURA_LOCAL {ty}* part{written}{parameters}) {{\n    \
                 if (t >= {active}) return;\n    \
                 const long long start = lane * {length}LL;\n    \
                 {ty} acc = {first};\n    \
                 for (long long k = t + {block}LL; k < {length}LL; k += {block}LL) acc = {step};\n    \
                 part[t] = acc;\n}}\n\
                 AURA_INLINE void l{slot}_{place}b(int t, AURA_LOCAL {ty}* part) {{\n    \
                 if (t >= {folded}) return;\n    \
                 {ty} acc = part[t];\n    \
                 for (int k = t + {fold}; k < {active}; k += {fold}) acc = {join};\n    \
                 part[t] = acc;\n}}\n\
                 AURA_INLINE void l{slot}_{place}c(int t, const AURA_LOCAL {ty}* part, AURA_LOCAL {ty}* kept) {{\n    \
                 if (t != 0) return;\n    \
                 {ty} acc = part[0];\n    \
                 for (int k = 1; k < {folded}; k++) acc = {join};\n    \
                 kept[0] = {finish};\n}}",
                block = width,
                fold = BLOCK_FOLD,
                step = combine(&next),
                join = combine("part[k]"),
            )
            .expect("writing to a string cannot fail");
            if warp {
                // Each warp of the block has its own part of the
                // shared arrays.
                writeln!(
                    shared,
                    "    AURA_SHARED {ty} Q{place}[{block}]; AURA_SHARED {ty} P{through}[8];\n    \
                     AURA_LOCAL {ty}* q{place} = Q{place} + (threadIdx.x & 224); \
                     AURA_LOCAL {ty}* p{through} = P{through} + (threadIdx.x >> 5);",
                    block = BLOCK_THREADS,
                )
                .expect("writing to a string cannot fail");
            } else {
                writeln!(
                    shared,
                    "    AURA_SHARED {ty} q{place}[{block}]; AURA_SHARED {ty} p{through}[1];",
                    block = BLOCK_THREADS,
                )
                .expect("writing to a string cannot fail");
            }
            writeln!(
                body,
                "    {phase}(l{slot}_{place}a(t, lane, q{place}{passed}{arguments}))\n    \
                 {phase}(l{slot}_{place}b(t, q{place}))\n    \
                 {phase}(l{slot}_{place}c(t, q{place}, p{through}))",
                phase = if warp {
                    "AURA_WARP_PHASE"
                } else {
                    "AURA_PHASE"
                },
            )
            .expect("writing to a string cannot fail");
        }
        self.held.clear();
        let inputs: Vec<usize> = leaves
            .iter()
            .copied()
            .filter(|leaf| !self.in_lane[*leaf])
            .collect();
        let (kernel_parameters, _) = self.signature(&inputs);
        let value = match (in_place, reductions.last()) {
            (Some(code), Some(&(_, through))) => binary(
                code,
                self.dtype(slot),
                "out[start + k]",
                &format!("p{through}[0]"),
            ),
            _ => format!("v{slot}_{slot}(start + k{arguments})"),
        };
        let (enter, last) = if warp {
            (format!("AURA_WARP_LANE({lanes}LL)"), "AURA_WARP_PHASE")
        } else {
            (
                "AURA_LANE\n    const long long lane = blockIdx.x;".to_string(),
                "AURA_LAST",
            )
        };
        writeln!(
            self.source,
            "AURA_INLINE void l{slot}_w(int t, long long lane, AURA_MEMORY {result}* out{parameters}) {{\n    \
             const long long start = lane * {length}LL;\n    \
             for (long long k = t; k < {length}LL; k += {block}LL) \
             out[start + k] = {value};\n}}\n\
             AURA_KERNEL void k{slot}(AURA_MEMORY {result}* out{kernel_parameters} AURA_PLACE) {{\n    \
             {enter}\n\
             {shared}{body}    \
             {last}(l{slot}_w(t, lane, out{arguments}))\n}}",
            block = width,
        )
        .expect("writing to a string cannot fail");
        let name = format!("k{slot}");
        let types: Vec<&str> = std::iter::once(result)
            .chain(inputs.iter().map(|&leaf| c_type(self.dtype(leaf))))
            .collect();
        self.all_buffers(&name, &types);
        self.actions.push(Action::Kernel {
            name,
            output: slot,
            bytes: checked_byte_len(count, kind_bytes(self.dtype(slot)), "buffer size")?,
            threads: checked_mul(lanes, width, "kernel thread count")?,
            inputs,
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }

    /// Emits the kernels of the elementwise actions. Small ones that
    /// follow each other and do not read each other's results share one
    /// launch: each thread runs the body its index falls in. An optimizer
    /// step updates every parameter this way in a few launches.
    fn launch_maps(&mut self) -> Result<()> {
        let maps = std::mem::take(&mut self.maps);
        let actions = std::mem::take(&mut self.actions);
        // A small elementwise kernel whose results no later action reads,
        // such as the update of a parameter, moves to the end, where it
        // meets the others like it.
        let small_map = |index: usize, action: &Action| {
            matches!(action, Action::Kernel { threads, .. }
                if maps.contains(&index) && *threads <= GROUPED_THREADS)
        };
        let mut read_later = vec![false; self.buffers];
        let mut last = vec![false; actions.len()];
        for (index, action) in actions.iter().enumerate().rev() {
            if let Action::Kernel { output, more, .. } = action {
                last[index] = small_map(index, action)
                    && !read_later[*output]
                    && !more.iter().any(|(other, _)| read_later[*other]);
            }
            for buffer in action.reads() {
                read_later[buffer] = true;
            }
        }
        let (ended, kept): (Vec<_>, Vec<_>) = actions
            .into_iter()
            .enumerate()
            .partition(|(index, _)| last[*index]);
        let actions: Vec<(usize, Action)> = kept.into_iter().chain(ended).collect();
        let maps: Vec<usize> = actions
            .iter()
            .enumerate()
            .filter(|(_, (index, _))| maps.contains(index))
            .map(|(place, _)| place)
            .collect();
        let actions: Vec<Action> = actions.into_iter().map(|(_, action)| action).collect();
        let mut grouped: Vec<Action> = Vec::with_capacity(actions.len());
        // The actions of the group being gathered, and the buffers they
        // write.
        let mut group: Vec<Action> = Vec::new();
        let mut written: Vec<usize> = Vec::new();
        let mut pointers = 0;
        for (index, action) in actions.into_iter().enumerate() {
            let small = match &action {
                Action::Kernel {
                    threads,
                    inputs,
                    more,
                    ..
                } if maps.contains(&index) && *threads <= GROUPED_THREADS => {
                    Some((inputs.clone(), 1 + more.len() + inputs.len()))
                }
                _ => None,
            };
            let joins = small.as_ref().is_some_and(|(inputs, count)| {
                pointers + count <= self.target.grouped_pointers()
                    && !inputs.iter().any(|input| written.contains(input))
            });
            if !joins {
                self.launch_group(std::mem::take(&mut group), &mut grouped)?;
                written.clear();
                pointers = 0;
            }
            match small {
                Some((_, count)) => {
                    if let Action::Kernel { output, more, .. } = &action {
                        written.push(*output);
                        written.extend(more.iter().map(|(other, _)| *other));
                    }
                    pointers += count;
                    group.push(action);
                }
                None if maps.contains(&index) => {
                    self.launch_group(vec![action], &mut grouped)?;
                }
                None => grouped.push(action),
            }
        }
        self.launch_group(group, &mut grouped)?;
        self.actions = grouped;
        Ok(())
    }

    /// Emits one kernel for the elementwise actions of `group` and adds
    /// its action to `actions`.
    fn launch_group(&mut self, group: Vec<Action>, actions: &mut Vec<Action>) -> Result<()> {
        let Some(Action::Kernel { output: first, .. }) = group.first() else {
            return Ok(());
        };
        let first = *first;
        let name = if group.len() == 1 {
            format!("k{first}")
        } else {
            format!("g{first}")
        };
        let (mut outputs, mut inputs): (Vec<(usize, usize)>, Vec<usize>) = (Vec::new(), Vec::new());
        let (mut body, mut threads) = (String::new(), 0_usize);
        for action in &group {
            let Action::Kernel {
                output,
                bytes,
                threads: count,
                inputs: read,
                more,
                ..
            } = action
            else {
                unreachable!("a group holds kernels")
            };
            let mut call = format!("b{output}(j, o{output}");
            outputs.push((*output, *bytes));
            for (other, bytes) in more {
                write!(call, ", o{other}").expect("writing to a string cannot fail");
                outputs.push((*other, *bytes));
            }
            for &input in read {
                write!(call, ", p{input}").expect("writing to a string cannot fail");
                if !inputs.contains(&input) {
                    inputs.push(input);
                }
            }
            writeln!(
                body,
                "    if (j < {count}LL) {{ {call}); return; }}\n    j -= {count}LL;"
            )
            .expect("writing to a string cannot fail");
            threads = threads
                .checked_add(*count)
                .ok_or_else(|| size_overflow("kernel thread count"))?;
        }
        let parameters: Vec<String> =
            outputs
                .iter()
                .map(|(slot, _)| format!("AURA_MEMORY {}* o{slot}", c_type(self.dtype(*slot))))
                .chain(inputs.iter().map(|&slot| {
                    format!("const AURA_MEMORY {}* p{slot}", c_type(self.dtype(slot)))
                }))
                .collect();
        writeln!(
            self.source,
            "AURA_KERNEL void {name}({} AURA_PLACE) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n{body}}}",
            parameters.join(", ")
        )
        .expect("writing to a string cannot fail");
        let types: Vec<&str> = outputs
            .iter()
            .map(|(slot, _)| c_type(self.dtype(*slot)))
            .chain(inputs.iter().map(|&slot| c_type(self.dtype(slot))))
            .collect();
        self.all_buffers(&name, &types);
        actions.push(Action::Kernel {
            name,
            output: outputs[0].0,
            bytes: outputs[0].1,
            threads,
            inputs,
            clear: false,
            more: outputs[1..].to_vec(),
            onto: None,
        });
        Ok(())
    }

    /// The buffers a kernel reads to compute `operands`, after emitting
    /// the functions of the ones that are fused into kernel `kernel`.
    pub(super) fn emit_operands(
        &mut self,
        kernel: usize,
        operands: &[usize],
    ) -> Result<Vec<usize>> {
        let mut leaves = Vec::new();
        for &operand in operands {
            for leaf in self.operand_leaves(operand) {
                if !leaves.contains(&leaf) {
                    leaves.push(leaf);
                }
            }
        }
        leaves.sort_unstable();
        let mut done = Vec::new();
        for &operand in operands {
            if !self.materialized[operand] {
                self.emit_value(kernel, operand, &leaves, &mut done)?;
            }
        }
        Ok(leaves)
    }

    /// The kernel of the indexed sum `slot`: one thread adds one element
    /// of `updates` into a buffer of zeros.
    fn index_add(
        &mut self,
        slot: usize,
        axis: usize,
        size: usize,
        updates: usize,
        indices: usize,
    ) -> Result<()> {
        let leaves = self.emit_operands(slot, &[updates, indices])?;
        let (parameters, arguments) = self.signature(&leaves);
        let ty = c_type(self.dtype(slot));
        let shape = self.shape(slot);
        let inner = inner_of(shape, axis)?;
        let count = len(self.shape(updates))?;
        let lane = split(inner, len(self.shape(indices))?)?;
        let index = self.element(slot, indices, &lane.1, &arguments);
        let value = self.element(slot, updates, "j", &arguments);
        let target = join(inner, size, &lane, "i");
        writeln!(
            self.source,
            "AURA_KERNEL void k{slot}(AURA_MEMORY {ty}* out{parameters} AURA_PLACE) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (j >= {count}LL) return;\n    \
             long long i = (long long){index};\n    \
             if (i >= 0 && i < {size}LL) atomicAdd(&out[{target}], {value});\n}}"
        )
        .expect("writing to a string cannot fail");
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes: checked_byte_len(len(shape)?, kind_bytes(self.dtype(slot)), "buffer size")?,
            threads: count,
            inputs: leaves,
            clear: true,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }

    /// The kernel of `slot`, the place of each lane's largest or smallest
    /// element: one thread reads one lane.
    fn arg_reduce(
        &mut self,
        slot: usize,
        largest: bool,
        axis: usize,
        operand: usize,
    ) -> Result<()> {
        let leaves = self.emit_operands(slot, &[operand])?;
        let (parameters, arguments) = self.signature(&leaves);
        let ty = value_type(self.dtype(operand));
        let source = self.shape(operand);
        let (length, inner) = (source[axis], inner_of(source, axis)?);
        let lanes = len(source)? / length;
        let first = self.element(slot, operand, "start", &arguments);
        let next = self.element(slot, operand, "(start + k * step)", &arguments);
        let wins = if largest { ">" } else { "<" };
        if let Some(parts) = lane_parts(inner, length).filter(|_| inner == 1) {
            // Thread `part` of a lane finds the best of the places `part`,
            // `part + parts` and so on, then one thread for each lane
            // picks among what its threads found.
            let (first, next, found) = (
                self.element(slot, operand, "(start + part)", &arguments),
                self.element(slot, operand, "(start + k)", &arguments),
                self.element(slot, operand, "(start + at)", &arguments),
            );
            let threads = checked_mul(lanes, parts, "reduction thread count")?;
            writeln!(
                self.source,
                "AURA_KERNEL void k{slot}r0(AURA_MEMORY long long* out{parameters} AURA_PLACE) {{\n    \
                 long long t = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                 if (t >= {threads}LL) return;\n    \
                 long long part = t % {parts}LL;\n    \
                 long long start = (t / {parts}LL) * {length}LL;\n    \
                 {ty} best = {first};\n    \
                 long long place = part;\n    \
                 for (long long k = part + {parts}LL; k < {length}LL; k += {parts}LL) {{\n        \
                 {ty} value = {next};\n        \
                 if (value {wins} best || (value != value && best == best)) {{ best = value; place = k; }}\n    \
                 }}\n    \
                 out[t] = place;\n}}\n\
                 AURA_KERNEL void k{slot}(AURA_MEMORY long long* out{parameters}, const AURA_MEMORY long long* in AURA_PLACE) {{\n    \
                 long long lane = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                 if (lane >= {lanes}LL) return;\n    \
                 long long start = lane * {length}LL;\n    \
                 long long place = in[lane * {parts}LL];\n    \
                 long long at = place;\n    \
                 {ty} best = {found};\n    \
                 for (long long part = 1; part < {parts}LL; part++) {{\n        \
                 at = in[lane * {parts}LL + part];\n        \
                 {ty} value = {found};\n        \
                 bool none = value != value, held = best != best;\n        \
                 if (none ? (!held || at < place) : (!held && (value {wins} best || (value == best && at < place)))) {{ best = value; place = at; }}\n    \
                 }}\n    \
                 out[lane] = place;\n}}"
            )
            .expect("writing to a string cannot fail");
            let partial = self.scratch();
            self.actions.push(Action::Kernel {
                name: format!("k{slot}r0"),
                output: partial,
                bytes: checked_byte_len(threads, 8, "reduction buffer size")?,
                threads,
                inputs: leaves.clone(),
                clear: false,
                more: Vec::new(),
                onto: None,
            });
            let mut inputs = leaves;
            inputs.push(partial);
            self.actions.push(Action::Kernel {
                name: format!("k{slot}"),
                output: slot,
                bytes: checked_byte_len(lanes, 8, "reduction buffer size")?,
                threads: lanes,
                inputs,
                clear: false,
                more: Vec::new(),
                onto: None,
            });
            return Ok(());
        }
        writeln!(
            self.source,
            "AURA_KERNEL void k{slot}(AURA_MEMORY long long* out{parameters} AURA_PLACE) {{\n    \
             long long lane = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (lane >= {lanes}LL) return;\n    \
             const long long step = {inner}LL;\n    \
             long long start = (lane / step) * ({length}LL * step) + lane % step;\n    \
             {ty} best = {first};\n    \
             long long place = 0;\n    \
             for (long long k = 1; k < {length}LL; k++) {{\n        \
             {ty} value = {next};\n        \
             if (value {wins} best || (value != value && best == best)) {{ best = value; place = k; }}\n    \
             }}\n    \
             out[lane] = place;\n}}"
        )
        .expect("writing to a string cannot fail");
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes: checked_byte_len(lanes, 8, "reduction buffer size")?,
            threads: lanes,
            inputs: leaves,
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }

    /// The kernels of the reduction step `slot`.
    fn reduce(
        &mut self,
        slot: usize,
        reduction: i64,
        axis: Option<i64>,
        operand: usize,
    ) -> Result<()> {
        let dtype = self.dtype(slot);
        // The threads add in `ty`. What they hand each other is kept in
        // it, and the result is stored as `out_ty`.
        let (ty, out_ty) = (value_type(dtype), c_type(dtype));
        let part_bytes = value_bytes(dtype);
        let suffix = if dtype == Kind::Float64 { "d" } else { "f" };
        let combine = |acc: &str, value: &str| match reduction {
            1 => format!("aura_min_{suffix}({acc}, {value})"),
            2 => format!("aura_max_{suffix}({acc}, {value})"),
            _ => format!("{acc} + {value}"),
        };
        let leaves = self.operand_leaves(operand);
        self.emit_operand(slot, operand, &leaves)?;
        let (parameters, arguments) = self.signature(&leaves);
        let source = self.shape(operand);
        let count = len(source)?;
        let at = |index: &str| self.element(slot, operand, index, &arguments);
        let bytes = kind_bytes(dtype);
        match axis {
            Some(axis) => {
                // One thread reduces one lane.
                let axis = if axis < 0 {
                    (axis + source.len() as i64) as usize
                } else {
                    axis as usize
                };
                let length = source[axis];
                let inner = strides(source)?[axis];
                let lanes = count / length;
                let finish = if reduction == 3 {
                    format!("acc / ({ty}){length}")
                } else {
                    "acc".to_string()
                };
                if let Some(parts) = lane_parts(inner, length) {
                    // Thread `part` of a lane reduces the places `part`,
                    // `part + parts` and so on, then one thread for each
                    // lane reduces what its threads wrote.
                    // Thread `t` is place `t % inner` after the axis,
                    // part `(t / inner) % parts`, so threads beside each
                    // other read memory beside each other.
                    let threads = checked_mul(lanes, parts, "reduction thread count")?;
                    let step = combine("acc", &at("(start + k * step)"));
                    let join = combine("acc", "in[base + part * step]");
                    writeln!(
                        self.source,
                        "AURA_KERNEL void k{slot}r0(AURA_MEMORY {ty}* out{parameters} AURA_PLACE) {{\n    \
                         long long t = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                         if (t >= {threads}LL) return;\n    \
                         const long long step = {inner}LL;\n    \
                         long long part = (t / step) % {parts}LL;\n    \
                         long long start = (t / (step * {parts}LL)) * ({length}LL * step) + t % step;\n    \
                         {ty} acc = {first};\n    \
                         for (long long k = part + {parts}LL; k < {length}LL; k += {parts}LL) acc = {step_code};\n    \
                         out[t] = acc;\n}}\n\
                         AURA_KERNEL void k{slot}(AURA_MEMORY {out_ty}* out, const AURA_MEMORY {ty}* in AURA_PLACE) {{\n    \
                         long long lane = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                         if (lane >= {lanes}LL) return;\n    \
                         const long long step = {inner}LL;\n    \
                         long long base = (lane / step) * ({parts}LL * step) + lane % step;\n    \
                         {ty} acc = in[base];\n    \
                         for (long long part = 1; part < {parts}LL; part++) acc = {join};\n    \
                         out[lane] = {finish};\n}}",
                        first = at("(start + part * step)"),
                        step_code = step,
                    )
                    .expect("writing to a string cannot fail");
                    let partial = self.scratch();
                    self.actions.push(Action::Kernel {
                        name: format!("k{slot}r0"),
                        output: partial,
                        bytes: checked_byte_len(threads, part_bytes, "reduction buffer size")?,
                        threads,
                        inputs: leaves,
                        clear: false,
                        more: Vec::new(),
                        onto: None,
                    });
                    self.actions.push(Action::Kernel {
                        name: format!("k{slot}"),
                        output: slot,
                        bytes: checked_byte_len(lanes, bytes, "reduction buffer size")?,
                        threads: lanes,
                        inputs: vec![partial],
                        clear: false,
                        more: Vec::new(),
                        onto: None,
                    });
                    return Ok(());
                }
                let (first, next) = (at("start"), at("(start + k * step)"));
                let step = combine("acc", &next);
                writeln!(
                    self.source,
                    "AURA_KERNEL void k{slot}(AURA_MEMORY {out_ty}* out{parameters} AURA_PLACE) {{\n    \
                     long long lane = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                     if (lane >= {lanes}LL) return;\n    \
                     const long long step = {inner}LL;\n    \
                     long long start = (lane / step) * ({length}LL * step) + lane % step;\n    \
                     {ty} acc = {first};\n    \
                     for (long long k = 1; k < {length}LL; k++) acc = {step};\n    \
                     out[lane] = {finish};\n}}"
                )
                .expect("writing to a string cannot fail");
                self.actions.push(Action::Kernel {
                    name: format!("k{slot}"),
                    output: slot,
                    bytes: checked_byte_len(lanes, bytes, "reduction buffer size")?,
                    threads: lanes,
                    inputs: leaves,
                    clear: false,
                    more: Vec::new(),
                    onto: None,
                });
            }
            None => {
                // The reduction runs in stages. In each stage thread `t`
                // of `threads` reduces the elements `t`, `t + threads`,
                // `t + 2 * threads` and so on, so the threads beside each
                // other read memory beside each other, and the next stage
                // reduces what the threads wrote. The last stage is one
                // thread.
                let operand_element = (at("t"), at("j"));
                let mut remaining = count;
                let mut input: Option<usize> = None;
                let mut stage = 0;
                loop {
                    let threads = if remaining <= LAST_STAGE {
                        1
                    } else {
                        remaining.div_ceil(STAGE_RUN)
                    };
                    let last = threads == 1;
                    let (first, next) = match input {
                        None => operand_element.clone(),
                        Some(_) => ("in[t]".to_string(), "in[j]".to_string()),
                    };
                    let step = combine("acc", &next);
                    let finish = if last && reduction == 3 {
                        format!("acc / ({ty}){count}")
                    } else {
                        "acc".to_string()
                    };
                    let parameters = match input {
                        None => parameters.clone(),
                        Some(_) => format!(", const AURA_MEMORY {ty}* in"),
                    };
                    let stage_ty = if last { out_ty } else { ty };
                    writeln!(
                        self.source,
                        "AURA_KERNEL void k{slot}r{stage}(AURA_MEMORY {stage_ty}* out{parameters} AURA_PLACE) {{\n    \
                         long long t = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
                         if (t >= {threads}LL) return;\n    \
                         {ty} acc = {first};\n    \
                         for (long long j = t + {threads}LL; j < {remaining}LL; j += {threads}LL) acc = {step};\n    \
                         out[t] = {finish};\n}}"
                    )
                    .expect("writing to a string cannot fail");
                    let output = if last { slot } else { self.scratch() };
                    self.actions.push(Action::Kernel {
                        name: format!("k{slot}r{stage}"),
                        output,
                        bytes: checked_byte_len(
                            threads,
                            if last { bytes } else { part_bytes },
                            "reduction buffer size",
                        )?,
                        threads,
                        inputs: match input {
                            None => leaves.clone(),
                            Some(input) => vec![input],
                        },
                        clear: false,
                        more: Vec::new(),
                        onto: None,
                    });
                    if last {
                        break;
                    }
                    input = Some(output);
                    remaining = threads;
                    stage += 1;
                }
            }
        }
        Ok(())
    }

    /// The products of the step `product` into the buffer of `slot`:
    /// the step itself, or the reshape that merges its heads.
    fn matmul(&mut self, slot: usize, product: usize) -> Result<()> {
        let Slot::Step { inputs, .. } = &self.plan.slots[product] else {
            unreachable!("a product is a step")
        };
        let (left, right) = (inputs[0], inputs[1]);
        let (left_shape, right_shape, shape) =
            (self.shape(left), self.shape(right), self.shape(product));
        let (rows, inner) = (
            left_shape[left_shape.len() - 2],
            left_shape[left_shape.len() - 1],
        );
        let columns = right_shape[right_shape.len() - 1];
        let lead = &shape[..shape.len() - 2];
        let left_lead = &left_shape[..left_shape.len() - 2];
        let right_lead = &right_shape[..right_shape.len() - 2];
        let lead_len = len(lead)?;
        let left_matrix = checked_mul(rows, inner, "matmul left matrix size")?;
        let right_matrix = checked_mul(inner, columns, "matmul right matrix size")?;
        let stored = |side: usize| Self::stored(self.plan, &self.materialized, side);
        let (left_stored, right_stored) = (stored(left), stored(right));
        // The element a side's matrix `at` starts at, and for heads read
        // in place the elements from one of its rows to the next: head
        // `h` of stack `b` starts `h` matrices' columns into the rows of
        // its stack, which hold every head.
        let place =
            |stored: Option<Stored>, at: usize, each: usize| -> Result<(usize, Option<usize>)> {
                match stored {
                    Some(Stored {
                        slot, heads: true, ..
                    }) => {
                        let base = self.shape(slot);
                        let (heads, width) = (base[2], base[3]);
                        let row = checked_mul(heads, width, "matmul head row")?;
                        let stack = checked_mul(
                            checked_mul(at / heads, base[1], "matmul head offset")?,
                            row,
                            "matmul head offset",
                        )?;
                        let start = stack
                            .checked_add(checked_mul(at % heads, width, "matmul head offset")?)
                            .ok_or_else(|| size_overflow("matmul head offset"))?;
                        Ok((start, Some(row)))
                    }
                    _ => Ok((checked_mul(at, each, "matmul offset")?, None)),
                }
            };
        let wide = (place(left_stored, 0, 0)?.1, place(right_stored, 0, 0)?.1);
        let mut pairs = Vec::new();
        pairs.try_reserve_exact(lead_len).map_err(|_| {
            Diagnostic::coded(
                "AU4007",
                "matmul batch table exceeds host allocation capacity",
            )
        })?;
        for product in 0..lead_len {
            pairs.push((
                place(
                    left_stored,
                    broadcast_offset(lead, left_lead, product),
                    left_matrix,
                )?
                .0,
                place(
                    right_stored,
                    broadcast_offset(lead, right_lead, product),
                    right_matrix,
                )?
                .0,
            ));
        }
        let dtype = self.dtype(product);
        // Merged heads: product `head` of stack `batch` starts `head`
        // matrices into the rows of its stack, which are all the heads
        // wide.
        let spread = if slot != product {
            checked_byte_len(lead_len, 24, "matmul spread table")?;
            let heads = shape[1];
            let width = checked_mul(heads, columns, "matmul spread width")?;
            let row_stride = checked_mul(rows, width, "matmul spread stride")?;
            let mut offsets = Vec::new();
            offsets.try_reserve_exact(lead_len).map_err(|_| {
                Diagnostic::coded(
                    "AU4007",
                    "matmul spread table exceeds host allocation capacity",
                )
            })?;
            for at in 0..lead_len {
                let batch_offset = checked_mul(at / heads, row_stride, "matmul spread offset")?;
                let head_offset = checked_mul(at % heads, columns, "matmul spread offset")?;
                let start = batch_offset
                    .checked_add(head_offset)
                    .ok_or_else(|| size_overflow("matmul spread offset"))?;
                offsets.push(start);
            }
            Some((width, offsets))
        } else {
            None
        };
        if (spread.is_some() || wide.0.is_some() || wide.1.is_some())
            && self.target == Target::Cuda
            && !self.source.contains(ADDRESSES)
        {
            self.source.push_str(ADDRESSES);
        }
        let swapped = (
            left_stored.is_some_and(|stored| stored.swapped),
            right_stored.is_some_and(|stored| stored.swapped),
        );
        let (left, right) = (
            left_stored.map_or(left, |stored| stored.slot),
            right_stored.map_or(right, |stored| stored.slot),
        );
        self.actions.push(Action::Matmul {
            left,
            right,
            output: slot,
            bytes: checked_byte_len(len(shape)?, kind_bytes(dtype), "buffer size")?,
            double: dtype == Kind::Float64,
            narrow: match dtype {
                Kind::Float16 => Some(Narrow::Half),
                Kind::Bfloat16 => Some(Narrow::Brain),
                _ => None,
            },
            rows,
            inner,
            columns,
            pairs,
            swapped,
            spread,
            wide,
        });
        Ok(())
    }

    /// The actions of an operation on a packed matrix.
    fn packed(&mut self, slot: usize, op: &PackedOp, inputs: &[usize]) -> Result<()> {
        let layout = op.layout;
        let first = inputs[0];
        let kind = self.dtype(slot);
        let count = len(self.shape(first))?;
        if op.kind == PackedKind::Product
            && self.dtype(first) == kind
            && tensor_quant_codegen::unpacks(count / layout.inner)
        {
            let whole = PackedOp {
                kind: PackedKind::Unpack,
                ..*op
            };
            let unpacked = self.scratch();
            self.packed_kernel(format!("u{slot}"), unpacked, &whole, &inputs[1..], kind)?;
            self.actions.push(Action::Matmul {
                left: first,
                right: unpacked,
                output: slot,
                bytes: checked_byte_len(len(self.shape(slot))?, kind_bytes(kind), "buffer size")?,
                double: false,
                narrow: match kind {
                    Kind::Float16 => Some(Narrow::Half),
                    Kind::Bfloat16 => Some(Narrow::Brain),
                    _ => None,
                },
                rows: count / layout.inner,
                inner: layout.inner,
                columns: layout.rows,
                pairs: vec![(0, 0)],
                swapped: (false, true),
                spread: None,
                wide: (None, None),
            });
            return Ok(());
        }
        self.packed_kernel(format!("k{slot}"), slot, op, inputs, kind)
    }

    /// The kernel `name` that writes `op` over `inputs` into the new
    /// buffer `output`, as elements of `kind`.
    fn packed_kernel(
        &mut self,
        name: String,
        output: usize,
        op: &PackedOp,
        inputs: &[usize],
        kind: Kind,
    ) -> Result<()> {
        let first = self.shape(inputs[0]);
        let kernel = tensor_quant_codegen::kernel(
            &name,
            op,
            len(first)?,
            c_type(self.dtype(inputs[0])),
            c_type(kind),
        )
        .ok_or_else(|| size_overflow("packed matrix"))?;
        self.source.push_str(&kernel.source);
        self.actions.push(Action::Kernel {
            name,
            output,
            bytes: checked_byte_len(len(&op.shape(first))?, kind_bytes(kind), "buffer size")?,
            threads: kernel.threads,
            inputs: inputs.to_vec(),
            clear: false,
            onto: None,
            more: Vec::new(),
        });
        Ok(())
    }

    pub(super) fn generate(mut self) -> Result<Program> {
        for slot in 0..self.plan.slots.len() {
            let Slot::Step {
                operation, inputs, ..
            } = &self.plan.slots[slot]
            else {
                continue;
            };
            if !self.materialized[slot] || self.in_lane[slot] {
                continue;
            }
            match operation {
                _ if !self.lanes[slot].is_empty() => self.lane(slot)?,
                _ if self.spread[slot].is_some() => {
                    let product = self.spread[slot].expect("checked above");
                    self.matmul(slot, product)?;
                }
                Operation::Reduce { reduction, axis } => {
                    self.reduce(slot, *reduction, *axis, inputs[0])?;
                }
                Operation::Matmul => self.matmul(slot, slot)?,
                Operation::IndexAdd { axis, size } => {
                    self.index_add(slot, *axis, *size, inputs[0], inputs[1])?;
                }
                Operation::ArgReduce { largest, axis } => {
                    self.arg_reduce(slot, *largest, *axis, inputs[0])?;
                }
                Operation::Packed(_) | Operation::Sample | Operation::Paged(_)
                    if self.target == Target::Metal =>
                {
                    self.metal_kernels(slot, operation, inputs)?;
                }
                Operation::Packed(op) => self.packed(slot, op, inputs)?,
                Operation::Sample => self.sample(slot, inputs)?,
                Operation::Paged(paged) => self.paged(slot, *paged, inputs)?,
                Operation::Reshape(_) if self.materialized[inputs[0]] => {
                    self.actions.push(Action::Alias {
                        output: slot,
                        input: inputs[0],
                    });
                }
                _ => self.map(slot)?,
            }
        }
        if self.target == Target::Metal {
            self.metal_products()?;
        }
        self.launch_maps()?;
        Ok(Program {
            source: self.source,
            actions: self.actions,
            buffers: self.buffers,
        })
    }
}

/// Integer arithmetic wraps. Signed overflow is undefined in C, so the
/// operation runs on the unsigned type.
fn wrapping(dtype: Kind, left: &str, symbol: &str, right: &str) -> String {
    let (signed, unsigned) = match dtype {
        Kind::Int32 => ("int", "unsigned int"),
        _ => ("long long", "unsigned long long"),
    };
    format!("({signed})(({unsigned}){left} {symbol} ({unsigned}){right})")
}

fn binary(code: i64, dtype: Kind, left: &str, right: &str) -> String {
    let float = is_float(dtype);
    let suffix = if dtype == Kind::Float64 { "d" } else { "f" };
    match code {
        0..=2 => {
            let symbol = ["+", "-", "*"][code as usize];
            if float {
                format!("({left} {symbol} {right})")
            } else {
                wrapping(dtype, left, symbol, right)
            }
        }
        3 => format!("({left} / {right})"),
        _ => match code - PAIR_OPERATION_BASE {
            0 if float => format!("aura_min_{suffix}({left}, {right})"),
            1 if float => format!("aura_max_{suffix}({left}, {right})"),
            0 => format!("({left} < {right} ? {left} : {right})"),
            1 => format!("({left} > {right} ? {left} : {right})"),
            _ if dtype == Kind::Float64 => format!("pow({left}, {right})"),
            _ => format!("powf({left}, {right})"),
        },
    }
}

fn unary(code: i64, dtype: Kind, operand: &str) -> String {
    if code == NEGATE_OPERATION {
        return match dtype {
            // The CPU device computes zero minus the element.
            Kind::Float16 | Kind::Bfloat16 | Kind::Float32 => format!("(0.0f - {operand})"),
            Kind::Float64 => format!("(0.0 - {operand})"),
            _ => wrapping(dtype, "0", "-", operand),
        };
    }
    if code == SIGMOID_OPERATION {
        return if dtype == Kind::Float64 {
            format!("(1.0 / (1.0 + exp(-({operand}))))")
        } else {
            format!("(1.0f / (1.0f + expf(-({operand}))))")
        };
    }
    let function = match code {
        TANH_OPERATION => "tanh",
        ERF_OPERATION => "erf",
        0 => "fabs",
        1 => "sqrt",
        2 => "exp",
        3 => "log",
        6 => "sin",
        _ => "cos",
    };
    if dtype == Kind::Float64 {
        format!("{function}({operand})")
    } else {
        format!("{function}f({operand})")
    }
}

/// The CUDA C for `plan` and the actions that run it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(crate) fn generate(plan: &Plan) -> Result<Program> {
    Generator::new(plan, Target::Cuda)?.generate()
}

/// The buffers each action of `program` is the last to read, leaving out
/// the plan's outputs.
pub(crate) fn finished_buffers(program: &Program, plan: &Plan) -> Vec<Vec<usize>> {
    let mut last: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (index, action) in program.actions.iter().enumerate() {
        for buffer in action.reads() {
            last.insert(buffer, index);
        }
    }
    let mut finished = vec![Vec::new(); program.actions.len()];
    for (buffer, index) in last {
        if !plan.outputs.contains(&buffer) {
            finished[index].push(buffer);
        }
    }
    finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_size_helpers_reject_overflow() {
        assert_eq!(
            checked_mul(usize::MAX, 2, "product").unwrap_err().code,
            "AU4005"
        );
        assert_eq!(
            checked_byte_len((1_usize << 62) + 1, 4, "buffer")
                .unwrap_err()
                .code,
            "AU4005"
        );
        assert_eq!(
            checked_byte_len(1_usize << 61, 4, "buffer")
                .unwrap_err()
                .code,
            "AU4005"
        );
        assert_eq!(strides(&[2, usize::MAX, 2]).unwrap_err().code, "AU4005");
        assert_eq!(split(usize::MAX, 2).unwrap_err().code, "AU4005");
        assert!(lane_parts(1, usize::MAX).is_some());
        let bad_dtype = Plan::new(
            vec![Slot::Leaf {
                dtype: 99,
                shape: vec![1],
            }],
            vec![0],
        );
        assert_eq!(generate(&bad_dtype).unwrap_err().code, "AU4007");
    }
}
