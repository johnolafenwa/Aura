//! The code generator interface of the native emitter.
//!
//! The emitter translates MIR and lays out values through these two traits
//! only: `ModuleBackend` declares and defines functions and data and writes
//! the object, and `FunctionBackend` builds one function's body. Handles are
//! plain indices that the code generator maps to its own entities, so the
//! emitter names no code generator types. LLVM 22, through inkwell,
//! implements both.

#[path = "native_backend_llvm.rs"]
mod llvm;

#[cfg(test)]
thread_local! {
    static UNOPTIMIZED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `emit` with LLVM's optimizer off on this thread, so a test reads
/// the object the emitter asked for: every function it defined and every
/// call it built.
#[cfg(test)]
pub(crate) fn without_optimization<R>(emit: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            UNOPTIMIZED.with(|unoptimized| unoptimized.set(self.0));
        }
    }
    let _restore = Restore(UNOPTIMIZED.with(|unoptimized| unoptimized.replace(true)));
    emit()
}

#[cfg(test)]
thread_local! {
    static JOINED_LANE_CHECKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `emit` with the joined overflow check of integer lane methods on
/// this thread, whatever the target CPU (see `joins_lane_checks`).
#[cfg(test)]
pub(crate) fn with_joined_lane_checks<R>(emit: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            JOINED_LANE_CHECKS.with(|joined| joined.set(self.0));
        }
    }
    let _restore = Restore(JOINED_LANE_CHECKS.with(|joined| joined.replace(true)));
    emit()
}

/// Whether LLVM runs its pass pipeline on this thread's objects.
fn optimizes() -> bool {
    #[cfg(test)]
    return !UNOPTIMIZED.with(std::cell::Cell::get);
    #[cfg(not(test))]
    true
}

/// The CPU names `--target-cpu` accepts on every host (ADR-0085).
const PORTABLE_TARGET_CPUS: &[&str] = &["generic", "native"];
/// The x86-64 microarchitecture levels, which LLVM knows as CPU names.
const X86_64_TARGET_CPUS: &[&str] = &["x86-64-v2", "x86-64-v3", "x86-64-v4"];

static TARGET_CPU: std::sync::RwLock<&'static str> = std::sync::RwLock::new("generic");

/// The CPU names host objects can be compiled for on `arch`.
fn target_cpu_names_for(arch: &str) -> Vec<&'static str> {
    let mut names = PORTABLE_TARGET_CPUS.to_vec();
    if arch == "x86_64" {
        names.extend_from_slice(X86_64_TARGET_CPUS);
    }
    names
}

/// The CPU names host objects can be compiled for on this host.
pub fn target_cpu_names() -> Vec<&'static str> {
    target_cpu_names_for(target_arch())
}

/// Compiles every later host object for the CPU `name`: `generic`, the
/// default, runs on every CPU of the host's architecture; `native` uses
/// every instruction the build machine's CPU has; and a level such as
/// `x86-64-v3` uses that level's instructions.
pub fn set_target_cpu(name: &str) -> Result<(), String> {
    if name == "native" && hosted_target().is_some() {
        return Err(
            "target CPU `native` names the build machine's CPU and does not apply with `--target`"
                .to_string(),
        );
    }
    let names = target_cpu_names();
    let Some(known) = names.iter().find(|known| **known == name) else {
        return Err(format!(
            "unknown target CPU `{name}`; this host accepts {}",
            names
                .iter()
                .map(|known| format!("`{known}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };
    *TARGET_CPU
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = known;
    Ok(())
}

/// The CPU name host objects are compiled for.
pub fn target_cpu() -> &'static str {
    *TARGET_CPU
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What decides the instructions host objects may use: the target CPU
/// name, and for `native` the build machine's CPU and its features. A
/// cache of built programs keys on it.
pub fn target_cpu_identity() -> String {
    match target_cpu() {
        "native" => llvm::host_cpu_identity(),
        name => name.to_string(),
    }
}

/// Whether host objects are compiled for a CPU on which one joined
/// overflow check for the lanes of a `simd` integer value beats a check
/// after each lane.
///
/// The joined check lets LLVM compute the lanes in vector registers. It
/// pays on x86-64 from AVX2 on, where four `int64` lanes fit a register:
/// an `I64x4` sum then takes under half the time of the scalar loop. On
/// the x86-64 baseline two lanes fit, the check costs more than the lanes
/// save, and the code is slower than a branch for each lane. Other
/// architectures are not measured and keep the branches. The results are
/// the same either way.
pub(crate) fn joins_lane_checks() -> bool {
    #[cfg(test)]
    if JOINED_LANE_CHECKS.with(std::cell::Cell::get) {
        return true;
    }
    lane_checks_join_on(target_arch(), target_cpu(), llvm::host_cpu_identity)
}

pub(crate) fn lane_checks_join_on(arch: &str, cpu: &str, host: impl FnOnce() -> String) -> bool {
    arch == "x86_64"
        && match cpu {
            "x86-64-v3" | "x86-64-v4" => true,
            "native" => host().split(',').any(|feature| feature == "+avx2"),
            _ => false,
        }
}

/// The module backend for the host, which the emitter writes one object
/// through.
pub(crate) fn host_module_backend() -> Result<Box<dyn ModuleBackend>, String> {
    Ok(Box::new(llvm::LlvmModule::for_host()?))
}

/// A raw memory access, including the operations of `mem` (ADR-0095).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemoryAccess {
    /// Compute an address plus a displacement in units of the element size.
    PointerOffset,
    /// The first lane equal to a byte, or 16. The address covers
    /// sixteen initialized bytes at any alignment on a little-endian target.
    FindByte16,
    WideCopy {
        volatile_read: bool,
        volatile_write: bool,
    },
    /// A read the optimizer may move or remove. Any alignment.
    Read,
    /// A write the optimizer may move or merge. Any alignment.
    Write,
    /// A read that happens exactly once, where the program says.
    VolatileRead,
    /// A write that happens exactly once, where the program says.
    VolatileWrite,
    AtomicLoad,
    AtomicStore,
    /// Stores the value and gives the previous one.
    AtomicSwap,
    /// Adds the value, wrapping, and gives the previous one.
    AtomicAdd,
    /// Stores the replacement if the cell holds the expected value, and
    /// gives the previous one either way.
    AtomicCompareExchange,
    Ordered(
        aura_core::atomic_order::AtomicOperation,
        std::sync::atomic::Ordering,
        std::sync::atomic::Ordering,
    ),
    /// Orders every earlier access before every later one.
    Fence,
}

impl MemoryAccess {
    /// Whether the access gives a value.
    pub fn has_result(self) -> bool {
        if let Self::Ordered(op, _, _) = self {
            return !matches!(
                op,
                aura_core::atomic_order::AtomicOperation::Store
                    | aura_core::atomic_order::AtomicOperation::Fence
            );
        }
        !matches!(
            self,
            Self::Write
                | Self::VolatileWrite
                | Self::AtomicStore
                | Self::WideCopy { .. }
                | Self::Fence
        )
    }
}

/// A Linux machine other than the build machine that `aura build
/// --target` writes a program for (ADR-0101).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HostedTarget {
    X86_64LinuxGnu,
    Aarch64LinuxGnu,
    X86_64LinuxMusl,
    Aarch64LinuxMusl,
}

static HOSTED_TARGET: std::sync::RwLock<Option<HostedTarget>> = std::sync::RwLock::new(None);

impl HostedTarget {
    /// Every target, in the order `--target` lists them.
    pub const ALL: [Self; 4] = [
        Self::X86_64LinuxGnu,
        Self::Aarch64LinuxGnu,
        Self::X86_64LinuxMusl,
        Self::Aarch64LinuxMusl,
    ];

    /// The name `--target` takes, which is also the LLVM triple and the
    /// Rust target the runtime library is built for.
    pub fn name(self) -> &'static str {
        match self {
            Self::X86_64LinuxGnu => "x86_64-unknown-linux-gnu",
            Self::Aarch64LinuxGnu => "aarch64-unknown-linux-gnu",
            Self::X86_64LinuxMusl => "x86_64-unknown-linux-musl",
            Self::Aarch64LinuxMusl => "aarch64-unknown-linux-musl",
        }
    }

    /// The target `name` names.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.name() == name)
    }

    /// The architecture, as `std::env::consts::ARCH` spells it.
    pub fn arch(self) -> &'static str {
        match self {
            Self::X86_64LinuxGnu | Self::X86_64LinuxMusl => "x86_64",
            Self::Aarch64LinuxGnu | Self::Aarch64LinuxMusl => "aarch64",
        }
    }

    /// The operating system, as `std::env::consts::OS` spells it.
    pub fn os(self) -> &'static str {
        match self {
            Self::X86_64LinuxGnu
            | Self::Aarch64LinuxGnu
            | Self::X86_64LinuxMusl
            | Self::Aarch64LinuxMusl => "linux",
        }
    }

    /// Whether programs for the target link the musl C library, and so
    /// link statically.
    pub fn is_musl(self) -> bool {
        matches!(self, Self::X86_64LinuxMusl | Self::Aarch64LinuxMusl)
    }
}

/// Compiles every later host object for `target` in place of the build
/// machine. `None` goes back to the build machine.
pub fn set_hosted_target(target: Option<HostedTarget>) {
    *HOSTED_TARGET
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = target;
}

/// The machine host objects are compiled for when it is not the build
/// machine.
pub fn hosted_target() -> Option<HostedTarget> {
    *HOSTED_TARGET
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The architecture host objects are compiled for, as
/// `std::env::consts::ARCH` spells it.
pub fn target_arch() -> &'static str {
    hosted_target().map_or(std::env::consts::ARCH, HostedTarget::arch)
}

/// The operating system host objects are compiled for, as
/// `std::env::consts::OS` spells it.
pub fn target_os() -> &'static str {
    hosted_target().map_or(std::env::consts::OS, HostedTarget::os)
}

/// A machine with no operating system that a freestanding build writes
/// an object for (ADR-0094).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FreestandingTarget {
    X86_64,
    /// x86-64 with the kernel code model and integer-register soft-float ABI.
    X86_64Kernel,
    Aarch64,
    Riscv64,
    Wasm,
    Wasi,
}

impl FreestandingTarget {
    pub fn wasm(name: &str) -> Option<Self> {
        [Self::Wasm, Self::Wasi]
            .into_iter()
            .find(|target| target.name() == name)
    }

    pub fn is_wasm(self) -> bool {
        matches!(self, Self::Wasm | Self::Wasi)
    }

    /// Every target, in the order `--target` lists them.
    pub const ALL: [Self; 3] = [Self::X86_64, Self::Aarch64, Self::Riscv64];

    /// The name `--target` takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::X86_64 | Self::X86_64Kernel => "x86_64-unknown-none",
            Self::Aarch64 => "aarch64-unknown-none",
            Self::Riscv64 => "riscv64gc-unknown-none-elf",
            Self::Wasm => "wasm32-unknown-unknown",
            Self::Wasi => "wasm32-wasip1",
        }
    }

    /// The target `name` names.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.name() == name)
    }

    /// The target with the architecture of the build machine.
    pub fn host() -> Option<Self> {
        Self::of_arch(std::env::consts::ARCH)
    }

    fn of_arch(arch: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|target| target.arch() == arch)
    }

    /// The architecture, as `std::env::consts::ARCH` spells it.
    pub fn arch(self) -> &'static str {
        match self {
            Self::X86_64 | Self::X86_64Kernel => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Riscv64 => "riscv64",
            Self::Wasm | Self::Wasi => "wasm32",
        }
    }
}

/// The module backend for a freestanding object for `target`.
pub(crate) fn freestanding_module_backend(
    target: FreestandingTarget,
) -> Result<Box<dyn ModuleBackend>, String> {
    Ok(Box::new(llvm::LlvmModule::for_freestanding(target)?))
}

/// An SSA value.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Val(pub(crate) u32);

/// A basic block, which takes parameters in place of phis.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Blk(pub(crate) u32);

/// A mutable variable, which the backend turns into SSA values.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Var(pub(crate) u32);

/// A stack slot of the function being built.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Slot(pub(crate) u32);

/// An instruction the emitter may rewrite after it builds it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct Inst(pub(crate) u32);

/// A function the module declares.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct FuncHandle(pub(crate) u32);

/// A data object the module declares.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct DataHandle(pub(crate) u32);

/// A declared function as one function body calls it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct FuncRef(pub(crate) u32);

/// A declared data object as one function body addresses it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct DataRef(pub(crate) u32);

/// A signature one function body calls through a pointer.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct SigRef(pub(crate) u32);

/// The type of one value. A comparison yields an `I8` flag.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum ScalarType {
    Inline {
        bytes: u32,
        align: u8,
    },
    /// Byte aggregate whose C alignment exceeds the LLVM integer element widths.
    OverAligned {
        bytes: u32,
        align: u16,
    },
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

/// The scalar types by their short names.
pub(crate) mod types {
    use super::ScalarType;

    pub(crate) const I8: ScalarType = ScalarType::I8;
    pub(crate) const I16: ScalarType = ScalarType::I16;
    pub(crate) const I32: ScalarType = ScalarType::I32;
    pub(crate) const I64: ScalarType = ScalarType::I64;
    pub(crate) const F32: ScalarType = ScalarType::F32;
    pub(crate) const F64: ScalarType = ScalarType::F64;
}

/// An integer comparison.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum IntCC {
    Equal,
    NotEqual,
    SignedLessThan,
    SignedGreaterThanOrEqual,
    SignedGreaterThan,
    SignedLessThanOrEqual,
    UnsignedLessThan,
    UnsignedGreaterThanOrEqual,
    UnsignedGreaterThan,
    UnsignedLessThanOrEqual,
}

/// An ordered float comparison, except `NotEqual`, which is unordered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FloatCC {
    Equal,
    NotEqual,
    LessThan,
    LessThanOrEqual,
    GreaterThan,
    GreaterThanOrEqual,
}

/// What a memory access may assume. A trusted access is aligned and cannot
/// trap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MemFlags {
    pub(crate) trusted: bool,
    pub(crate) alias: AliasClass,
}

/// The memory an access touches, when the emitter knows it. Accesses of two
/// different known classes never touch the same bytes, which lets the code
/// generator keep a value in a register across the other class's accesses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AliasClass {
    /// Any memory.
    Any,
    /// The header of a task's frame stack.
    FrameHeader,
    /// An entry of a task's frame stack.
    FrameEntry,
    /// The access code of a box's list view. Each word of a box's header
    /// that generated code reads is a class of its own, so a write of one
    /// box's length keeps another box's access code and element address.
    BoxAccess,
    /// The element address of a box's list view, which is the address of
    /// the field block of an instance kept in place.
    BoxElements,
    /// The length of a box's list view.
    BoxLen,
    /// The room of a box's list view.
    BoxRoom,
    /// The bytes of a class instance's fields where the instance keeps them.
    ClassFields,
    /// An unboxed element of a list that keeps scalars.
    ListElements,
}

impl MemFlags {
    pub(crate) const fn new() -> Self {
        Self {
            trusted: false,
            alias: AliasClass::Any,
        }
    }

    pub(crate) const fn trusted() -> Self {
        Self {
            trusted: true,
            alias: AliasClass::Any,
        }
    }

    /// A trusted access of `alias` memory.
    pub(crate) const fn trusted_in(alias: AliasClass) -> Self {
        Self {
            trusted: true,
            alias,
        }
    }
}

/// A defined function as a debugger names it: its source file, the name
/// a call stack shows, and the line of its `def`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FunctionSource {
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) line: u32,
}

/// How a debugger reads the one word of a variable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DebugEncoding {
    Signed,
    Unsigned,
    Float,
    Bool,
    /// The address of a runtime value.
    Value,
}

/// A source variable a debugger shows, held in one variable of the body.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DebugVariable {
    pub(crate) name: String,
    /// The Aura type, as the debugger names the variable's type.
    pub(crate) type_name: String,
    pub(crate) encoding: DebugEncoding,
}

/// A source variable of a plain class type a debugger shows, whose fields
/// are each held in one variable of the body. Each field's `name` is the
/// field's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DebugRecord {
    pub(crate) name: String,
    pub(crate) type_name: String,
    pub(crate) fields: Vec<(Var, DebugVariable)>,
}

/// Why a trap ends the task. Nothing reads the code; it only marks the
/// path in the machine code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TrapCode {
    IntegerOverflow,
    IntegerDivisionByZero,
    User(u8),
}

/// A calling convention. Aura functions call each other through a private
/// convention that may return many values; the runtime and the host call
/// through the C ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CallConv {
    Aura,
    C,
}

/// How a call widens an integer parameter narrower than a register, as the
/// platform's C ABI asks of the caller. A C callee may read the whole
/// register, so a foreign call states the extension of every `I8` and `I16`
/// parameter.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Extension {
    #[default]
    None,
    Sign,
    Zero,
}

/// How a pointer parameter of a foreign C signature carries a struct that
/// the convention passes in memory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Indirect {
    /// The call copies the `size` bytes the pointer names to the argument
    /// area of the stack: LLVM's `byval`.
    ByValue {
        size: u32,
    },
    ByValueAligned {
        size: u32,
        alignment: u32,
    },
    /// The call passes the `count` values of type `element` the pointer
    /// names as one array argument. AArch64 gives an array either
    /// consecutive registers or the stack, never both, and after one goes
    /// to the stack no later argument takes a register of its kind.
    Aggregate {
        element: ScalarType,
        count: u32,
    },
    /// The callee writes its `size`-byte result through the pointer, which
    /// travels where the convention puts a struct result's address: LLVM's
    /// `sret`.
    Result {
        size: u32,
    },
}

/// A function signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Signature {
    pub(crate) call_conv: CallConv,
    pub(crate) params: Vec<ScalarType>,
    pub(crate) returns: Vec<ScalarType>,
    /// The extension of each parameter of a foreign C signature, in order.
    /// A signature that leaves it empty extends nothing.
    pub(crate) extensions: Vec<Extension>,
    /// The pointer parameters of a foreign C signature that carry a struct
    /// in memory, by index. Each is an `I64` in `params`.
    pub(crate) indirects: Vec<(usize, Indirect)>,
}

impl Signature {
    pub(crate) fn new(call_conv: CallConv) -> Self {
        Self {
            call_conv,
            params: Vec::new(),
            returns: Vec::new(),
            extensions: Vec::new(),
            indirects: Vec::new(),
        }
    }
}

/// Where a declared symbol is visible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Linkage {
    /// Defined by another object.
    Import,
    /// Defined here and private to the object.
    Local,
    /// Defined here and visible to the linker.
    Export,
}

/// The address a data object holds at one offset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DataAddress {
    Function(FuncHandle),
    Data(DataHandle),
}

/// The contents of a data object: its bytes, its alignment, and the
/// addresses written into it, in order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct DataDescription {
    pub(crate) placement: Option<crate::machine_data::DataPlacement>,
    /// Retain the complete object and its address through whole-module optimization.
    pub(crate) preserve_address: bool,
    pub(crate) bytes: Vec<u8>,
    pub(crate) align: Option<u64>,
    pub(crate) addresses: Vec<(u32, DataAddress)>,
}

impl DataDescription {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            ..Self::default()
        }
    }

    pub(crate) fn write_function_addr(&mut self, offset: u32, function: FuncHandle) {
        self.addresses
            .push((offset, DataAddress::Function(function)));
    }

    pub(crate) fn write_data_addr(&mut self, offset: u32, data: DataHandle) {
        self.addresses.push((offset, DataAddress::Data(data)));
    }
}

/// A call instruction and its results.
#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub(crate) inst: Inst,
    pub(crate) results: Vec<Val>,
}

/// Why a function definition failed: its body's own error, or the code
/// generator's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum DefineError {
    Body(String),
    Backend(String),
}

/// Builds the body of one function.
pub(crate) type FunctionBody<'b> =
    Box<dyn FnOnce(&mut dyn FunctionBackend) -> Result<(), String> + 'b>;

/// Where the data object of [`FunctionBackend::set_line_base`] holds the
/// line.
pub(crate) const LINE_BASE_OFFSET: i32 = 8;

/// One object file of a development build.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DevObject {
    /// A hash of everything the object's bytes depend on.
    pub key: String,
    /// The object's bytes, or `None` when the caller holds the object of
    /// this key.
    pub bytes: Option<Vec<u8>>,
}

/// Declares and defines the functions and data of one object.
pub(crate) trait ModuleBackend {
    fn mark_machine(
        &mut self,
        function: FuncHandle,
        attrs: crate::machine_attributes::MachineAttributes,
    );
    fn set_module_asm(&mut self, fragments: &[String]);
    /// Gives a generated helper a fresh local name in this object.
    fn declare_private_entry(&mut self, signature: &Signature) -> Result<FuncHandle, String>;

    fn declare_function(
        &mut self,
        name: &str,
        linkage: Linkage,
        signature: &Signature,
    ) -> Result<FuncHandle, String>;

    fn declare_data(
        &mut self,
        name: &str,
        linkage: Linkage,
        writable: bool,
    ) -> Result<DataHandle, String>;

    /// Declares `name` as a symbol another object or a library defines,
    /// whatever its C signature. A call goes through its address with
    /// `call_indirect` and the signature the caller declares, so two
    /// declarations of one symbol never disagree here. A name the module
    /// already declares as a function keeps that declaration.
    fn declare_foreign_symbol(&mut self, name: &str) -> Result<FuncHandle, String>;

    fn define_data(&mut self, data: DataHandle, contents: DataDescription) -> Result<(), String>;
    /// Makes the object a debug build: unoptimized, with DWARF for the
    /// functions `describe_function` names.
    fn enable_debug_info(&mut self);
    /// Makes the object a development build: unoptimized, and written by
    /// [`Self::finish_dev`].
    fn enable_dev(&mut self);
    /// The symbol `function` is declared under.
    fn symbol(&self, function: FuncHandle) -> &str;
    /// Gives `function` a debugger's name and source position. Only a
    /// debug build reads it.
    fn describe_function(&mut self, function: FuncHandle, source: FunctionSource);

    /// Declares that `function`, an import, only reads memory, cannot unwind,
    /// and returns, so the code generator may merge calls when nothing between
    /// them can write memory.
    fn mark_read_only(&mut self, function: FuncHandle);

    /// Asks the code generator to inline `function`, a small local
    /// function, into every caller.
    fn mark_inline(&mut self, function: FuncHandle);

    /// Asks the code generator to keep `function`, a small local function
    /// that only cold ways call, out of line in every caller.
    fn mark_cold(&mut self, function: FuncHandle);

    /// Makes `function`, an export, a weak definition: another object's
    /// definition of the symbol replaces it at link time. Its body is
    /// compiled as written, so a byte loop stays a loop and never becomes
    /// a call of the C routine it defines.
    fn mark_weak_routine(&mut self, function: FuncHandle);

    /// Defines `function`, whose body `body` builds. A body that fails
    /// leaves the function undefined.
    fn define_function(
        &mut self,
        function: FuncHandle,
        signature: &Signature,
        body: FunctionBody<'_>,
    ) -> Result<(), DefineError>;

    /// The object file's bytes, as one object.
    fn finish(self: Box<Self>) -> Result<Vec<u8>, String>;

    /// The object files' bytes. A large module splits into several
    /// objects, which the code generator writes in parallel; a small one
    /// writes the one object `finish` would.
    fn finish_units(self: Box<Self>) -> Result<Vec<Vec<u8>>, String>;

    /// The object files of a development build, in a fixed order. Each has
    /// a key that covers everything its bytes depend on, with `compiler`
    /// standing for this compiler. An object whose key `held` accepts is
    /// not compiled and comes without bytes.
    fn finish_dev(
        self: Box<Self>,
        compiler: &str,
        held: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Vec<DevObject>, String>;

    #[cfg(test)]
    fn llvm_ir(self: Box<Self>) -> Result<String, String>;
}

/// An entry to blocks a backend copies: the pad that jumps into them, the
/// condition that picks the copy, and the values the copy also expects to
/// equal a constant each.
pub(crate) type VersionEntry = (Blk, Val, Vec<(Val, i64)>);

/// Builds one function body: blocks, variables, stack slots, and
/// instructions.
pub(crate) trait FunctionBackend {
    fn inline_asm(
        &mut self,
        asm: &crate::inline_asm::MachineAsm,
        operands: &[Val],
        results: &[ScalarType],
    ) -> Vec<Val>;
    /// The module the function belongs to, for declarations made while the
    /// body is built.
    fn module(&mut self) -> &mut dyn ModuleBackend;

    /// Names the data object whose word at [`LINE_BASE_OFFSET`] holds
    /// `line`, the source line of the function's `def`. A development build
    /// reads a source line from there, so lines added above a function
    /// change the data object and leave the function's code alone.
    fn set_line_base(&mut self, _data: DataHandle, _line: i64) {}
    /// The source line `line` as a word.
    fn source_line(&mut self, line: i64) -> Val {
        self.iconst(types::I64, line)
    }

    fn create_block(&mut self) -> Blk;
    /// How many blocks the function has, so the next block made is
    /// `Blk(block_count())`.
    fn block_count(&self) -> u32;
    /// Says that each loop the next `version_blocks` call copies, one
    /// that an entry of the call enters, runs at most `passes` times, so
    /// the optimizer is to unroll it that many times in the copy, which
    /// leaves no loop once it finds the count. It is a hint: a loop that
    /// runs more often keeps its meaning.
    fn unroll_next_copy(&mut self, passes: u32);
    /// Says that the loop `header` heads runs at most `passes` times each
    /// time it is entered, so the optimizer is to unroll it that many
    /// times, as [`Self::unroll_next_copy`] asks for a copy.
    fn unroll_loop(&mut self, header: Blk, passes: u32);
    /// Gives `blocks` a second copy that runs while a condition holds.
    ///
    /// Each `(pad, condition)` of `entries` is a block outside `blocks` that
    /// ends in a jump into them; it then jumps to the copy when
    /// `condition` is not zero, and each given value equals its
    /// constant, and to `blocks` otherwise. A pad whose jump an earlier
    /// call already turned into a branch among copies keeps that branch
    /// where the condition fails, and runs a copy of it among the new
    /// copies where it holds. Each value of `selects` is a
    /// `select` in `blocks` on that condition: the copy keeps its true value,
    /// or the constant given with it, and `blocks` its false one. Nothing is
    /// copied, and
    /// every select keeps its false value, when a block outside `blocks`
    /// uses a value defined in them, `entries` is empty, one of the blocks
    /// has several versions already, or the copy would grow the body past a
    /// few times its size; the result says whether the copy was made.
    fn version_blocks(
        &mut self,
        blocks: &[Blk],
        selects: &[(Val, Option<i64>)],
        entries: &[VersionEntry],
    ) -> bool;
    /// Ends the calls of `version_blocks` for one set of blocks. A later
    /// call for blocks that share some of them copies the copies made up
    /// to here along with them, so each version of a loop inside another,
    /// or across another, stays a version inside the other's copy.
    fn seal_versions(&mut self);
    fn switch_to_block(&mut self, block: Blk);
    /// Declares that every branch to `block` is built.
    fn seal_block(&mut self, block: Blk);
    fn seal_all_blocks(&mut self);
    /// Marks `block` as rarely run, so the code generator lays it out and
    /// predicts branches to it as cold.
    fn set_cold_block(&mut self, block: Blk);
    /// The source position of the instructions built from here on, for a
    /// debug build's line table.
    fn source_location(&self) -> Option<(u32, u32)>;
    fn set_source_location(&mut self, line: u32, column: u32);
    /// Shows `var` in a debugger as `variable`, in a debug build.
    fn describe_var(&mut self, var: Var, variable: DebugVariable);
    /// Shows the variables of `record`'s fields in a debugger as one
    /// record, in a debug build.
    fn describe_record(&mut self, record: DebugRecord);
    fn current_block(&self) -> Option<Blk>;
    fn block_params(&self, block: Blk) -> Vec<Val>;
    fn append_block_param(&mut self, block: Blk, ty: ScalarType) -> Val;
    fn append_block_params_for_function_params(&mut self, block: Blk);

    fn bind_array_parameter(&mut self, var: Var, index: usize);
    fn borrow_array_argument(&mut self, value: Val, address: Val) -> Val;
    fn var_addr(&mut self, var: Var) -> Val;
    fn declare_var(&mut self, var: Var, ty: ScalarType);
    fn def_var(&mut self, var: Var, value: Val);
    fn use_var(&mut self, var: Var) -> Val;

    /// A stack slot of `size` bytes aligned to `1 << align_shift`.
    fn create_sized_stack_slot(&mut self, size: u32, align_shift: u8) -> Slot;
    fn stack_addr(&mut self, ty: ScalarType, slot: Slot, offset: i32) -> Val;

    fn import_function(&mut self, function: FuncHandle) -> FuncRef;
    fn import_data(&mut self, data: DataHandle) -> DataRef;
    fn import_signature(&mut self, signature: Signature) -> SigRef;
    fn func_addr(&mut self, ty: ScalarType, function: FuncRef) -> Val;
    fn symbol_value(&mut self, ty: ScalarType, data: DataRef) -> Val;

    fn call(&mut self, callee: FuncRef, args: &[Val]) -> Call;
    /// The signature `callee` was declared with, for a call through its
    /// address.
    fn signature_of(&mut self, callee: FuncRef) -> SigRef;
    fn call_indirect(&mut self, signature: SigRef, callee: Val, args: &[Val]) -> Call;
    fn jump(&mut self, block: Blk, args: &[Val]);
    fn brif(
        &mut self,
        condition: Val,
        then_block: Blk,
        then_args: &[Val],
        else_block: Blk,
        else_args: &[Val],
    );
    fn return_(&mut self, values: &[Val]);
    fn trap(&mut self, code: TrapCode);

    fn value_type(&self, value: Val) -> ScalarType;
    /// The constant `value` holds when an `iconst` defines it.
    fn integer_constant(&self, value: Val) -> Option<i64>;
    /// Whether `inst` is in the current block and each call after it there
    /// calls one of `allowed`.
    fn only_calls_since(&self, inst: Inst, allowed: &[FuncRef]) -> bool;
    /// Whether `block` is the current block and each call in it so far
    /// calls one of `allowed`.
    fn only_calls_in(&self, block: Blk, allowed: &[FuncRef]) -> bool;
    /// From here on, runs `enter` with `descriptor` in a cold block before
    /// each call of a callee not in `free`, unless the variable `framed`
    /// is set, and then sets it: the function pushes its frame record only
    /// on the ways that call out.
    fn defer_frame(&mut self, framed: Var, descriptor: Val, enter: FuncRef, free: &[FuncRef]);
    /// After `defer_frame`: calls of `callee` need no record either.
    fn call_without_frame(&mut self, callee: FuncRef);
    /// After `defer_frame`: a push in a cold block calls `enter` instead,
    /// a callee with the same effect that stays out of line, so the many
    /// cold ways of a function share one copy of the push.
    fn defer_cold_frame(&mut self, enter: FuncRef);
    /// Whether a block the entry reaches without crossing a cold block,
    /// and that does not end in a trap, calls a callee not in `free`.
    #[cfg(test)]
    fn calls_when_warm(&self, free: &[FuncRef]) -> bool;
    /// As `calls_when_warm`, for a direct call of a callee `needs` picks,
    /// or any indirect call.
    fn calls_when_warm_where(&self, needs: &dyn Fn(FuncRef) -> bool) -> bool;
    /// Branches on `condition` to `then_block` or `else_block`, until
    /// `settle_frame`, which makes the branch a jump to `then_block`.
    fn frame_branch(&mut self, condition: Val, then_block: Blk, else_block: Blk);
    /// Pushes the deferred frame record as any function does after all:
    /// each `frame_branch`, and each test before a call, takes its `then`
    /// block.
    fn settle_frame(&mut self);
    /// Notes that `block` has every predecessor it will get, though it is
    /// not sealed, for `holds_since`.
    fn note_complete(&mut self, block: Blk);
    /// Whether what the branch ending `check` tested of the box `then` still
    /// holds for the box `now` in the current block: `check` dominates the
    /// current block and lies on no loop, each call on a way from its edge
    /// to `taken` to here calls one of `allowed`, and `now` is `then` or
    /// reads the variable that held `then`, which nothing on the way sets.
    fn holds_since(&self, check: Blk, taken: Blk, then: Val, now: Val, allowed: &[FuncRef])
        -> bool;
    /// Turns the call `inst` into a call of `callee`, keeping its results.
    fn replace_with_call(&mut self, inst: Inst, callee: FuncRef, args: &[Val]);
    /// Removes `inst`, which defines no value anything uses.
    fn replace_with_nop(&mut self, inst: Inst);
    /// Turns `inst` into a copy of `value` that keeps its one result.
    fn replace_with_copy(&mut self, inst: Inst, value: Val);
    /// Checks the function, with its text in the error.
    fn verify(&self) -> Result<(), String>;
    /// The number of instructions built so far.
    #[cfg(test)]
    fn instruction_count(&self) -> usize;

    fn iconst(&mut self, ty: ScalarType, value: i64) -> Val;
    fn f64const(&mut self, value: f64) -> Val;
    fn integer_bits(
        &mut self,
        method: aura_core::integer_bits::BitMethod,
        kind: aura_core::integer::IntegerKind,
        value: Val,
        count: Val,
    ) -> Val;
    fn iadd(&mut self, left: Val, right: Val) -> Val;
    /// The address `offset` bytes past the address `base`: the same word
    /// as `iadd`, which a load or a store through it reaches as an offset
    /// from `base`, so loop analyses see an element's address advance
    /// with its index.
    fn element_address(&mut self, base: Val, offset: Val) -> Val;
    fn iadd_imm(&mut self, value: Val, imm: i64) -> Val;
    fn isub(&mut self, left: Val, right: Val) -> Val;
    fn imul(&mut self, left: Val, right: Val) -> Val;
    /// The high word of the full signed product of two 64-bit integers.
    fn smul_high(&mut self, left: Val, right: Val) -> Val;
    fn imul_imm(&mut self, value: Val, imm: i64) -> Val;
    fn ineg(&mut self, value: Val) -> Val;
    fn sdiv(&mut self, left: Val, right: Val) -> Val;
    fn udiv(&mut self, left: Val, right: Val) -> Val;
    fn srem(&mut self, left: Val, right: Val) -> Val;
    fn urem(&mut self, left: Val, right: Val) -> Val;
    fn band(&mut self, left: Val, right: Val) -> Val;
    fn band_imm(&mut self, value: Val, imm: i64) -> Val;
    fn bor(&mut self, left: Val, right: Val) -> Val;
    fn bxor(&mut self, left: Val, right: Val) -> Val;
    fn bxor_imm(&mut self, value: Val, imm: i64) -> Val;
    /// `value` shifted left, logically right, or arithmetically right by
    /// `count`, which must be below the width of `value`'s type.
    fn ishl(&mut self, value: Val, count: Val) -> Val;
    fn ushr(&mut self, value: Val, count: Val) -> Val;
    fn sshr(&mut self, value: Val, count: Val) -> Val;
    fn icmp(&mut self, cond: IntCC, left: Val, right: Val) -> Val;
    fn icmp_imm(&mut self, cond: IntCC, value: Val, imm: i64) -> Val;
    fn select(&mut self, condition: Val, if_true: Val, if_false: Val) -> Val;
    fn uextend(&mut self, ty: ScalarType, value: Val) -> Val;
    fn ireduce(&mut self, ty: ScalarType, value: Val) -> Val;
    fn bitcast(&mut self, ty: ScalarType, value: Val) -> Val;
    /// The sum, difference, or product of two integers, with a flag set
    /// when the operation overflows.
    fn sadd_overflow(&mut self, left: Val, right: Val) -> (Val, Val);
    fn uadd_overflow(&mut self, left: Val, right: Val) -> (Val, Val);
    fn ssub_overflow(&mut self, left: Val, right: Val) -> (Val, Val);
    fn usub_overflow(&mut self, left: Val, right: Val) -> (Val, Val);
    fn smul_overflow(&mut self, left: Val, right: Val) -> (Val, Val);
    fn umul_overflow(&mut self, left: Val, right: Val) -> (Val, Val);

    /// One access of the `mem` module. `operands` are 64-bit words: the
    /// address, then the access's values. `width` is the integer type the
    /// access reads or writes. The result, when the access has one, is that
    /// integer zero-extended to a word.
    fn memory_access(
        &mut self,
        access: MemoryAccess,
        width: ScalarType,
        operands: &[Val],
    ) -> Option<Val>;

    fn load(&mut self, ty: ScalarType, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn uload8(&mut self, ty: ScalarType, flags: MemFlags, address: Val, offset: i32) -> Val;
    /// A narrow integer load, sign- or zero-extended to 64 bits.
    fn sload8(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn uload16(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn sload16(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn uload32(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn sload32(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val;
    fn store(&mut self, flags: MemFlags, value: Val, address: Val, offset: i32);

    fn fadd(&mut self, left: Val, right: Val) -> Val;
    fn fsub(&mut self, left: Val, right: Val) -> Val;
    fn fmul(&mut self, left: Val, right: Val) -> Val;
    fn fdiv(&mut self, left: Val, right: Val) -> Val;
    fn fneg(&mut self, value: Val) -> Val;
    /// The correctly rounded square root, NaN for a negative value.
    fn fsqrt(&mut self, value: Val) -> Val;
    fn fcmp(&mut self, cond: FloatCC, left: Val, right: Val) -> Val;
    fn fpromote(&mut self, ty: ScalarType, value: Val) -> Val;
    fn fdemote(&mut self, ty: ScalarType, value: Val) -> Val;
    fn fcvt_from_uint(&mut self, ty: ScalarType, value: Val) -> Val;
    fn fcvt_from_sint(&mut self, ty: ScalarType, value: Val) -> Val;
    /// A float truncated toward zero to a signed or unsigned integer of
    /// type `ty`. The truncated value must fit the type.
    fn fcvt_to_sint(&mut self, ty: ScalarType, value: Val) -> Val;
    fn fcvt_to_uint(&mut self, ty: ScalarType, value: Val) -> Val;
}
