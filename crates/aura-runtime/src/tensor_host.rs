//! The host part of the builtin `tensor` module.
//!
//! A `tensor.Node` is a reference-counted handle to memory a device owns.
//! `std/tensor.au` keeps one in each `Tensor[T]` and calls the functions
//! here for every operation. Shapes and dtypes are checked here, on the
//! host, with the Array rules, so a mistake is reported by the call that
//! made it on every device.
//!
//! The CPU device keeps a node's elements in an [`ArrayValue`] and runs
//! each operation through the Array kernels when it is asked for. Integer
//! arithmetic wraps, as it does on a GPU, so a result does not depend on
//! the device.
//!
//! A GPU device keeps an operation its library has as a waiting node, and
//! runs the whole expression behind a tensor as one [`Plan`] when the
//! tensor is read. An operation the library lacks runs through the Array
//! kernels at once, in host memory, so every operation exists on every
//! device with one meaning.

use super::*;
use host_builtins::HostBuiltinFn;
use std::sync::Mutex;
use tensor_quant::{Format, Layout, PackedKind, PackedOp};

#[cfg(target_os = "macos")]
#[path = "tensor_metal.rs"]
pub(crate) mod tensor_metal;

#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
#[path = "tensor_codegen.rs"]
pub(crate) mod tensor_codegen;

#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
#[path = "tensor_paged_codegen.rs"]
pub(crate) mod tensor_paged_codegen;

#[cfg(target_os = "linux")]
#[path = "tensor_cuda.rs"]
pub(crate) mod tensor_cuda;

#[path = "tensor_kernels.rs"]
pub(crate) mod tensor_kernels;

#[path = "tensor_grad.rs"]
mod tensor_grad;

#[path = "tensor_weights.rs"]
mod tensor_weights;

#[path = "tensor_quant.rs"]
pub(crate) mod tensor_quant;

#[path = "tensor_gguf.rs"]
mod tensor_gguf;

#[path = "tensor_sample.rs"]
pub(crate) mod tensor_sample;

#[path = "tensor_paged.rs"]
pub(crate) mod tensor_paged;

#[path = "tensor_replay.rs"]
mod tensor_replay;

/// Where a tensor's memory lives. The codes are the ones `std/tensor.au`
/// passes.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TensorDevice {
    Cpu = 0,
    Metal = 1,
    Cuda = 2,
}

impl TensorDevice {
    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            0 => Some(Self::Cpu),
            1 => Some(Self::Metal),
            2 => Some(Self::Cuda),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Metal => "metal",
            Self::Cuda => "cuda",
        }
    }

    /// Whether this process can run work on the device.
    pub fn is_available(self) -> bool {
        match self {
            Self::Cpu => true,
            #[cfg(target_os = "macos")]
            Self::Metal => tensor_metal::is_available(),
            #[cfg(not(target_os = "macos"))]
            Self::Metal => false,
            #[cfg(target_os = "linux")]
            Self::Cuda => tensor_cuda::is_available(),
            #[cfg(not(target_os = "linux"))]
            Self::Cuda => false,
        }
    }

    /// Whether the device has `float64` elements. Metal has none.
    pub const fn has_float64(self) -> bool {
        !matches!(self, Self::Metal)
    }

    /// Whether an operation on the device waits until its result is read.
    const fn is_gpu(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

/// One operation over tensors. A node that is waiting keeps the operation
/// that makes it, and a plan is a list of them.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Operation {
    /// Arithmetic by [`ArrayBinaryOp`] code, or a pair operation by
    /// [`ArrayPairOp`] code plus [`PAIR_OPERATION_BASE`].
    Binary(i64),
    /// An [`ArrayUnaryOp`] code, or [`NEGATE_OPERATION`].
    Unary(i64),
    /// An [`ArrayCompareOp`] code.
    Compare(i64),
    /// Mask, value where it holds, value where it does not.
    Where,
    /// An [`ArrayReduction`] code over one axis, or over every element.
    Reduce {
        reduction: i64,
        axis: Option<i64>,
    },
    Matmul,
    Reshape(Vec<i64>),
    /// The axes in a new order. An empty order reverses them.
    Permute(Vec<i64>),
    /// An [`ArrayDType`] code.
    Cast(i64),
    /// `length` elements of each lane along `axis`, `step` apart, from
    /// the place the second operand holds: a tensor of one `int64`. The
    /// start is an operand so that slices which differ only in where
    /// they start, such as the batches of a training loop, share a plan.
    Slice {
        axis: usize,
        step: usize,
        length: usize,
    },
    /// The reverse of a slice: lanes of `size` elements that hold the
    /// operand's elements from the start the second operand holds,
    /// `step` apart, and zero elsewhere.
    Unslice {
        axis: usize,
        step: usize,
        size: usize,
    },
    /// The operand repeated to a shape its own broadcasts to.
    Expand(Vec<usize>),
    /// Each lane of the first operand followed by the lane of the second.
    Concat {
        axis: usize,
    },
    /// For each index of the second operand, the entry of the first at
    /// that place along `axis`.
    Take {
        axis: usize,
    },
    /// The reverse of a take: lanes of `size` entries, where entry `k` is
    /// the sum of the entries of the first operand whose index, in the
    /// second, is `k`.
    IndexAdd {
        axis: usize,
        size: usize,
    },
    /// The place along `axis` of each lane's largest element, or smallest.
    ArgReduce {
        largest: bool,
        axis: usize,
    },
    /// Random floats of an [`ArrayDType`] code, by a
    /// [`tensor_kernels::Fill`] code. The operand is one `int64`, the
    /// seed, so every seed has the same plan.
    Random {
        fill: i64,
        dtype: i64,
        shape: Vec<usize>,
    },
    /// An operation on a packed matrix of 4 to 8 bits an element.
    Packed(tensor_quant::PackedOp),
    /// An operation on a key-value cache in pages.
    Paged(tensor_paged::Paged),
    /// The next token of each row of scores.
    Sample,
}

/// The dtype code of a `float16` tensor, in [`Operation::Cast`], in
/// [`Operation::Random`] and in a [`Slot`]. `Array` has no such dtype: a
/// `float16` tensor's host memory is a `float32` Array whose elements
/// are all half-precision values, and every result is rounded to one.
/// `float32` holds the exact sum, difference, product, quotient and
/// square root of two halves closely enough that rounding it gives the
/// half-precision result.
pub(crate) const HALF_DTYPE: i64 = 5;

/// The dtype code of a `bfloat16` tensor. Like a `float16` tensor it
/// keeps `float32` values in host memory, each one a `bfloat16`.
pub(crate) const BRAIN_DTYPE: i64 = 6;

/// A 16-bit float dtype that only tensors have. The tensor's dtype on
/// the host is `float32`, and every result is rounded to the narrow one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Narrow {
    /// IEEE half precision: 5 bits of exponent and 10 of fraction.
    Half,
    /// The top half of a `float32`: 8 bits of exponent and 7 of fraction.
    Brain,
}

impl Narrow {
    /// The narrow dtype with the dtype code `code`.
    pub(crate) const fn from_code(code: i64) -> Option<Self> {
        match code {
            HALF_DTYPE => Some(Self::Half),
            BRAIN_DTYPE => Some(Self::Brain),
            _ => None,
        }
    }

    pub(crate) const fn code(self) -> i64 {
        match self {
            Self::Half => HALF_DTYPE,
            Self::Brain => BRAIN_DTYPE,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Half => "float16",
            Self::Brain => "bfloat16",
        }
    }
}

/// The codes of the functions in [`Operation::Unary`] that `Array` does
/// not have.
pub(crate) const TANH_OPERATION: i64 = 65;
pub(crate) const SIGMOID_OPERATION: i64 = 66;
pub(crate) const ERF_OPERATION: i64 = 67;

/// Where a tensor's elements are.
#[derive(Clone)]
pub(crate) enum Storage {
    /// Host memory. The CPU device keeps every tensor here, and a GPU
    /// device keeps here an empty tensor and the result of an operation
    /// its library does not have.
    Host(ArrayValue),
    /// A buffer the Metal device owns.
    #[cfg(target_os = "macos")]
    Metal(Arc<tensor_metal::Buffer>),
    /// Memory the CUDA device owns.
    #[cfg(target_os = "linux")]
    Cuda(Arc<tensor_cuda::Buffer>),
}

impl Storage {
    /// The elements in host memory, for memory of `dtype` and `shape`.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "linux")),
        allow(unused_variables)
    )]
    fn to_host(&self, dtype: i64, shape: &[usize]) -> Result<ArrayValue> {
        match self {
            Self::Host(elements) => Ok(elements.clone()),
            #[cfg(target_os = "linux")]
            Self::Cuda(buffer) if Narrow::from_code(dtype).is_some() => {
                let narrow = Narrow::from_code(dtype).expect("the guard checked the dtype");
                buffer.to_narrow_array(shape, narrow)
            }
            #[cfg(target_os = "macos")]
            Self::Metal(buffer) if Narrow::from_code(dtype).is_some() => {
                let narrow = Narrow::from_code(dtype).expect("the guard checked the dtype");
                buffer.to_narrow_array(shape, narrow)
            }
            #[cfg(target_os = "macos")]
            Self::Metal(buffer) => buffer.to_array(
                ArrayDType::from_code(dtype).expect("a plan holds known dtypes"),
                shape,
            ),
            #[cfg(target_os = "linux")]
            Self::Cuda(buffer) => buffer.to_array(
                ArrayDType::from_code(dtype).expect("a plan holds known dtypes"),
                shape,
            ),
        }
    }
}

/// A node that has not run yet.
struct Pending {
    operation: Operation,
    inputs: Vec<TensorValue>,
    /// The longest chain of waiting nodes below this one, counting it.
    depth: usize,
}

enum State {
    Ready(Storage),
    Pending(Pending),
}

struct TensorNode {
    device: TensorDevice,
    dtype: ArrayDType,
    /// The 16-bit dtype of a `float16` or `bfloat16` tensor: `dtype` is
    /// then `float32`, the dtype of its host memory.
    narrow: Option<Narrow>,
    shape: Box<[usize]>,
    state: Mutex<State>,
    /// Whether a gradient can be asked for with respect to this tensor:
    /// it is watched, or it was computed from a tensor that is.
    tracked: bool,
    /// How a tracked tensor was computed. A watched tensor has none.
    history: Option<History>,
    /// The gradients of this tensor with respect to each watched tensor
    /// it was computed from, once one has been asked for.
    gradients: Mutex<Option<Vec<(TensorValue, TensorValue)>>>,
    /// The watched tensor a variable holds now. Only the node behind a
    /// `Variable[T]` has one.
    variable: Option<Mutex<TensorValue>>,
    /// The sum of the gradients `backward` left on this watched tensor.
    grad: Mutex<Option<TensorValue>>,
    /// The steps a `tensor.Replay` keeps. Only the node behind one has
    /// them.
    recorder: Option<Box<Mutex<tensor_replay::Recorder>>>,
}

/// The tensors `node` holds, moved out of it into `into`.
fn release_held(node: &mut TensorNode, into: &mut Vec<TensorValue>) {
    let state = node
        .state
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let State::Pending(pending) = state {
        into.append(&mut pending.inputs);
    }
    if let Some(history) = &mut node.history {
        into.append(&mut history.inputs);
    }
    let kept = node
        .gradients
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (watched, gradient) in kept.take().into_iter().flatten() {
        into.push(watched);
        into.push(gradient);
    }
    let grad = node
        .grad
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    into.extend(grad.take());
}

impl Drop for TensorNode {
    /// Frees the tensors this one holds without recursion: a chain of
    /// waiting or tracked tensors can be thousands long, and freeing each
    /// from inside the one before it would overflow the stack.
    fn drop(&mut self) {
        let mut held = Vec::new();
        release_held(self, &mut held);
        while let Some(value) = held.pop() {
            if let Some(mut node) = Arc::into_inner(value.0) {
                release_held(&mut node, &mut held);
            }
        }
    }
}

/// The operation that gave a tracked tensor, and its operands.
struct History {
    operation: Operation,
    inputs: Vec<TensorValue>,
}

/// A `tensor.Node`: shared, immutable device memory, or the work that
/// will fill it.
#[derive(Clone)]
pub struct TensorValue(Arc<TensorNode>);

thread_local! {
    /// Tensors assigned to a variable while their work still waited. The
    /// next work that runs on their device computes them.
    static DEFERRED: std::cell::RefCell<Vec<TensorValue>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl PartialEq for TensorValue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for TensorValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("<tensor-node>")
    }
}

/// A chain of waiting nodes longer than this runs when it is made, so a
/// loop that never reads a result cannot grow one without bound. A
/// training step of a deep network is a chain of a few thousand nodes,
/// and it must stay one plan.
const MAX_PENDING_DEPTH: usize = 8192;

impl TensorValue {
    fn ready(
        device: TensorDevice,
        dtype: ArrayDType,
        shape: Box<[usize]>,
        storage: Storage,
    ) -> Self {
        Self::in_state(device, dtype, shape, State::Ready(storage))
    }

    fn in_state(
        device: TensorDevice,
        dtype: ArrayDType,
        shape: Box<[usize]>,
        state: State,
    ) -> Self {
        Self(Arc::new(TensorNode {
            device,
            dtype,
            narrow: None,
            shape,
            state: Mutex::new(state),
            tracked: false,
            history: None,
            gradients: Mutex::new(None),
            variable: None,
            grad: Mutex::new(None),
            recorder: None,
        }))
    }

    /// A watched tensor of the elements of this float tensor, after
    /// running the work it waits on.
    fn watched(&self, name: &str) -> Result<Self> {
        if !matches!(self.dtype(), ArrayDType::Float32 | ArrayDType::Float64) {
            return Err(tensor_error(
                name,
                "expects a float tensor; a gradient exists for floats only",
            ));
        }
        Ok(Self::ready(
            self.device(),
            self.dtype(),
            self.shape().into(),
            self.storage()?,
        )
        .narrowed(self.narrow())
        .tracking(None))
    }

    /// A watched tensor of this tensor's elements, for a variable to
    /// hold. Work this tensor waits on stays waiting and joins the next
    /// work that runs on its device, so
    /// assigning a variable in the middle of a training step does not cut
    /// the step in two.
    fn watched_later(&self, name: &str) -> Result<Self> {
        let depth = self.depth();
        let floats = matches!(self.dtype(), ArrayDType::Float32 | ArrayDType::Float64);
        if depth == 0 || !floats {
            return self.watched(name);
        }
        let later = Self::in_state(
            self.device(),
            self.dtype(),
            self.shape().into(),
            State::Pending(Pending {
                operation: Operation::Reshape(
                    self.shape()
                        .iter()
                        .map(|&dimension| dimension as i64)
                        .collect(),
                ),
                inputs: vec![self.clone()],
                depth: depth + 1,
            }),
        )
        .narrowed(self.narrow())
        .tracking(None);
        DEFERRED.with(|deferred| deferred.borrow_mut().push(later.clone()));
        Ok(later)
    }

    /// The assigned tensors that still wait on `device`, taken off the
    /// list, apart from `roots`.
    fn deferred(device: TensorDevice, roots: &[&TensorValue]) -> Vec<TensorValue> {
        DEFERRED.with(|deferred| {
            let mut deferred = deferred.borrow_mut();
            let mut taken = Vec::new();
            deferred.retain(|node| {
                if node.is_ready() {
                    return false;
                }
                if node.device() != device || roots.contains(&node) {
                    return true;
                }
                taken.push(node.clone());
                false
            });
            taken
        })
    }

    /// The watched tensor this variable holds now.
    fn held(&self, name: &str) -> Result<std::sync::MutexGuard<'_, TensorValue>> {
        self.0
            .variable
            .as_ref()
            .map(|held| {
                held.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            })
            .ok_or_else(|| tensor_error(name, "expects a parameter"))
    }

    /// This new tensor as a tracked one. `history` is how it was computed,
    /// or `None` for a watched tensor.
    fn tracking(mut self, history: Option<History>) -> Self {
        let node = Arc::get_mut(&mut self.0).expect("a new tensor has one holder");
        node.tracked = true;
        node.history = history;
        self
    }

    /// This new tensor as one of the 16-bit dtype `narrow`, if any.
    fn narrowed(mut self, narrow: Option<Narrow>) -> Self {
        if narrow.is_some() {
            Arc::get_mut(&mut self.0)
                .expect("a new tensor has one holder")
                .narrow = narrow;
        }
        self
    }

    /// The tensor's 16-bit float dtype, if it has one.
    pub(crate) fn narrow(&self) -> Option<Narrow> {
        self.0.narrow
    }

    /// The tensor's dtype code in a plan.
    fn code(&self) -> i64 {
        self.0.narrow.map_or(self.0.dtype as i64, Narrow::code)
    }

    /// The name of the tensor's dtype.
    fn dtype_name(&self) -> &'static str {
        self.0
            .narrow
            .map_or_else(|| self.0.dtype.runtime_type_name(), Narrow::name)
    }

    /// The gradient `backward` left on this tensor, if any.
    fn grad(&self) -> Option<TensorValue> {
        self.0
            .grad
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_grad(&self, gradient: Option<TensorValue>) {
        *self
            .0
            .grad
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = gradient;
    }

    pub fn is_tracked(&self) -> bool {
        self.0.tracked
    }

    /// Whether this node is a `Parameter` slot rather than a tensor value.
    fn is_variable(&self) -> bool {
        self.0.variable.is_some()
    }

    /// A tensor of the elements of `elements`, in host memory.
    fn host(device: TensorDevice, elements: ArrayValue) -> Self {
        Self::ready(
            device,
            elements.dtype(),
            elements.shape.clone(),
            Storage::Host(elements),
        )
    }

    pub fn device(&self) -> TensorDevice {
        self.0.device
    }

    pub fn dtype(&self) -> ArrayDType {
        self.0.dtype
    }

    pub fn shape(&self) -> &[usize] {
        &self.0.shape
    }

    pub fn len(&self) -> usize {
        if self.0.shape.contains(&0) {
            return 0;
        }
        self.0.shape.iter().product()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn depth(&self) -> usize {
        match &*self.state() {
            State::Ready(_) => 0,
            State::Pending(pending) => pending.depth,
        }
    }

    /// Whether the tensor's work has run.
    pub fn is_ready(&self) -> bool {
        matches!(&*self.state(), State::Ready(_))
    }

    /// The tensor's memory, after running the work it waits on. Two
    /// threads that ask at once both run the work and store equal results.
    fn storage(&self) -> Result<Storage> {
        if self.is_variable() {
            return Err(tensor_error(
                "tensor",
                "expects a tensor value rather than a parameter",
            ));
        }
        if let State::Ready(storage) = &*self.state() {
            return Ok(storage.clone());
        }
        if trace_level() > 0 && self.device() == TensorDevice::Cuda {
            // The run's own line then reports the time to collect the plan.
            eprintln!("aura tensor: program={:.2}ms", trace_gap());
        }
        tensor_replay::interrupted();
        let deferred = Self::deferred(self.device(), &[self]);
        let mut roots = vec![self];
        roots.extend(&deferred);
        let (plan, leaves, held, spent) = Plan::collect_with_spent(&roots);
        TRACKED_WAITS.with(|waits| waits.set(false));
        let mut storages = plan.run(self.device(), &leaves, &spent)?.into_iter();
        let storage = storages.next().expect("a plan gives its result");
        *self.state() = State::Ready(storage.clone());
        for (node, storage) in deferred.iter().chain(&held).zip(storages) {
            *node.state() = State::Ready(storage);
        }
        Ok(storage)
    }

    /// The tensor's elements in host memory.
    fn elements(&self) -> Result<ArrayValue> {
        if self.device().is_gpu() {
            tensor_replay::interrupted();
        }
        let storage = self.storage()?;
        if trace_level() > 0 && self.device().is_gpu() {
            let host = trace_gap();
            let elements = storage.to_host(self.code(), self.shape());
            eprintln!(
                "aura tensor: read shape={:?} host={host:.2}ms copy={:.2}ms",
                self.shape(),
                trace_gap()
            );
            return elements;
        }
        storage.to_host(self.code(), self.shape())
    }
}

/// One value of a plan: memory that exists, or the result of a step over
/// earlier values.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Slot {
    Leaf {
        dtype: i64,
        shape: Vec<usize>,
    },
    Step {
        operation: Operation,
        inputs: Vec<usize>,
        dtype: i64,
        shape: Vec<usize>,
    },
}

/// A hasher for the address of a node: addresses are spread already, so
/// one multiplication mixes them, and a walk over thousands of nodes does
/// not pay for a keyed hash.
#[derive(Clone, Copy, Default)]
struct PointerHasher(u64);

impl std::hash::Hasher for PointerHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_usize(&mut self, address: usize) {
        self.0 = (address as u64 >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

impl std::hash::BuildHasher for PointerHasher {
    type Hasher = Self;

    fn build_hasher(&self) -> Self {
        *self
    }
}

/// The work one tensor waits on, with every value before the values made
/// from it. The last slot is the tensor. A plan names no memory, so two
/// runs of one expression over tensors of the same shapes have equal
/// plans, and a device compiles the plan once.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    /// Shared, so that a plan that runs again and again is found among the
    /// compiled ones without comparing its steps.
    pub(crate) slots: Arc<Vec<Slot>>,
    /// The slots whose values the run gives back, in the order they were
    /// asked for. The plan of one tensor has its last slot here.
    pub(crate) outputs: Vec<usize>,
    /// The hash of the slots, once it was asked for.
    hash: std::sync::OnceLock<u64>,
}

impl PartialEq for Plan {
    fn eq(&self, other: &Self) -> bool {
        self.outputs == other.outputs
            && (Arc::ptr_eq(&self.slots, &other.slots) || self.slots == other.slots)
    }
}

impl Eq for Plan {}

impl std::hash::Hash for Plan {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        let slots = self.hash.get_or_init(|| {
            let mut hasher = std::hash::DefaultHasher::new();
            self.slots.hash(&mut hasher);
            std::hash::Hasher::finish(&hasher)
        });
        state.write_u64(*slots);
        self.outputs.hash(state);
    }
}

impl Plan {
    pub(crate) fn new(slots: Vec<Slot>, outputs: Vec<usize>) -> Self {
        Self {
            slots: Arc::new(slots),
            outputs,
            hash: std::sync::OnceLock::new(),
        }
    }

    /// The plan for `root` and the memory of its leaves, in slot order.
    #[cfg(test)]
    fn collect(root: &TensorValue) -> (Self, Vec<Storage>) {
        Self::collect_all(&[root])
    }

    /// One plan for all of `roots`, so work they share runs once.
    #[cfg(test)]
    fn collect_all(roots: &[&TensorValue]) -> (Self, Vec<Storage>) {
        let (plan, leaves, _) = Self::collect_nodes(roots);
        (plan, leaves)
    }

    /// The plan for `roots`, with one more output for each waiting tensor
    /// in it that the program still holds, and those tensors in the order
    /// of their outputs. A tensor the program holds is one it can read
    /// again, so the run keeps its memory. Without this, a loop that
    /// computes each value from the last would compute every earlier
    /// value again on each pass.
    #[cfg(test)]
    fn collect_held(roots: &[&TensorValue]) -> (Self, Vec<Storage>, Vec<TensorValue>) {
        let (plan, leaves, held, _) = Self::collect_with_spent(roots);
        (plan, leaves, held)
    }

    /// The plan, the memory of its leaves, the tensors the program holds,
    /// and which leaves are spent.
    fn collect_with_spent(
        roots: &[&TensorValue],
    ) -> (Self, Vec<Storage>, Vec<TensorValue>, Vec<bool>) {
        let (plan, leaves, held, spent, _) = Self::collect_with_leaves(roots);
        (plan, leaves, held, spent)
    }

    /// The same, and for each leaf whether only the waiting work holds
    /// it: nothing reads such a tensor after the run, so a step may write
    /// over its memory. The last list is the tensor of each leaf.
    #[allow(clippy::type_complexity)]
    fn collect_with_leaves(
        roots: &[&TensorValue],
    ) -> (
        Self,
        Vec<Storage>,
        Vec<TensorValue>,
        Vec<bool>,
        Vec<TensorValue>,
    ) {
        let (mut plan, leaves, nodes) = Self::collect_nodes(roots);
        // The holders of each node that are part of the waiting work
        // itself: an operand list, a gradient record, or kept gradients.
        let mut inside: HashMap<*const TensorNode, usize> = HashMap::new();
        let mut count = |node: &TensorValue| {
            *inside.entry(Arc::as_ptr(&node.0)).or_insert(0) += 1;
        };
        for node in &nodes {
            if let State::Pending(pending) = &*node.state() {
                pending.inputs.iter().for_each(&mut count);
            }
            if let Some(history) = &node.0.history {
                history.inputs.iter().for_each(&mut count);
            }
            let kept = node
                .0
                .gradients
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (watched, gradient) in kept.iter().flatten() {
                count(watched);
                count(gradient);
            }
        }
        let mut held = Vec::new();
        let mut spent = Vec::with_capacity(leaves.len());
        for (slot, node) in nodes.iter().enumerate() {
            let waits = matches!(plan.slots[slot], Slot::Step { .. });
            // One holder is the list of nodes here.
            let holders = Arc::strong_count(&node.0) - 1;
            let within = inside.get(&Arc::as_ptr(&node.0)).copied().unwrap_or(0);
            if !waits {
                spent.push(holders <= within && !roots.contains(&node));
            } else if holders > within && !plan.outputs.contains(&slot) {
                plan.outputs.push(slot);
                held.push(node.clone());
            }
        }
        let mut slots = plan.slots.iter();
        let mut nodes = nodes;
        nodes.retain(|_| matches!(slots.next(), Some(Slot::Leaf { .. })));
        (plan, leaves, held, spent, nodes)
    }

    /// The plan for `roots`, the memory of its leaves, and the tensor of
    /// each slot.
    fn collect_nodes(roots: &[&TensorValue]) -> (Self, Vec<Storage>, Vec<TensorValue>) {
        let mut slots = Vec::new();
        let mut leaves = Vec::new();
        let mut nodes = Vec::new();
        let mut seen: HashMap<*const TensorNode, usize, PointerHasher> =
            HashMap::with_hasher(PointerHasher::default());
        let mut outputs = Vec::with_capacity(roots.len());
        // A chain of waiting nodes can be thousands long, so the walk
        // keeps its own stack. A node is entered once to queue its
        // operands and once more, after them, to take its slot.
        let mut stack: Vec<(TensorValue, bool)> = Vec::new();
        for root in roots {
            stack.push(((*root).clone(), false));
            while let Some((node, entered)) = stack.pop() {
                let key = Arc::as_ptr(&node.0);
                if seen.contains_key(&key) {
                    continue;
                }
                let dtype = node.code();
                let slot = {
                    let state = node.state();
                    match &*state {
                        State::Ready(storage) => {
                            leaves.push(storage.clone());
                            Slot::Leaf {
                                dtype,
                                shape: node.shape().to_vec(),
                            }
                        }
                        State::Pending(pending) if !entered => {
                            // The first operand is walked first.
                            stack.push((node.clone(), true));
                            for input in pending.inputs.iter().rev() {
                                if !seen.contains_key(&Arc::as_ptr(&input.0)) {
                                    stack.push((input.clone(), false));
                                }
                            }
                            continue;
                        }
                        State::Pending(pending) => Slot::Step {
                            operation: pending.operation.clone(),
                            inputs: pending
                                .inputs
                                .iter()
                                .map(|input| seen[&Arc::as_ptr(&input.0)])
                                .collect(),
                            dtype,
                            shape: node.shape().to_vec(),
                        },
                    }
                };
                slots.push(slot);
                seen.insert(key, slots.len() - 1);
                nodes.push(node);
            }
            outputs.push(seen[&Arc::as_ptr(&root.0)]);
        }
        (Self::new(slots, outputs), leaves, nodes)
    }

    /// The memory of each output, in order. `spent` says which leaves
    /// nothing reads after the run.
    fn run(
        &self,
        device: TensorDevice,
        leaves: &[Storage],
        spent: &[bool],
    ) -> Result<Vec<Storage>> {
        #[cfg(target_os = "macos")]
        if device == TensorDevice::Metal {
            return tensor_metal::run(self, leaves, spent);
        }
        #[cfg(target_os = "linux")]
        if device == TensorDevice::Cuda {
            return tensor_cuda::run(self, leaves, spent);
        }
        let _ = (device, spent);
        Ok(self
            .run_on_host(leaves)?
            .into_iter()
            .map(Storage::Host)
            .collect())
    }

    /// Runs every step through the Array kernels. This is what a plan
    /// means: a device's result is checked against it.
    pub(crate) fn run_on_host(&self, leaves: &[Storage]) -> Result<Vec<ArrayValue>> {
        let mut leaves = leaves.iter();
        let mut values: Vec<ArrayValue> = Vec::with_capacity(self.slots.len());
        for slot in self.slots.iter() {
            let value = match slot {
                Slot::Leaf { dtype, shape } => leaves
                    .next()
                    .expect("a plan has memory for each leaf")
                    .to_host(*dtype, shape)?,
                Slot::Step {
                    operation,
                    inputs,
                    dtype,
                    ..
                } => {
                    let inputs: Vec<&ArrayValue> =
                        inputs.iter().map(|&input| &values[input]).collect();
                    let result = apply(operation, &inputs)?;
                    match Narrow::from_code(*dtype) {
                        Some(narrow) => tensor_kernels::round_narrow(&result, narrow)?,
                        None => result,
                    }
                }
            };
            values.push(value);
        }
        Ok(self
            .outputs
            .iter()
            .map(|&output| values[output].clone())
            .collect())
    }
}

/// Runs the work `nodes` wait on. Tensors on one GPU device run as one
/// plan, so an expression several of them share is computed once.
fn evaluate_together(nodes: &[TensorValue]) -> Result<()> {
    let mut waiting: Vec<&TensorValue> = Vec::new();
    for node in nodes {
        if !node.is_ready() && !waiting.contains(&node) {
            waiting.push(node);
        }
    }
    let Some(first) = waiting.first() else {
        return Ok(());
    };
    let device = first.device();
    let together = waiting.len() > 1 && waiting.iter().all(|node| node.device() == device);
    if !together {
        return waiting
            .iter()
            .try_for_each(|node| node.storage().map(|_| ()));
    }
    tensor_replay::interrupted();
    let deferred = TensorValue::deferred(device, &waiting);
    let waiting: Vec<&TensorValue> = waiting.into_iter().chain(&deferred).collect();
    let (plan, leaves, held, spent) = Plan::collect_with_spent(&waiting);
    if !runs_early() {
        TRACKED_WAITS.with(|waits| waits.set(false));
    }
    let storages = plan.run(device, &leaves, &spent)?;
    for (node, storage) in waiting.iter().copied().chain(&held).zip(storages) {
        *node.state() = State::Ready(storage);
    }
    Ok(())
}

/// What `AURA_TENSOR_TRACE` asks to be written to standard error: `0`
/// nothing, `2` one line for each run of a plan, each read into host
/// memory and each operation that ran in host memory, `all` (`3`) those
/// lines and every action of each run, and any other value those lines
/// and the slowest actions of each run. The fuller traces wait for the
/// device after every action, so they run slower.
pub(crate) fn trace_level() -> u8 {
    static LEVEL: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *LEVEL.get_or_init(|| match std::env::var("AURA_TENSOR_TRACE").as_deref() {
        Err(_) | Ok("" | "0") => 0,
        Ok("2") => 2,
        Ok("all") => 3,
        Ok(_) => 1,
    })
}

/// The milliseconds since the last call, for the trace: the time the
/// program spent between two traced events.
pub(crate) fn trace_gap() -> f64 {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = std::time::Instant::now();
    let gap = last.map_or(0.0, |last| now.duration_since(last).as_secs_f64() * 1000.0);
    *last = Some(now);
    gap
}

thread_local! {
    /// The tensors set aside to be run together.
    static TOGETHER: std::cell::RefCell<Vec<TensorValue>> = const { std::cell::RefCell::new(Vec::new()) };
}

thread_local! {
    /// Makes the CPU device wait like a GPU device, so the tests of
    /// waiting nodes and plans run on every machine.
    static DEFER_ON_CPU: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether an operation on `device` waits until its result is read.
fn defers(device: TensorDevice) -> bool {
    device.is_gpu() || DEFER_ON_CPU.with(std::cell::Cell::get)
}

/// Validates that `shape` and `dtype` have a non-overflowing element count and
/// byte size within host allocation bounds, returning `(count, bytes)`.
pub(crate) fn checked_tensor_byte_len(
    shape: &[usize],
    dtype: ArrayDType,
) -> Result<(usize, usize)> {
    let count = checked_array_element_count(shape)?;
    let width = tensor_codegen::element_bytes(dtype);
    let mut non_zero_bytes = width;
    for &dimension in shape {
        if dimension != 0 {
            non_zero_bytes = non_zero_bytes
                .checked_mul(dimension)
                .filter(|&bytes| bytes <= isize::MAX as usize)
                .ok_or_else(|| {
                    Diagnostic::coded(
                        "AU4005",
                        format!(
                            "tensor byte size overflows host allocation bounds for shape {shape:?} and dtype `{}`",
                            dtype.runtime_type_name()
                        ),
                    )
                })?;
        }
    }
    let bytes = if count == 0 { 0 } else { non_zero_bytes };
    Ok((count, bytes))
}

pub(crate) fn checked_concat_axis(left: usize, right: usize) -> Result<usize> {
    left.checked_add(right).ok_or_else(|| {
        Diagnostic::coded(
            "AU4005",
            "tensor concatenation axis overflows host allocation bounds",
        )
    })
}

/// Validates that a host-mapped GPU buffer contents pointer is non-null before
/// performing memory copies.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn checked_non_null_buffer_ptr(ptr: *mut u8, device: &str) -> Result<*mut u8> {
    if ptr.is_null() {
        return Err(Diagnostic::coded(
            "AU4007",
            format!("the {device} device returned a buffer with null host contents"),
        ));
    }
    Ok(ptr)
}

/// The dtype and shape of an operation a GPU library runs, or `None` for
/// one it does not: an operand that is empty, a dtype or operation the
/// library lacks or gives a different meaning, or operands the Array rules
/// reject. Those run through the Array kernels at once, which also words
/// the error of a mistake.
fn planned_result(
    operation: &Operation,
    inputs: &[&TensorValue],
) -> Result<Option<(ArrayDType, Box<[usize]>)>> {
    let Some((dtype, shape)) = planned_result_candidate(operation, inputs)? else {
        return Ok(None);
    };
    checked_tensor_byte_len(&shape, dtype)?;
    if shape.is_empty() || shape.contains(&0) {
        return Ok(None);
    }
    Ok(Some((dtype, shape)))
}

/// Whether the Metal device runs the kernels Aura writes.
fn metal_kernels() -> bool {
    #[cfg(target_os = "macos")]
    return tensor_metal::has_kernels();
    #[cfg(not(target_os = "macos"))]
    false
}

fn planned_result_candidate(
    operation: &Operation,
    inputs: &[&TensorValue],
) -> Result<Option<(ArrayDType, Box<[usize]>)>> {
    use ArrayDType::{Bool, Float32, Int32, Int64};
    if inputs
        .iter()
        .any(|input| input.is_variable() || input.is_empty())
    {
        return Ok(None);
    }
    let dtype = inputs[0].dtype();
    let same_dtype = inputs.iter().all(|input| input.dtype() == dtype);
    // CUDA has `float64`. Metal does not.
    let double = inputs[0].device() == TensorDevice::Cuda;
    let half = inputs.iter().any(|input| input.narrow().is_some());
    let metal = inputs[0].device() == TensorDevice::Metal;
    // Whether the device runs the kernels Aura writes. A Mac older than
    // the M1 keeps a 16-bit float tensor in host memory.
    let kernels = !metal || metal_kernels();
    if !kernels
        && (half
            || matches!(
                operation,
                Operation::Cast(HALF_DTYPE | BRAIN_DTYPE)
                    | Operation::Random {
                        dtype: HALF_DTYPE | BRAIN_DTYPE,
                        ..
                    }
            ))
    {
        return Ok(None);
    }
    let is_real = |dtype: ArrayDType| dtype == Float32 || (double && dtype == ArrayDType::Float64);
    let real = is_real(dtype);
    let number = real || matches!(dtype, Int32 | Int64);
    let broadcast = || {
        inputs[1..]
            .iter()
            .try_fold(inputs[0].shape().to_vec(), |shape, input| {
                array_layout::broadcast_shape(&shape, input.shape())
            })
            .map(Vec::into_boxed_slice)
    };
    // The Metal device moves elements by index where its library can,
    // and makes random floats where it makes the CPU kernel's floats.
    // It gathers and scatters elements as `float32`, which rounds an
    // integer past 2^24, so it moves floats and masks only. A kernel moves
    // integers that wait for other kernels, and the CPU the others.
    let gathered = !metal
        || !matches!(dtype, Int32 | Int64)
        || (kernels && inputs.iter().any(|input| !input.is_ready()));
    #[cfg(target_os = "macos")]
    let (indexed, random) = (
        !metal || tensor_metal::moves_by_index(),
        !metal || tensor_metal::makes_random(),
    );
    #[cfg(not(target_os = "macos"))]
    let (indexed, random) = (!metal, !metal);
    let resized = |axis: usize, length: usize| {
        let mut shape = inputs[0].shape().to_vec();
        shape[axis] = length;
        (dtype, shape.into_boxed_slice())
    };
    let rank = inputs[0].shape().len();
    let normalize = |axis: i64| {
        let rank = rank as i64;
        let axis = if axis < 0 { axis + rank } else { axis };
        (0..rank).contains(&axis).then_some(axis as usize)
    };
    Ok(match operation {
        Operation::Binary(code) => {
            let supported = match *code {
                0..=2 | 16 | 17 => number,
                3 | 18 => real,
                _ => false,
            };
            (supported && same_dtype)
                .then(broadcast)
                .flatten()
                .map(|shape| (dtype, shape))
        }
        Operation::Unary(code) => {
            let supported = match *code {
                NEGATE_OPERATION => number,
                0..=3 | 6 | 7 => real,
                TANH_OPERATION..=ERF_OPERATION => real && indexed,
                _ => false,
            };
            supported.then(|| (dtype, inputs[0].shape().into()))
        }
        Operation::Compare(code) => ((0..=5).contains(code) && number && same_dtype)
            .then(broadcast)
            .flatten()
            .map(|shape| (Bool, shape)),
        Operation::Where => {
            let value = inputs[1].dtype();
            (dtype == Bool
                && inputs[2].dtype() == value
                && (is_real(value) || matches!(value, Int32 | Int64)))
            .then(broadcast)
            .flatten()
            .map(|shape| (value, shape))
        }
        Operation::Reduce { reduction, axis } => {
            if !real || !(0..=3).contains(reduction) {
                return Ok(None);
            }
            let shape: Vec<usize> = match axis {
                None => vec![1],
                Some(axis) => {
                    let Some(axis) = normalize(*axis) else {
                        return Ok(None);
                    };
                    let mut shape = inputs[0].shape().to_vec();
                    shape.remove(axis);
                    if shape.is_empty() {
                        shape.push(1);
                    }
                    shape
                }
            };
            Some((dtype, shape.into()))
        }
        Operation::Matmul => {
            let (left, right) = (inputs[0].shape(), inputs[1].shape());
            if !real || !same_dtype || left.len() < 2 || right.len() < 2 {
                return Ok(None);
            }
            let (left_lead, left_matrix) = left.split_at(left.len() - 2);
            let (right_lead, right_matrix) = right.split_at(right.len() - 2);
            if left_matrix[1] != right_matrix[0] {
                return Ok(None);
            }
            let Some(mut shape) = array_layout::broadcast_shape(left_lead, right_lead) else {
                return Ok(None);
            };
            shape.extend([left_matrix[0], right_matrix[1]]);
            Some((dtype, shape.into()))
        }
        Operation::Reshape(shape) => {
            let len = inputs[0].len();
            let Some(known) = shape
                .iter()
                .filter(|&&dimension| dimension != -1)
                .try_fold(1_usize, |known, &dimension| {
                    known.checked_mul(usize::try_from(dimension).ok()?)
                })
            else {
                return Ok(None);
            };
            let inferred = shape.iter().filter(|&&dimension| dimension == -1).count();
            if shape.is_empty() || inferred > 1 || known == 0 || !len.is_multiple_of(known) {
                return Ok(None);
            }
            if inferred == 0 && known != len {
                return Ok(None);
            }
            let shape = shape
                .iter()
                .map(|&dimension| {
                    if dimension == -1 {
                        len / known
                    } else {
                        dimension as usize
                    }
                })
                .collect();
            Some((dtype, shape))
        }
        Operation::Permute(axes) => {
            let axes: Vec<usize> = if axes.is_empty() {
                (0..rank).rev().collect()
            } else {
                let Some(axes) = axes
                    .iter()
                    .map(|&axis| normalize(axis))
                    .collect::<Option<_>>()
                else {
                    return Ok(None);
                };
                axes
            };
            let mut seen = vec![false; rank];
            if axes.len() != rank
                || axes
                    .iter()
                    .any(|&axis| std::mem::replace(&mut seen[axis], true))
            {
                return Ok(None);
            }
            Some((
                dtype,
                axes.iter().map(|&axis| inputs[0].shape()[axis]).collect(),
            ))
        }
        Operation::Cast(HALF_DTYPE | BRAIN_DTYPE) => {
            // Rounding to a 16-bit float never fails.
            (number && (dtype != ArrayDType::Float64 || double))
                .then(|| (Float32, inputs[0].shape().into()))
        }
        Operation::Cast(target) if half => {
            // A 16-bit float is a `float32` and a `float64` exactly.
            let Some(target) = ArrayDType::from_code(*target) else {
                return Ok(None);
            };
            (target == Float32 || (double && target == ArrayDType::Float64))
                .then(|| (target, inputs[0].shape().into()))
        }
        Operation::Cast(target) => {
            let Some(target) = ArrayDType::from_code(*target) else {
                return Ok(None);
            };
            // A float to integer cast traps on a value out of range, which
            // a GPU cannot do, so it runs on the host.
            let exact = matches!((dtype, target), (Int32 | Int64, Float32) | (Int32, Int64))
                || (double
                    && matches!(
                        (dtype, target),
                        (Int32 | Int64 | Float32, ArrayDType::Float64)
                    ));
            exact.then(|| (target, inputs[0].shape().into()))
        }
        Operation::Slice { axis, length, .. } => {
            (indexed && gathered).then(|| resized(*axis, *length))
        }
        // Metal fills the gaps by adding into zeros, which a mask cannot do.
        Operation::Unslice { axis, size, .. } => {
            (indexed && (real || !metal)).then(|| resized(*axis, *size))
        }
        Operation::Expand(shape) => indexed.then(|| (dtype, shape.clone().into())),
        Operation::Concat { axis } => {
            if indexed && same_dtype {
                Some(resized(
                    *axis,
                    checked_concat_axis(inputs[0].shape()[*axis], inputs[1].shape()[*axis])?,
                ))
            } else {
                None
            }
        }
        Operation::Take { axis } => (indexed && gathered).then(|| {
            (
                dtype,
                tensor_kernels::take_shape(inputs[0].shape(), inputs[1].shape(), *axis),
            )
        }),
        // A GPU has no atomic addition of 16-bit floats.
        Operation::IndexAdd { axis, size } => (indexed && real && !half).then(|| {
            let after = *axis + inputs[1].shape().len();
            let shape = inputs[0].shape();
            (
                dtype,
                shape[..*axis]
                    .iter()
                    .copied()
                    .chain([*size])
                    .chain(shape[after..].iter().copied())
                    .collect(),
            )
        }),
        Operation::ArgReduce { axis, .. } => (indexed && number)
            .then(|| (Int64, tensor_kernels::lane_shape(inputs[0].shape(), *axis))),
        Operation::Sample => (kernels && dtype == Float32)
            .then(|| {
                let shapes: Vec<&[usize]> = inputs.iter().map(|input| input.shape()).collect();
                tensor_sample::result_shape(&shapes)
            })
            .transpose()?
            .map(|shape| (Int64, shape.into())),
        Operation::Paged(paged) => {
            let floats = &inputs[..inputs.len() - 1];
            // The kernels hold one tile of a page for each lane of 32.
            let width = inputs[0].shape()[inputs[0].shape().len() - 1];
            (kernels && dtype == Float32 && width <= tensor_paged_codegen::MAX_WIDTH)
                .then(|| {
                    let shapes: Vec<&[usize]> = inputs.iter().map(|input| input.shape()).collect();
                    debug_assert!(floats.iter().all(|input| input.dtype() == dtype));
                    paged.result_shape(&shapes)
                })
                .transpose()?
                .map(|shape| (dtype, shape.into()))
        }
        Operation::Random { fill, dtype, shape } => {
            let Some(dtype) = (if Narrow::from_code(*dtype).is_some() {
                Some(Float32)
            } else {
                ArrayDType::from_code(*dtype)
            }) else {
                return Ok(None);
            };
            // Metal counts the words it reads in an `int32`: one for each
            // uniform float and two for each normal one.
            let words = if *fill == 1 { 2 } else { 1 };
            let counted = !metal
                || shape
                    .iter()
                    .try_fold(words, |count: usize, &dimension| {
                        count.checked_mul(dimension)
                    })
                    .is_some_and(|count| i32::try_from(count).is_ok());
            (random && counted && !shape.contains(&0) && (dtype == Float32 || double))
                .then(|| (dtype, shape.clone().into()))
        }
        Operation::Packed(packed) => {
            kernels.then(|| (Float32, packed.shape(inputs[0].shape()).into()))
        }
    })
}

/// Integer tensors wrap on every device, because a GPU cannot trap. The
/// Array kernels take the wrapping mode for integer elements only.
fn arithmetic_mode(dtype: ArrayDType) -> IntegerArithmeticMode {
    if matches!(dtype, ArrayDType::Int32 | ArrayDType::Int64) {
        IntegerArithmeticMode::Wrapping
    } else {
        IntegerArithmeticMode::Checked
    }
}

/// The first code of the pair operations in [`Operation::Binary`]. The
/// codes below it are [`ArrayBinaryOp`]'s.
pub(crate) const PAIR_OPERATION_BASE: i64 = 16;

/// The code of negation in [`Operation::Unary`]. The codes below it are
/// [`ArrayUnaryOp`]'s.
pub(crate) const NEGATE_OPERATION: i64 = 64;

/// One function for `float32` elements and the same one for `float64`.
type FloatFunctions = (fn(f32) -> f32, fn(f64) -> f64);

/// A float function of every element, or `None` for an Array that is not
/// float. A tensor's float maths follows IEEE 754 on every device: an
/// overflow is an infinity and a value outside the domain is a NaN,
/// because a GPU cannot stop the program. The Array members stop it.
fn float_map(
    elements: &ArrayValue,
    single: fn(f32) -> f32,
    double: fn(f64) -> f64,
) -> Result<Option<ArrayValue>> {
    let values = elements.elements()?;
    let storage = match &*values {
        ArrayStorage::Float32(values) => ArrayStorage::Float32(
            values
                .iter()
                .map(|&value| single(value))
                .collect::<Box<[f32]>>()
                .into(),
        ),
        ArrayStorage::Float64(values) => ArrayStorage::Float64(
            values
                .iter()
                .map(|&value| double(value))
                .collect::<Box<[f64]>>()
                .into(),
        ),
        _ => return Ok(None),
    };
    ArrayValue::new(elements.try_shape()?, storage).map(Some)
}

/// A float function of each pair of elements of two float Arrays of one
/// dtype whose shapes broadcast, by the IEEE rules.
fn float_zip(
    left: &ArrayValue,
    right: &ArrayValue,
    single: fn(f32, f32) -> f32,
    double: fn(f64, f64) -> f64,
) -> Result<ArrayValue> {
    // Multiplying by ones of the other shape broadcasts each operand and
    // keeps every value, a NaN and a negative zero included.
    let ones =
        |like: &ArrayValue| ArrayValue::full(left.dtype(), like.shape.clone(), &Value::Float(1.0));
    let mode = IntegerArithmeticMode::Checked;
    let left = left.binary(&ones(right)?, ArrayBinaryOp::Mul, mode)?;
    let right = right.binary(&ones(&left)?, ArrayBinaryOp::Mul, mode)?;
    let (lefts, rights) = (left.elements()?, right.elements()?);
    let storage = match (&*lefts, &*rights) {
        (ArrayStorage::Float32(lefts), ArrayStorage::Float32(rights)) => ArrayStorage::Float32(
            lefts
                .iter()
                .zip(rights.iter())
                .map(|(&left, &right)| single(left, right))
                .collect::<Box<[f32]>>()
                .into(),
        ),
        (ArrayStorage::Float64(lefts), ArrayStorage::Float64(rights)) => ArrayStorage::Float64(
            lefts
                .iter()
                .zip(rights.iter())
                .map(|(&left, &right)| double(left, right))
                .collect::<Box<[f64]>>()
                .into(),
        ),
        _ => unreachable!("both operands are floats of one dtype"),
    };
    ArrayValue::new(left.try_shape()?, storage)
}

/// The result of `operation` by the Array kernels, which is what the
/// operation means on every device.
fn apply(operation: &Operation, inputs: &[&ArrayValue]) -> Result<ArrayValue> {
    let unknown = || tensor_error("tensor", "was given an unknown operation");
    let first = inputs[0];
    let other = |index: usize| Value::Array(inputs[index].clone());
    match operation {
        Operation::Binary(code) => {
            let floats = matches!(first.dtype(), ArrayDType::Float32 | ArrayDType::Float64)
                && inputs[1].dtype() == first.dtype();
            if *code < PAIR_OPERATION_BASE {
                let operation = ArrayBinaryOp::from_code(*code).ok_or_else(unknown)?;
                if operation == ArrayBinaryOp::Div && floats {
                    // The Array division stops the program on a zero
                    // divisor.
                    return float_zip(first, inputs[1], |a, b| a / b, |a, b| a / b);
                }
                return first.binary(inputs[1], operation, arithmetic_mode(first.dtype()));
            }
            let operation =
                ArrayPairOp::from_code(code - PAIR_OPERATION_BASE).ok_or_else(unknown)?;
            if operation == ArrayPairOp::Pow && floats {
                float_zip(first, inputs[1], f32::powf, f64::powf)
            } else {
                first.pairwise(&other(1), operation)
            }
        }
        Operation::Unary(NEGATE_OPERATION) => ArrayValue::zeros(first.dtype(), Box::new([1]))?
            .binary(first, ArrayBinaryOp::Sub, arithmetic_mode(first.dtype())),
        Operation::Unary(code @ TANH_OPERATION..=ERF_OPERATION) => {
            let (single, double): FloatFunctions = match *code {
                TANH_OPERATION => (f32::tanh, f64::tanh),
                SIGMOID_OPERATION => (|x| 1.0 / (1.0 + (-x).exp()), tensor_kernels::sigmoid),
                _ => (
                    |x| tensor_kernels::erf(x.into()) as f32,
                    tensor_kernels::erf,
                ),
            };
            float_map(first, single, double)?
                .ok_or_else(|| tensor_error("tensor", "expects a float tensor"))
        }
        Operation::Unary(code) => {
            let operation = ArrayUnaryOp::from_code(*code).ok_or_else(unknown)?;
            let functions: Option<FloatFunctions> = match operation {
                ArrayUnaryOp::Sqrt => Some((f32::sqrt, f64::sqrt)),
                ArrayUnaryOp::Exp => Some((f32::exp, f64::exp)),
                ArrayUnaryOp::Log => Some((f32::ln, f64::ln)),
                ArrayUnaryOp::Sin => Some((f32::sin, f64::sin)),
                ArrayUnaryOp::Cos => Some((f32::cos, f64::cos)),
                _ => None,
            };
            match functions {
                Some((single, double)) => match float_map(first, single, double)? {
                    Some(mapped) => Ok(mapped),
                    None => first.unary(operation),
                },
                None => first.unary(operation),
            }
        }
        Operation::Compare(code) => first.compare(
            &other(1),
            ArrayCompareOp::from_code(*code).ok_or_else(unknown)?,
        ),
        Operation::Where => {
            if inputs[1].dtype() != inputs[2].dtype() {
                return Err(tensor_error(
                    "tensor::choose",
                    "expects two tensors of one dtype",
                ));
            }
            first.choose(&other(1), &other(2), inputs[1].dtype())
        }
        Operation::Reduce { reduction, axis } => {
            let float = matches!(first.dtype(), ArrayDType::Float32 | ArrayDType::Float64);
            // A tensor's float sum has no fixed order, so the CPU device
            // takes the reordered sum, which is faster and loses less.
            let reduction = match ArrayReduction::from_code(*reduction).ok_or_else(unknown)? {
                ArrayReduction::Sum if float => ArrayReduction::FastSum,
                ArrayReduction::Mean if float => ArrayReduction::FastMean,
                reduction => reduction,
            };
            let reduced = match axis {
                Some(axis) => first.reduce_axis(reduction, *axis)?,
                None => {
                    let value = first.reduce(reduction)?;
                    let dtype = match reduction {
                        ArrayReduction::Mean | ArrayReduction::FastMean => ArrayDType::Float64,
                        _ => first.dtype(),
                    };
                    ArrayValue::full(dtype, Box::new([1]), &value)?
                }
            };
            // A mean keeps a float tensor's dtype.
            if reduced.dtype() != first.dtype()
                && matches!(first.dtype(), ArrayDType::Float32 | ArrayDType::Float64)
            {
                reduced.cast(first.dtype())
            } else {
                Ok(reduced)
            }
        }
        Operation::Matmul => first.matmul(inputs[1]),
        Operation::Reshape(shape) => first.reshape(shape),
        Operation::Permute(axes) if axes.is_empty() => first.transpose(),
        Operation::Permute(axes) => first.permute(axes),
        // The caller rounds the elements of a 16-bit float result.
        Operation::Cast(HALF_DTYPE | BRAIN_DTYPE) => first.cast(ArrayDType::Float32),
        Operation::Cast(dtype) => first.cast(ArrayDType::from_code(*dtype).ok_or_else(unknown)?),
        Operation::Slice { axis, step, length } => {
            tensor_kernels::slice(first, *axis, slice_start(inputs[1])?, *step, *length)
        }
        Operation::Unslice { axis, step, size } => {
            tensor_kernels::unslice(first, *axis, slice_start(inputs[1])?, *step, *size)
        }
        Operation::Expand(shape) => tensor_kernels::expand(first, shape),
        Operation::Concat { axis } => tensor_kernels::concat(first, inputs[1], *axis),
        Operation::Take { axis } => tensor_kernels::take(first, inputs[1], *axis),
        Operation::IndexAdd { axis, size } => {
            tensor_kernels::index_add(first, inputs[1], *axis, *size)
        }
        Operation::ArgReduce { largest, axis } => {
            tensor_kernels::arg_reduce(first, *axis, *largest)
        }
        Operation::Paged(paged) => paged.apply(inputs),
        Operation::Sample => tensor_sample::sample(inputs),
        Operation::Random { fill, dtype, shape } => {
            let Value::Int(seed) = first.value_at_flat(0) else {
                return Err(unknown());
            };
            tensor_kernels::filled(
                tensor_kernels::Fill::from_code(*fill).ok_or_else(unknown)?,
                shape.clone().into(),
                seed.as_i128().unwrap_or(0) as u64,
                if Narrow::from_code(*dtype).is_some() {
                    ArrayDType::Float32
                } else {
                    ArrayDType::from_code(*dtype).ok_or_else(unknown)?
                },
            )
        }
        Operation::Packed(packed) => packed.apply(inputs),
    }
}

/// The depth of waiting work at which a product starts its operands
/// when `AURA_TENSOR_EARLY_DEPTH` does not set one.
const EARLY_DEPTH: usize = 32;

/// The depth `setting`, the value of `AURA_TENSOR_EARLY_DEPTH`, asks
/// for. Zero turns early starts off.
fn early_depth_from(setting: Option<&str>) -> usize {
    setting
        .and_then(|setting| setting.parse().ok())
        .unwrap_or(EARLY_DEPTH)
}

fn early_depth() -> usize {
    static DEPTH: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *DEPTH
        .get_or_init(|| early_depth_from(std::env::var("AURA_TENSOR_EARLY_DEPTH").ok().as_deref()))
}

thread_local! {
    /// Whether the plan being run was started early: the device runs it
    /// while the program goes on, and nothing waits for it.
    static EARLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the run under way is one a product started early.
pub(crate) fn runs_early() -> bool {
    EARLY.with(std::cell::Cell::get)
}

/// The tensor whose memory a product reads the waiting operand `operand`
/// from. A product reads the transpose of memory in place, and the heads
/// of an attention from the rows that hold every head, so the memory to
/// write is the operand of the transpose and of the split.
fn read_in_place(operand: &TensorValue) -> TensorValue {
    // The operand of `node` when `fits` holds for its waiting operation
    // and that operand's rank.
    let under = |node: &TensorValue, fits: fn(&Operation, usize) -> bool| match &*node.state() {
        State::Pending(pending) if fits(&pending.operation, pending.inputs[0].shape().len()) => {
            Some(pending.inputs[0].clone())
        }
        _ => None,
    };
    let straight = under(operand, tensor_codegen::swaps_matrix);
    let stored = straight.as_ref().unwrap_or(operand);
    if tensor_codegen::heads_in_place() {
        if let Some(rows) = under(stored, tensor_codegen::splits_heads) {
            return rows;
        }
    }
    stored.clone()
}

/// Starts the waiting work of a product's operands when it is `depth`
/// steps deep or more. A product reads its operands from memory, so
/// they are written in any case, and the device computes them while the
/// program builds the work that follows. Without this, the device is
/// idle until the program reads a result. Nothing starts early while
/// work with gradients waits.
fn start_operands(inputs: &[&TensorValue], depth: usize) -> Result<()> {
    // Work with gradients stays one plan: its backward pass shares
    // most of the forward one.
    if depth == 0
        || tensor_replay::stays_whole()
        || TRACKED_WAITS.with(std::cell::Cell::get)
        || inputs.iter().all(|input| input.depth() < depth)
    {
        return Ok(());
    }
    let roots: Vec<TensorValue> = inputs
        .iter()
        .filter(|input| !input.is_ready())
        .map(|input| read_in_place(input))
        .collect();
    evaluate_early(&roots)
}

/// Runs the work `roots` wait on without waiting for the device.
fn evaluate_early(roots: &[TensorValue]) -> Result<()> {
    early(|| evaluate_together(roots))
}

/// Runs `body`, whose plans the device goes on with by itself.
fn early<T>(body: impl FnOnce() -> T) -> T {
    EARLY.with(|early| early.set(true));
    let outcome = body();
    EARLY.with(|early| early.set(false));
    outcome
}

/// Starts the copy of a tensor's elements to host memory, after the work
/// started so far.
fn read_ahead(node: &TensorValue) -> Result<()> {
    #[cfg(target_os = "linux")]
    if let Storage::Cuda(buffer) = node.storage()? {
        tensor_cuda::start_reading(&buffer)?;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = node;
    Ok(())
}

/// Starts the work of `nodes` and the copy of their elements to host
/// memory. The CPU device finishes the work here. The GPU devices go on
/// by themselves, and a later read of one of `nodes` waits for that one
/// only, not for work started after it. A read on the Metal device needs
/// no copy, since both address one memory.
fn start(nodes: &[TensorValue]) -> Result<()> {
    evaluate_early(nodes)?;
    nodes.iter().try_for_each(read_ahead)
}

/// The tensor `operation` gives over `inputs`, which are on one device. A
/// GPU device keeps the operation to run with the ones after it. The CPU
/// device, and a GPU device whose library lacks the operation, run it now.
fn operate(operation: Operation, inputs: &[&TensorValue]) -> Result<Value> {
    if inputs.iter().any(|input| input.is_variable()) {
        return Err(tensor_error(
            "tensor",
            "expects tensor operands rather than a parameter",
        ));
    }
    let device = inputs[0].device();
    let narrow = narrow_result(&operation, inputs)?;
    if defers(device) {
        if let Some((dtype, shape)) = planned_result(&operation, inputs)? {
            if matches!(operation, Operation::Matmul) && device != TensorDevice::Metal {
                start_operands(inputs, early_depth())?;
            }
            let depth = 1 + inputs.iter().map(|input| input.depth()).max().unwrap_or(0);
            let node = TensorValue::in_state(
                device,
                dtype,
                shape,
                State::Pending(Pending {
                    operation: operation.clone(),
                    inputs: inputs.iter().map(|&input| input.clone()).collect(),
                    depth,
                }),
            )
            .narrowed(narrow);
            let node = recorded(node, operation, inputs);
            if depth > MAX_PENDING_DEPTH {
                node.storage()?;
            }
            return Ok(Value::Tensor(node));
        }
    }
    if trace_level() > 0 && device.is_gpu() {
        eprintln!(
            "aura tensor: in host memory {operation:?} over {:?}",
            inputs
                .iter()
                .map(|input| (input.dtype_name(), input.shape().to_vec()))
                .collect::<Vec<_>>()
        );
    }
    let arrays = inputs
        .iter()
        .map(|input| input.elements())
        .collect::<Result<Vec<_>>>()?;
    let mut result = apply(&operation, &arrays.iter().collect::<Vec<_>>())?;
    if !device.has_float64() && result.dtype() == ArrayDType::Float64 {
        return Err(float64_error(device));
    }
    if let Some(narrow) = narrow {
        result = tensor_kernels::round_narrow(&result, narrow)?;
    }
    Ok(Value::Tensor(recorded(
        TensorValue::host(device, result).narrowed(narrow),
        operation,
        inputs,
    )))
}

/// The 16-bit float dtype `operation` over `inputs` gives, if any. Operands
/// that must share a dtype are checked here: a `float16` tensor and a
/// `float32` one have the same host memory, so the Array rules cannot
/// tell them apart.
fn narrow_result(operation: &Operation, inputs: &[&TensorValue]) -> Result<Option<Narrow>> {
    let together: &[&TensorValue] = match operation {
        Operation::Binary(_)
        | Operation::Compare(_)
        | Operation::Matmul
        | Operation::Concat { .. } => inputs,
        Operation::Where => &inputs[1..],
        Operation::Paged(_) => &inputs[..inputs.len() - 1],
        _ => &inputs[..1],
    };
    if let Some(other) = together
        .iter()
        .find(|input| input.narrow() != together[0].narrow())
    {
        return Err(tensor_error(
            "tensor",
            format!(
                "expects tensors of one dtype, found {} and {}",
                together[0].dtype_name(),
                other.dtype_name()
            ),
        ));
    }
    Ok(match operation {
        Operation::Cast(target) => Narrow::from_code(*target),
        Operation::Random { dtype, .. } => Narrow::from_code(*dtype),
        Operation::Packed(packed) => Narrow::from_code(packed.dtype),
        Operation::Compare(_) | Operation::ArgReduce { .. } | Operation::Sample => None,
        _ => together[0].narrow(),
    })
}

thread_local! {
    /// Off while a gradient is being computed, so the operations of the
    /// gradient are not themselves recorded.
    static RECORDING: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether operations record gradients: `tensor.set_grad_enabled`. One
/// setting serves the whole program.
#[cfg(not(test))]
static GRADIENTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[cfg(test)]
thread_local! {
    /// Each test thread has its own setting, so tests run side by side.
    static GRADIENTS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

fn gradients_enabled() -> bool {
    #[cfg(not(test))]
    return GRADIENTS.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    GRADIENTS.with(std::cell::Cell::get)
}

fn set_gradients_enabled(enabled: bool) {
    #[cfg(not(test))]
    GRADIENTS.store(enabled, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    GRADIENTS.with(|gradients| gradients.set(enabled));
}

thread_local! {
    /// Whether a waiting tensor with gradients was made since the last
    /// run the program waited for. While one may wait, no product
    /// starts its operands early: the backward pass shares the work.
    static TRACKED_WAITS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The new tensor `node`, tracked when it is a float tensor computed from
/// a tracked one.
fn recorded(node: TensorValue, operation: Operation, inputs: &[&TensorValue]) -> TensorValue {
    let float = matches!(node.dtype(), ArrayDType::Float32 | ArrayDType::Float64);
    if float
        && RECORDING.with(std::cell::Cell::get)
        && gradients_enabled()
        && inputs.iter().any(|input| input.is_tracked())
    {
        if !node.is_ready() {
            TRACKED_WAITS.with(|waits| waits.set(true));
        }
        node.tracking(Some(History {
            operation,
            inputs: inputs.iter().map(|&input| input.clone()).collect(),
        }))
    } else {
        node
    }
}

/// Metal has no `float64`, and a tensor never narrows one silently.
fn float64_error(device: TensorDevice) -> Diagnostic {
    Diagnostic::coded(
        "AU4007",
        format!(
            "the {} device has no float64 elements; convert to float32 first",
            device.name()
        ),
    )
}

/// A leaf in host memory of at most this many bytes goes to the CUDA
/// device together with the other such leaves of its run, as one copy.
#[cfg(target_os = "linux")]
pub(crate) const SMALL_LEAF_BYTES: usize = 4096;

/// A tensor of `elements` on `device`, in the device's own memory when it
/// has one.
fn place(device: TensorDevice, elements: ArrayValue) -> Result<Value> {
    place_as(device, elements, None)
}

/// A tensor of `elements` on `device`, rounded to the 16-bit float dtype
/// `narrow` when there is one.
fn place_as(device: TensorDevice, elements: ArrayValue, narrow: Option<Narrow>) -> Result<Value> {
    let Some(narrow) = narrow else {
        return place_whole(device, elements);
    };
    let elements = tensor_kernels::round_narrow(&elements, narrow)?;
    #[cfg(target_os = "macos")]
    if device == TensorDevice::Metal && elements.len() > 1 && metal_kernels() {
        let buffer = tensor_metal::Buffer::from_narrow_array(&elements, narrow)?;
        return Ok(Value::Tensor(
            TensorValue::ready(
                device,
                ArrayDType::Float32,
                elements.shape.clone(),
                Storage::Metal(Arc::new(buffer)),
            )
            .narrowed(Some(narrow)),
        ));
    }
    #[cfg(target_os = "linux")]
    if device == TensorDevice::Cuda && elements.len() * 2 > SMALL_LEAF_BYTES {
        let buffer = tensor_cuda::Buffer::from_narrow_array(&elements, narrow)?;
        return Ok(Value::Tensor(
            TensorValue::ready(
                device,
                ArrayDType::Float32,
                elements.shape.clone(),
                Storage::Cuda(Arc::new(buffer)),
            )
            .narrowed(Some(narrow)),
        ));
    }
    Ok(Value::Tensor(
        TensorValue::host(device, elements).narrowed(Some(narrow)),
    ))
}

fn place_whole(device: TensorDevice, elements: ArrayValue) -> Result<Value> {
    if !device.has_float64() && elements.dtype() == ArrayDType::Float64 {
        return Err(float64_error(device));
    }
    #[cfg(target_os = "linux")]
    if device == TensorDevice::Cuda && !elements.is_empty() {
        // A small tensor, such as the counts a mask is made from, stays
        // in host memory. A run copies the small leaves of its plan
        // together and keeps the copy, where a copy made here would
        // wait for the kernels launched so far.
        let (_, bytes) = checked_tensor_byte_len(&elements.shape, elements.dtype())?;
        if bytes <= SMALL_LEAF_BYTES {
            return Ok(Value::Tensor(TensorValue::host(device, elements)));
        }
        let buffer = tensor_cuda::Buffer::from_array(&elements)?;
        return Ok(Value::Tensor(TensorValue::ready(
            device,
            elements.dtype(),
            elements.shape.clone(),
            Storage::Cuda(Arc::new(buffer)),
        )));
    }
    // One number stays in host memory, as on CUDA, so that a step which
    // makes it anew is seen to be the step before it.
    #[cfg(target_os = "macos")]
    if device == TensorDevice::Metal && elements.len() > 1 {
        let buffer = tensor_metal::Buffer::from_array(&elements)?;
        return Ok(Value::Tensor(TensorValue::ready(
            device,
            elements.dtype(),
            elements.shape.clone(),
            Storage::Metal(Arc::new(buffer)),
        )));
    }
    Ok(Value::Tensor(TensorValue::host(device, elements)))
}

fn tensor_error(name: &str, message: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::coded(
        "AU4007",
        format!(
            "`{}` {message}",
            name.replace("::__aura_", ".").replace("::", ".")
        ),
    )
}

fn raw_node_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a TensorValue> {
    match &args[index] {
        Value::Tensor(node) => Ok(node),
        _ => Err(tensor_error(name, "expects a tensor")),
    }
}

fn node_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a TensorValue> {
    let node = raw_node_arg(args, index, name)?;
    if node.is_variable() {
        return Err(tensor_error(
            name,
            "expects a tensor rather than a parameter",
        ));
    }
    Ok(node)
}

fn array_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a ArrayValue> {
    match &args[index] {
        Value::Array(array) => Ok(array),
        _ => Err(tensor_error(name, "expects an `Array`")),
    }
}

fn int_arg(args: &[Value], index: usize, name: &str) -> Result<i64> {
    match &args[index] {
        Value::Int(value) => value.as_i128().and_then(|value| i64::try_from(value).ok()),
        _ => None,
    }
    .ok_or_else(|| tensor_error(name, "expects an `int64`"))
}

fn bool_arg(args: &[Value], index: usize, name: &str) -> Result<bool> {
    match &args[index] {
        Value::Bool(value) => Ok(*value),
        _ => Err(tensor_error(name, "expects a `bool`")),
    }
}

fn int_list_arg(args: &[Value], index: usize, name: &str) -> Result<Vec<i64>> {
    let Value::Vec(list) = &args[index] else {
        return Err(tensor_error(name, "expects a `list[int64]`"));
    };
    list.elements
        .iter()
        .map(|element| match &*element {
            Value::Int(value) => value.as_i128().and_then(|value| i64::try_from(value).ok()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| tensor_error(name, "expects a `list[int64]`"))
}

fn device_arg(args: &[Value], index: usize, name: &str) -> Result<TensorDevice> {
    let device = TensorDevice::from_code(int_arg(args, index, name)?)
        .ok_or_else(|| tensor_error(name, "was given an unknown device"))?;
    if device.is_available() {
        Ok(device)
    } else {
        Err(tensor_error(
            name,
            format!("cannot use the {} device on this machine", device.name()),
        ))
    }
}

fn shape_arg(args: &[Value], index: usize, name: &str) -> Result<Box<[usize]>> {
    int_list_arg(args, index, name)?
        .into_iter()
        .map(|dimension| usize::try_from(dimension).ok())
        .collect::<Option<Box<[usize]>>>()
        .ok_or_else(|| tensor_error(name, "expects a shape with no negative dimension"))
}

/// Both operands of a two-tensor operation, which must be on one device.
fn pair_args<'a>(args: &'a [Value], name: &str) -> Result<(&'a TensorValue, &'a TensorValue)> {
    let left = node_arg(args, 0, name)?;
    let right = node_arg(args, 1, name)?;
    if left.device() != right.device() {
        return Err(tensor_error(
            name,
            format!(
                "expects tensors on one device, found {} and {}",
                left.device().name(),
                right.device().name()
            ),
        ));
    }
    Ok((left, right))
}

fn int_value(value: i64) -> Value {
    Value::Int(IntegerValue::from_i64(value))
}

/// `tensor::__aura_device_available`.
pub fn host_tensor_device_available(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_device_available";
    host_expect_arity(name, &args, 1)?;
    let device = TensorDevice::from_code(int_arg(&args, 0, name)?);
    Ok(Value::Bool(device.is_some_and(TensorDevice::is_available)))
}

/// `tensor::__aura_from_array`: a tensor holding a copy of an Array's
/// elements.
pub fn host_tensor_from_array(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_from_array";
    host_expect_arity(name, &args, 2)?;
    let device = device_arg(&args, 1, name)?;
    place(device, array_arg(&args, 0, name)?.detached()?)
}

/// `tensor::__aura_to_array`: an Array holding a copy of a tensor's
/// elements.
pub fn host_tensor_to_array(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_to_array";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Array(
        node_arg(&args, 0, name)?.elements()?.try_clone()?,
    ))
}

/// `tensor::__aura_item`: the element of a one-element tensor.
pub fn host_tensor_item(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_item";
    host_expect_arity(name, &args, 1)?;
    let node = node_arg(&args, 0, name)?;
    if node.len() != 1 {
        return Err(tensor_error(
            name,
            format!(
                "expects a tensor of one element, found shape {:?}",
                node.shape()
            ),
        ));
    }
    Ok(node.elements()?.value_at_flat(0))
}

/// `tensor::__aura_full`: a tensor of one value.
pub fn host_tensor_full(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_full";
    host_expect_arity(name, &args, 4)?;
    let shape = shape_arg(&args, 0, name)?;
    let code = int_arg(&args, 2, name)?;
    let dtype = dtype_arg(code, name)?;
    let device = device_arg(&args, 3, name)?;
    checked_tensor_byte_len(&shape, dtype)?;
    place_as(
        device,
        ArrayValue::full(dtype, shape, &args[1])?,
        Narrow::from_code(code),
    )
}

/// The dtype of the host memory of a tensor with the dtype code `code`.
fn dtype_arg(code: i64, name: &str) -> Result<ArrayDType> {
    if Narrow::from_code(code).is_some() {
        return Ok(ArrayDType::Float32);
    }
    ArrayDType::from_code(code).ok_or_else(|| tensor_error(name, "was given an unknown dtype"))
}

/// `tensor::__aura_shape`.
pub fn host_tensor_shape(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_shape";
    host_expect_arity(name, &args, 1)?;
    let shape = node_arg(&args, 0, name)?.shape();
    let mut elements = try_array_buffer(shape.len(), "Tensor.shape result")?;
    elements.extend(shape.iter().map(|&dimension| {
        int_value(i64::try_from(dimension).expect("a live tensor's shape fits int64"))
    }));
    Ok(Value::Vec(VecValue {
        element_type: SharedType::named("int64"),
        elements: elements.into(),
        str_view: Default::default(),
    }))
}

/// `tensor::__aura_len`.
pub fn host_tensor_len(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_len";
    host_expect_arity(name, &args, 1)?;
    let len = node_arg(&args, 0, name)?.len();
    Ok(int_value(
        i64::try_from(len).expect("a live tensor's length fits int64"),
    ))
}

/// `tensor::__aura_device`.
pub fn host_tensor_device(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_device";
    host_expect_arity(name, &args, 1)?;
    Ok(int_value(node_arg(&args, 0, name)?.device() as i64))
}

/// `tensor::__aura_binary`: arithmetic, minimum, maximum, or power over
/// two tensors whose shapes broadcast.
pub fn host_tensor_binary(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_binary";
    host_expect_arity(name, &args, 3)?;
    let (left, right) = pair_args(&args, name)?;
    operate(Operation::Binary(int_arg(&args, 2, name)?), &[left, right])
}

/// `tensor::__aura_unary`: one function of every element.
pub fn host_tensor_unary(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_unary";
    host_expect_arity(name, &args, 2)?;
    let operand = node_arg(&args, 0, name)?;
    operate(Operation::Unary(int_arg(&args, 1, name)?), &[operand])
}

/// `tensor::__aura_compare`: a mask of where a comparison holds.
pub fn host_tensor_compare(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_compare";
    host_expect_arity(name, &args, 3)?;
    let (left, right) = pair_args(&args, name)?;
    operate(Operation::Compare(int_arg(&args, 2, name)?), &[left, right])
}

/// `tensor::__aura_where`: each element from the second tensor where the
/// mask holds, else from the third.
pub fn host_tensor_where(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_where";
    host_expect_arity(name, &args, 3)?;
    let (mask, when_true) = pair_args(&args, name)?;
    let (_, when_false) = pair_args(&args[1..], name)?;
    operate(Operation::Where, &[mask, when_true, when_false])
}

/// `tensor::__aura_reduce`: a reduction over one axis, or over every
/// element when `has_axis` is false, which gives a tensor of shape `[1]`.
/// A mean keeps a float tensor's dtype.
pub fn host_tensor_reduce(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_reduce";
    host_expect_arity(name, &args, 4)?;
    let operand = node_arg(&args, 0, name)?;
    let reduction = int_arg(&args, 1, name)?;
    let axis = bool_arg(&args, 3, name)?.then_some(int_arg(&args, 2, name)?);
    operate(Operation::Reduce { reduction, axis }, &[operand])
}

/// `tensor::__aura_matmul`.
pub fn host_tensor_matmul(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_matmul";
    host_expect_arity(name, &args, 2)?;
    let (left, right) = pair_args(&args, name)?;
    operate(Operation::Matmul, &[left, right])
}

/// `tensor::__aura_reshape`.
pub fn host_tensor_reshape(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_reshape";
    host_expect_arity(name, &args, 2)?;
    let operand = node_arg(&args, 0, name)?;
    operate(
        Operation::Reshape(int_list_arg(&args, 1, name)?),
        &[operand],
    )
}

/// `tensor::__aura_permute`: the axes in a new order. An empty order
/// reverses them.
pub fn host_tensor_permute(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_permute";
    host_expect_arity(name, &args, 2)?;
    let operand = node_arg(&args, 0, name)?;
    operate(
        Operation::Permute(int_list_arg(&args, 1, name)?),
        &[operand],
    )
}

/// `tensor::__aura_cast`: every element converted to another dtype.
pub fn host_tensor_cast(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_cast";
    host_expect_arity(name, &args, 2)?;
    let operand = node_arg(&args, 0, name)?;
    let dtype = int_arg(&args, 1, name)?;
    dtype_arg(dtype, name)?;
    if dtype == operand.code() {
        return Ok(Value::Tensor(operand.clone()));
    }
    if !operand.device().has_float64() && dtype == ArrayDType::Float64 as i64 {
        return Err(float64_error(operand.device()));
    }
    operate(Operation::Cast(dtype), &[operand])
}

/// `tensor::__aura_to_device`: the tensor on another device, or the same
/// tensor when it is already there.
pub fn host_tensor_to_device(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_to_device";
    host_expect_arity(name, &args, 2)?;
    let operand = node_arg(&args, 0, name)?;
    let device = device_arg(&args, 1, name)?;
    if device == operand.device() {
        return Ok(Value::Tensor(operand.clone()));
    }
    place_as(device, operand.elements()?, operand.narrow())
}

/// `tensor::__aura_eval`: runs the work a tensor is waiting on. The CPU
/// device runs each operation when it is asked for, so nothing waits.
pub fn host_tensor_eval(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_eval";
    host_expect_arity(name, &args, 1)?;
    node_arg(&args, 0, name)?.storage()?;
    Ok(Value::Unit)
}

/// `tensor::__aura_share`: another handle to the same memory.
pub fn host_tensor_share(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_share";
    host_expect_arity(name, &args, 1)?;
    Ok(Value::Tensor(raw_node_arg(&args, 0, name)?.clone()))
}

/// `tensor::__aura_scalar_like`: one number as a tensor of the node's
/// dtype, on its device, for an operator with a number on one side. A
/// float tensor takes any number. An integer tensor takes an integer its
/// dtype holds, and no float, which would lose its fraction unseen.
pub fn host_tensor_scalar_like(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_scalar_like";
    host_expect_arity(name, &args, 2)?;
    let like = node_arg(&args, 0, name)?;
    let dtype = like.dtype();
    let type_name = dtype.runtime_type_name();
    let storage = match (&args[1], dtype) {
        (Value::Float(value), ArrayDType::Float32) => {
            ArrayStorage::Float32(vec![*value as f32].into())
        }
        (Value::Float(value), ArrayDType::Float64) => ArrayStorage::Float64(vec![*value].into()),
        (Value::Float(_), _) => {
            return Err(tensor_error(
                name,
                format!("cannot use a float with a `Tensor[{type_name}]`"),
            ))
        }
        (_, ArrayDType::Bool) => {
            return Err(tensor_error(
                name,
                "cannot use a number with a `Tensor[bool]`",
            ))
        }
        (_, dtype) => {
            let value = int_arg(&args, 1, name)?;
            match dtype {
                ArrayDType::Float32 => ArrayStorage::Float32(vec![value as f32].into()),
                ArrayDType::Float64 => ArrayStorage::Float64(vec![value as f64].into()),
                ArrayDType::Int64 => ArrayStorage::Int64(vec![value].into()),
                _ => ArrayStorage::Int32(
                    vec![i32::try_from(value).map_err(|_| {
                        tensor_error(
                            name,
                            format!("was given {value}, which `int32` cannot hold"),
                        )
                    })?]
                    .into(),
                ),
            }
        }
    };
    let number = ArrayValue::new(Box::new([1]), storage)?;
    // On the CUDA device a number stays in host memory, and a run copies
    // all the numbers of its plan to the device at once: `place_as`
    // keeps a tensor this small there.
    place_as(like.device(), number, like.narrow())
}

/// The axis `axis` names in a tensor of `rank` axes. A negative axis
/// counts from the last.
fn axis_arg(axis: i64, rank: usize, name: &str) -> Result<usize> {
    let wrapped = if axis < 0 { axis + rank as i64 } else { axis };
    usize::try_from(wrapped)
        .ok()
        .filter(|&axis| axis < rank)
        .ok_or_else(|| {
            tensor_error(
                name,
                format!("was given axis {axis} for a tensor of rank {rank}"),
            )
        })
}

fn parameters<const N: usize>(args: &[Value], index: usize, name: &str) -> Result<[i64; N]> {
    <[i64; N]>::try_from(int_list_arg(args, index, name)?)
        .map_err(|_| tensor_error(name, format!("expects {N} parameters")))
}

/// `tensor::__aura_node_op`: an operation on one tensor that takes
/// integer parameters. The codes are the ones `std/tensor.au` passes.
pub fn host_tensor_node_op(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_node_op";
    host_expect_arity(name, &args, 3)?;
    let op = int_arg(&args, 1, name)?;
    let operand = if matches!(op, 6 | 7) {
        raw_node_arg(&args, 0, name)?
    } else {
        node_arg(&args, 0, name)?
    };
    let rank = operand.shape().len();
    match op {
        0 => {
            let name = "tensor::slice";
            let [axis, start, stop, step] = parameters(&args, 2, name)?;
            let axis = axis_arg(axis, rank, name)?;
            let length = operand.shape()[axis] as i64;
            if step < 1 {
                return Err(tensor_error(name, "expects a step of at least 1"));
            }
            // A negative bound counts from the end, as in a list slice.
            let bound = |at: i64| {
                (if at < 0 {
                    at.saturating_add(length)
                } else {
                    at
                })
                .clamp(0, length)
            };
            let (start, stop) = (bound(start), bound(stop));
            let taken = if stop <= start {
                0
            } else {
                let span = (stop - start) as u64;
                usize::try_from(1 + (span - 1) / (step as u64))
                    .expect("slice length fits within the input axis")
            };
            let step = usize::try_from(step).unwrap_or(usize::MAX);
            let start = start_tensor(operand.device(), start as usize)?;
            operate(
                Operation::Slice {
                    axis,
                    step,
                    length: taken,
                },
                &[operand, &start],
            )
        }
        1 => {
            let name = "tensor::broadcast_to";
            let shape = shape_arg(&args, 2, name)?;
            if array_layout::broadcast_shape(operand.shape(), &shape).as_deref() != Some(&*shape) {
                return Err(tensor_error(
                    name,
                    format!(
                        "cannot broadcast shape {:?} to {:?}",
                        operand.shape(),
                        &*shape
                    ),
                ));
            }
            operate(Operation::Expand(shape.into_vec()), &[operand])
        }
        code @ (2 | 3) => {
            let name = "tensor::argmax";
            let [axis] = parameters(&args, 2, name)?;
            if operand.dtype() == ArrayDType::Bool || operand.is_empty() {
                return Err(tensor_error(
                    name,
                    "expects a tensor of numbers with at least one element",
                ));
            }
            operate(
                Operation::ArgReduce {
                    largest: code == 2,
                    axis: axis_arg(axis, rank, name)?,
                },
                &[operand],
            )
        }
        4 => operand.watched("tensor::requires_grad").map(Value::Tensor),
        5 => {
            if !operand.is_tracked() {
                return Ok(Value::Tensor(operand.clone()));
            }
            let state = match &*operand.state() {
                State::Ready(storage) => State::Ready(storage.clone()),
                // The same waiting work, read through a reshape to the
                // same shape, which is not recorded.
                State::Pending(pending) => State::Pending(Pending {
                    operation: Operation::Reshape(
                        operand
                            .shape()
                            .iter()
                            .map(|&dimension| dimension as i64)
                            .collect(),
                    ),
                    inputs: vec![operand.clone()],
                    depth: pending.depth + 1,
                }),
            };
            Ok(Value::Tensor(
                TensorValue::in_state(
                    operand.device(),
                    operand.dtype(),
                    operand.shape().into(),
                    state,
                )
                .narrowed(operand.narrow()),
            ))
        }
        6 => {
            // A variable: a node that holds a watched tensor and can be
            // given another.
            if operand.0.variable.is_some() {
                // Already a variable: another handle to it.
                return Ok(Value::Tensor(operand.clone()));
            }
            let watched = operand.watched("tensor::Parameter")?;
            let mut variable = TensorValue::ready(
                operand.device(),
                operand.dtype(),
                operand.shape().into(),
                Storage::Host(ArrayValue::zeros(operand.dtype(), Box::new([0]))?),
            )
            .narrowed(operand.narrow());
            Arc::get_mut(&mut variable.0)
                .expect("a new tensor has one holder")
                .variable = Some(Mutex::new(watched));
            Ok(Value::Tensor(variable))
        }
        7 => Ok(Value::Tensor(
            operand.held("tensor::Parameter.value")?.clone(),
        )),
        8 => {
            // Sets the tensor aside to be run with the others set aside.
            TOGETHER.with(|together| together.borrow_mut().push(operand.clone()));
            Ok(Value::Tensor(operand.clone()))
        }
        9 => {
            // Runs the tensors set aside, and this one, together.
            let mut nodes = TOGETHER.with(|together| std::mem::take(&mut *together.borrow_mut()));
            nodes.push(operand.clone());
            evaluate_together(&nodes)?;
            Ok(Value::Tensor(operand.clone()))
        }
        10 => {
            // Adds the gradient of this tensor to every watched tensor
            // behind it, and sets the tensor aside so that it runs with
            // the optimizer step that follows.
            tensor_grad::backward_into(operand)?;
            TOGETHER.with(|together| together.borrow_mut().push(operand.clone()));
            Ok(Value::Tensor(operand.clone()))
        }
        11 => tensor_grad::kept_gradient(operand).map(Value::Tensor),
        15 => {
            // The tensor in the dtype its sums are added in: a 16-bit
            // float tensor as `float32`, and any other as it is. A mean
            // of squares of halves overflows a half long before the
            // result does.
            if operand.narrow().is_some() {
                operate(Operation::Cast(ArrayDType::Float32 as i64), &[operand])
            } else {
                Ok(Value::Tensor(operand.clone()))
            }
        }
        19 => {
            // Starts the work of the tensors set aside, and of this one,
            // and the copy of each to host memory. The program goes on.
            let mut nodes = TOGETHER.with(|together| std::mem::take(&mut *together.borrow_mut()));
            nodes.push(operand.clone());
            start(&nodes)?;
            Ok(Value::Tensor(operand.clone()))
        }
        16 => {
            tensor_paged::set_aside(operand);
            Ok(Value::Tensor(operand.clone()))
        }
        code @ (17 | 18) => {
            let sizes = parameters(&args, 2, "tensor::paged_attention")?;
            tensor_paged::operate_paged(code - 17, operand, sizes)
        }
        20 => tensor_paged::operate_sample(operand),
        21 => {
            #[cfg(target_os = "linux")]
            let count = tensor_cuda::compiled_plans();
            #[cfg(target_os = "macos")]
            let count = tensor_metal::compiled_plans();
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            let count = 0;
            place(
                operand.device(),
                ArrayValue::new(Box::new([1]), ArrayStorage::Int64(vec![count].into()))?,
            )
        }
        22 => {
            // A new recorder of steps.
            let mut recorder = TensorValue::ready(
                operand.device(),
                operand.dtype(),
                operand.shape().into(),
                operand.storage()?,
            );
            Arc::get_mut(&mut recorder.0)
                .expect("a new tensor has one holder")
                .recorder = Some(Box::default());
            Ok(Value::Tensor(recorder))
        }
        23 => {
            tensor_replay::give(operand);
            Ok(Value::Tensor(operand.clone()))
        }
        code @ 24..=26 => {
            let name = "tensor::Replay";
            let mut recorder = operand
                .0
                .recorder
                .as_ref()
                .ok_or_else(|| tensor_error(name, "expects a recorder"))?
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match code {
                24 => {
                    let [key] = parameters(&args, 2, name)?;
                    let known = recorder.run(key)?;
                    place(
                        TensorDevice::Cpu,
                        ArrayValue::new(Box::new([1]), ArrayStorage::Bool(vec![known].into()))?,
                    )
                }
                25 => {
                    let [key, reads] = parameters(&args, 2, name)?;
                    recorder.record(key, usize::try_from(reads).unwrap_or(0))?;
                    Ok(Value::Tensor(operand.clone()))
                }
                _ => {
                    let [dtype] = parameters(&args, 2, name)?;
                    recorder.take(dtype).map(Value::Tensor)
                }
            }
        }
        12 => {
            operand.set_grad(None);
            Ok(Value::Tensor(operand.clone()))
        }
        14 => {
            let [enabled] = parameters::<1>(&args, 2, "tensor::set_grad_enabled")?;
            set_gradients_enabled(enabled != 0);
            Ok(Value::Tensor(operand.clone()))
        }
        13 => {
            let name = "tensor::conv2d";
            let window = parameters::<6>(&args, 2, name)?;
            window_indices(operand.device(), window, name).map(Value::Tensor)
        }
        30 => {
            let name = "tensor::PackedTensor.to_float32";
            let [format, rows, inner, dtype] = parameters(&args, 2, name)?;
            let layout = packed_arg(operand, [format, rows, inner], name)?;
            packed(PackedKind::Unpack, layout, dtype, &[operand])
        }
        31 => {
            // The words of a float matrix rounded to a packed format.
            let name = "tensor::pack";
            let [format] = parameters(&args, 2, name)?;
            let format = Format::from_code(format)
                .ok_or_else(|| tensor_error(name, "was given an unknown format"))?;
            let refused = |error: &str| tensor_error(name, error);
            let &[rows, inner] = operand.shape() else {
                return Err(refused("expects a tensor of two axes"));
            };
            let layout = Layout::new(format, rows, inner).map_err(|error| refused(&error))?;
            let elements = operand.elements()?;
            let elements = elements.elements()?;
            let ArrayStorage::Float32(elements) = &*elements else {
                return Err(refused("expects a tensor of 32 bits an element or fewer"));
            };
            let blocks = tensor_quant::quantize(format, elements).map_err(refused)?;
            let words = layout.pack(&blocks).map_err(|error| refused(&error))?;
            place_words(operand.device(), words)
        }
        _ => Err(tensor_error(name, "was given an unknown operation")),
    }
}

/// The layout the numbers `[format, rows, inner]` name, for the packed
/// matrix `words`.
fn packed_arg(words: &TensorValue, numbers: [i64; 3], name: &str) -> Result<Layout> {
    let [format, rows, inner] = numbers;
    let layout = Format::from_code(format)
        .zip(usize::try_from(rows).ok().zip(usize::try_from(inner).ok()))
        .and_then(|(format, (rows, inner))| Layout::new(format, rows, inner).ok())
        .filter(|layout| {
            words.dtype() == ArrayDType::Int32 && words.shape() == [layout.words()].as_slice()
        });
    layout.ok_or_else(|| tensor_error(name, "was given words of another matrix"))
}

/// An operation on the packed matrix that is the last of `inputs`.
fn packed(kind: PackedKind, layout: Layout, dtype: i64, inputs: &[&TensorValue]) -> Result<Value> {
    if dtype != ArrayDType::Float32 as i64 && Narrow::from_code(dtype).is_none() {
        return Err(tensor_error(
            "tensor::PackedTensor",
            "gives elements of 32 bits or fewer",
        ));
    }
    let op = PackedOp {
        kind,
        layout,
        dtype,
    };
    operate(Operation::Packed(op), inputs)
}

/// The tensor of the words of a packed matrix.
fn place_words(device: TensorDevice, words: Box<[i32]>) -> Result<Value> {
    let shape = Box::new([words.len()]);
    place(
        device,
        ArrayValue::new(shape, ArrayStorage::Int32(words.into()))?,
    )
}

/// The start of a slice as the tensor of one `int64` its operation
/// takes.
pub(super) fn start_tensor(device: TensorDevice, start: usize) -> Result<TensorValue> {
    let elements = ArrayValue::new(
        Box::new([1]),
        ArrayStorage::Int64(vec![start as i64].into()),
    )?;
    match place(device, elements)? {
        Value::Tensor(node) => Ok(node),
        _ => unreachable!("placing elements gives a tensor"),
    }
}

/// The start a slice's second operand holds.
fn slice_start(start: &ArrayValue) -> Result<usize> {
    match start.value_at_flat(0) {
        Value::Int(start) => usize::try_from(start.as_i128().unwrap_or(-1))
            .map_err(|_| tensor_error("tensor::slice", "was given a negative start")),
        _ => Err(tensor_error(
            "tensor::slice",
            "was given a start that is not an integer",
        )),
    }
}

/// `tensor::__aura_pair_op`: an operation on two tensors that takes
/// integer parameters. The codes are the ones `std/tensor.au` passes.
pub fn host_tensor_pair_op(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_pair_op";
    host_expect_arity(name, &args, 4)?;
    let op = int_arg(&args, 2, name)?;
    let (left, right) = if op == 4 {
        let left = raw_node_arg(&args, 0, name)?;
        let right = node_arg(&args, 1, name)?;
        if left.device() != right.device() {
            return Err(tensor_error(
                name,
                format!(
                    "expects tensors on one device, found {} and {}",
                    left.device().name(),
                    right.device().name()
                ),
            ));
        }
        (left, right)
    } else {
        pair_args(&args, name)?
    };
    let rank = left.shape().len();
    let integer =
        |node: &TensorValue| matches!(node.dtype(), ArrayDType::Int32 | ArrayDType::Int64);
    match op {
        0 => {
            let name = "tensor::cat";
            let [axis] = parameters(&args, 3, name)?;
            let axis = axis_arg(axis, rank, name)?;
            let fits = right.shape().len() == rank
                && (0..rank).all(|at| at == axis || left.shape()[at] == right.shape()[at]);
            if !fits || left.code() != right.code() {
                return Err(tensor_error(
                    name,
                    format!(
                        "expects tensors of one dtype whose shapes differ on axis {axis} only, found {:?} and {:?}",
                        left.shape(),
                        right.shape()
                    ),
                ));
            }
            operate(Operation::Concat { axis }, &[left, right])
        }
        1 => {
            let name = "tensor::index_select";
            let [axis] = parameters(&args, 3, name)?;
            if !integer(right) {
                return Err(tensor_error(name, "expects integer indices"));
            }
            operate(
                Operation::Take {
                    axis: axis_arg(axis, rank, name)?,
                },
                &[left, right],
            )
        }
        2 => {
            let name = "tensor::index_add";
            let [axis, size] = parameters(&args, 3, name)?;
            let axis = axis_arg(axis, rank, name)?;
            let size = usize::try_from(size)
                .map_err(|_| tensor_error(name, "expects a size that is not negative"))?;
            if !integer(right) {
                return Err(tensor_error(name, "expects integer indices"));
            }
            if left.dtype() == ArrayDType::Bool {
                return Err(tensor_error(name, "expects a tensor of numbers"));
            }
            if !left.shape()[axis..].starts_with(right.shape()) {
                return Err(tensor_error(
                    name,
                    format!(
                        "expects the indices' shape {:?} to be the tensor's shape {:?} from axis {axis}",
                        right.shape(),
                        left.shape()
                    ),
                ));
            }
            operate(Operation::IndexAdd { axis, size }, &[left, right])
        }
        3 => tensor_grad::gradient(left, right).map(Value::Tensor),
        5 => {
            // The left tensor in the dtype of the right one.
            if left.code() == right.code() {
                Ok(Value::Tensor(left.clone()))
            } else {
                operate(Operation::Cast(right.code()), &[left])
            }
        }
        6 => {
            let name = "tensor::PackedTensor.linear";
            let layout = packed_arg(right, parameters(&args, 3, name)?, name)?;
            let shape = left.shape();
            if left.dtype() != ArrayDType::Float32 || shape.last() != Some(&layout.inner) {
                return Err(tensor_error(
                    name,
                    format!(
                        "expects a tensor of 32 bits an element or fewer whose last axis is {}, found {} of shape {shape:?}",
                        layout.inner,
                        left.dtype_name()
                    ),
                ));
            }
            packed(PackedKind::Product, layout, left.code(), &[left, right])
        }
        7 => {
            let name = "tensor::PackedTensor.rows";
            let [format, rows, inner, dtype] = parameters(&args, 3, name)?;
            let layout = packed_arg(right, [format, rows, inner], name)?;
            if !integer(left) {
                return Err(tensor_error(name, "expects integer indices"));
            }
            packed(PackedKind::Rows, layout, dtype, &[left, right])
        }
        4 => {
            let name = "tensor::Parameter.assign";
            let mut held = left.held(name)?;
            if right.code() != left.code() || right.shape() != left.shape() {
                return Err(tensor_error(
                    name,
                    format!(
                        "expects a tensor of the parameter's dtype and shape {:?}, found shape {:?}",
                        left.shape(),
                        right.shape()
                    ),
                ));
            }
            *held = right.watched_later(name)?;
            Ok(Value::Tensor(left.clone()))
        }
        _ => Err(tensor_error(name, "was given an unknown operation")),
    }
}

thread_local! {
    /// The window indices made so far, by device and window. A network
    /// asks for the same few on every step.
    static WINDOWS: std::cell::RefCell<HashMap<(i64, [i64; 6]), TensorValue>> =
        std::cell::RefCell::new(HashMap::new());
}

/// How many window index tensors are kept before the list is emptied.
const KEPT_WINDOWS: usize = 64;

/// For each window of an image, in row order, the places of its elements
/// in the flattened image. `window` is the image's height and width, the
/// kernel's height and width, the stride and the padding. A place outside
/// the image is `height * width`: one past the image's last element.
fn window_indices(device: TensorDevice, window: [i64; 6], name: &str) -> Result<TensorValue> {
    let [height, width, kernel_height, kernel_width, stride, padding] = window;
    if height < 1 || width < 1 || kernel_height < 1 || kernel_width < 1 {
        return Err(tensor_error(
            name,
            "expects an image and a kernel of at least one element",
        ));
    }
    if stride < 1 || padding < 0 {
        return Err(tensor_error(
            name,
            "expects a stride of at least 1 and a padding of at least 0",
        ));
    }
    let overflow = || {
        Diagnostic::coded(
            "AU4005",
            format!(
                "`{}` window dimensions overflow size limits",
                name.replace("::", ".")
            ),
        )
    };
    let double_padding = padding.checked_mul(2).ok_or_else(overflow)?;
    let padded_height = height.checked_add(double_padding).ok_or_else(overflow)?;
    let padded_width = width.checked_add(double_padding).ok_or_else(overflow)?;
    let outside = height.checked_mul(width).ok_or_else(overflow)?;
    if kernel_height > padded_height || kernel_width > padded_width {
        return Err(tensor_error(
            name,
            format!(
                "expects a kernel no larger than the padded image: the kernel is {kernel_height} by {kernel_width} and the padded image {padded_height} by {padded_width}",
            ),
        ));
    }
    let key = (device as i64, window);
    if let Some(found) = WINDOWS.with(|kept| kept.borrow().get(&key).cloned()) {
        return Ok(found);
    }
    let rows = (padded_height - kernel_height)
        .checked_div(stride)
        .and_then(|value| value.checked_add(1))
        .ok_or_else(overflow)?;
    let columns = (padded_width - kernel_width)
        .checked_div(stride)
        .and_then(|value| value.checked_add(1))
        .ok_or_else(overflow)?;
    let total = usize::try_from(rows)
        .ok()
        .and_then(|r| r.checked_mul(usize::try_from(columns).ok()?))
        .and_then(|rc| rc.checked_mul(usize::try_from(kernel_height).ok()?))
        .and_then(|rck| rck.checked_mul(usize::try_from(kernel_width).ok()?))
        .ok_or_else(overflow)?;
    checked_tensor_byte_len(&[total], ArrayDType::Int64)?;
    let mut picks = try_array_buffer(total, "tensor::conv2d window indices")?;
    for row in 0..rows {
        let row_base = row.checked_mul(stride).ok_or_else(overflow)?;
        for column in 0..columns {
            let col_base = column.checked_mul(stride).ok_or_else(overflow)?;
            for i in 0..kernel_height {
                let y = row_base
                    .checked_add(i)
                    .and_then(|value| value.checked_sub(padding))
                    .ok_or_else(overflow)?;
                for j in 0..kernel_width {
                    let x = col_base
                        .checked_add(j)
                        .and_then(|value| value.checked_sub(padding))
                        .ok_or_else(overflow)?;
                    let inside = (0..height).contains(&y) && (0..width).contains(&x);
                    picks.push(if inside { y * width + x } else { outside });
                }
            }
        }
    }
    let count = picks.len();
    let Value::Tensor(made) = place(
        device,
        ArrayValue::new(Box::new([count]), ArrayStorage::Int64(picks.into()))?,
    )?
    else {
        unreachable!("placing elements gives a tensor")
    };
    WINDOWS.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= KEPT_WINDOWS {
            kept.clear();
        }
        kept.insert(key, made.clone());
    });
    Ok(made)
}

/// `tensor::__aura_filled`: a tensor of random floats, or of the integers
/// from zero. Element `j` of a random tensor depends on the seed and `j`
/// only, so one seed gives the same tensor on every device.
pub fn host_tensor_filled(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_filled";
    host_expect_arity(name, &args, 5)?;
    let shape = shape_arg(&args, 0, name)?;
    let code = int_arg(&args, 1, name)?;
    let fill = tensor_kernels::Fill::from_code(code)
        .ok_or_else(|| tensor_error(name, "was given an unknown fill"))?;
    let seed = int_arg(&args, 2, name)?;
    let dtype_code = int_arg(&args, 3, name)?;
    let dtype = dtype_arg(dtype_code, name)?;
    let device = device_arg(&args, 4, name)?;
    checked_tensor_byte_len(&shape, dtype)?;
    let float = matches!(dtype, ArrayDType::Float32 | ArrayDType::Float64);
    if fill == tensor_kernels::Fill::Count || !float {
        return place(
            device,
            tensor_kernels::filled(fill, shape, seed as u64, dtype)?,
        );
    }
    if !device.has_float64() && dtype == ArrayDType::Float64 {
        return Err(float64_error(device));
    }
    // The seed is a tensor, so a GPU makes the floats in its own memory.
    let seed = place(
        device,
        ArrayValue::new(Box::new([1]), ArrayStorage::Int64(vec![seed].into()))?,
    )?;
    let Value::Tensor(seed) = &seed else {
        unreachable!("placing elements gives a tensor")
    };
    operate(
        Operation::Random {
            fill: code,
            dtype: dtype_code,
            shape: shape.into_vec(),
        },
        &[seed],
    )
}

fn string_arg<'a>(args: &'a [Value], index: usize, name: &str) -> Result<&'a str> {
    host_string_ref_arg(args, index, name)
}

fn result_of(outcome: std::result::Result<Value, String>) -> Value {
    match outcome {
        Ok(value) => result_ok(value),
        Err(message) => result_err(Value::string(message)),
    }
}

/// `tensor::__aura_weights_names`: the names of the tensors in a
/// safetensors file.
pub fn host_tensor_weights_names(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_names";
    host_expect_arity(name, &args, 1)?;
    Ok(result_of(
        tensor_weights::names(string_arg(&args, 0, name)?).map(|names| {
            Value::Vec(VecValue {
                element_type: SharedType::named("str"),
                elements: names.into_iter().map(Value::string).collect(),
                str_view: Default::default(),
            })
        }),
    ))
}

/// `tensor::__aura_weights_packed`: the words of a packed matrix of a
/// GGUF file, on a device.
pub fn host_tensor_weights_packed(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_packed";
    host_expect_arity(name, &args, 3)?;
    let device = device_arg(&args, 2, name)?;
    let loaded = tensor_gguf::load_packed(string_arg(&args, 0, name)?, string_arg(&args, 1, name)?);
    Ok(result_of(loaded.and_then(|(_, words)| {
        place_words(device, words).map_err(|error| error.message)
    })))
}

/// `tensor::__aura_weights_layout`: the numbers `[format, rows, inner]`
/// of a packed matrix of a GGUF file.
pub fn host_tensor_weights_layout(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_layout";
    host_expect_arity(name, &args, 2)?;
    let layout =
        tensor_gguf::packed_layout(string_arg(&args, 0, name)?, string_arg(&args, 1, name)?);
    Ok(result_of(layout.map(|layout| {
        let numbers = [
            layout.format as i64,
            layout.rows as i64,
            layout.inner as i64,
        ];
        list_value("int64", numbers.into_iter().map(int_value))
    })))
}

/// A list of `values`, whose type is named `element`.
fn list_value(element: &'static str, values: impl Iterator<Item = Value>) -> Value {
    Value::Vec(VecValue {
        element_type: SharedType::named(element),
        elements: values.collect(),
        str_view: Default::default(),
    })
}

/// The value named `key` in the GGUF file at `path`, both arguments of a
/// host function, as a list of `element`. `read` gives the list, or
/// `None` for a value of another type.
fn gguf_value(
    args: &[Value],
    name: &str,
    element: &'static str,
    read: impl FnOnce(tensor_gguf::Entry) -> Option<Vec<Value>>,
) -> Result<Value> {
    host_expect_arity(name, args, 2)?;
    let (path, key) = (string_arg(args, 0, name)?, string_arg(args, 1, name)?);
    Ok(result_of(tensor_gguf::entry(path, key).and_then(|entry| {
        read(entry)
            .map(|values| list_value(element, values.into_iter()))
            .ok_or_else(|| format!("value `{key}` of `{path}` does not hold `{element}` values"))
    })))
}

/// `tensor::__aura_gguf_ints`: integers, or flags as one and zero.
pub fn host_tensor_gguf_ints(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    gguf_value(
        &args,
        "tensor::__aura_gguf_ints",
        "int64",
        |entry| match entry {
            tensor_gguf::Entry::Ints(values) => Some(values.into_iter().map(int_value).collect()),
            _ => None,
        },
    )
}

/// `tensor::__aura_gguf_floats`: floats.
pub fn host_tensor_gguf_floats(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    gguf_value(
        &args,
        "tensor::__aura_gguf_floats",
        "float64",
        |entry| match entry {
            tensor_gguf::Entry::Floats(values) => {
                Some(values.into_iter().map(Value::Float).collect())
            }
            _ => None,
        },
    )
}

/// `tensor::__aura_gguf_strings`: texts.
pub fn host_tensor_gguf_strings(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    gguf_value(
        &args,
        "tensor::__aura_gguf_strings",
        "str",
        |entry| match entry {
            tensor_gguf::Entry::Texts(values) => {
                Some(values.into_iter().map(Value::string).collect())
            }
            _ => None,
        },
    )
}

/// `tensor::__aura_weights_load`: one tensor of a safetensors file, as
/// elements of the dtype asked for, on a device.
pub fn host_tensor_weights_load(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_load";
    host_expect_arity(name, &args, 4)?;
    let code = int_arg(&args, 2, name)?;
    let dtype = dtype_arg(code, name)?;
    let device = device_arg(&args, 3, name)?;
    let (path, tensor) = (string_arg(&args, 0, name)?, string_arg(&args, 1, name)?);
    let narrow = Narrow::from_code(code);
    let loaded = tensor_weights::read(path, tensor).and_then(|stored| {
        #[cfg(target_os = "linux")]
        if let Some(narrow) = narrow.filter(|&narrow| {
            device == TensorDevice::Cuda
                && stored.is_narrow(narrow)
                && stored.bytes.len() > SMALL_LEAF_BYTES
        }) {
            // The file holds what the device keeps, so the elements are
            // never made as `float32` in host memory.
            return tensor_cuda::Buffer::from_bytes(&stored.bytes)
                .map(|buffer| {
                    let storage = Storage::Cuda(Arc::new(buffer));
                    let node =
                        TensorValue::ready(device, ArrayDType::Float32, stored.shape(), storage);
                    Value::Tensor(node.narrowed(Some(narrow)))
                })
                .map_err(|error| error.message);
        }
        #[cfg(target_os = "macos")]
        if let Some(narrow) = narrow.filter(|&narrow| {
            device == TensorDevice::Metal
                && metal_kernels()
                && stored.is_narrow(narrow)
                && !stored.bytes.is_empty()
        }) {
            return tensor_metal::Buffer::from_bytes(&stored.bytes)
                .map(|buffer| {
                    let storage = Storage::Metal(Arc::new(buffer));
                    let node =
                        TensorValue::ready(device, ArrayDType::Float32, stored.shape(), storage);
                    Value::Tensor(node.narrowed(Some(narrow)))
                })
                .map_err(|error| error.message);
        }
        let elements = tensor_weights::decode(&stored, tensor, dtype)?;
        drop(stored);
        place_as(device, elements, narrow).map_err(|error| error.message)
    });
    Ok(result_of(loaded))
}

/// A tensor set aside for a file: its name, its elements, and the
/// 16-bit float dtype they are in, if any.
type SavedTensor = (String, ArrayValue, Option<Narrow>);

thread_local! {
    /// The tensors put aside for the file of each path, until the file is
    /// written.
    static WEIGHTS_TO_SAVE: std::cell::RefCell<HashMap<String, Vec<SavedTensor>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// `tensor::__aura_weights_put`: puts a tensor aside under a name, for
/// the file of a path.
pub fn host_tensor_weights_put(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_put";
    host_expect_arity(name, &args, 3)?;
    let path = string_arg(&args, 0, name)?.to_string();
    let tensor_name = string_arg(&args, 1, name)?.to_string();
    let node = node_arg(&args, 2, name)?;
    let elements = (node.elements()?, node.narrow());
    WEIGHTS_TO_SAVE.with(|pending| {
        pending
            .borrow_mut()
            .entry(path)
            .or_default()
            .push((tensor_name, elements.0, elements.1));
    });
    Ok(Value::Unit)
}

/// `tensor::__aura_weights_write`: writes the tensors put aside for a
/// path as a safetensors file, and gives the file's length.
pub fn host_tensor_weights_write(args: Vec<Value>, _: Option<&[String]>) -> Result<Value> {
    let name = "tensor::__aura_weights_write";
    host_expect_arity(name, &args, 1)?;
    let path = string_arg(&args, 0, name)?;
    let tensors = WEIGHTS_TO_SAVE
        .with(|pending| pending.borrow_mut().remove(path))
        .unwrap_or_default();
    Ok(result_of(
        tensor_weights::save(path, &tensors).map(|length| int_value(length as i64)),
    ))
}

/// The suffixes of the host functions that exist once for each dtype,
/// because their Aura signatures name an `Array[T]` or a `T`.
const DTYPE_SUFFIXES: [&str; 5] = ["_i32", "_i64", "_f32", "_f64", "_bool"];

/// The interpreter's entry for a `tensor` host builtin.
pub fn tensor_host_function(name: &str) -> Option<HostBuiltinFn> {
    let generic = DTYPE_SUFFIXES
        .iter()
        .find_map(|suffix| name.strip_suffix(suffix))
        .unwrap_or(name);
    Some(match generic {
        "tensor::__aura_device_available" => host_tensor_device_available,
        "tensor::__aura_from_array" => host_tensor_from_array,
        "tensor::__aura_to_array" => host_tensor_to_array,
        "tensor::__aura_item" => host_tensor_item,
        "tensor::__aura_full" => host_tensor_full,
        "tensor::__aura_shape" => host_tensor_shape,
        "tensor::__aura_len" => host_tensor_len,
        "tensor::__aura_device" => host_tensor_device,
        "tensor::__aura_binary" => host_tensor_binary,
        "tensor::__aura_unary" => host_tensor_unary,
        "tensor::__aura_compare" => host_tensor_compare,
        "tensor::__aura_where" => host_tensor_where,
        "tensor::__aura_reduce" => host_tensor_reduce,
        "tensor::__aura_matmul" => host_tensor_matmul,
        "tensor::__aura_reshape" => host_tensor_reshape,
        "tensor::__aura_permute" => host_tensor_permute,
        "tensor::__aura_cast" => host_tensor_cast,
        "tensor::__aura_to_device" => host_tensor_to_device,
        "tensor::__aura_eval" => host_tensor_eval,
        "tensor::__aura_share" => host_tensor_share,
        "tensor::__aura_scalar_like" => host_tensor_scalar_like,
        "tensor::__aura_node_op" => host_tensor_node_op,
        "tensor::__aura_pair_op" => host_tensor_pair_op,
        "tensor::__aura_filled" => host_tensor_filled,
        "tensor::__aura_weights_names" => host_tensor_weights_names,
        "tensor::__aura_weights_load" => host_tensor_weights_load,
        "tensor::__aura_weights_packed" => host_tensor_weights_packed,
        "tensor::__aura_weights_layout" => host_tensor_weights_layout,
        "tensor::__aura_gguf_ints" => host_tensor_gguf_ints,
        "tensor::__aura_gguf_floats" => host_tensor_gguf_floats,
        "tensor::__aura_gguf_strings" => host_tensor_gguf_strings,
        "tensor::__aura_weights_put" => host_tensor_weights_put,
        "tensor::__aura_weights_write" => host_tensor_weights_write,
        _ => return None,
    })
}

#[cfg(test)]
#[path = "tensor_host_tests.rs"]
mod tests;
