//! The Metal device of the `tensor` module.
//!
//! A tensor on this device is an `MTLBuffer` Aura owns. A plan becomes one
//! MPSGraph, which reads its leaves from their buffers and writes its
//! result into a buffer made for it, so nothing is copied and a kernel
//! compiled later can use the same memory. The Objective-C side is
//! `metal_shim.m`. It loads Metal when a program first asks for the
//! device, so a program that never does pays nothing.
//!
//! The steps of a language model that serves requests run as Aura's own
//! kernels instead. `tensor_metal_run.rs` runs those.

use super::{Narrow, Operation, Plan, Slot, Storage, NEGATE_OPERATION, PAIR_OPERATION_BASE};
use crate::runtime_value::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[path = "tensor_metal_run.rs"]
mod tensor_metal_run;

pub(crate) use tensor_metal_run::has_kernels;
#[cfg(test)]
pub(crate) use tensor_metal_run::run as run_kernels;

extern "C" {
    fn aura_metal_available() -> i32;
    fn aura_metal_indexed() -> i32;
    fn aura_metal_buffer_new(bytes: usize) -> *mut c_void;
    fn aura_metal_buffer_contents(buffer: *mut c_void) -> *mut u8;
    fn aura_metal_buffer_release(buffer: *mut c_void);
    fn aura_metal_graph_new() -> *mut c_void;
    fn aura_metal_graph_release(graph: *mut c_void);
    fn aura_metal_graph_placeholder(
        graph: *mut c_void,
        dtype: i32,
        rank: i32,
        shape: *const i64,
    ) -> i32;
    #[allow(clippy::too_many_arguments)]
    fn aura_metal_graph_step(
        graph: *mut c_void,
        kind: i32,
        code: i32,
        inputs: *const i32,
        dtype: i32,
        rank: i32,
        shape: *const i64,
        count: i32,
        numbers: *const i64,
    ) -> i32;
    fn aura_metal_graph_run(
        graph: *mut c_void,
        feeds: i32,
        placeholders: *const i32,
        buffers: *const *mut c_void,
        count: i32,
        targets: *const i32,
        outputs: *const *mut c_void,
    ) -> i32;
}

/// Whether this machine has a Metal device that can run a graph.
pub(crate) fn is_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    // SAFETY: the shim call takes no arguments and may run on any thread.
    *AVAILABLE.get_or_init(|| unsafe { aura_metal_available() } == 1)
}

/// Whether the device runs the operations that move elements by index:
/// slices, broadcasts to a shape, joins, index selects and adds, and the
/// place of a maximum. They need macOS 12.
pub(crate) fn moves_by_index() -> bool {
    static INDEXED: OnceLock<bool> = OnceLock::new();
    // SAFETY: the shim call takes no arguments and may run on any thread.
    *INDEXED.get_or_init(|| unsafe { aura_metal_indexed() } == 1)
}

/// Whether the device makes random tensors. The random bits are 64-bit
/// integer arithmetic, which the library must do exactly, so the first
/// call makes a few floats on the device and compares them with the
/// floats of the CPU kernel: the uniform ones bit for bit, and the normal
/// ones within the rounding of the library's own logarithm and cosine. A
/// device that differs, or cannot build the graph, leaves random tensors
/// to the CPU kernel.
pub(crate) fn makes_random() -> bool {
    static RANDOM: OnceLock<bool> = OnceLock::new();
    *RANDOM.get_or_init(|| {
        const COUNT: usize = 96;
        let agrees = |fill: i64, seed: i64| -> Result<bool> {
            let plan = Plan::new(
                vec![
                    Slot::Leaf {
                        dtype: ArrayDType::Int64 as i64,
                        shape: vec![1],
                    },
                    Slot::Step {
                        operation: Operation::Random {
                            fill,
                            dtype: ArrayDType::Float32 as i64,
                            shape: vec![COUNT],
                        },
                        inputs: vec![0],
                        dtype: ArrayDType::Float32 as i64,
                        shape: vec![COUNT],
                    },
                ],
                vec![1],
            );
            let leaf = ArrayValue::new(Box::new([1]), ArrayStorage::Int64(vec![seed].into()))?;
            let storage = run_graph(&plan, &[Storage::Host(leaf)])?
                .pop()
                .expect("a plan gives its result");
            let found = storage.to_host(ArrayDType::Float32 as i64, &[COUNT])?;
            let kernel = if fill == 0 {
                super::tensor_kernels::Fill::Uniform
            } else {
                super::tensor_kernels::Fill::Normal
            };
            let expected = super::tensor_kernels::filled(
                kernel,
                Box::new([COUNT]),
                seed as u64,
                ArrayDType::Float32,
            )?;
            let same = match (&*found.elements()?, &*expected.elements()?) {
                (ArrayStorage::Float32(found), ArrayStorage::Float32(expected)) if fill == 0 => {
                    found[..] == expected[..]
                }
                (ArrayStorage::Float32(found), ArrayStorage::Float32(expected)) => {
                    found.iter().zip(expected.iter()).all(|(found, expected)| {
                        (found - expected).abs() <= 8.0 * f32::EPSILON * expected.abs().max(1.0)
                    })
                }
                _ => false,
            };
            Ok(same)
        };
        moves_by_index()
            && [0_i64, 1].into_iter().all(|fill| {
                [7_i64, -3, i64::MIN + 12_345]
                    .into_iter()
                    .all(|seed| agrees(fill, seed).unwrap_or(false))
            })
    })
}

fn metal_error(message: &str) -> Diagnostic {
    Diagnostic::coded("AU4007", format!("the metal device {message}"))
}

/// An `MTLBuffer` in shared storage, which the CPU and the GPU both
/// address, and the last kernels started that use it.
pub(crate) struct Memory {
    handle: *mut c_void,
    /// The bytes of the whole buffer, a multiple of [`ROOM`].
    room: usize,
    /// The number of the last command buffer that reads or writes it. See
    /// `tensor_metal_run.rs`.
    last: AtomicU64,
}

// SAFETY: an `MTLBuffer` may be retained, released and read on any thread.
// The CPU writes one only before it is shared, when no kernel uses it.
unsafe impl Send for Memory {}
// SAFETY: as above.
unsafe impl Sync for Memory {}

/// The elements of a tensor: the first bytes of a buffer.
pub(crate) struct Buffer {
    memory: Arc<Memory>,
    bytes: usize,
}

/// Buffers no tensor holds any more, by size. Allocating a large buffer
/// costs more than the arithmetic that fills it, and a loop makes and
/// drops buffers of the same few sizes, so a dropped buffer waits here for
/// the next tensor of its size.
struct Pool {
    /// Each buffer's handle and the last kernels that use it.
    free: HashMap<usize, Vec<(usize, u64)>>,
    bytes: usize,
}

/// The most memory the pool keeps. A buffer dropped beyond it is released.
const MAX_POOLED_BYTES: usize = 1 << 29;

/// Buffers are made in multiples of this, so tensors of nearly one size
/// share them and a kernel may read whole vectors.
const ROOM: usize = 256;

fn pool() -> std::sync::MutexGuard<'static, Pool> {
    static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
    POOL.get_or_init(|| {
        Mutex::new(Pool {
            free: HashMap::new(),
            bytes: 0,
        })
    })
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for Memory {
    fn drop(&mut self) {
        let mut pool = pool();
        if let Some(total) = pool.bytes.checked_add(self.room) {
            if total <= MAX_POOLED_BYTES {
                pool.bytes = total;
                pool.free
                    .entry(self.room)
                    .or_default()
                    .push((self.handle as usize, *self.last.get_mut()));
                return;
            }
        }
        drop(pool);
        // SAFETY: `handle` is the one reference this value owns. Kernels
        // under way hold their own.
        unsafe { aura_metal_buffer_release(self.handle) }
    }
}

impl Memory {
    /// Memory of at least `bytes` bytes whose contents are not set. The
    /// CPU may write it at once when `idle` asks for memory no kernel
    /// uses. Otherwise only a kernel may, which waits for the ones before
    /// it.
    fn new(bytes: usize, idle: bool) -> Result<Arc<Self>> {
        let room = bytes
            .max(1)
            .checked_next_multiple_of(ROOM)
            .ok_or_else(|| metal_error("cannot make so large a buffer"))?;
        let ended = if idle {
            tensor_metal_run::ended()
        } else {
            u64::MAX
        };
        let pooled = {
            let mut pool = pool();
            let taken = pool.free.get_mut(&room).and_then(|free| {
                let place = free.iter().rposition(|&(_, last)| last <= ended)?;
                Some(free.swap_remove(place))
            });
            if taken.is_some() {
                pool.bytes -= room;
            }
            taken
        };
        let (handle, last) = match pooled {
            Some((handle, last)) => (handle as *mut c_void, last),
            // SAFETY: the shim returns a retained buffer or null.
            None => (unsafe { aura_metal_buffer_new(room) }, 0),
        };
        if handle.is_null() {
            return Err(metal_error(&format!(
                "could not allocate a buffer of {room} bytes"
            )));
        }
        Ok(Arc::new(Self {
            handle,
            room,
            last: AtomicU64::new(last),
        }))
    }
}

impl Buffer {
    /// A buffer of `bytes` bytes for a kernel to write.
    fn new(bytes: usize) -> Result<Self> {
        Ok(Self {
            memory: Memory::new(bytes, false)?,
            bytes,
        })
    }

    /// A buffer holding `bytes`.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let buffer = Self {
            memory: Memory::new(bytes.len(), true)?,
            bytes: bytes.len(),
        };
        let dst = buffer.contents()?;
        // SAFETY: `dst` is non-null, the buffer holds `bytes.len()` bytes,
        // no kernel uses it and nothing else refers to it yet.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len()) };
        Ok(buffer)
    }

    /// Which memory this is.
    #[cfg(test)]
    pub(crate) fn place(&self) -> usize {
        self.memory.handle as usize
    }

    /// The first byte of the buffer, after waiting for the kernels that
    /// write it.
    fn contents(&self) -> Result<*mut u8> {
        tensor_metal_run::finish(self.memory.last.load(Ordering::Acquire))?;
        // SAFETY: `handle` is a live shared-storage buffer.
        let ptr = unsafe { aura_metal_buffer_contents(self.memory.handle) };
        super::checked_non_null_buffer_ptr(ptr, "metal")
    }

    /// A buffer holding the elements of a non-empty Array in row-major
    /// order.
    pub(crate) fn from_array(elements: &ArrayValue) -> Result<Self> {
        let storage = elements.elements()?;
        fn bytes_of<T>(values: &[T]) -> &[u8] {
            // SAFETY: the element types are plain numbers and `bool`, which
            // have no padding.
            unsafe {
                std::slice::from_raw_parts(values.as_ptr().cast(), std::mem::size_of_val(values))
            }
        }
        let bytes = match &*storage {
            ArrayStorage::Int32(values) => bytes_of::<i32>(values),
            ArrayStorage::Int64(values) => bytes_of::<i64>(values),
            ArrayStorage::Float32(values) => bytes_of::<f32>(values),
            ArrayStorage::Float64(values) => bytes_of::<f64>(values),
            ArrayStorage::Bool(values) => bytes_of::<bool>(values),
        };
        Self::from_bytes(bytes)
    }

    /// A buffer holding the elements of a non-empty `float32` Array as
    /// 16-bit floats.
    pub(crate) fn from_narrow_array(elements: &ArrayValue, narrow: Narrow) -> Result<Self> {
        Self::from_bytes(&super::tensor_kernels::narrow_bytes(elements, narrow)?)
    }

    /// A `float32` Array of the buffer's 16-bit floats.
    pub(crate) fn to_narrow_array(&self, shape: &[usize], narrow: Narrow) -> Result<ArrayValue> {
        let count = checked_array_element_count(shape)?;
        if count.checked_mul(2) != Some(self.bytes) {
            return Err(metal_error(
                "received a buffer whose size does not match its shape",
            ));
        }
        let from = self.contents()?;
        // SAFETY: `from` is non-null and the buffer holds `bytes` bytes,
        // which no kernel writes any more.
        let bytes = unsafe { std::slice::from_raw_parts(from, self.bytes) };
        super::tensor_kernels::from_narrow_bytes(shape, bytes, narrow)
    }

    /// An Array holding a copy of the buffer's elements.
    pub(crate) fn to_array(&self, dtype: ArrayDType, shape: &[usize]) -> Result<ArrayValue> {
        let (len, expected_bytes) = super::checked_tensor_byte_len(shape, dtype)?;
        if expected_bytes != self.bytes {
            return Err(metal_error(
                "received a buffer whose size does not match its shape",
            ));
        }
        fn read<T: Copy + Default>(
            buffer: &Buffer,
            len: usize,
            expected_bytes: usize,
        ) -> Result<Box<[T]>> {
            let mut values = try_array_buffer(len, "Metal tensor read")?;
            values.resize(len, T::default());
            let src = buffer.contents()?;
            // SAFETY: `src` is non-null, the buffer holds `expected_bytes`
            // bytes for `len` elements of `T`, and `values` is a separate
            // allocation of the same size.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    src,
                    values.as_mut_ptr().cast::<u8>(),
                    expected_bytes,
                );
            }
            Ok(values.into_boxed_slice())
        }
        let storage = match dtype {
            ArrayDType::Int32 => {
                ArrayStorage::Int32(read::<i32>(self, len, expected_bytes)?.into())
            }
            ArrayDType::Int64 => {
                ArrayStorage::Int64(read::<i64>(self, len, expected_bytes)?.into())
            }
            ArrayDType::Float32 => {
                ArrayStorage::Float32(read::<f32>(self, len, expected_bytes)?.into())
            }
            ArrayDType::Float64 => {
                ArrayStorage::Float64(read::<f64>(self, len, expected_bytes)?.into())
            }
            ArrayDType::Bool => {
                // A byte the GPU wrote may be any non-zero value for true.
                let flags: Box<[bool]> = read::<u8>(self, len, expected_bytes)?
                    .iter()
                    .map(|&byte| byte != 0)
                    .collect();
                ArrayStorage::Bool(flags.into())
            }
        };
        ArrayValue::new(shape.into(), storage)
    }
}

/// A compiled plan: an MPSGraph, the index in it of each leaf's tensor,
/// and the index of each output's.
struct Graph {
    handle: *mut c_void,
    placeholders: Vec<i32>,
    targets: Vec<i32>,
}

// SAFETY: a graph is used only under the cache's lock.
unsafe impl Send for Graph {}

impl Drop for Graph {
    fn drop(&mut self) {
        // SAFETY: `handle` is the one reference this value owns.
        unsafe { aura_metal_graph_release(self.handle) }
    }
}

/// The shim's code for a dtype.
fn dtype_code(dtype: i64) -> i32 {
    dtype as i32
}

fn shape_numbers(shape: &[usize]) -> Vec<i64> {
    shape.iter().map(|&dimension| dimension as i64).collect()
}

impl Graph {
    fn compile(plan: &Plan) -> Result<Self> {
        // SAFETY: the shim returns a retained graph or null.
        let handle = unsafe { aura_metal_graph_new() };
        if handle.is_null() {
            return Err(metal_error("could not make a graph"));
        }
        let mut graph = Self {
            handle,
            placeholders: Vec::new(),
            targets: Vec::new(),
        };
        let shape_of = |slot: usize| match &plan.slots[slot] {
            Slot::Leaf { shape, .. } | Slot::Step { shape, .. } => shape,
        };
        let mut tensors: Vec<i32> = Vec::with_capacity(plan.slots.len());
        for slot in plan.slots.iter() {
            let (slot_dtype, slot_shape) = match slot {
                Slot::Leaf { dtype, shape } | Slot::Step { dtype, shape, .. } => (*dtype, shape),
            };
            let slot_dtype = ArrayDType::from_code(slot_dtype)
                .ok_or_else(|| metal_error("received an unknown dtype"))?;
            super::checked_tensor_byte_len(slot_shape, slot_dtype)?;
            let tensor = match slot {
                Slot::Leaf { dtype, shape } => {
                    let shape = shape_numbers(shape);
                    // SAFETY: `shape` holds `rank` numbers.
                    let tensor = unsafe {
                        aura_metal_graph_placeholder(
                            handle,
                            dtype_code(*dtype),
                            shape.len() as i32,
                            shape.as_ptr(),
                        )
                    };
                    graph.placeholders.push(tensor);
                    tensor
                }
                Slot::Step {
                    operation,
                    inputs,
                    dtype,
                    shape,
                } => {
                    let (kind, code, numbers): (i32, i64, Vec<i64>) = match operation {
                        Operation::Binary(code) if *code < PAIR_OPERATION_BASE => {
                            (0, *code, Vec::new())
                        }
                        Operation::Binary(code) => (0, 4 + code - PAIR_OPERATION_BASE, Vec::new()),
                        Operation::Unary(NEGATE_OPERATION) => (1, 8, Vec::new()),
                        Operation::Unary(code) => (1, *code, Vec::new()),
                        Operation::Compare(code) => (2, *code, Vec::new()),
                        Operation::Where => (3, 0, Vec::new()),
                        Operation::Reduce { reduction, axis } => {
                            let rank = match &plan.slots[inputs[0]] {
                                Slot::Leaf { shape, .. } | Slot::Step { shape, .. } => {
                                    shape.len() as i64
                                }
                            };
                            let axes = match axis {
                                Some(axis) if *axis < 0 => vec![axis + rank],
                                Some(axis) => vec![*axis],
                                None => (0..rank).collect(),
                            };
                            (4, *reduction, axes)
                        }
                        Operation::Matmul => (5, 0, Vec::new()),
                        Operation::Reshape(_) => (6, 0, Vec::new()),
                        Operation::Permute(axes) => {
                            let rank = shape.len() as i64;
                            let axes = if axes.is_empty() {
                                (0..rank).rev().collect()
                            } else {
                                axes.iter()
                                    .map(|&axis| if axis < 0 { axis + rank } else { axis })
                                    .collect()
                            };
                            (7, 0, axes)
                        }
                        Operation::Cast(_) => (8, 0, Vec::new()),
                        Operation::Slice { axis, step, length } => {
                            (9, 0, vec![*axis as i64, *step as i64, *length as i64])
                        }
                        Operation::Unslice { axis, step, .. } => (
                            10,
                            0,
                            vec![
                                *axis as i64,
                                *step as i64,
                                shape_of(inputs[0])[*axis] as i64,
                            ],
                        ),
                        Operation::Expand(_) => (11, 0, Vec::new()),
                        Operation::Concat { axis } => (12, 0, vec![*axis as i64]),
                        Operation::Take { axis } => {
                            (13, 0, vec![*axis as i64, shape_of(inputs[0])[*axis] as i64])
                        }
                        Operation::IndexAdd { axis, size } => {
                            (14, 0, vec![*axis as i64, *size as i64])
                        }
                        Operation::ArgReduce { largest, axis } => (
                            15,
                            i64::from(*largest),
                            vec![*axis as i64, shape_of(inputs[0])[*axis] as i64],
                        ),
                        Operation::Random { fill, .. } => (16, *fill, Vec::new()),
                        Operation::Packed(_) => {
                            unreachable!("a product with a packed matrix runs as a kernel")
                        }
                        Operation::Paged(_) | Operation::Sample => {
                            unreachable!("paged caches and picks of tokens run as kernels")
                        }
                    };
                    let mut operands = [-1_i32; 3];
                    for (operand, &input) in operands.iter_mut().zip(inputs) {
                        *operand = tensors[input];
                    }
                    let shape = shape_numbers(shape);
                    // SAFETY: `operands` holds three indices, `shape` holds
                    // `rank` numbers and `numbers` holds `count`.
                    unsafe {
                        aura_metal_graph_step(
                            handle,
                            kind,
                            code as i32,
                            operands.as_ptr(),
                            dtype_code(*dtype),
                            shape.len() as i32,
                            shape.as_ptr(),
                            numbers.len() as i32,
                            numbers.as_ptr(),
                        )
                    }
                }
            };
            if tensor < 0 {
                return Err(metal_error("could not build an operation"));
            }
            tensors.push(tensor);
        }
        graph.targets = plan.outputs.iter().map(|&output| tensors[output]).collect();
        Ok(graph)
    }
}

/// The most compiled plans kept. A program has a handful of expression
/// shapes, so this only bounds one that makes a new shape forever.
const MAX_COMPILED_PLANS: usize = 256;

/// The plans compiled so far.
static COMPILED_PLANS: AtomicU64 = AtomicU64::new(0);

/// How many plans this program has made kernels or a graph for.
pub(crate) fn compiled_plans() -> i64 {
    COMPILED_PLANS.load(Ordering::Relaxed) as i64
}

/// Whether Aura's own kernels run `plan`. The library has no 16-bit
/// brain floats, paged caches, picks of tokens or packed matrices, and it
/// moves integers as `float32`. The other plans, such as the steps of a
/// training loop, are graphs of the library.
fn needs_kernels(plan: &Plan) -> bool {
    static ALWAYS: OnceLock<bool> = OnceLock::new();
    let always = *ALWAYS.get_or_init(|| {
        std::env::var("AURA_TENSOR_METAL_KERNELS").is_ok_and(|setting| setting == "all")
    });
    let whole = |dtype: i64| {
        matches!(
            ArrayDType::from_code(dtype),
            Some(ArrayDType::Int32 | ArrayDType::Int64)
        )
    };
    (always && has_kernels())
        || plan.slots.iter().any(|slot| match slot {
            Slot::Leaf { dtype, .. } => Narrow::from_code(*dtype).is_some(),
            Slot::Step {
                operation, dtype, ..
            } => {
                Narrow::from_code(*dtype).is_some()
                    || match operation {
                        Operation::Paged(_) | Operation::Sample | Operation::Packed(_) => true,
                        Operation::Slice { .. } | Operation::Take { .. } => whole(*dtype),
                        _ => false,
                    }
            }
        })
}

/// Runs `plan` over `leaves` and gives the memory of each of its outputs,
/// in order. `spent` says which leaves nothing reads after the run. The
/// kernels may still be running: a read of an output waits for them.
pub(crate) fn run(plan: &Plan, leaves: &[Storage], spent: &[bool]) -> Result<Vec<Storage>> {
    if !needs_kernels(plan) {
        return run_graph(plan, leaves);
    }
    if let Some(outputs) = tensor_metal_run::run(plan, leaves, spent)? {
        return Ok(outputs);
    }
    // A plan the kernels do not cover, such as one of too many operands.
    Ok(plan
        .run_on_host(leaves)?
        .into_iter()
        .map(Storage::Host)
        .collect())
}

/// Runs `plan` as a graph of the library.
fn run_graph(plan: &Plan, leaves: &[Storage]) -> Result<Vec<Storage>> {
    static COMPILED: OnceLock<Mutex<HashMap<Plan, Graph>>> = OnceLock::new();
    let trace = super::trace_level() > 0;
    if trace {
        eprintln!("aura tensor: program={:.2}ms", super::trace_gap());
    }
    // A leaf in host memory is copied to a buffer for this run.
    let mut uploaded: Vec<Arc<Buffer>> = Vec::new();
    let mut buffers: Vec<*mut c_void> = Vec::with_capacity(leaves.len());
    let mut leaf_iter = leaves.iter();
    for slot in plan.slots.iter() {
        let Slot::Leaf {
            dtype: leaf_dtype,
            shape: leaf_shape,
        } = slot
        else {
            continue;
        };
        let leaf_dtype = ArrayDType::from_code(*leaf_dtype)
            .ok_or_else(|| metal_error("received an unknown leaf dtype"))?;
        let (_, expected_bytes) = super::checked_tensor_byte_len(leaf_shape, leaf_dtype)?;
        let leaf = leaf_iter
            .next()
            .ok_or_else(|| metal_error("received fewer leaves than the plan expects"))?;
        match leaf {
            Storage::Metal(buffer) => {
                if buffer.bytes != expected_bytes {
                    return Err(metal_error(&format!(
                        "received a leaf buffer of {} bytes for a shape requiring {expected_bytes} bytes",
                        buffer.bytes
                    )));
                }
                // The library waits for the kernels that write a leaf, but
                // says nothing when one failed.
                tensor_metal_run::finish(buffer.memory.last.load(Ordering::Acquire))?;
                buffers.push(buffer.memory.handle);
            }
            Storage::Host(elements) => {
                let buffer = Arc::new(Buffer::from_array(elements)?);
                if buffer.bytes != expected_bytes {
                    return Err(metal_error(&format!(
                        "received a host leaf of {} bytes for a shape requiring {expected_bytes} bytes",
                        buffer.bytes
                    )));
                }
                buffers.push(buffer.memory.handle);
                uploaded.push(buffer);
            }
        }
    }
    if leaf_iter.next().is_some() {
        return Err(metal_error("received more leaves than the plan expects"));
    }
    let mut outputs: Vec<Buffer> = Vec::with_capacity(plan.outputs.len());
    for &output in &plan.outputs {
        let (dtype, shape) = match &plan.slots[output] {
            Slot::Leaf { dtype, shape } | Slot::Step { dtype, shape, .. } => (*dtype, shape),
        };
        let dtype = ArrayDType::from_code(dtype)
            .ok_or_else(|| metal_error("received an unknown output dtype"))?;
        let (_, output_bytes) = super::checked_tensor_byte_len(shape, dtype)?;
        outputs.push(Buffer::new(output_bytes)?);
    }
    let handles: Vec<*mut c_void> = outputs.iter().map(|output| output.memory.handle).collect();
    let mut compiled = COMPILED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let known = compiled.contains_key(plan);
    if !known {
        if compiled.len() >= MAX_COMPILED_PLANS {
            compiled.clear();
        }
        compiled.insert(plan.clone(), Graph::compile(plan)?);
        COMPILED_PLANS.fetch_add(1, Ordering::Relaxed);
    }
    let graph = &compiled[plan];
    let built = if trace { super::trace_gap() } else { 0.0 };
    // SAFETY: `placeholders` and `buffers` hold one entry per leaf,
    // `targets` and `handles` one per output, and every buffer is alive
    // and holds its tensor's shape.
    let status = unsafe {
        aura_metal_graph_run(
            graph.handle,
            buffers.len() as i32,
            graph.placeholders.as_ptr(),
            buffers.as_ptr(),
            handles.len() as i32,
            graph.targets.as_ptr(),
            handles.as_ptr(),
        )
    };
    drop(compiled);
    drop(uploaded);
    if status != 0 {
        return Err(metal_error("could not run a graph"));
    }
    if trace {
        // The first run of a graph includes the library's own compile.
        eprintln!(
            "aura tensor: metal steps={} leaves={} outputs={} new={} build={built:.2}ms run={:.2}ms",
            plan.slots.len() - leaves.len(),
            leaves.len(),
            outputs.len(),
            !known,
            super::trace_gap()
        );
    }
    Ok(outputs
        .into_iter()
        .map(|output| Storage::Metal(Arc::new(output)))
        .collect())
}
