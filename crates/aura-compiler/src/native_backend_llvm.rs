//! The LLVM implementation of the native backend interface.
//!
//! A function body is recorded as the emitter builds it, in a small
//! instruction list of this file's own, so the emitter's inspections and
//! rewrites see the same instructions they built. `finish` then lowers the
//! whole object to LLVM IR in one context, runs LLVM's `O3` pipeline, and
//! writes the object. `finish_units` splits a large object into codegen
//! units first, and threads lower, optimize, and write one unit each, as
//! `native_backend_llvm_units.rs` describes.
//!
//! Lowering keeps every value a 64-bit integer, as the emitter does:
//! loads and stores turn the address into a pointer, and addresses turn
//! back into integers. Blocks become basic blocks, block parameters become
//! phis, and variables and stack slots become allocas in an entry block
//! that `mem2reg` and SROA clean up. A function in the private Aura
//! convention returns many values as one struct, which every Aura caller and
//! callee in the object shares; the C convention uses the C ABI.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::basic_block::BasicBlock;
use inkwell::builder::{Builder, BuilderError};
use inkwell::context::Context;
use inkwell::debug_info::{
    AsDIScope, DICompileUnit, DIFile, DIFlags, DIFlagsConstants, DILocalVariable, DILocation,
    DIScope, DISubprogram, DIType, DWARFEmissionKind, DWARFSourceLanguage, DebugInfoBuilder,
};
use inkwell::intrinsics::Intrinsic;
use inkwell::module::{FlagBehavior, Linkage as LlvmLinkage, Module};
use inkwell::passes::PassBuilderOptions;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine,
    TargetMachineOptions, TargetTriple,
};
use inkwell::types::{
    AnyType, BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType, IntType,
};
use inkwell::values::{
    AsValueRef, BasicMetadataValueEnum, BasicValue, BasicValueEnum, FunctionValue, GlobalValue,
    InstructionValue, IntValue, PhiValue, PointerValue,
};
use inkwell::{
    AddressSpace, AtomicOrdering, AtomicRMWBinOp, FloatPredicate, GlobalVisibility, IntPredicate,
    OptimizationLevel,
};

#[path = "native_backend_llvm_machine.rs"]
mod machine_attributes;

use units::{Partition, Placement};

use super::{
    AliasClass, Blk, Call, CallConv, DataAddress, DataDescription, DataHandle, DataRef,
    DebugEncoding, DebugRecord, DebugVariable, DefineError, Extension, FloatCC, FuncHandle,
    FuncRef, FunctionBackend, FunctionBody, FunctionSource, Indirect, Inst, IntCC, Linkage,
    MemFlags, MemoryAccess, ModuleBackend, ScalarType, SigRef, Signature, Slot, TrapCode, Val, Var,
};

/// The pass pipeline every object runs. Step 9c measured `O1`, `O2`, and
/// `O3`: `O3` alone sped up a benchmark, by unswitching a list loop on its
/// layout check, and it costs under 1% more compile work than `O2`.
const PASS_PIPELINE: &str = "default<O3>";

/// The pass that inlines the functions marked `alwaysinline`, which runs
/// on its own before [`PASS_PIPELINE`].
const INLINE_PIPELINE: &str = "always-inline";

/// The LLVM `uwtable` kind for asynchronous unwind tables. Task failures
/// unwind through generated frames, so every function needs one.
const UWTABLE_ASYNC: u64 = 2;

/// How a function whose frame is larger than a page touches the stack
/// before it uses it: one page at a time, inline, as rustc asks for. A task
/// stack has a single guard page below it, and a frame that moved the stack
/// pointer past that page in one step could write into whatever lies below
/// the stack instead of faulting.
const PROBE_STACK: (&str, &str) = ("probe-stack", "inline-asm");

/// The LLVM `memory` attribute value that allows reading any memory location
/// (`MemoryEffectsBase::readOnly()`: `ModRefInfo::Ref` for all six
/// `IRMemLocation` slots in LLVM 22).
const MEMORY_READ: u64 = 0x555;

/// The `branch_weights` of a branch to a cold block, against the other
/// edge, as Clang weighs `__builtin_expect`.
const COLD_BRANCH_WEIGHTS: (u64, u64) = (1, 2000);

/// The `branch_weights` of the branch into a loop's versioned copy against
/// the loop as written. The register allocator keeps the values of the
/// likelier loop in registers when the two share them.
const VERSIONED_LOOP_WEIGHTS: (u64, u64) = (2000, 1);

/// The stack of a thread that writes one unit, as large as a main
/// thread's.
const UNIT_THREAD_STACK: usize = 8 << 20;

/// What an object is built for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ObjectMode {
    /// Runs the pass pipeline.
    Release,
    /// Written without the pass pipeline and with DWARF for the functions
    /// that have a source.
    Debug,
    /// Written without the pass pipeline, in units an edit leaves alone
    /// (see `native_backend_llvm_dev.rs`).
    Dev,
}

/// One object built with LLVM for the host.
pub(super) struct LlvmModule {
    module_asm: String,
    functions: Vec<FunctionDecl>,
    data: Vec<DataDecl>,
    names: HashMap<String, Symbol>,
    mode: ObjectMode,
    /// The machine of a freestanding object. A host object has none.
    freestanding: Option<super::FreestandingTarget>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Symbol {
    Function(u32),
    Data(u32),
}

struct FunctionDecl {
    name: String,
    linkage: Linkage,
    signature: Signature,
    body: Option<FunctionIr>,
    read_only: bool,
    inline: bool,
    cold: bool,
    weak_routine: bool,
    machine: Option<Box<crate::machine_attributes::MachineAttributes>>,
    source: Option<FunctionSource>,
}

struct DataDecl {
    name: String,
    linkage: Linkage,
    writable: bool,
    contents: Option<DataDescription>,
}

impl LlvmModule {
    pub(super) fn for_host() -> Result<Self, String> {
        // Fail at selection, not at the end of a build, when the host has no
        // LLVM target.
        host_target_machine()?;
        Ok(Self {
            module_asm: String::new(),
            functions: Vec::new(),
            data: Vec::new(),
            names: HashMap::new(),
            mode: ObjectMode::Release,
            freestanding: None,
        })
    }

    pub(super) fn for_freestanding(target: super::FreestandingTarget) -> Result<Self, String> {
        freestanding_target_machine(target)?;
        Ok(Self {
            module_asm: String::new(),
            functions: Vec::new(),
            data: Vec::new(),
            names: HashMap::new(),
            mode: ObjectMode::Release,
            freestanding: Some(target),
        })
    }
}

impl LlvmModule {
    /// The object as one verified LLVM module, before any pass runs.
    #[cfg(test)]
    fn lower<'ctx>(
        &self,
        context: &'ctx Context,
        machine: &TargetMachine,
    ) -> Result<Module<'ctx>, String> {
        self.lower_unit(context, machine, &Partition::whole(self), 0)
    }

    /// One unit of `partition` as a verified LLVM module, before any pass
    /// runs.
    fn lower_unit<'ctx>(
        &self,
        context: &'ctx Context,
        machine: &TargetMachine,
        partition: &Partition,
        unit: usize,
    ) -> Result<Module<'ctx>, String> {
        let name = match partition.units() {
            1 => "aura_direct".to_string(),
            _ => format!("aura_direct.{unit}"),
        };
        let module = context.create_module(&name);
        if unit == 0 && !self.module_asm.is_empty() {
            module.set_inline_assembly(&self.module_asm);
        }
        module.set_source_file_name(&name);
        module.set_triple(&machine.get_triple());
        module.set_data_layout(&machine.get_target_data().get_data_layout());
        let debug =
            (self.mode == ObjectMode::Debug).then(|| DebugInfo::new(context, &module, self));
        let lowerer = ObjectLowerer::new(context, &module, self, partition, unit, debug)?;
        lowerer.lower_bodies(self)?;
        if self.freestanding.is_some() {
            machine_attributes::apply(&lowerer, self)?;
        }
        if module
            .get_function(crate::native_codegen::wide_numbers::SYMBOL)
            .is_some()
        {
            link_wide_integer_helpers(context, &module)?;
        }
        if let Some(debug) = &lowerer.debug {
            debug.builder.finalize();
        }
        if let Err(error) = module.verify() {
            return Err(format!("LLVM rejected the generated module: {error}"));
        }
        Ok(module)
    }
}

/// The more visible of two linkages, which a repeated declaration keeps.
fn merge_linkage(previous: Linkage, declared: Linkage) -> Linkage {
    fn rank(linkage: Linkage) -> u8 {
        match linkage {
            Linkage::Import => 0,
            Linkage::Local => 1,
            Linkage::Export => 2,
        }
    }
    if rank(declared) > rank(previous) {
        declared
    } else {
        previous
    }
}

impl ModuleBackend for LlvmModule {
    fn mark_machine(
        &mut self,
        id: FuncHandle,
        attrs: crate::machine_attributes::MachineAttributes,
    ) {
        self.functions[id.0 as usize].machine = Some(Box::new(attrs));
    }
    fn set_module_asm(&mut self, fragments: &[String]) {
        self.module_asm = fragments.join("\n");
    }

    fn declare_private_entry(&mut self, signature: &Signature) -> Result<FuncHandle, String> {
        let mut index = self.functions.len();
        loop {
            let name = format!(".aura_private_{index}");
            if !self.names.contains_key(&name) {
                return self.declare_function(&name, Linkage::Local, signature);
            }
            index += 1;
        }
    }

    fn declare_function(
        &mut self,
        name: &str,
        linkage: Linkage,
        signature: &Signature,
    ) -> Result<FuncHandle, String> {
        match self.names.get(name) {
            Some(Symbol::Function(id)) => {
                let decl = &mut self.functions[*id as usize];
                if decl.signature != *signature {
                    return Err(format!(
                        "Function {name} signature {signature:?} is incompatible with previous declaration {:?}",
                        decl.signature
                    ));
                }
                decl.linkage = merge_linkage(decl.linkage, linkage);
                Ok(FuncHandle(*id))
            }
            Some(Symbol::Data(_)) => Err(format!("Incompatible declaration of identifier: {name}")),
            None => {
                let id = self.functions.len() as u32;
                self.functions.push(FunctionDecl {
                    name: name.to_string(),
                    linkage,
                    signature: signature.clone(),
                    body: None,
                    read_only: false,
                    inline: false,
                    cold: false,
                    weak_routine: false,
                    machine: None,
                    source: None,
                });
                self.names.insert(name.to_string(), Symbol::Function(id));
                Ok(FuncHandle(id))
            }
        }
    }

    fn declare_foreign_symbol(&mut self, name: &str) -> Result<FuncHandle, String> {
        match self.names.get(name) {
            Some(Symbol::Function(id)) => Ok(FuncHandle(*id)),
            Some(Symbol::Data(_)) => Err(format!("Incompatible declaration of identifier: {name}")),
            None => self.declare_function(name, Linkage::Import, &Signature::new(CallConv::C)),
        }
    }

    fn declare_data(
        &mut self,
        name: &str,
        linkage: Linkage,
        writable: bool,
    ) -> Result<DataHandle, String> {
        match self.names.get(name) {
            Some(Symbol::Data(id)) => {
                let decl = &mut self.data[*id as usize];
                if decl.writable != writable {
                    return Err(format!("Incompatible declaration of identifier: {name}"));
                }
                decl.linkage = merge_linkage(decl.linkage, linkage);
                Ok(DataHandle(*id))
            }
            Some(Symbol::Function(_)) => {
                Err(format!("Incompatible declaration of identifier: {name}"))
            }
            None => {
                let id = self.data.len() as u32;
                self.data.push(DataDecl {
                    name: name.to_string(),
                    linkage,
                    writable,
                    contents: None,
                });
                self.names.insert(name.to_string(), Symbol::Data(id));
                Ok(DataHandle(id))
            }
        }
    }

    fn define_data(&mut self, data: DataHandle, contents: DataDescription) -> Result<(), String> {
        let decl = &mut self.data[data.0 as usize];
        if decl.linkage == Linkage::Import {
            return Err(format!(
                "Invalid to define identifier declared as an import: {}",
                decl.name
            ));
        }
        if decl.contents.is_some() {
            return Err(format!("Duplicate definition of identifier: {}", decl.name));
        }
        decl.contents = Some(contents);
        Ok(())
    }

    fn mark_read_only(&mut self, function: FuncHandle) {
        self.functions[function.0 as usize].read_only = true;
    }

    fn mark_inline(&mut self, function: FuncHandle) {
        self.functions[function.0 as usize].inline = true;
    }

    fn mark_cold(&mut self, function: FuncHandle) {
        self.functions[function.0 as usize].cold = true;
    }

    fn mark_weak_routine(&mut self, function: FuncHandle) {
        self.functions[function.0 as usize].weak_routine = true;
    }

    fn enable_debug_info(&mut self) {
        self.mode = ObjectMode::Debug;
    }

    fn enable_dev(&mut self) {
        self.mode = ObjectMode::Dev;
    }

    fn symbol(&self, function: FuncHandle) -> &str {
        &self.functions[function.0 as usize].name
    }

    fn describe_function(&mut self, function: FuncHandle, source: FunctionSource) {
        self.functions[function.0 as usize].source = Some(source);
    }

    fn define_function(
        &mut self,
        function: FuncHandle,
        signature: &Signature,
        body: FunctionBody<'_>,
    ) -> Result<(), DefineError> {
        let mut builder = LlvmFunction {
            module: self,
            ir: FunctionIr::new(signature.clone()),
            deferred_frame: None,
            cold_frame_enter: None,
            frame_branches: Vec::new(),
            line_base: None,
        };
        // The body's own error comes first. The definition is checked only
        // once the body is built.
        if let Err(error) = body(&mut builder) {
            return Err(DefineError::Body(error));
        }
        let mut ir = builder.ir;
        // A debug build keeps one body, as written.
        if self.optimizes() {
            let recursive = ir.calls(function);
            let functions = &self.functions;
            ir.continue_slow_paths(recursive, &|callee| {
                functions[callee.0 as usize].linkage == Linkage::Import
            });
        }
        let decl = &self.functions[function.0 as usize];
        if decl.linkage == Linkage::Import {
            return Err(DefineError::Backend(format!(
                "Invalid to define identifier declared as an import: {}",
                decl.name
            )));
        }
        if decl.body.is_some() {
            return Err(DefineError::Backend(format!(
                "Duplicate definition of identifier: {}",
                decl.name
            )));
        }
        if decl.signature != *signature {
            return Err(DefineError::Backend(format!(
                "Function {} signature {signature:?} is incompatible with previous declaration {:?}",
                decl.name, decl.signature
            )));
        }
        self.functions[function.0 as usize].body = Some(ir);
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<Vec<u8>, String> {
        self.inline_calls_copied_with_their_loops();
        self.limit_marked_inlining();
        self.unit_object(
            &self.target_machine()?,
            &Partition::whole(&self),
            0,
            self.optimizes(),
        )
    }

    fn finish_units(self: Box<Self>) -> Result<Vec<Vec<u8>>, String> {
        // A debug build is one unit: it runs no passes, so it gains little
        // from threads, and one compile unit keeps its DWARF whole.
        if self.mode == ObjectMode::Debug {
            return self.finish().map(|object| vec![object]);
        }
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let mut module = self;
        module.inline_calls_copied_with_their_loops();
        module.limit_marked_inlining();
        module.unit_objects(&Partition::split(&module), threads)
    }

    fn finish_dev(
        self: Box<Self>,
        compiler: &str,
        held: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<Vec<super::DevObject>, String> {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        self.dev_objects(compiler, held, threads)
    }

    #[cfg(test)]
    fn llvm_ir(self: Box<Self>) -> Result<String, String> {
        let machine = self.target_machine()?;
        let context = Context::create();
        let lowered = self.lower(&context, &machine)?;
        Ok(lowered.print_to_string().to_string())
    }
}

/// A function of more recorded instructions is never marked for inlining
/// because its calls were copied. A method of a few statements that
/// checks each list access and each overflow records over a thousand,
/// most of them in slow ways LLVM moves out of the loop's warm path.
const COPIED_CALL_INLINE_WEIGHT: usize = 2_048;

impl LlvmModule {
    /// Marks for inlining each local function that one call reaches, when
    /// `version_blocks` copied that call with its loop, and each one whose
    /// every call `version_blocks` copied so.
    ///
    /// LLVM inlines a local function with one call whatever its size. A
    /// loop that reads a list view once has two copies, so the function it
    /// calls has two calls and LLVM weighs each against its size. The
    /// copies stand for one call in the source, and this keeps the
    /// function inlined in both. A function called only from such loops,
    /// as a method that updates a few fields for the loop of each side of
    /// an order book, is inlined into each of them too: the call, its
    /// saved registers, and the checks of the receiver it repeats cost the
    /// loop more than the copy of the function's warm path, and its slow
    /// ways stay out of the way.
    ///
    /// Only calls in functions the program can reach count: the emitter
    /// declares a thunk for every function, and LLVM drops the ones
    /// nothing names before it inlines. A function whose address a
    /// function or data object takes is left alone. A debug build runs no
    /// passes and keeps every function.
    fn inline_calls_copied_with_their_loops(&mut self) {
        if !self.optimizes() {
            return;
        }
        let count = self.functions.len();
        let mut reached = vec![false; count];
        let mut address_taken = vec![false; count];
        let mut pending = Vec::new();
        for (index, decl) in self.functions.iter().enumerate() {
            if decl.linkage != Linkage::Local {
                reached[index] = true;
                pending.push(index);
            }
        }
        // Every data object counts as reached: none is large enough to be
        // worth following.
        for decl in &self.data {
            let addresses = decl
                .contents
                .iter()
                .flat_map(|contents| &contents.addresses);
            for (_, address) in addresses {
                if let DataAddress::Function(function) = address {
                    let index = function.0 as usize;
                    address_taken[index] = true;
                    if !std::mem::replace(&mut reached[index], true) {
                        pending.push(index);
                    }
                }
            }
        }
        let mut calls = vec![0_usize; count];
        let mut copies = vec![0_usize; count];
        let mut calls_itself = vec![false; count];
        while let Some(caller) = pending.pop() {
            let Some(body) = &self.functions[caller].body else {
                continue;
            };
            let callee_of = |callee: &FuncRef| body.func_refs[callee.0 as usize].0 as usize;
            let mut names = Vec::new();
            // A call of the copy `continue_slow_paths` made stands for its
            // call in the first body.
            let built = body.insts.len() - body.slow_copy_insts;
            for inst in &body.insts[..built] {
                match &inst.op {
                    Op::Call(callee, _) => {
                        let callee = callee_of(callee);
                        calls[callee] += 1;
                        calls_itself[callee] |= callee == caller;
                        names.push(callee);
                    }
                    Op::FuncAddr(callee) => {
                        let callee = callee_of(callee);
                        address_taken[callee] = true;
                        names.push(callee);
                    }
                    _ => {}
                }
            }
            for callee in &body.copied_calls {
                copies[callee_of(callee)] += 1;
            }
            for callee in names {
                if !std::mem::replace(&mut reached[callee], true) {
                    pending.push(callee);
                }
            }
        }
        for (index, decl) in self.functions.iter_mut().enumerate() {
            let small = decl
                .body
                .as_ref()
                .is_some_and(|body| body.weight() <= COPIED_CALL_INLINE_WEIGHT);
            // A cold function stays out of line, and LLVM refuses a
            // function marked both `noinline` and `alwaysinline`.
            if decl.linkage == Linkage::Local
                && small
                && !decl.cold
                && copies[index] > 0
                && (calls[index] == copies[index] + 1 || calls[index] == 2 * copies[index])
                && !address_taken[index]
                && !calls_itself[index]
            {
                decl.inline = true;
            }
        }
    }
}

/// The most instructions a function marked for inlining may bring into its
/// caller, with those of the marked functions it calls. The largest in the
/// benchmark programs brings 9,400.
const INLINED_WEIGHT: usize = 16_384;

impl LlvmModule {
    /// Takes the mark for inlining off each function that would bring more
    /// than [`INLINED_WEIGHT`] instructions along.
    ///
    /// LLVM inlines a marked function at every call, whatever its size.
    /// Marked functions that call each other in loops multiply: five short
    /// methods, each called in the loop of the next, grew a `main` to two
    /// million instructions, and its build did not end. LLVM still weighs a
    /// function without the mark at each of its calls.
    fn limit_marked_inlining(&mut self) {
        let count = self.functions.len();
        // The marked functions each body calls, once for each call.
        let marked_calls = self
            .functions
            .iter()
            .map(|decl| {
                let Some(body) = &decl.body else {
                    return Vec::new();
                };
                body.insts
                    .iter()
                    .filter_map(|inst| match &inst.op {
                        Op::Call(callee, _) => Some(body.func_refs[callee.0 as usize].0 as usize),
                        _ => None,
                    })
                    .filter(|callee| self.functions[*callee].inline)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        // What a call of each function brings, once its callees are known.
        let mut brings = vec![None::<usize>; count];
        let mut entered = vec![false; count];
        for root in 0..count {
            let mut work = vec![root];
            while let Some(index) = work.last().copied() {
                if brings[index].is_some() {
                    work.pop();
                    continue;
                }
                if !std::mem::replace(&mut entered[index], true) {
                    // A callee entered before is done, or calls this one.
                    work.extend(
                        marked_calls[index]
                            .iter()
                            .filter(|callee| !entered[**callee]),
                    );
                    continue;
                }
                let own = self.functions[index]
                    .body
                    .as_ref()
                    .map_or(0, |body| body.insts.len());
                let weight = marked_calls[index]
                    .iter()
                    .filter(|callee| self.functions[**callee].inline)
                    .filter_map(|callee| brings[*callee])
                    .fold(own, usize::saturating_add);
                if weight > INLINED_WEIGHT {
                    self.functions[index].inline = false;
                }
                brings[index] = Some(weight);
                work.pop();
            }
        }
    }
}

impl LlvmModule {
    /// The host machine the object is written for. A debug build's machine
    /// optimizes nothing, so every variable keeps its stack slot.
    fn target_machine(&self) -> Result<TargetMachine, String> {
        if let Some(target) = self.freestanding {
            return freestanding_target_machine(target);
        }
        match self.mode {
            ObjectMode::Release => host_target_machine(),
            ObjectMode::Debug | ObjectMode::Dev => host_target_machine_at(OptimizationLevel::None),
        }
    }

    /// Whether the object runs LLVM's pass pipeline.
    fn optimizes(&self) -> bool {
        super::optimizes() && self.mode == ObjectMode::Release
    }

    /// The object for `machine`: lowered, optimized, and written.
    #[cfg(test)]
    fn object_for(&self, machine: &TargetMachine) -> Result<Vec<u8>, String> {
        self.unit_object(machine, &Partition::whole(self), 0, super::optimizes())
    }

    /// The objects of every unit of `partition`, in unit order, written
    /// by up to `threads` threads. Threads take the units largest first,
    /// and each writes its unit in its own LLVM context, so the bytes do
    /// not depend on which thread wrote them or how many ran.
    fn unit_objects(&self, partition: &Partition, threads: usize) -> Result<Vec<Vec<u8>>, String> {
        // The optimizer setting is this thread's, as a test sets it.
        let optimize = super::optimizes();
        let order = partition.units_by_weight();
        let next = AtomicUsize::new(0);
        let objects = (0..partition.units())
            .map(|_| OnceLock::new())
            .collect::<Vec<OnceLock<Result<Vec<u8>, String>>>>();
        let work = || {
            while let Some(&unit) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                let object = host_target_machine()
                    .and_then(|machine| self.unit_object(&machine, partition, unit, optimize));
                let _ = objects[unit].set(object);
            }
        };
        std::thread::scope(|scope| {
            // This thread works too, so the units are written even when no
            // other thread starts.
            for _ in 1..threads.min(partition.units()) {
                let _ = std::thread::Builder::new()
                    .name("aura-llvm-unit".to_string())
                    .stack_size(UNIT_THREAD_STACK)
                    .spawn_scoped(scope, work);
            }
            work();
        });
        objects
            .into_iter()
            .map(|object| object.into_inner().expect("every unit is written"))
            .collect()
    }

    /// One unit's object for `machine`: lowered, optimized unless
    /// `optimize` is off, and written.
    fn unit_object(
        &self,
        machine: &TargetMachine,
        partition: &Partition,
        unit: usize,
        optimize: bool,
    ) -> Result<Vec<u8>, String> {
        let context = Context::create();
        let module = self.lower_unit(&context, machine, partition, unit)?;
        if optimize {
            if let Err(error) = run_object_passes(
                &module,
                machine,
                &self.frame_stack_takers(),
                self.freestanding.is_none(),
            ) {
                return Err(format!("LLVM failed to optimize the module: {error}"));
            }
        }
        if optimize
            && self.freestanding.is_none()
            && machine
                .get_triple()
                .as_str()
                .to_bytes()
                .starts_with(b"x86_64-")
        {
            selections::mark(&module);
        }
        if self.freestanding == Some(super::FreestandingTarget::X86_64Kernel) {
            x86_kernel::disable_red_zone(&context, &module);
        }
        place_functions_in_own_sections(&module, &machine.get_triple());
        if let Some(prefix) = std::env::var_os("AURA_DUMP_LLVM_IR") {
            dump_unit_ir(&module, prefix, unit)?;
        }
        if self.freestanding.is_some() {
            return inline_asm::write_object(machine, &module);
        }
        match machine.write_to_memory_buffer(&module, FileType::Object) {
            Ok(buffer) => Ok(buffer.as_slice().to_vec()),
            Err(error) => Err(format!("LLVM failed to write the object: {error}")),
        }
    }
}

/// How many versions of one block `version_blocks` may leave. Three nested
/// loops would leave eight of the innermost body, which take LLVM most of
/// the build and make no program measurably faster.
const MAX_VERSIONS: usize = 4;

/// Runs the passes of an optimized object on `module`. The inline retain
/// and release are inlined first, so the pass that shares one read of the
/// task's frame stack sees the reads they make (see
/// [`frame_stacks::share_frame_stacks`]), and LLVM's passes then start
/// from the shared reads, which [`frame_args::pass_frame_stacks`] has made
/// arguments where a caller holds the address. A hosted object also gets
/// its `simd` lane values as vectors (see [`lanes`]); a freestanding one
/// may run where vector registers are not set up.
fn run_object_passes(
    module: &Module<'_>,
    machine: &TargetMachine,
    frame_stack_takers: &HashSet<String>,
    hosted: bool,
) -> Result<(), inkwell::support::LLVMString> {
    let lanes = hosted && lanes::join_results(module, machine)?;
    module.run_passes(INLINE_PIPELINE, machine, PassBuilderOptions::create())?;
    frame_stacks::share_frame_stacks(module);
    frame_args::pass_frame_stacks(module, frame_stack_takers);
    if lanes {
        lanes::join_phis(module, machine)?;
    }
    module.run_passes(PASS_PIPELINE, machine, PassBuilderOptions::create())
}

/// Gives every defined function its own section, so the linker drops the
/// ones nothing calls: a named ELF section for `--gc-sections`, a COMDAT
/// group in a COFF object for `/OPT:REF`. It runs after the passes, so it also covers any function they
/// create. Mach-O needs nothing: LLVM marks its objects
/// `MH_SUBSECTIONS_VIA_SYMBOLS`, and `-dead_strip` works per symbol.
fn place_functions_in_own_sections(module: &Module<'_>, triple: &TargetTriple) {
    let triple = triple.as_str().to_string_lossy();
    if triple.contains("apple") {
        return;
    }
    let coff = triple.contains("windows");
    let mut function = module.get_first_function();
    while let Some(current) = function {
        if current.get_section().is_some() {
            function = current.get_next_function();
            continue;
        }
        if current.count_basic_blocks() > 0 {
            if coff {
                set_own_comdat(module, current);
            } else {
                let section = format!(".text.{}", current.get_name().to_string_lossy());
                set_section(current, &section);
            }
        }
        function = current.get_next_function();
    }
}

/// Puts `function` in a COMDAT group of its own, which a COFF object writes
/// as a separate `.text` section that `/OPT:REF` can drop. The group is
/// never merged with another: each function is defined once.
fn set_own_comdat(module: &Module<'_>, function: FunctionValue<'_>) {
    use inkwell::llvm_sys::comdat::{
        LLVMComdatSelectionKind, LLVMGetOrInsertComdat, LLVMSetComdat, LLVMSetComdatSelectionKind,
    };

    // SAFETY: `module` and `function` are live values this thread owns, and
    // LLVM copies the name before the call returns.
    unsafe {
        let comdat = LLVMGetOrInsertComdat(module.as_mut_ptr(), function.get_name().as_ptr());
        LLVMSetComdatSelectionKind(
            comdat,
            LLVMComdatSelectionKind::LLVMNoDuplicatesComdatSelectionKind,
        );
        LLVMSetComdat(function.as_value_ref(), comdat);
    }
}

/// Names `function`'s section exactly. inkwell's `set_section` prefixes a
/// comma on a macOS host, for Mach-O's `segment,section` form, which turns
/// an ELF name into `,.text.<symbol>` when a macOS host writes ELF.
fn set_section(function: FunctionValue<'_>, section: &str) {
    let name = std::ffi::CString::new(section).expect("symbol names hold no NUL byte");
    // SAFETY: `function` is a live value of a module this thread owns, and
    // LLVM copies the name before the call returns.
    unsafe { inkwell::llvm_sys::core::LLVMSetSection(function.as_value_ref(), name.as_ptr()) }
}

/// The LLVM triple of the host. On macOS it names the deployment target
/// rustc builds the runtime for, so the linker sees one minimum version.
fn host_triple() -> TargetTriple {
    triple_for(super::hosted_target())
}

/// The LLVM triple of `target`, or of the build machine for `None`.
fn triple_for(target: Option<super::HostedTarget>) -> TargetTriple {
    if let Some(target) = target {
        return TargetTriple::create(target.name());
    }
    match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => TargetTriple::create("x86_64-unknown-linux-gnu"),
        ("aarch64", "linux") => TargetTriple::create("aarch64-unknown-linux-gnu"),
        ("aarch64", "macos") => TargetTriple::create("arm64-apple-macosx11.0.0"),
        ("x86_64", "macos") => TargetTriple::create("x86_64-apple-macosx10.12.0"),
        ("x86_64", "windows") => TargetTriple::create("x86_64-pc-windows-msvc"),
        _ => TargetMachine::get_default_triple(),
    }
}

fn host_target_machine() -> Result<TargetMachine, String> {
    host_target_machine_at(OptimizationLevel::Default)
}

fn host_target_machine_at(level: OptimizationLevel) -> Result<TargetMachine, String> {
    static INITIALIZED: OnceLock<Result<(), String>> = OnceLock::new();
    INITIALIZED
        .get_or_init(|| Target::initialize_native(&InitializationConfig::default()))
        .clone()
        .map_err(|error| format!("failed to initialize the LLVM host target: {error}"))?;
    if super::hosted_target().is_some() {
        static CROSS_INITIALIZED: OnceLock<()> = OnceLock::new();
        CROSS_INITIALIZED.get_or_init(|| {
            let config = InitializationConfig::default();
            Target::initialize_x86(&config);
            Target::initialize_aarch64(&config);
        });
    }
    target_machine_at(&host_triple(), level)
}

/// The machine a freestanding object for `target` is written for.
///
/// Code is position independent, so the linker script may place it at any
/// address. The x86-64 machine keeps no red zone, since an interrupt
/// handler runs on the stack of the code it interrupts. AArch64 never
/// reads or writes a wide value at an unaligned address, which faults
/// while the system control register forbids it. RISC-V is RV64GC with
/// the `lp64d` calling convention, and reaches every symbol relative to
/// the program counter.
///
/// On x86-64 only the kernel profile enforces the no-red-zone rule. That
/// profile also uses static relocation and the kernel code model (ADR-0148).
fn freestanding_target_machine(target: super::FreestandingTarget) -> Result<TargetMachine, String> {
    use super::FreestandingTarget;
    static INITIALIZED: OnceLock<()> = OnceLock::new();
    INITIALIZED.get_or_init(|| {
        let config = InitializationConfig::default();
        Target::initialize_x86(&config);
        Target::initialize_aarch64(&config);
        Target::initialize_riscv(&config);
        Target::initialize_webassembly(&config);
    });
    let (triple, cpu, features, abi, code_model) = match target {
        FreestandingTarget::X86_64Kernel => x86_kernel::TARGET,
        FreestandingTarget::Wasm | FreestandingTarget::Wasi => (
            target.name(),
            "generic",
            "+bulk-memory",
            None,
            CodeModel::Default,
        ),
        FreestandingTarget::X86_64 => (
            "x86_64-unknown-none-elf",
            "x86-64",
            "",
            None,
            CodeModel::Default,
        ),
        FreestandingTarget::Aarch64 => (
            "aarch64-unknown-none-elf",
            "generic",
            "+strict-align",
            None,
            CodeModel::Default,
        ),
        FreestandingTarget::Riscv64 => (
            "riscv64-unknown-none-elf",
            "generic-rv64",
            "+m,+a,+f,+d,+c",
            Some("lp64d"),
            CodeModel::Medium,
        ),
    };
    let triple = TargetTriple::create(triple);
    let llvm_target = Target::from_triple(&triple)
        .map_err(|error| format!("LLVM has no target for {triple}: {error}"))?;
    let mut options = TargetMachineOptions::new()
        .set_cpu(cpu)
        .set_features(features)
        .set_level(OptimizationLevel::Default)
        .set_reloc_mode(RelocMode::PIC)
        .set_code_model(code_model);
    if target == FreestandingTarget::X86_64Kernel || target.is_wasm() {
        options = options.set_reloc_mode(RelocMode::Static);
    }
    if let Some(abi) = abi {
        options = options.set_abi(abi);
    }
    llvm_target
        .create_target_machine_from_options(&triple, options)
        .ok_or_else(|| format!("LLVM could not create a target machine for {triple}"))
}

/// A machine for `triple`, whose target must already be initialized.
#[cfg(test)]
fn target_machine(triple: &TargetTriple) -> Result<TargetMachine, String> {
    target_machine_at(triple, OptimizationLevel::Default)
}

/// Writes the optimized IR of unit `unit` to `<prefix>.<unit>.ll`, where a
/// compiler developer reads it (`AURA_DUMP_LLVM_IR=<prefix>`).
fn dump_unit_ir(
    module: &Module<'_>,
    prefix: std::ffi::OsString,
    unit: usize,
) -> Result<(), String> {
    let mut path = prefix;
    path.push(format!(".{unit}.ll"));
    module
        .print_to_file(&path)
        .map_err(|error| format!("failed to write LLVM IR: {error}"))
}

/// The build machine's CPU name and feature string, as LLVM detects them.
fn host_cpu() -> (String, String) {
    (
        TargetMachine::get_host_cpu_name()
            .to_string_lossy()
            .into_owned(),
        TargetMachine::get_host_cpu_features()
            .to_string_lossy()
            .into_owned(),
    )
}

/// The build machine's CPU and features in one string.
pub(super) fn host_cpu_identity() -> String {
    let (cpu, features) = host_cpu();
    format!("native:{cpu}:{features}")
}

/// A machine for `triple` that optimizes at `level`, whose target must
/// already be initialized.
fn target_machine_at(
    triple: &TargetTriple,
    level: OptimizationLevel,
) -> Result<TargetMachine, String> {
    let target = Target::from_triple(triple)
        .map_err(|error| format!("LLVM has no target for {triple}: {error}"))?;
    // The default, a generic CPU, keeps objects the same on every host of
    // one target. `native` names the build machine's CPU and its features.
    let (cpu, features) = match super::target_cpu() {
        "native" => host_cpu(),
        name => (name.to_string(), String::new()),
    };
    target
        .create_target_machine(
            triple,
            &cpu,
            &features,
            level,
            RelocMode::PIC,
            CodeModel::Default,
        )
        .ok_or_else(|| format!("LLVM could not create a target machine for {triple}"))
}

/// What a recorded instruction does. Result types live with its results.
#[derive(Clone, Debug)]
enum Op {
    InlineAsm(crate::inline_asm::MachineAsm, Vec<Val>),
    Nop,
    Copy(Val),
    Iconst(i64),
    Fconst(f64),
    Unary(UnaryOp, Val),
    IntegerBits(
        aura_core::integer_bits::BitMethod,
        aura_core::integer::IntegerKind,
        Val,
        Val,
    ),
    Binary(BinaryOp, Val, Val),
    BinaryImm(BinaryOp, Val, i64),
    Icmp(IntCC, Val, Val),
    IcmpImm(IntCC, Val, i64),
    Fcmp(FloatCC, Val, Val),
    Select(Val, Val, Val),
    Overflow(OverflowOp, Val, Val),
    Load(LoadKind, MemFlags, Val, i32),
    Store(MemFlags, Val, Val, i32),
    Memory(MemoryAccess, ScalarType, Vec<Val>),
    ArrayBorrow(Val, Val),
    VarAddr(Var),
    StackAddr(Slot, i32),
    FuncAddr(FuncRef),
    SymbolValue(DataRef),
    Call(FuncRef, Vec<Val>),
    CallIndirect(SigRef, Val, Vec<Val>),
    UseVar(Var),
    DefVar(Var, Val),
    Jump(Blk, Vec<Val>),
    Brif(Val, Blk, Vec<Val>, Blk, Vec<Val>),
    Return(Vec<Val>),
    Trap,
}

impl Op {
    fn is_terminator(&self) -> bool {
        matches!(
            self,
            Op::Jump(..) | Op::Brif(..) | Op::Return(..) | Op::Trap
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UnaryOp {
    Ineg,
    Fneg,
    Fsqrt,
    Uextend,
    Ireduce,
    Bitcast,
    Fpromote,
    Fdemote,
    FcvtFromUint,
    FcvtFromSint,
    FcvtToUint,
    FcvtToSint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BinaryOp {
    Iadd,
    /// `Iadd` of an address and a byte offset (see `element_address`).
    ElementAddress,
    Isub,
    Imul,
    SmulHigh,
    Sdiv,
    Udiv,
    Srem,
    Urem,
    Band,
    Bor,
    Bxor,
    Ishl,
    Ushr,
    Sshr,
    Fadd,
    Fsub,
    Fmul,
    Fdiv,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OverflowOp {
    Sadd,
    Uadd,
    Ssub,
    Usub,
    Smul,
    Umul,
}

impl OverflowOp {
    fn intrinsic(self) -> &'static str {
        match self {
            OverflowOp::Sadd => "llvm.sadd.with.overflow",
            OverflowOp::Uadd => "llvm.uadd.with.overflow",
            OverflowOp::Ssub => "llvm.ssub.with.overflow",
            OverflowOp::Usub => "llvm.usub.with.overflow",
            OverflowOp::Smul => "llvm.smul.with.overflow",
            OverflowOp::Umul => "llvm.umul.with.overflow",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LoadKind {
    Plain,
    Uload8,
    Sload8,
    Uload16,
    Sload16,
    Uload32,
    Sload32,
}

#[derive(Clone, Debug)]
struct InstIr {
    op: Op,
    results: Vec<Val>,
    block: u32,
    /// The source line and column the instruction was built for.
    location: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default)]
struct BlockIr {
    params: Vec<Val>,
    insts: Vec<u32>,
    sealed: bool,
    cold: bool,
    /// A copy of a loop that runs while its checks hold at entry.
    versioned: bool,
    /// How many times the loop this block heads is unrolled (see
    /// [`FunctionBackend::unroll_next_copy`]), or 0.
    unrolled: u32,
    in_layout: bool,
    /// Holds a branch that picks among copies where they are entered:
    /// the branch earlier copies left, which runs when a later copy's
    /// condition fails, or a copy of such a branch.
    version_decision: bool,
    predecessors: Vec<u32>,
    /// Has every predecessor it will get, though it is not sealed.
    complete: bool,
    /// The value each variable last got in this block.
    definitions: HashMap<u32, Val>,
}

/// One function body as the emitter built it.
#[derive(Clone, Debug)]
struct FunctionIr {
    signature: Signature,
    values: Vec<ScalarType>,
    /// The instruction that defines each value, unless a block parameter.
    value_defs: Vec<Option<u32>>,
    blocks: Vec<BlockIr>,
    layout: Vec<u32>,
    insts: Vec<InstIr>,
    borrowed_arrays: BTreeMap<u32, usize>,
    addressable: HashSet<u32>,
    vars: BTreeMap<u32, ScalarType>,
    slots: Vec<(u32, u8)>,
    func_refs: Vec<FuncHandle>,
    data_refs: Vec<DataHandle>,
    sig_refs: Vec<Signature>,
    /// The callee of each direct call `version_blocks` copied, once per
    /// copy.
    copied_calls: Vec<FuncRef>,
    /// The instructions that test and push a deferred frame record before
    /// calls (see `defer_frame`), which weigh nothing for inlining or for
    /// splitting the module.
    frame_insts: HashSet<u32>,
    /// Each block that goes on after a deferred frame's push in a cold
    /// block: the half of that block with its call (see
    /// `continue_slow_paths`).
    frame_continuations: Vec<u32>,
    /// The instructions of the copy `continue_slow_paths` made, the last of
    /// `insts`, which weigh nothing for inlining.
    slow_copy_insts: usize,
    /// The copies `version_blocks` made of each select while it was not
    /// settled, by the select's result, so a later call for blocks that
    /// were already copied settles those copies too.
    select_copies: HashMap<Val, Vec<u32>>,
    /// The select each copy of a select in `select_copies` was made from,
    /// through any number of copies.
    select_roots: HashMap<Val, Val>,
    /// The value each select `version_blocks` settled keeps in a copy
    /// that runs while its condition holds, by the select's result, so a
    /// later copy of the same blocks for a stronger condition keeps it too.
    settled_selects: HashMap<Val, Val>,
    /// The copies `version_blocks` made of each block, and the blocks it
    /// added beside a block that enters copied blocks. A later copy of the
    /// block takes them along.
    block_copies: HashMap<u32, Vec<u32>>,
    /// The copies made since `seal_versions`, which the next call for the
    /// same blocks leaves alone.
    pending_copies: Vec<(u32, u32)>,
    /// How many instructions the body may grow to through copies.
    version_budget: Option<usize>,
    /// How many times the loops the next `version_blocks` call copies
    /// are unrolled (see [`FunctionBackend::unroll_next_copy`]), or 0.
    pending_unroll: u32,
    current: Option<u32>,
    params_block: Option<u32>,
    /// The source position of the instructions built from here on.
    location: Option<(u32, u32)>,
    /// The variables a debugger shows, by variable.
    debug_vars: BTreeMap<u32, DebugVariable>,
    /// The plain class variables a debugger shows.
    debug_records: Vec<DebugRecord>,
}

/// The versions of copied blocks the branches at an entry pick among (see
/// `FunctionIr::pick`).
enum Pick {
    /// A jump to a block, with its arguments.
    Leaf(Blk, Vec<Val>),
    /// A branch on a condition, to the first while it holds.
    Branch(Val, Box<Pick>, Box<Pick>),
}

/// Where a variable's value comes from at a use.
enum VarSource {
    Value(Val),
    Zero,
    Memory,
}

/// The values `op` reads.
fn op_operands(op: &Op) -> Vec<Val> {
    match op {
        Op::InlineAsm(_, inputs) => inputs.clone(),
        Op::Nop
        | Op::Iconst(_)
        | Op::Fconst(_)
        | Op::VarAddr(_)
        | Op::StackAddr(..)
        | Op::FuncAddr(_)
        | Op::SymbolValue(_)
        | Op::UseVar(_)
        | Op::Trap => Vec::new(),
        Op::ArrayBorrow(value, address) => vec![*value, *address],
        Op::Copy(value)
        | Op::Unary(_, value)
        | Op::BinaryImm(_, value, _)
        | Op::IcmpImm(_, value, _) => {
            vec![*value]
        }
        Op::IntegerBits(_, _, left, right) => vec![*left, *right],
        Op::Binary(_, left, right)
        | Op::Icmp(_, left, right)
        | Op::Fcmp(_, left, right)
        | Op::Overflow(_, left, right) => vec![*left, *right],
        Op::Select(condition, if_true, if_false) => vec![*condition, *if_true, *if_false],
        Op::Load(_, _, address, _) => vec![*address],
        Op::Store(_, value, address, _) => vec![*value, *address],
        Op::Call(_, args) | Op::Return(args) | Op::Memory(_, _, args) => args.clone(),
        Op::CallIndirect(_, callee, args) => std::iter::once(*callee)
            .chain(args.iter().copied())
            .collect(),
        Op::DefVar(_, value) => vec![*value],
        Op::Jump(_, args) => args.clone(),
        Op::Brif(condition, _, then_args, _, else_args) => std::iter::once(*condition)
            .chain(then_args.iter().copied())
            .chain(else_args.iter().copied())
            .collect(),
    }
}

/// The blocks `op` branches to.
fn op_targets(op: &Op) -> Vec<Blk> {
    match op {
        Op::Jump(target, _) => vec![*target],
        Op::Brif(_, then_block, _, else_block, _) => vec![*then_block, *else_block],
        _ => Vec::new(),
    }
}

/// `op` with each value and block replaced as `value` and `block` say.
fn map_op(op: &Op, value: impl Fn(Val) -> Val, block: impl Fn(Blk) -> Blk) -> Op {
    let values = |args: &[Val]| args.iter().map(|arg| value(*arg)).collect::<Vec<_>>();
    match op {
        Op::InlineAsm(asm, inputs) => Op::InlineAsm(asm.clone(), values(inputs)),
        Op::Nop => Op::Nop,
        Op::Copy(source) => Op::Copy(value(*source)),
        Op::Iconst(constant) => Op::Iconst(*constant),
        Op::Fconst(constant) => Op::Fconst(*constant),
        Op::Unary(unary, source) => Op::Unary(*unary, value(*source)),
        Op::IntegerBits(method, kind, word, count) => {
            Op::IntegerBits(*method, *kind, value(*word), value(*count))
        }
        Op::Binary(binary, left, right) => Op::Binary(*binary, value(*left), value(*right)),
        Op::BinaryImm(binary, left, imm) => Op::BinaryImm(*binary, value(*left), *imm),
        Op::Icmp(cc, left, right) => Op::Icmp(*cc, value(*left), value(*right)),
        Op::IcmpImm(cc, left, imm) => Op::IcmpImm(*cc, value(*left), *imm),
        Op::Fcmp(cc, left, right) => Op::Fcmp(*cc, value(*left), value(*right)),
        Op::Select(condition, if_true, if_false) => {
            Op::Select(value(*condition), value(*if_true), value(*if_false))
        }
        Op::Overflow(overflow, left, right) => Op::Overflow(*overflow, value(*left), value(*right)),
        Op::Load(kind, flags, address, offset) => Op::Load(*kind, *flags, value(*address), *offset),
        Op::Store(flags, stored, address, offset) => {
            Op::Store(*flags, value(*stored), value(*address), *offset)
        }
        Op::Memory(access, width, operands) => Op::Memory(*access, *width, values(operands)),
        Op::ArrayBorrow(v, addr) => Op::ArrayBorrow(value(*v), value(*addr)),
        Op::VarAddr(var) => Op::VarAddr(*var),
        Op::StackAddr(slot, offset) => Op::StackAddr(*slot, *offset),
        Op::FuncAddr(function) => Op::FuncAddr(*function),
        Op::SymbolValue(data) => Op::SymbolValue(*data),
        Op::Call(callee, args) => Op::Call(*callee, values(args)),
        Op::CallIndirect(signature, callee, args) => {
            Op::CallIndirect(*signature, value(*callee), values(args))
        }
        Op::UseVar(var) => Op::UseVar(*var),
        Op::DefVar(var, source) => Op::DefVar(*var, value(*source)),
        Op::Jump(target, args) => Op::Jump(block(*target), values(args)),
        Op::Brif(condition, then_block, then_args, else_block, else_args) => Op::Brif(
            value(*condition),
            block(*then_block),
            values(then_args),
            block(*else_block),
            values(else_args),
        ),
        Op::Return(args) => Op::Return(values(args)),
        Op::Trap => Op::Trap,
    }
}

impl FunctionIr {
    fn new(signature: Signature) -> Self {
        Self {
            signature,
            values: Vec::new(),
            value_defs: Vec::new(),
            blocks: Vec::new(),
            layout: Vec::new(),
            insts: Vec::new(),
            borrowed_arrays: BTreeMap::new(),
            addressable: HashSet::new(),
            vars: BTreeMap::new(),
            slots: Vec::new(),
            func_refs: Vec::new(),
            data_refs: Vec::new(),
            sig_refs: Vec::new(),
            copied_calls: Vec::new(),
            frame_insts: HashSet::new(),
            frame_continuations: Vec::new(),
            slow_copy_insts: 0,
            select_copies: HashMap::new(),
            select_roots: HashMap::new(),
            settled_selects: HashMap::new(),
            block_copies: HashMap::new(),
            pending_copies: Vec::new(),
            version_budget: None,
            pending_unroll: 0,
            current: None,
            params_block: None,
            location: None,
            debug_vars: BTreeMap::new(),
            debug_records: Vec::new(),
        }
    }

    fn new_value(&mut self, ty: ScalarType) -> Val {
        self.values.push(ty);
        self.value_defs.push(None);
        Val(self.values.len() as u32 - 1)
    }

    fn ty(&self, value: Val) -> ScalarType {
        self.values[value.0 as usize]
    }

    fn push(&mut self, op: Op, result_types: &[ScalarType]) -> (Inst, Vec<Val>) {
        let block = self
            .current
            .expect("the LLVM backend needs a current block to build an instruction");
        let results = result_types
            .iter()
            .map(|ty| self.new_value(*ty))
            .collect::<Vec<_>>();
        if let Op::Jump(target, _) = &op {
            self.blocks[target.0 as usize].predecessors.push(block);
        }
        if let Op::Brif(_, then_block, _, else_block, _) = &op {
            self.blocks[then_block.0 as usize].predecessors.push(block);
            self.blocks[else_block.0 as usize].predecessors.push(block);
        }
        let inst = self.insts.len() as u32;
        for result in &results {
            self.value_defs[result.0 as usize] = Some(inst);
        }
        self.insts.push(InstIr {
            op,
            results: results.clone(),
            block,
            location: self.location,
        });
        let entry = &mut self.blocks[block as usize];
        if !entry.in_layout {
            entry.in_layout = true;
            self.layout.push(block);
        }
        entry.insts.push(inst);
        (Inst(inst), results)
    }

    fn push_value(&mut self, op: Op, ty: ScalarType) -> Val {
        self.push(op, &[ty]).1[0]
    }

    fn push_effect(&mut self, op: Op) {
        self.push(op, &[]);
    }

    fn call_results(&mut self, op: Op, returns: &[ScalarType]) -> Call {
        let (inst, results) = self.push(op, returns);
        Call { inst, results }
    }

    /// Follows sealed blocks with one predecessor back to the variable's
    /// last definition, as an SSA builder answers `use_var`.
    fn var_source(&self, var: Var) -> VarSource {
        let Some(mut block) = self.current else {
            return VarSource::Memory;
        };
        let mut visited = Vec::new();
        loop {
            let entry = &self.blocks[block as usize];
            if let Some(value) = entry.definitions.get(&var.0) {
                return VarSource::Value(*value);
            }
            if !entry.sealed || visited.contains(&block) {
                return VarSource::Memory;
            }
            visited.push(block);
            match entry.predecessors.as_slice() {
                [] => return VarSource::Zero,
                [single] => block = *single,
                _ => return VarSource::Memory,
            }
        }
    }

    /// How many versions of `block` sealed calls of `version_blocks` left,
    /// itself among them.
    fn version_count(&self, block: u32) -> usize {
        let mut versions = HashSet::from([block]);
        let mut work = vec![block];
        while let Some(block) = work.pop() {
            let copies = self.block_copies.get(&block).into_iter().flatten();
            work.extend(copies.filter(|copy| versions.insert(**copy)));
        }
        versions.len()
    }

    /// See [`FunctionBackend::version_blocks`].
    fn version_blocks(
        &mut self,
        blocks: &[Blk],
        selects: &[(Val, Option<i64>)],
        entries: &[crate::native_backend::VersionEntry],
    ) -> bool {
        // Only the loops of this call's copy, made or not, are unrolled.
        let unroll = std::mem::take(&mut self.pending_unroll);
        // The copies keep the order of the layout, where each value is
        // defined before the blocks that use it. A block may be created
        // long before it gets its first instruction, so the order of the
        // block numbers is not that order.
        let mut set = blocks.iter().map(|block| block.0).collect::<HashSet<_>>();
        // The copies earlier calls made of these blocks for other
        // conditions are copied with them, so the copy keeps every version
        // of a loop inside it or across it.
        let mut work = set.iter().copied().collect::<Vec<_>>();
        while let Some(block) = work.pop() {
            let copies = self.block_copies.get(&block).into_iter().flatten();
            work.extend(copies.filter(|copy| set.insert(**copy)));
        }
        let members = self
            .layout
            .iter()
            .copied()
            .filter(|block| set.contains(block))
            .collect::<Vec<_>>();
        let set = members.iter().copied().collect::<HashSet<_>>();
        let mut defined = HashSet::new();
        for block in &members {
            let entry = &self.blocks[*block as usize];
            defined.extend(entry.params.iter().copied());
            for inst in &entry.insts {
                defined.extend(self.insts[*inst as usize].results.iter().copied());
            }
        }
        // The value each select keeps in the copy, before `blocks` keep
        // their false one.
        let mut kept = HashMap::new();
        for (select, constant) in selects {
            // The select, and each copy of it in the copy of a loop that
            // shares these blocks, reads memory where the blocks run. Left
            // alone a copy would test the condition on every pass. The copy
            // this call makes of each keeps the true value, which an earlier
            // call for a weaker condition may have settled already.
            let copies = self.select_copies.get(select).cloned().unwrap_or_default();
            for inst in self.value_defs[select.0 as usize].into_iter().chain(copies) {
                let inst = &mut self.insts[inst as usize];
                let result = inst.results[0];
                if let Op::Select(_, if_true, if_false) = inst.op {
                    inst.op = Op::Copy(if_false);
                    self.settled_selects.insert(result, if_true);
                }
                if let Some(if_true) = self.settled_selects.get(&result) {
                    kept.insert(result, constant.ok_or(*if_true));
                }
            }
        }
        let escapes = self.layout.iter().any(|block| {
            !set.contains(block)
                && self.blocks[*block as usize].insts.iter().any(|inst| {
                    op_operands(&self.insts[*inst as usize].op)
                        .iter()
                        .any(|value| defined.contains(value))
                })
        });
        let enters = entries.iter().all(|(pad, _, _)| {
            !set.contains(&pad.0)
                && self.blocks[pad.0 as usize]
                    .insts
                    .last()
                    .is_some_and(|inst| self.pick(&self.insts[*inst as usize].op, &set).is_some())
        });
        // Each loop around another doubles the versions of the inner one.
        let versions = blocks
            .iter()
            .map(|block| self.version_count(block.0))
            .max()
            .unwrap_or(0);
        // A body grows to a few times its size at most.
        let size = members
            .iter()
            .map(|block| self.blocks[*block as usize].insts.len())
            .sum::<usize>();
        let budget = *self
            .version_budget
            .get_or_insert(self.insts.len() * 3 + 4096);
        if members.is_empty()
            || entries.is_empty()
            || escapes
            || !enters
            || versions * 2 > MAX_VERSIONS
            || self.insts.len() + size > budget
        {
            return false;
        }
        let mut block_map = HashMap::new();
        let mut value_map = HashMap::new();
        for block in &members {
            let copy = self.blocks.len() as u32;
            let original = &self.blocks[*block as usize];
            let mut entry = BlockIr {
                sealed: true,
                cold: original.cold,
                versioned: true,
                unrolled: original.unrolled,
                in_layout: true,
                ..BlockIr::default()
            };
            let params = original.params.clone();
            self.blocks.push(BlockIr::default());
            for param in params {
                let value = self.new_value(self.ty(param));
                value_map.insert(param, value);
                entry.params.push(value);
            }
            self.blocks[copy as usize] = entry;
            block_map.insert(*block, copy);
            self.pending_copies.push((*block, copy));
        }
        for block in &members {
            for inst in self.blocks[*block as usize].insts.clone() {
                for result in self.insts[inst as usize].results.clone() {
                    let value = self.new_value(self.ty(result));
                    value_map.insert(result, value);
                }
            }
        }
        let value = |value: Val| value_map.get(&value).copied().unwrap_or(value);
        let target = |block: Blk| Blk(block_map.get(&block.0).copied().unwrap_or(block.0));
        for block in &members {
            let copy = block_map[block];
            for inst in self.blocks[*block as usize].insts.clone() {
                let original = self.insts[inst as usize].clone();
                let op = match kept.get(&original.results.first().copied().unwrap_or(Val(u32::MAX)))
                {
                    Some(Ok(constant)) => Op::Iconst(*constant),
                    Some(Err(if_true)) => Op::Copy(value(*if_true)),
                    None => map_op(&original.op, value, target),
                };
                if let Op::Call(callee, _) = &op {
                    self.copied_calls.push(*callee);
                }
                for successor in op_targets(&op) {
                    self.blocks[successor.0 as usize].predecessors.push(copy);
                }
                let results = original
                    .results
                    .iter()
                    .map(|result| value(*result))
                    .collect::<Vec<_>>();
                let index = self.insts.len() as u32;
                for result in &results {
                    self.value_defs[result.0 as usize] = Some(index);
                }
                if let (Op::Select(..), Some(result)) = (&op, original.results.first()) {
                    let root = self.select_roots.get(result).copied().unwrap_or(*result);
                    self.select_copies.entry(root).or_default().push(index);
                    self.select_roots.insert(results[0], root);
                }
                self.insts.push(InstIr {
                    op,
                    results,
                    block: copy,
                    location: original.location,
                });
                self.blocks[copy as usize].insts.push(index);
            }
            self.layout.push(copy);
        }
        for (pad, condition, equal) in entries {
            let last = *self.blocks[pad.0 as usize]
                .insts
                .last()
                .expect("an entry ends in a branch");
            let earlier = self.insts[last as usize].op.clone();
            if unroll != 0 {
                // The blocks the pad enters head the loops, and so does
                // each copy an earlier call made of one.
                let mut heads = Vec::new();
                self.entered(&earlier, &set, &mut heads);
                for head in heads {
                    self.blocks[block_map[&head] as usize].unrolled = unroll;
                }
            }
            let pick = self.pick(&earlier, &set).expect("checked above");
            let mut condition = *condition;
            if !equal.is_empty() {
                // The checks go in before the pad's branch.
                self.blocks[pad.0 as usize].insts.pop();
                let saved = (self.current, self.location);
                self.current = Some(pad.0);
                self.location = self.insts[last as usize].location;
                for (word, constant) in equal {
                    let same = self
                        .push_value(Op::IcmpImm(IntCC::Equal, *word, *constant), ScalarType::I8);
                    let wide = self.push_value(Op::Unary(UnaryOp::Uextend, same), ScalarType::I64);
                    condition = self
                        .push_value(Op::Binary(BinaryOp::Band, condition, wide), ScalarType::I64);
                }
                (self.current, self.location) = saved;
                self.blocks[pad.0 as usize].insts.push(last);
            }
            let location = self.insts[last as usize].location;
            let (copy, copy_args) = self.place_pick(pick, pad.0, &block_map, &value_map, location);
            self.blocks[copy.0 as usize].predecessors.push(pad.0);
            if let Op::Jump(original, args) = earlier {
                self.insts[last as usize].op = Op::Brif(condition, copy, copy_args, original, args);
                continue;
            }
            // Earlier copies left branches that pick among them. Where
            // this copy's condition holds, the copies of those branches
            // pick among this copy's versions; where it fails, the
            // branches run as they did, from a block of their own.
            let fallback = self.blocks.len() as u32;
            self.insts[last as usize].block = fallback;
            self.blocks.push(BlockIr {
                sealed: true,
                in_layout: true,
                version_decision: true,
                insts: vec![last],
                predecessors: vec![pad.0],
                ..BlockIr::default()
            });
            self.layout.push(fallback);
            self.block_copies.entry(pad.0).or_default().push(fallback);
            self.blocks[pad.0 as usize].insts.pop();
            let branch = self.insts.len() as u32;
            self.insts.push(InstIr {
                op: Op::Brif(condition, copy, copy_args, Blk(fallback), Vec::new()),
                results: Vec::new(),
                block: pad.0,
                location,
            });
            self.blocks[pad.0 as usize].insts.push(branch);
        }
        true
    }

    /// Adds to `heads` the blocks of `set` that `op`, the branch an entry
    /// pad ends in, enters, through the branches that pick among copies.
    fn entered(&self, op: &Op, set: &HashSet<u32>, heads: &mut Vec<u32>) {
        for target in op_targets(op) {
            let block = &self.blocks[target.0 as usize];
            if block.version_decision {
                self.entered(&self.insts[block.insts[0] as usize].op, set, heads);
            } else if set.contains(&target.0) {
                heads.push(target.0);
            }
        }
    }

    /// The versions of the blocks of `set` that `op`, the branch an entry
    /// pad ends in, picks among, or `None` when it does not enter them.
    /// A copy made since `seal_versions` is one for a weaker condition of
    /// the same blocks, which a stronger copy replaces where its own
    /// condition holds, so the pick leaves it out.
    fn pick(&self, op: &Op, set: &HashSet<u32>) -> Option<Pick> {
        match op {
            Op::Jump(target, args) => self.pick_target(*target, args, set),
            Op::Brif(condition, then_block, then_args, else_block, else_args) => {
                let otherwise = self.pick_target(*else_block, else_args, set)?;
                Some(match self.pick_target(*then_block, then_args, set) {
                    Some(then) => Pick::Branch(*condition, Box::new(then), Box::new(otherwise)),
                    None => otherwise,
                })
            }
            _ => None,
        }
    }

    /// See [`FunctionIr::pick`]: a branch's target.
    fn pick_target(&self, target: Blk, args: &[Val], set: &HashSet<u32>) -> Option<Pick> {
        let block = &self.blocks[target.0 as usize];
        if block.version_decision {
            return self.pick(&self.insts[block.insts[0] as usize].op, set);
        }
        set.contains(&target.0)
            .then(|| Pick::Leaf(target, args.to_vec()))
    }

    /// Builds the branches of `pick` among the copies `block_map` names,
    /// in blocks that belong to entry `pad`, and returns where they start.
    fn place_pick(
        &mut self,
        pick: Pick,
        pad: u32,
        block_map: &HashMap<u32, u32>,
        value_map: &HashMap<Val, Val>,
        location: Option<(u32, u32)>,
    ) -> (Blk, Vec<Val>) {
        let value = |value: Val| value_map.get(&value).copied().unwrap_or(value);
        match pick {
            Pick::Leaf(target, args) => (
                Blk(block_map[&target.0]),
                args.into_iter().map(value).collect(),
            ),
            Pick::Branch(condition, then, otherwise) => {
                let (then_block, then_args) =
                    self.place_pick(*then, pad, block_map, value_map, location);
                let (else_block, else_args) =
                    self.place_pick(*otherwise, pad, block_map, value_map, location);
                let block = self.blocks.len() as u32;
                let inst = self.insts.len() as u32;
                self.insts.push(InstIr {
                    op: Op::Brif(
                        value(condition),
                        then_block,
                        then_args,
                        else_block,
                        else_args,
                    ),
                    results: Vec::new(),
                    block,
                    location,
                });
                self.blocks.push(BlockIr {
                    sealed: true,
                    in_layout: true,
                    versioned: true,
                    version_decision: true,
                    insts: vec![inst],
                    predecessors: Vec::new(),
                    ..BlockIr::default()
                });
                self.blocks[then_block.0 as usize].predecessors.push(block);
                self.blocks[else_block.0 as usize].predecessors.push(block);
                self.layout.push(block);
                self.block_copies.entry(pad).or_default().push(block);
                (Blk(block), Vec::new())
            }
        }
    }

    /// See [`FunctionBackend::seal_versions`].
    fn seal_versions(&mut self) {
        for (block, copy) in std::mem::take(&mut self.pending_copies) {
            self.block_copies.entry(block).or_default().push(copy);
        }
    }

    /// A readable listing for verifier errors.
    fn display(&self) -> String {
        let mut text = format!("function {:?}\n", self.signature);
        for block in &self.layout {
            let entry = &self.blocks[*block as usize];
            text.push_str(&format!("block{block}({:?}):\n", entry.params));
            for inst in &entry.insts {
                let inst = &self.insts[*inst as usize];
                text.push_str(&format!("    {:?} = {:?}\n", inst.results, inst.op));
            }
        }
        text
    }

    fn verify(&self) -> Result<(), String> {
        for block in &self.layout {
            let entry = &self.blocks[*block as usize];
            let last = entry
                .insts
                .last()
                .map(|inst| &self.insts[*inst as usize].op);
            if !last.is_some_and(Op::is_terminator) {
                return Err(format!("block{block} does not end with a terminator"));
            }
            for inst in &entry.insts[..entry.insts.len() - 1] {
                if self.insts[*inst as usize].op.is_terminator() {
                    return Err(format!("block{block} has a terminator before its end"));
                }
            }
            let targets: Vec<(&Blk, &Vec<Val>)> = match last {
                Some(Op::Jump(target, args)) => vec![(target, args)],
                Some(Op::Brif(_, then_block, then_args, else_block, else_args)) => {
                    vec![(then_block, then_args), (else_block, else_args)]
                }
                _ => Vec::new(),
            };
            for (target, args) in targets {
                let target_entry = &self.blocks[target.0 as usize];
                if !target_entry.in_layout {
                    return Err(format!(
                        "block{block} branches to block{}, which has no instructions",
                        target.0
                    ));
                }
                if target_entry.params.len() != args.len() {
                    return Err(format!(
                        "block{block} passes {} arguments to block{}, which takes {}",
                        args.len(),
                        target.0,
                        target_entry.params.len()
                    ));
                }
            }
        }
        Ok(())
    }
}

/// One function body under construction, with the module it belongs to.
struct LlvmFunction<'a> {
    module: &'a mut LlvmModule,
    ir: FunctionIr,
    /// See [`FunctionBackend::defer_frame`]: the variable, the descriptor,
    /// the callee that pushes it, and the callees that need no frame.
    deferred_frame: Option<(Var, Val, FuncRef, Vec<FuncRef>)>,
    /// See [`FunctionBackend::defer_cold_frame`]: the callee a push in a
    /// cold block runs instead of the deferred frame's own.
    cold_frame_enter: Option<FuncRef>,
    /// Each `frame_branch`, as its instruction and `then` block.
    frame_branches: Vec<(u32, Blk)>,
    /// See [`FunctionBackend::set_line_base`].
    line_base: Option<(DataHandle, i64)>,
}

impl LlvmFunction<'_> {
    /// Pushes the deferred frame record before a call of `callee`, or of
    /// an indirect callee, that needs it, unless an earlier call did.
    fn frame_for_call(&mut self, callee: Option<FuncRef>) {
        let Some((framed, descriptor, enter, free)) = self.deferred_frame.take() else {
            return;
        };
        if !callee.is_some_and(|callee| free.contains(&callee)) {
            let before = self.ir.insts.len();
            let pushed = self.use_var(framed);
            let push = self.create_block();
            let after = self.create_block();
            self.set_cold_block(push);
            let current = self.ir.current.expect("a call's block");
            if self.ir.blocks[current as usize].cold {
                self.ir.frame_continuations.push(after.0);
            }
            self.frame_branch(pushed, after, push);
            self.switch_to_block(push);
            self.seal_block(push);
            let enter = match self.cold_frame_enter {
                Some(cold) if self.ir.blocks[current as usize].cold => cold,
                _ => enter,
            };
            self.call(enter, &[descriptor]);
            let one = self.iconst(ScalarType::I64, 1);
            self.def_var(framed, one);
            self.jump(after, &[]);
            self.switch_to_block(after);
            self.seal_block(after);
            let guard = before as u32..self.ir.insts.len() as u32;
            self.ir.frame_insts.extend(guard);
        }
        self.deferred_frame = Some((framed, descriptor, enter, free));
    }

    fn unary(&mut self, op: UnaryOp, ty: ScalarType, operand: Val) -> Val {
        self.ir.push_value(Op::Unary(op, operand), ty)
    }

    fn binary(&mut self, op: BinaryOp, left: Val, right: Val) -> Val {
        let ty = self.ir.ty(left);
        self.ir.push_value(Op::Binary(op, left, right), ty)
    }

    fn binary_imm(&mut self, op: BinaryOp, operand: Val, imm: i64) -> Val {
        let ty = self.ir.ty(operand);
        self.ir.push_value(Op::BinaryImm(op, operand, imm), ty)
    }

    fn overflow(&mut self, op: OverflowOp, left: Val, right: Val) -> (Val, Val) {
        let ty = self.ir.ty(left);
        let (_, results) = self
            .ir
            .push(Op::Overflow(op, left, right), &[ty, ScalarType::I8]);
        (results[0], results[1])
    }

    fn load_kind(
        &mut self,
        kind: LoadKind,
        ty: ScalarType,
        flags: MemFlags,
        address: Val,
        offset: i32,
    ) -> Val {
        self.ir
            .push_value(Op::Load(kind, flags, address, offset), ty)
    }
}

impl FunctionBackend for LlvmFunction<'_> {
    fn module(&mut self) -> &mut dyn ModuleBackend {
        self.module
    }

    fn set_line_base(&mut self, data: DataHandle, line: i64) {
        if self.module.mode == ObjectMode::Dev {
            self.line_base = Some((data, line));
        }
    }

    fn source_line(&mut self, line: i64) -> Val {
        let Some((data, base)) = self.line_base else {
            return self.iconst(ScalarType::I64, line);
        };
        let data = self.import_data(data);
        let address = self.symbol_value(ScalarType::I64, data);
        let held = self.load(
            ScalarType::I64,
            MemFlags::trusted(),
            address,
            super::LINE_BASE_OFFSET,
        );
        self.iadd_imm(held, line - base)
    }

    fn create_block(&mut self) -> Blk {
        self.ir.blocks.push(BlockIr::default());
        Blk(self.ir.blocks.len() as u32 - 1)
    }

    fn switch_to_block(&mut self, block: Blk) {
        self.ir.current = Some(block.0);
    }

    fn block_count(&self) -> u32 {
        self.ir.blocks.len() as u32
    }

    fn version_blocks(
        &mut self,
        blocks: &[Blk],
        selects: &[(Val, Option<i64>)],
        entries: &[crate::native_backend::VersionEntry],
    ) -> bool {
        self.ir.version_blocks(blocks, selects, entries)
    }

    fn unroll_next_copy(&mut self, passes: u32) {
        self.ir.pending_unroll = passes;
    }

    fn unroll_loop(&mut self, header: Blk, passes: u32) {
        self.ir.blocks[header.0 as usize].unrolled = passes;
    }

    fn seal_versions(&mut self) {
        self.ir.seal_versions();
    }

    fn seal_block(&mut self, block: Blk) {
        self.ir.blocks[block.0 as usize].sealed = true;
    }

    fn defer_frame(&mut self, framed: Var, descriptor: Val, enter: FuncRef, free: &[FuncRef]) {
        let mut free = free.to_vec();
        free.push(enter);
        self.deferred_frame = Some((framed, descriptor, enter, free));
    }

    fn call_without_frame(&mut self, callee: FuncRef) {
        if let Some((_, _, _, free)) = &mut self.deferred_frame {
            free.push(callee);
        }
    }

    fn defer_cold_frame(&mut self, enter: FuncRef) {
        self.call_without_frame(enter);
        self.cold_frame_enter = Some(enter);
    }

    #[cfg(test)]
    fn calls_when_warm(&self, free: &[FuncRef]) -> bool {
        self.calls_when_warm_where(&|callee| !free.contains(&callee))
    }

    fn calls_when_warm_where(&self, needs: &dyn Fn(FuncRef) -> bool) -> bool {
        let ir = &self.ir;
        let mut warm = ir.layout.first().copied().into_iter().collect::<Vec<_>>();
        let mut seen = warm.iter().copied().collect::<HashSet<_>>();
        let mut index = 0;
        while let Some(block) = warm.get(index).copied() {
            index += 1;
            let entry = &ir.blocks[block as usize];
            // A way that ends in a trap reports a failure, which no hot
            // path does, so it pushes the record before its calls.
            if entry
                .insts
                .last()
                .is_some_and(|inst| matches!(ir.insts[*inst as usize].op, Op::Trap))
            {
                continue;
            }
            for inst in &entry.insts {
                let targets = match &ir.insts[*inst as usize].op {
                    Op::Call(callee, _) if needs(*callee) => return true,
                    Op::CallIndirect(..) => return true,
                    Op::Jump(target, _) => vec![target.0],
                    Op::Brif(_, then_block, _, else_block, _) => vec![then_block.0, else_block.0],
                    _ => Vec::new(),
                };
                for target in targets {
                    if !ir.blocks[target as usize].cold && seen.insert(target) {
                        warm.push(target);
                    }
                }
            }
        }
        false
    }

    fn frame_branch(&mut self, condition: Val, then_block: Blk, else_block: Blk) {
        self.brif(condition, then_block, &[], else_block, &[]);
        let block = &self.ir.blocks[self.ir.current.expect("a branch's block") as usize];
        let inst = *block.insts.last().expect("the branch");
        self.frame_branches.push((inst, then_block));
    }

    fn settle_frame(&mut self) {
        for (inst, then_block) in std::mem::take(&mut self.frame_branches) {
            self.ir.insts[inst as usize].op = Op::Jump(then_block, Vec::new());
        }
    }

    fn note_complete(&mut self, block: Blk) {
        self.ir.blocks[block.0 as usize].complete = true;
    }

    fn seal_all_blocks(&mut self) {
        for block in &mut self.ir.blocks {
            block.sealed = true;
        }
    }

    fn set_cold_block(&mut self, block: Blk) {
        self.ir.blocks[block.0 as usize].cold = true;
    }

    fn source_location(&self) -> Option<(u32, u32)> {
        self.ir.location
    }

    fn set_source_location(&mut self, line: u32, column: u32) {
        self.ir.location = Some((line, column));
    }

    fn describe_var(&mut self, var: Var, variable: DebugVariable) {
        self.ir.debug_vars.insert(var.0, variable);
    }

    fn describe_record(&mut self, record: DebugRecord) {
        self.ir.debug_records.push(record);
    }

    fn current_block(&self) -> Option<Blk> {
        self.ir.current.map(Blk)
    }

    fn block_params(&self, block: Blk) -> Vec<Val> {
        self.ir.blocks[block.0 as usize].params.clone()
    }

    fn append_block_param(&mut self, block: Blk, ty: ScalarType) -> Val {
        let value = self.ir.new_value(ty);
        self.ir.blocks[block.0 as usize].params.push(value);
        value
    }

    fn append_block_params_for_function_params(&mut self, block: Blk) {
        for ty in self.ir.signature.params.clone() {
            self.append_block_param(block, ty);
        }
        self.ir.params_block = Some(block.0);
    }

    fn borrow_array_argument(&mut self, v: Val, addr: Val) -> Val {
        self.ir.push_value(Op::ArrayBorrow(v, addr), self.ir.ty(v))
    }

    fn bind_array_parameter(&mut self, var: Var, index: usize) {
        self.ir.borrowed_arrays.insert(var.0, index);
    }

    fn var_addr(&mut self, var: Var) -> Val {
        self.ir.addressable.insert(var.0);
        self.ir.push_value(Op::VarAddr(var), ScalarType::I64)
    }

    fn declare_var(&mut self, var: Var, ty: ScalarType) {
        self.ir.vars.insert(var.0, ty);
    }

    fn def_var(&mut self, var: Var, value: Val) {
        self.ir.push_effect(Op::DefVar(var, value));
        let block = self
            .ir
            .current
            .expect("the LLVM backend needs a current block to define a variable");
        self.ir.blocks[block as usize]
            .definitions
            .insert(var.0, value);
    }

    fn use_var(&mut self, var: Var) -> Val {
        let ty = self.ir.vars.get(&var.0).copied().unwrap_or(ScalarType::I64);
        if matches!(ty, ScalarType::OverAligned { .. }) {
            return self.ir.push_value(Op::UseVar(var), ty);
        }
        if self.ir.addressable.contains(&var.0) || matches!(ty, ScalarType::Inline { .. }) {
            return self.ir.push_value(Op::UseVar(var), ty);
        }
        match self.ir.var_source(var) {
            VarSource::Value(value) => value,
            VarSource::Zero => match ty {
                ScalarType::F32 | ScalarType::F64 => self.ir.push_value(Op::Fconst(0.0), ty),
                _ => self.ir.push_value(Op::Iconst(0), ty),
            },
            VarSource::Memory => self.ir.push_value(Op::UseVar(var), ty),
        }
    }

    fn create_sized_stack_slot(&mut self, size: u32, align_shift: u8) -> Slot {
        self.ir.slots.push((size, align_shift));
        Slot(self.ir.slots.len() as u32 - 1)
    }

    fn stack_addr(&mut self, ty: ScalarType, slot: Slot, offset: i32) -> Val {
        self.ir.push_value(Op::StackAddr(slot, offset), ty)
    }

    fn import_function(&mut self, function: FuncHandle) -> FuncRef {
        self.ir.func_refs.push(function);
        FuncRef(self.ir.func_refs.len() as u32 - 1)
    }

    fn import_data(&mut self, data: DataHandle) -> DataRef {
        self.ir.data_refs.push(data);
        DataRef(self.ir.data_refs.len() as u32 - 1)
    }

    fn import_signature(&mut self, signature: Signature) -> SigRef {
        self.ir.sig_refs.push(signature);
        SigRef(self.ir.sig_refs.len() as u32 - 1)
    }

    fn func_addr(&mut self, ty: ScalarType, function: FuncRef) -> Val {
        self.ir.push_value(Op::FuncAddr(function), ty)
    }

    fn symbol_value(&mut self, ty: ScalarType, data: DataRef) -> Val {
        self.ir.push_value(Op::SymbolValue(data), ty)
    }

    fn call(&mut self, callee: FuncRef, args: &[Val]) -> Call {
        self.frame_for_call(Some(callee));
        let function = self.ir.func_refs[callee.0 as usize];
        let returns = self.module.functions[function.0 as usize]
            .signature
            .returns
            .clone();
        self.ir
            .call_results(Op::Call(callee, args.to_vec()), &returns)
    }

    fn signature_of(&mut self, callee: FuncRef) -> SigRef {
        let function = self.ir.func_refs[callee.0 as usize];
        let signature = self.module.functions[function.0 as usize].signature.clone();
        self.import_signature(signature)
    }

    fn call_indirect(&mut self, signature: SigRef, callee: Val, args: &[Val]) -> Call {
        self.frame_for_call(None);
        let returns = self.ir.sig_refs[signature.0 as usize].returns.clone();
        self.ir
            .call_results(Op::CallIndirect(signature, callee, args.to_vec()), &returns)
    }

    fn jump(&mut self, block: Blk, args: &[Val]) {
        self.ir.push_effect(Op::Jump(block, args.to_vec()));
    }

    fn brif(
        &mut self,
        condition: Val,
        then_block: Blk,
        then_args: &[Val],
        else_block: Blk,
        else_args: &[Val],
    ) {
        self.ir.push_effect(Op::Brif(
            condition,
            then_block,
            then_args.to_vec(),
            else_block,
            else_args.to_vec(),
        ));
    }

    fn return_(&mut self, values: &[Val]) {
        self.ir.push_effect(Op::Return(values.to_vec()));
    }

    fn trap(&mut self, _code: TrapCode) {
        self.ir.push_effect(Op::Trap);
    }

    fn value_type(&self, value: Val) -> ScalarType {
        self.ir.ty(value)
    }

    fn integer_constant(&self, value: Val) -> Option<i64> {
        let inst = self
            .ir
            .value_defs
            .get(value.0 as usize)
            .copied()
            .flatten()?;
        match self.ir.insts[inst as usize].op {
            Op::Iconst(constant) => Some(constant),
            _ => None,
        }
    }

    fn only_calls_in(&self, block: Blk, allowed: &[FuncRef]) -> bool {
        self.ir.current == Some(block.0)
            && self.ir.blocks[block.0 as usize].insts.iter().all(|inst| {
                match &self.ir.insts[*inst as usize].op {
                    Op::Call(callee, _) => allowed.contains(callee),
                    Op::CallIndirect(..) => false,
                    _ => true,
                }
            })
    }

    fn holds_since(
        &self,
        check: Blk,
        taken: Blk,
        then: Val,
        now: Val,
        allowed: &[FuncRef],
    ) -> bool {
        // A walk this long gives up.
        const LIMIT: usize = 64;
        let ir = &self.ir;
        let current = ir.current.expect("a test is made in a block");
        let check = check.0;
        // The blocks on a way from `check` to here.
        let mut ways = vec![current];
        let mut work = vec![current];
        while let Some(block) = work.pop() {
            let entry = &ir.blocks[block as usize];
            if !(entry.sealed || entry.complete)
                || entry.predecessors.is_empty()
                || ways.len() > LIMIT
            {
                return false;
            }
            for predecessor in &entry.predecessors {
                if *predecessor != check && !ways.contains(predecessor) {
                    ways.push(*predecessor);
                    work.push(*predecessor);
                }
            }
        }
        // A value of a loop's blocks used after it would keep the loop from
        // being copied (see `version_blocks`).
        let mut back = ir.blocks[check as usize].predecessors.clone();
        let mut seen = HashSet::new();
        while let Some(block) = back.pop() {
            if block == check || seen.len() > LIMIT {
                return false;
            }
            if seen.insert(block) {
                back.extend(&ir.blocks[block as usize].predecessors);
            }
        }
        // The blocks a way through `taken` reaches: a call in any other
        // block runs only where the test failed, which a later test repeats
        // the slow way.
        let mut after = vec![taken.0];
        let mut grew = ways.contains(&taken.0);
        while grew {
            grew = false;
            for block in &ways {
                let reached = ir.blocks[*block as usize]
                    .predecessors
                    .iter()
                    .any(|predecessor| after.contains(predecessor));
                if reached && !after.contains(block) {
                    after.push(*block);
                    grew = true;
                }
            }
        }
        let calls_kept = ways
            .iter()
            .filter(|block| after.contains(block))
            .all(|block| {
                ir.blocks[*block as usize].insts.iter().all(|inst| {
                    match &ir.insts[*inst as usize].op {
                        Op::Call(callee, _) => allowed.contains(callee),
                        Op::CallIndirect(..) => false,
                        _ => true,
                    }
                })
            });
        if !calls_kept {
            return false;
        }
        if now == then {
            return true;
        }
        let read_of = |value: Val| {
            let inst = ir.value_defs.get(value.0 as usize).copied().flatten()?;
            match ir.insts[inst as usize].op {
                Op::UseVar(var) => Some((var, ir.insts[inst as usize].block)),
                _ => None,
            }
        };
        let Some((var, _)) = read_of(now) else {
            return false;
        };
        // The variable holds `then` where `check` ends.
        let held = match ir.blocks[check as usize].definitions.get(&var.0) {
            Some(value) => *value == then,
            None => read_of(then) == Some((var, check)),
        };
        held && ways.iter().all(|block| {
            ir.blocks[*block as usize].insts.iter().all(
                |inst| !matches!(ir.insts[*inst as usize].op, Op::DefVar(set, _) if set == var),
            )
        })
    }

    fn only_calls_since(&self, inst: Inst, allowed: &[FuncRef]) -> bool {
        let Some(current) = self.ir.current else {
            return false;
        };
        if self.ir.insts[inst.0 as usize].block != current {
            return false;
        }
        for later in self.ir.blocks[current as usize].insts.iter().rev() {
            if *later == inst.0 {
                return true;
            }
            match &self.ir.insts[*later as usize].op {
                Op::Call(callee, _) if allowed.contains(callee) => {}
                Op::Call(..) | Op::CallIndirect(..) => return false,
                _ => {}
            }
        }
        false
    }

    fn replace_with_call(&mut self, inst: Inst, callee: FuncRef, args: &[Val]) {
        self.ir.insts[inst.0 as usize].op = Op::Call(callee, args.to_vec());
    }

    fn replace_with_nop(&mut self, inst: Inst) {
        let replaced = &mut self.ir.insts[inst.0 as usize];
        replaced.op = Op::Nop;
        replaced.results.clear();
    }

    fn replace_with_copy(&mut self, inst: Inst, value: Val) {
        let replaced = &mut self.ir.insts[inst.0 as usize];
        replaced.op = Op::Copy(value);
        replaced.results.truncate(1);
    }

    fn verify(&self) -> Result<(), String> {
        match self.ir.verify() {
            Ok(()) => Ok(()),
            Err(error) => Err(format!("{error}\n{}", self.ir.display())),
        }
    }

    #[cfg(test)]
    fn instruction_count(&self) -> usize {
        self.ir.insts.len()
    }

    fn iconst(&mut self, ty: ScalarType, value: i64) -> Val {
        self.ir.push_value(Op::Iconst(value), ty)
    }

    fn f64const(&mut self, value: f64) -> Val {
        self.ir.push_value(Op::Fconst(value), ScalarType::F64)
    }

    fn iadd(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Iadd, left, right)
    }

    fn element_address(&mut self, base: Val, offset: Val) -> Val {
        self.binary(BinaryOp::ElementAddress, base, offset)
    }

    fn iadd_imm(&mut self, value: Val, imm: i64) -> Val {
        self.binary_imm(BinaryOp::Iadd, value, imm)
    }

    fn isub(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Isub, left, right)
    }

    fn imul(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Imul, left, right)
    }

    fn smul_high(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::SmulHigh, left, right)
    }

    fn imul_imm(&mut self, value: Val, imm: i64) -> Val {
        self.binary_imm(BinaryOp::Imul, value, imm)
    }

    fn ineg(&mut self, value: Val) -> Val {
        let ty = self.ir.ty(value);
        self.unary(UnaryOp::Ineg, ty, value)
    }

    fn sdiv(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Sdiv, left, right)
    }

    fn udiv(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Udiv, left, right)
    }

    fn srem(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Srem, left, right)
    }

    fn urem(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Urem, left, right)
    }

    fn band(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Band, left, right)
    }

    fn band_imm(&mut self, value: Val, imm: i64) -> Val {
        self.binary_imm(BinaryOp::Band, value, imm)
    }

    fn bor(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Bor, left, right)
    }

    fn bxor(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Bxor, left, right)
    }

    fn bxor_imm(&mut self, value: Val, imm: i64) -> Val {
        self.binary_imm(BinaryOp::Bxor, value, imm)
    }

    fn ishl(&mut self, value: Val, count: Val) -> Val {
        self.binary(BinaryOp::Ishl, value, count)
    }

    fn ushr(&mut self, value: Val, count: Val) -> Val {
        self.binary(BinaryOp::Ushr, value, count)
    }

    fn sshr(&mut self, value: Val, count: Val) -> Val {
        self.binary(BinaryOp::Sshr, value, count)
    }

    fn icmp(&mut self, cond: IntCC, left: Val, right: Val) -> Val {
        self.ir
            .push_value(Op::Icmp(cond, left, right), ScalarType::I8)
    }

    fn icmp_imm(&mut self, cond: IntCC, value: Val, imm: i64) -> Val {
        self.ir
            .push_value(Op::IcmpImm(cond, value, imm), ScalarType::I8)
    }

    fn select(&mut self, condition: Val, if_true: Val, if_false: Val) -> Val {
        let ty = self.ir.ty(if_true);
        self.ir
            .push_value(Op::Select(condition, if_true, if_false), ty)
    }

    fn uextend(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::Uextend, ty, value)
    }

    fn ireduce(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::Ireduce, ty, value)
    }

    fn bitcast(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::Bitcast, ty, value)
    }

    fn sadd_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Sadd, left, right)
    }

    fn uadd_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Uadd, left, right)
    }

    fn ssub_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Ssub, left, right)
    }

    fn usub_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Usub, left, right)
    }

    fn smul_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Smul, left, right)
    }

    fn umul_overflow(&mut self, left: Val, right: Val) -> (Val, Val) {
        self.overflow(OverflowOp::Umul, left, right)
    }

    fn inline_asm(
        &mut self,
        asm: &crate::inline_asm::MachineAsm,
        operands: &[Val],
        results: &[ScalarType],
    ) -> Vec<Val> {
        self.ir
            .push(Op::InlineAsm(asm.clone(), operands.to_vec()), results)
            .1
    }

    fn memory_access(
        &mut self,
        access: MemoryAccess,
        width: ScalarType,
        operands: &[Val],
    ) -> Option<Val> {
        let op = Op::Memory(access, width, operands.to_vec());
        if access.has_result() {
            Some(self.ir.push_value(op, ScalarType::I64))
        } else {
            self.ir.push_effect(op);
            None
        }
    }

    fn load(&mut self, ty: ScalarType, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Plain, ty, flags, address, offset)
    }

    fn uload8(&mut self, ty: ScalarType, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Uload8, ty, flags, address, offset)
    }

    fn sload8(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Sload8, ScalarType::I64, flags, address, offset)
    }

    fn uload16(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Uload16, ScalarType::I64, flags, address, offset)
    }

    fn sload16(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Sload16, ScalarType::I64, flags, address, offset)
    }

    fn uload32(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Uload32, ScalarType::I64, flags, address, offset)
    }

    fn sload32(&mut self, flags: MemFlags, address: Val, offset: i32) -> Val {
        self.load_kind(LoadKind::Sload32, ScalarType::I64, flags, address, offset)
    }

    fn store(&mut self, flags: MemFlags, value: Val, address: Val, offset: i32) {
        self.ir
            .push_effect(Op::Store(flags, value, address, offset));
    }

    fn fadd(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Fadd, left, right)
    }

    fn fsub(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Fsub, left, right)
    }

    fn fmul(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Fmul, left, right)
    }

    fn fdiv(&mut self, left: Val, right: Val) -> Val {
        self.binary(BinaryOp::Fdiv, left, right)
    }

    fn fneg(&mut self, value: Val) -> Val {
        let ty = self.ir.ty(value);
        self.unary(UnaryOp::Fneg, ty, value)
    }

    fn integer_bits(
        &mut self,
        method: aura_core::integer_bits::BitMethod,
        kind: aura_core::integer::IntegerKind,
        value: Val,
        count: Val,
    ) -> Val {
        self.ir
            .push_value(Op::IntegerBits(method, kind, value, count), ScalarType::I64)
    }

    fn fsqrt(&mut self, value: Val) -> Val {
        let ty = self.ir.ty(value);
        self.unary(UnaryOp::Fsqrt, ty, value)
    }

    fn fcmp(&mut self, cond: FloatCC, left: Val, right: Val) -> Val {
        self.ir
            .push_value(Op::Fcmp(cond, left, right), ScalarType::I8)
    }

    fn fpromote(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::Fpromote, ty, value)
    }

    fn fdemote(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::Fdemote, ty, value)
    }

    fn fcvt_from_uint(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::FcvtFromUint, ty, value)
    }

    fn fcvt_from_sint(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::FcvtFromSint, ty, value)
    }

    fn fcvt_to_sint(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::FcvtToSint, ty, value)
    }

    fn fcvt_to_uint(&mut self, ty: ScalarType, value: Val) -> Val {
        self.unary(UnaryOp::FcvtToUint, ty, value)
    }
}

fn built<T>(result: Result<T, BuilderError>) -> Result<T, String> {
    result.map_err(|error| format!("LLVM builder error: {error}"))
}

fn basic_type<'ctx>(context: &'ctx Context, ty: ScalarType) -> BasicTypeEnum<'ctx> {
    match ty {
        ScalarType::OverAligned { bytes, .. } => context.i8_type().array_type(bytes).into(),
        ScalarType::Inline { bytes, align } => {
            let element = match align {
                1 => context.i8_type(),
                2 => context.i16_type(),
                4 => context.i32_type(),
                8 => context.i64_type(),
                16 => context.i128_type(),
                _ => unreachable!("invalid inline array alignment"),
            };
            element.array_type(bytes / u32::from(align)).into()
        }
        ScalarType::I8 => context.i8_type().into(),
        ScalarType::I16 => context.i16_type().into(),
        ScalarType::I32 => context.i32_type().into(),
        ScalarType::I64 => context.i64_type().into(),
        ScalarType::F32 => context.f32_type().into(),
        ScalarType::F64 => context.f64_type().into(),
    }
}

fn function_type<'ctx>(context: &'ctx Context, signature: &Signature) -> FunctionType<'ctx> {
    let params = signature
        .params
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if matches!(ty, ScalarType::OverAligned { .. }) {
                return context.ptr_type(AddressSpace::default()).into();
            }
            // A struct in memory travels as a real pointer, which `byval`
            // and `sret` need.
            if matches!(ty, ScalarType::Inline { .. }) {
                return context.ptr_type(AddressSpace::default()).into();
            }
            match signature.indirects.iter().find(|(at, _)| *at == index) {
                Some((_, Indirect::Aggregate { element, count })) => {
                    basic_type(context, *element).array_type(*count).into()
                }
                Some(_) => context.ptr_type(AddressSpace::default()).into(),
                None => BasicMetadataTypeEnum::from(basic_type(context, *ty)),
            }
        })
        .collect::<Vec<_>>();
    // Both conventions lower to the C convention. A private Aura function
    // with many results returns them as one struct, which LLVM passes back
    // through memory when it does not fit the return registers.
    match (signature.call_conv, signature.returns.as_slice()) {
        (_, []) => context.void_type().fn_type(&params, false),
        (_, [single]) => basic_type(context, *single).fn_type(&params, false),
        (CallConv::Aura | CallConv::C, many) => {
            let fields = many
                .iter()
                .map(|ty| basic_type(context, *ty))
                .collect::<Vec<_>>();
            context.struct_type(&fields, false).fn_type(&params, false)
        }
    }
}

fn int_predicate(cond: IntCC) -> IntPredicate {
    match cond {
        IntCC::Equal => IntPredicate::EQ,
        IntCC::NotEqual => IntPredicate::NE,
        IntCC::SignedLessThan => IntPredicate::SLT,
        IntCC::SignedGreaterThanOrEqual => IntPredicate::SGE,
        IntCC::SignedGreaterThan => IntPredicate::SGT,
        IntCC::SignedLessThanOrEqual => IntPredicate::SLE,
        IntCC::UnsignedLessThan => IntPredicate::ULT,
        IntCC::UnsignedGreaterThanOrEqual => IntPredicate::UGE,
        IntCC::UnsignedGreaterThan => IntPredicate::UGT,
        IntCC::UnsignedLessThanOrEqual => IntPredicate::ULE,
    }
}

fn float_predicate(cond: FloatCC) -> FloatPredicate {
    match cond {
        FloatCC::Equal => FloatPredicate::OEQ,
        FloatCC::NotEqual => FloatPredicate::UNE,
        FloatCC::LessThan => FloatPredicate::OLT,
        FloatCC::LessThanOrEqual => FloatPredicate::OLE,
        FloatCC::GreaterThan => FloatPredicate::OGT,
        FloatCC::GreaterThanOrEqual => FloatPredicate::OGE,
    }
}

/// The alignment an access may assume: natural when it is trusted,
/// otherwise none, since the emitter's other accesses may be unaligned.
fn access_alignment(ty: ScalarType, flags: MemFlags) -> u32 {
    if !flags.trusted {
        return 1;
    }
    match ty {
        ScalarType::I8 => 1,
        ScalarType::I16 => 2,
        ScalarType::I32 | ScalarType::F32 => 4,
        ScalarType::OverAligned { align, .. } => u32::from(align),
        ScalarType::Inline { align, .. } => u32::from(align),
        ScalarType::I64 | ScalarType::F64 => 8,
    }
}

/// One run of a data object's contents: plain bytes or an address.
enum DataField {
    Bytes(usize, usize),
    Address(DataAddress),
}

/// The runs of `contents`, in order. An address takes eight bytes.
fn data_fields(name: &str, contents: &DataDescription) -> Result<Vec<DataField>, String> {
    let mut addresses = contents.addresses.clone();
    addresses.sort_by_key(|(offset, _)| *offset);
    let mut fields = Vec::new();
    let mut cursor = 0usize;
    for (offset, address) in addresses {
        let offset = offset as usize;
        if offset < cursor || offset + 8 > contents.bytes.len() {
            return Err(format!(
                "data `{name}` writes an address at offset {offset} outside its bytes"
            ));
        }
        if offset > cursor {
            fields.push(DataField::Bytes(cursor, offset));
        }
        fields.push(DataField::Address(address));
        cursor = offset + 8;
    }
    if cursor < contents.bytes.len() || fields.is_empty() {
        fields.push(DataField::Bytes(cursor, contents.bytes.len()));
    }
    Ok(fields)
}

/// The LLVM type of a data object: a byte array, or a packed struct of
/// byte arrays and pointers.
fn data_type<'ctx>(context: &'ctx Context, fields: &[DataField]) -> BasicTypeEnum<'ctx> {
    let types = fields
        .iter()
        .map(|field| match field {
            DataField::Bytes(start, end) => {
                context.i8_type().array_type((end - start) as u32).into()
            }
            DataField::Address(_) => context.ptr_type(AddressSpace::default()).into(),
        })
        .collect::<Vec<BasicTypeEnum<'ctx>>>();
    match (fields, types.as_slice()) {
        ([DataField::Bytes(..)], [bytes]) => *bytes,
        _ => context.struct_type(&types, true).into(),
    }
}

/// The module's functions and globals while its bodies are lowered.
struct ObjectLowerer<'ctx, 'm> {
    context: &'ctx Context,
    module: &'m Module<'ctx>,
    functions: Vec<FunctionValue<'ctx>>,
    globals: Vec<GlobalValue<'ctx>>,
    /// The functions whose bodies this unit lowers, in declaration order.
    bodies: Vec<usize>,
    debug: Option<DebugInfo<'ctx>>,
    /// Whether the object is written for RISC-V.
    riscv: bool,
}

/// The DWARF of a debug build's module, as its functions are lowered.
struct DebugInfo<'ctx> {
    builder: DebugInfoBuilder<'ctx>,
    unit: DICompileUnit<'ctx>,
    files: RefCell<HashMap<String, DIFile<'ctx>>>,
    types: RefCell<HashMap<(String, ScalarType, bool), DIType<'ctx>>>,
    runtime_value: std::cell::Cell<Option<DIType<'ctx>>>,
}

/// The DWARF version a debug build writes, which every lldb and gdb in use
/// reads.
const DWARF_VERSION: u64 = 4;

/// The DWARF name of the record type every runtime value's word is.
const RUNTIME_VALUE_TYPE: &str = "AuraValue";

/// The DWARF expression operation that places a slot's bits at an offset
/// of a variable, as LLVM numbers it: `DW_OP_LLVM_fragment`.
const DW_OP_LLVM_FRAGMENT: i64 = 0x1000;

/// The `DW_ATE` encodings of a variable's word.
const DW_ATE_BOOLEAN: u32 = 0x02;
const DW_ATE_FLOAT: u32 = 0x04;
const DW_ATE_SIGNED: u32 = 0x05;
const DW_ATE_UNSIGNED: u32 = 0x07;

impl<'ctx> DebugInfo<'ctx> {
    /// The compile unit of `module`, named for the first source file the
    /// object describes.
    fn new(context: &'ctx Context, module: &Module<'ctx>, object: &LlvmModule) -> Self {
        let path = object
            .functions
            .iter()
            .find_map(|decl| decl.source.as_ref())
            .map_or("aura", |source| source.path.as_str());
        let (directory, file) = split_source_path(path);
        let (builder, unit) = module.create_debug_info_builder(
            true,
            DWARFSourceLanguage::C,
            &file,
            &directory,
            "aura",
            false,
            "",
            0,
            "",
            DWARFEmissionKind::Full,
            0,
            false,
            false,
            "",
            "",
        );
        let i32_type = context.i32_type();
        module.add_basic_value_flag(
            "Debug Info Version",
            FlagBehavior::Warning,
            i32_type.const_int(u64::from(module.get_debug_metadata_version()), false),
        );
        module.add_basic_value_flag(
            "Dwarf Version",
            FlagBehavior::Warning,
            i32_type.const_int(DWARF_VERSION, false),
        );
        Self {
            builder,
            unit,
            files: RefCell::new(HashMap::new()),
            types: RefCell::new(HashMap::new()),
            runtime_value: std::cell::Cell::new(None),
        }
    }

    fn file(&self, path: &str) -> DIFile<'ctx> {
        *self
            .files
            .borrow_mut()
            .entry(path.to_string())
            .or_insert_with(|| {
                let (directory, file) = split_source_path(path);
                self.builder.create_file(&file, &directory)
            })
    }

    /// The subprogram of a function defined at `source`.
    fn subprogram(&self, source: &FunctionSource) -> DISubprogram<'ctx> {
        let file = self.file(&source.path);
        let ty = self
            .builder
            .create_subroutine_type(file, None, &[], DIFlags::ZERO);
        self.builder.create_function(
            self.unit.as_debug_info_scope(),
            &source.name,
            None,
            file,
            source.line,
            ty,
            false,
            true,
            source.line,
            DIFlags::ZERO,
            false,
        )
    }

    /// The width a debugger reads of `variable`'s word of `ty`. A flag lives
    /// in the low byte of its word, which every host Aura targets stores
    /// first.
    fn variable_bits(variable: &DebugVariable, ty: ScalarType) -> u64 {
        match variable.encoding {
            DebugEncoding::Bool => 8,
            _ => scalar_bits(ty),
        }
    }

    /// The record every runtime value's word is, as `RUNTIME_VALUE_TYPE`
    /// describes it.
    fn runtime_value_type(&self, bits: u64) -> DIType<'ctx> {
        if let Some(found) = self.runtime_value.get() {
            return found;
        }
        let file = self.unit.get_file();
        let scope = self.unit.as_debug_info_scope();
        let address = self
            .builder
            .create_basic_type("__aura_address", bits, DW_ATE_UNSIGNED, DIFlags::ZERO)
            .expect("the basic type has a name");
        let member = self.builder.create_member_type(
            scope,
            "address",
            file,
            0,
            bits,
            0,
            0,
            DIFlags::ZERO,
            address.as_type(),
        );
        let record = self
            .builder
            .create_struct_type(
                scope,
                RUNTIME_VALUE_TYPE,
                file,
                0,
                bits,
                0,
                DIFlags::ZERO,
                None,
                &[member.as_type()],
                0,
                None,
                RUNTIME_VALUE_TYPE,
            )
            .as_type();
        self.runtime_value.set(Some(record));
        record
    }

    /// The type a debugger reads `variable` as, held in a word of `ty`. A
    /// runtime value reads as a pointer to an opaque type of its Aura name.
    fn variable_type(&self, variable: &DebugVariable, ty: ScalarType) -> DIType<'ctx> {
        let value = variable.encoding == DebugEncoding::Value;
        let key = (variable.type_name.clone(), ty, value);
        if let Some(found) = self.types.borrow().get(&key) {
            return *found;
        }
        let bits = Self::variable_bits(variable, ty);
        let created = if value {
            // Every runtime value is one record type holding the value's
            // address, which the Aura formatter for lldb renders, under a
            // typedef of its Aura name. A record has no value of its own, so
            // a debugger shows only the rendering.
            let file = self.unit.get_file();
            let scope = self.unit.as_debug_info_scope();
            self.builder
                .create_typedef(
                    self.runtime_value_type(bits),
                    &variable.type_name,
                    file,
                    0,
                    scope,
                    0,
                )
                .as_type()
        } else {
            let (encoding, kind) = match variable.encoding {
                DebugEncoding::Signed => (DW_ATE_SIGNED, "signed"),
                DebugEncoding::Unsigned => (DW_ATE_UNSIGNED, "unsigned"),
                DebugEncoding::Float => (DW_ATE_FLOAT, "float"),
                DebugEncoding::Bool | DebugEncoding::Value => (DW_ATE_BOOLEAN, "bool"),
            };
            // lldb reads a C basic type by its name, so each size and
            // encoding has its own, and the Aura name is a typedef of it.
            let basic = self
                .builder
                .create_basic_type(
                    &format!("__aura_{kind}{bits}"),
                    bits,
                    encoding,
                    DIFlags::ZERO,
                )
                .expect("the basic type has a name");
            self.builder
                .create_typedef(
                    basic.as_type(),
                    &variable.type_name,
                    self.unit.get_file(),
                    0,
                    self.unit.as_debug_info_scope(),
                    0,
                )
                .as_type()
        };
        self.types.borrow_mut().insert(key, created);
        created
    }
}

/// The directory and file name of a source path, as DWARF splits them.
fn split_source_path(path: &str) -> (String, String) {
    let path = std::path::Path::new(path);
    let file = path
        .file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned();
    let directory = path
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default();
    (directory, file)
}

/// The width of a word of `ty`.
fn scalar_bits(ty: ScalarType) -> u64 {
    match ty {
        ScalarType::OverAligned { bytes, .. } => u64::from(bytes) * 8,
        ScalarType::Inline { bytes, .. } => u64::from(bytes) * 8,
        ScalarType::I8 => 8,
        ScalarType::I16 => 16,
        ScalarType::I32 | ScalarType::F32 => 32,
        ScalarType::I64 | ScalarType::F64 => 64,
    }
}

impl<'ctx, 'm> ObjectLowerer<'ctx, 'm> {
    /// Declares every function and data object of `object` in `module`, as
    /// `unit` of `partition` holds it.
    fn new(
        context: &'ctx Context,
        module: &'m Module<'ctx>,
        object: &LlvmModule,
        partition: &Partition,
        unit: usize,
        debug: Option<DebugInfo<'ctx>>,
    ) -> Result<Self, String> {
        let uwtable = context
            .create_enum_attribute(Attribute::get_named_enum_kind_id("uwtable"), UWTABLE_ASYNC);
        let probe_stack = context.create_string_attribute(PROBE_STACK.0, PROBE_STACK.1);
        // A read-only runtime helper only reads memory, cannot unwind, and
        // returns, so LLVM may merge calls with no intervening writes while
        // preserving ordering across side-effecting runtime boundaries.
        let read_only =
            [("memory", MEMORY_READ), ("nounwind", 0), ("willreturn", 0)].map(|(name, value)| {
                context.create_enum_attribute(Attribute::get_named_enum_kind_id(name), value)
            });
        let always_inline =
            context.create_enum_attribute(Attribute::get_named_enum_kind_id("alwaysinline"), 0);
        let cold = ["cold", "noinline"]
            .map(|name| context.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0));
        let no_unwind =
            context.create_enum_attribute(Attribute::get_named_enum_kind_id("nounwind"), 0);
        let no_red_zone =
            context.create_enum_attribute(Attribute::get_named_enum_kind_id("noredzone"), 0);
        let no_builtins = context.create_string_attribute("no-builtins", "");
        let mut bodies = Vec::new();
        let functions = object
            .functions
            .iter()
            .enumerate()
            .map(|(index, decl)| {
                let local = decl.linkage == Linkage::Local;
                let placement = partition.function(unit, index);
                let (linkage, hidden) = match placement {
                    Placement::Private if local => (LlvmLinkage::Internal, false),
                    Placement::Private => (LlvmLinkage::External, false),
                    Placement::Shared => (LlvmLinkage::External, local),
                    Placement::Copy => (LlvmLinkage::AvailableExternally, local),
                    // A body here means another unit defines it.
                    Placement::Elsewhere => (LlvmLinkage::External, local && decl.body.is_some()),
                };
                let function = module.add_function(
                    &decl.name,
                    function_type(context, &decl.signature),
                    Some(linkage),
                );
                if hidden {
                    function
                        .as_global_value()
                        .set_visibility(GlobalVisibility::Hidden);
                }
                if placement != Placement::Elsewhere {
                    // A freestanding object has no unwinder and no guard
                    // page, so it carries no unwind table and no probe.
                    if object.freestanding.is_none() {
                        function.add_attribute(AttributeLoc::Function, uwtable);
                        function.add_attribute(AttributeLoc::Function, probe_stack);
                    } else {
                        function.add_attribute(AttributeLoc::Function, no_unwind);
                        if object.freestanding == Some(super::FreestandingTarget::X86_64) {
                            function.add_attribute(AttributeLoc::Function, no_red_zone);
                        }
                    }
                    bodies.push(index);
                }
                if decl.weak_routine {
                    function.set_linkage(LlvmLinkage::WeakAny);
                    function.add_attribute(AttributeLoc::Function, no_builtins);
                    // A fallback stays a plain byte loop: small, and with
                    // no vector code.
                    for name in ["minsize", "optsize"] {
                        function.add_attribute(
                            AttributeLoc::Function,
                            context
                                .create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0),
                        );
                    }
                }
                if decl.name == crate::runtime_abi::RECOVER_SET_JUMP {
                    // The call returns a second time when a recovered
                    // call traps, so its caller keeps every value it
                    // needs afterwards where the first return left it.
                    function.add_attribute(
                        AttributeLoc::Function,
                        context.create_enum_attribute(
                            Attribute::get_named_enum_kind_id("returns_twice"),
                            0,
                        ),
                    );
                }
                if decl.read_only {
                    for attribute in &read_only {
                        function.add_attribute(AttributeLoc::Function, *attribute);
                    }
                }
                if decl.inline {
                    function.add_attribute(AttributeLoc::Function, always_inline);
                }
                if decl.cold {
                    for attribute in &cold {
                        function.add_attribute(AttributeLoc::Function, *attribute);
                    }
                }
                function
            })
            .collect::<Vec<_>>();
        // Every global exists before any initializer, since data may hold
        // the address of data declared after it.
        let mut globals = Vec::new();
        let mut initialized = Vec::new();
        for (index, decl) in object.data.iter().enumerate() {
            let local = decl.linkage == Linkage::Local;
            let placement = partition.data(unit, index);
            let global = match &decl.contents {
                Some(contents) => {
                    let fields = data_fields(&decl.name, contents)?;
                    let global = module.add_global(data_type(context, &fields), None, &decl.name);
                    global.set_constant(!decl.writable);
                    let (linkage, hidden) = match placement {
                        Placement::Private if local => (LlvmLinkage::Internal, false),
                        Placement::Private => (LlvmLinkage::External, false),
                        Placement::Shared => (LlvmLinkage::External, local),
                        Placement::Copy => (LlvmLinkage::AvailableExternally, local),
                        Placement::Elsewhere => (LlvmLinkage::External, local),
                    };
                    global.set_linkage(linkage);
                    if hidden {
                        global.set_visibility(GlobalVisibility::Hidden);
                    }
                    global.set_alignment(contents.align.unwrap_or(1) as u32);
                    if placement != Placement::Elsewhere {
                        initialized.push((index, fields));
                    }
                    global
                }
                None => {
                    let global =
                        module.add_global(context.i8_type().array_type(0), None, &decl.name);
                    global.set_linkage(LlvmLinkage::External);
                    global
                }
            };
            globals.push(global);
        }
        let retained = initialized
            .iter()
            .filter(|(index, _)| {
                object.data[*index]
                    .contents
                    .as_ref()
                    .is_some_and(|data| data.preserve_address)
            })
            .map(|(index, _)| globals[*index].as_pointer_value())
            .collect::<Vec<_>>();
        if !retained.is_empty() {
            let pointers = context
                .ptr_type(AddressSpace::default())
                .const_array(&retained);
            let used = module.add_global(pointers.get_type(), None, "llvm.compiler.used");
            used.set_linkage(LlvmLinkage::Appending);
            used.set_section(Some("llvm.metadata"));
            used.set_initializer(&pointers);
        }
        let lowerer = Self {
            context,
            module,
            functions,
            globals,
            bodies,
            debug,
            riscv: object.freestanding == Some(super::FreestandingTarget::Riscv64),
        };
        for (index, fields) in initialized {
            if let Some(contents) = &object.data[index].contents {
                lowerer.globals[index]
                    .set_initializer(&lowerer.data_initializer(contents, &fields));
            }
        }
        Ok(lowerer)
    }

    /// The bytes of a data object, with the addresses it holds written in.
    fn data_initializer(
        &self,
        contents: &DataDescription,
        fields: &[DataField],
    ) -> BasicValueEnum<'ctx> {
        let values = fields
            .iter()
            .map(|field| match field {
                DataField::Bytes(start, end) => self
                    .context
                    .const_string(&contents.bytes[*start..*end], false)
                    .into(),
                DataField::Address(DataAddress::Function(function)) => self.functions
                    [function.0 as usize]
                    .as_global_value()
                    .as_pointer_value()
                    .into(),
                DataField::Address(DataAddress::Data(data)) => {
                    self.globals[data.0 as usize].as_pointer_value().into()
                }
            })
            .collect::<Vec<BasicValueEnum<'ctx>>>();
        match (fields, values.as_slice()) {
            ([DataField::Bytes(..)], [bytes]) => *bytes,
            _ => self.context.const_struct(&values, true).into(),
        }
    }

    fn lower_bodies(&self, object: &LlvmModule) -> Result<(), String> {
        for index in &self.bodies {
            let decl = &object.functions[*index];
            if decl
                .machine
                .as_ref()
                .is_some_and(|attrs| attrs.naked.is_some())
            {
                continue;
            }
            if let Some(body) = &decl.body {
                let mut lowerer = FunctionLowerer::new(self, self.functions[*index], body);
                if let (Some(debug), Some(source)) = (&self.debug, &decl.source) {
                    let subprogram = debug.subprogram(source);
                    self.functions[*index].set_subprogram(subprogram);
                    lowerer.scope = Some(FunctionScope {
                        subprogram,
                        file: debug.file(&source.path),
                        line: source.line,
                    });
                }
                lowerer.lower()?;
            }
        }
        Ok(())
    }
}

/// The LLVM values of one function body while it is lowered.
struct FunctionLowerer<'ctx, 'm, 'o> {
    object: &'o ObjectLowerer<'ctx, 'm>,
    context: &'ctx Context,
    function: FunctionValue<'ctx>,
    ir: &'o FunctionIr,
    builder: Builder<'ctx>,
    values: Vec<Option<BasicValueEnum<'ctx>>>,
    blocks: HashMap<u32, BasicBlock<'ctx>>,
    phis: HashMap<u32, Vec<PhiValue<'ctx>>>,
    vars: BTreeMap<u32, (PointerValue<'ctx>, BasicTypeEnum<'ctx>)>,
    slots: Vec<PointerValue<'ctx>>,
    trap_block: Option<BasicBlock<'ctx>>,
    /// The function's DWARF, in a debug build.
    scope: Option<FunctionScope<'ctx>>,
    /// The dominator tree of a body with a loop to unroll (see
    /// [`Self::hint_unroll`]).
    unrolled: Option<HashMap<u32, u32>>,
    /// The node of each such loop, by its header.
    unroll_nodes: std::cell::RefCell<HashMap<u32, inkwell::llvm_sys::prelude::LLVMMetadataRef>>,
}

/// Where a debug build's function is defined.
#[derive(Clone, Copy)]
struct FunctionScope<'ctx> {
    subprogram: DISubprogram<'ctx>,
    file: DIFile<'ctx>,
    line: u32,
}

impl<'ctx, 'm, 'o> FunctionLowerer<'ctx, 'm, 'o> {
    fn new(
        object: &'o ObjectLowerer<'ctx, 'm>,
        function: FunctionValue<'ctx>,
        ir: &'o FunctionIr,
    ) -> Self {
        let context = object.context;
        Self {
            object,
            context,
            function,
            ir,
            builder: context.create_builder(),
            values: vec![None; ir.values.len()],
            blocks: HashMap::new(),
            phis: HashMap::new(),
            vars: BTreeMap::new(),
            slots: Vec::new(),
            trap_block: None,
            scope: None,
            unrolled: ir
                .layout
                .iter()
                .any(|block| ir.blocks[*block as usize].unrolled != 0)
                .then(|| ir.dominators(ir.layout[0])),
            unroll_nodes: std::cell::RefCell::default(),
        }
    }

    /// Makes the instructions built next carry `location`, or the line of
    /// the function's `def` before its first statement. A function with no
    /// DWARF carries none.
    fn set_location(&self, location: Option<(u32, u32)>) {
        let (Some(scope), Some(debug)) = (self.scope, &self.object.debug) else {
            return;
        };
        let (line, column) = location.unwrap_or((scope.line, 0));
        let location = debug.builder.create_debug_location(
            self.context,
            line,
            column,
            scope.subprogram.as_debug_info_scope(),
            None,
        );
        self.builder.set_current_debug_location(location);
    }

    /// Declares the variables a debugger shows at their slots, at the end
    /// of `entry`. A record's fields each declare their part of it.
    fn declare_debug_vars(&self, entry: BasicBlock<'ctx>) {
        let (Some(scope), Some(debug)) = (self.scope, &self.object.debug) else {
            return;
        };
        let function_scope: DIScope<'ctx> = scope.subprogram.as_debug_info_scope();
        let location =
            debug
                .builder
                .create_debug_location(self.context, scope.line, 0, function_scope, None);
        let auto_variable = |name: &str, ty: DIType<'ctx>| {
            debug.builder.create_auto_variable(
                function_scope,
                name,
                scope.file,
                scope.line,
                ty,
                true,
                DIFlags::ZERO,
                0,
            )
        };
        for (var, variable) in &self.ir.debug_vars {
            let (Some((slot, _)), Some(ty)) = (self.vars.get(var), self.ir.vars.get(var)) else {
                continue;
            };
            let info = auto_variable(&variable.name, debug.variable_type(variable, *ty));
            self.declare(debug, *slot, info, Vec::new(), location, entry);
        }
        for record in &self.ir.debug_records {
            let mut members = Vec::new();
            let mut parts = Vec::new();
            let mut offset = 0u64;
            for (var, field) in &record.fields {
                let (Some((slot, _)), Some(ty)) = (self.vars.get(&var.0), self.ir.vars.get(&var.0))
                else {
                    continue;
                };
                let field_type = debug.variable_type(field, *ty);
                let bits = DebugInfo::variable_bits(field, *ty);
                members.push(
                    debug
                        .builder
                        .create_member_type(
                            function_scope,
                            &field.name,
                            scope.file,
                            0,
                            bits,
                            0,
                            offset,
                            DIFlags::ZERO,
                            field_type,
                        )
                        .as_type(),
                );
                parts.push((*slot, offset, bits));
                offset += bits;
            }
            let record_type = debug.builder.create_struct_type(
                function_scope,
                &record.type_name,
                scope.file,
                0,
                offset,
                0,
                DIFlags::ZERO,
                None,
                &members,
                0,
                None,
                "",
            );
            let info = auto_variable(&record.name, record_type.as_type());
            // A record of one field is wholly that field's slot, which LLVM
            // takes only without a fragment.
            let whole = parts.len() == 1;
            for (slot, offset, bits) in parts {
                let fragment = if whole {
                    Vec::new()
                } else {
                    vec![DW_OP_LLVM_FRAGMENT, offset as i64, bits as i64]
                };
                self.declare(debug, slot, info, fragment, location, entry);
            }
        }
    }

    /// Declares that `slot` holds `info`, or the part of it `expression`
    /// names, at the end of `entry`.
    fn declare(
        &self,
        debug: &DebugInfo<'ctx>,
        slot: PointerValue<'ctx>,
        info: DILocalVariable<'ctx>,
        expression: Vec<i64>,
        location: DILocation<'ctx>,
        entry: BasicBlock<'ctx>,
    ) {
        let expression = debug.builder.create_expression(expression);
        // inkwell's `insert_declare_at_end` treats the debug record LLVM
        // returns as an instruction, which it is not since LLVM 19.
        // SAFETY: every handle is live in this thread's context, and the
        // record LLVM inserts is owned by `entry`.
        unsafe {
            inkwell::llvm_sys::debuginfo::LLVMDIBuilderInsertDeclareRecordAtEnd(
                debug.builder.as_mut_ptr(),
                slot.as_value_ref(),
                info.as_mut_ptr(),
                expression.as_mut_ptr(),
                location.as_mut_ptr(),
                entry.as_mut_ptr(),
            );
        }
    }

    fn lower(mut self) -> Result<(), String> {
        let context = self.context;
        let entry = context.append_basic_block(self.function, "entry");
        for block in &self.ir.layout {
            let basic_block = context.append_basic_block(self.function, &format!("block{block}"));
            self.blocks.insert(*block, basic_block);
        }
        // Variables and stack slots live in the entry block, so mem2reg can
        // promote the variables. A variable read before any write reads
        // zero.
        self.builder.position_at_end(entry);
        self.set_location(None);
        for (var, ty) in &self.ir.vars {
            let llvm_ty = basic_type(context, *ty);
            if let Some(index) = self.ir.borrowed_arrays.get(var) {
                let pointer = self
                    .function
                    .get_nth_param(*index as u32)
                    .unwrap()
                    .into_pointer_value();
                self.vars.insert(*var, (pointer, llvm_ty));
                continue;
            }
            let slot = built(self.builder.build_alloca(llvm_ty, &format!("var{var}")))?;
            if let ScalarType::OverAligned { align, .. } = ty {
                slot.as_instruction_value()
                    .expect("an alloca is an instruction")
                    .set_alignment(u32::from(*align))
                    .map_err(|_| "invalid fixed array variable alignment")?;
            }
            built(self.builder.build_store(slot, llvm_ty.const_zero()))?;
            self.vars.insert(*var, (slot, llvm_ty));
        }
        for (size, align_shift) in &self.ir.slots {
            let slot = built(
                self.builder
                    .build_alloca(context.i8_type().array_type(*size), "slot"),
            )?;
            if let Some(instruction) = slot.as_instruction_value() {
                let _ = instruction.set_alignment(1u32 << align_shift);
            }
            self.slots.push(slot);
        }
        self.declare_debug_vars(entry);
        for block in &self.ir.layout {
            self.builder.position_at_end(self.blocks[block]);
            let mut phis = Vec::new();
            for param in &self.ir.blocks[*block as usize].params {
                let phi = built(
                    self.builder
                        .build_phi(basic_type(context, self.ir.ty(*param)), ""),
                )?;
                self.values[param.0 as usize] = Some(phi.as_basic_value());
                phis.push(phi);
            }
            self.phis.insert(*block, phis);
        }
        self.builder.position_at_end(entry);
        match self.ir.layout.first() {
            Some(first) => {
                if self.ir.params_block.is_some_and(|block| block != *first) {
                    return Err("the function parameters are not the entry block's".to_string());
                }
                let params = self.function.get_params();
                let params = self.load_array_parameters(params)?;
                if self.ir.params_block.is_some() {
                    let phis = &self.phis[first];
                    if phis.len() != params.len() {
                        return Err(
                            "the entry block takes other parameters than the function".to_string()
                        );
                    }
                    for (phi, param) in phis.iter().zip(&params) {
                        phi.add_incoming(&[(param as &dyn BasicValue<'ctx>, entry)]);
                    }
                }
                built(self.builder.build_unconditional_branch(self.blocks[first]))?;
            }
            None => {
                built(self.builder.build_unreachable())?;
            }
        }
        for block in &self.ir.layout {
            self.builder.position_at_end(self.blocks[block]);
            for inst in &self.ir.blocks[*block as usize].insts {
                let inst = &self.ir.insts[*inst as usize];
                self.set_location(inst.location);
                self.lower_inst(inst)?;
                if inst.op.is_terminator() {
                    break;
                }
            }
        }
        Ok(())
    }

    fn value(&self, value: Val) -> Result<BasicValueEnum<'ctx>, String> {
        match self.values.get(value.0 as usize).copied().flatten() {
            Some(lowered) => Ok(lowered),
            None => Err(format!("value v{} is used before it is defined", value.0)),
        }
    }

    fn int(&self, value: Val) -> Result<IntValue<'ctx>, String> {
        match self.value(value)? {
            BasicValueEnum::IntValue(int) => Ok(int),
            other => Err(format!("value v{} is not an integer: {other:?}", value.0)),
        }
    }

    fn values(&self, values: &[Val]) -> Result<Vec<BasicValueEnum<'ctx>>, String> {
        values.iter().map(|value| self.value(*value)).collect()
    }

    fn args(&self, values: &[Val]) -> Result<Vec<BasicMetadataValueEnum<'ctx>>, String> {
        if values
            .iter()
            .any(|v| matches!(self.ir.ty(*v), ScalarType::OverAligned { .. }))
        {
            return self.array_arguments(values);
        }
        if values
            .iter()
            .any(|v| matches!(self.ir.ty(*v), ScalarType::Inline { .. }))
        {
            return self.array_arguments(values);
        }
        Ok(self
            .values(values)?
            .into_iter()
            .map(BasicMetadataValueEnum::from)
            .collect())
    }

    fn define(&mut self, inst: &InstIr, value: BasicValueEnum<'ctx>) {
        if let Some(result) = inst.results.first() {
            self.values[result.0 as usize] = Some(value);
        }
    }

    /// Compare all lanes at once. On a little-endian target the first
    /// byte becomes bit zero, so a sentinel in bit 16 also handles a miss.
    fn find_byte16(
        &self,
        pointer: PointerValue<'ctx>,
        needle: IntValue<'ctx>,
    ) -> Result<IntValue<'ctx>, String> {
        let byte = self.context.i8_type();
        let word = self.context.i32_type();
        let lanes = byte.vec_type(16);
        let loaded = built(self.builder.build_load(lanes, pointer, ""))?;
        loaded
            .as_instruction_value()
            .ok_or("missing byte search load")?
            .set_alignment(1)
            .map_err(|_| "invalid byte search alignment")?;
        let needle = built(self.builder.build_int_truncate(needle, byte, ""))?;
        let first = built(self.builder.build_insert_element(
            lanes.const_zero(),
            needle,
            word.const_zero(),
            "",
        ))?;
        let repeated = built(self.builder.build_shuffle_vector(
            first,
            first,
            word.vec_type(16).const_zero(),
            "",
        ))?;
        let matches = built(self.builder.build_int_compare(
            IntPredicate::EQ,
            loaded.into_vector_value(),
            repeated,
            "",
        ))?;
        let mask = built(
            self.builder
                .build_bit_cast(matches, self.context.i16_type(), ""),
        )?
        .into_int_value();
        let bits = built(self.builder.build_int_z_extend(mask, word, ""))?;
        let sentinel = built(
            self.builder
                .build_or(bits, word.const_int(1 << 16, false), ""),
        )?;
        let cttz = Intrinsic::find("llvm.cttz")
            .and_then(|op| op.get_declaration(self.object.module, &[word.into()]))
            .ok_or_else(|| "LLVM has no llvm.cttz intrinsic".to_string())?;
        let call = built(self.builder.build_call(
            cttz,
            &[
                sentinel.into(),
                self.context.bool_type().const_int(1, false).into(),
            ],
            "",
        ))?;
        let Some(BasicValueEnum::IntValue(index)) = call.try_as_basic_value().basic() else {
            return Err("llvm.cttz returned no integer".into());
        };
        built(
            self.builder
                .build_int_z_extend(index, self.context.i64_type(), ""),
        )
    }

    /// Lowers one memory access. A result is zero-extended
    /// to a word.
    fn memory_access(
        &self,
        access: MemoryAccess,
        width: ScalarType,
        operands: &[Val],
    ) -> Result<Option<IntValue<'ctx>>, String> {
        const ORDER: AtomicOrdering = AtomicOrdering::SequentiallyConsistent;
        if access == MemoryAccess::Fence {
            built(self.builder.build_fence(ORDER, false, ""))?;
            return Ok(None);
        }
        if let MemoryAccess::Ordered(op, success, failure) = access {
            return self.ordered_atomic(op, success, failure, width, operands);
        }
        let ty = self.int_type(width);
        let natural = ty.get_bit_width() / 8;
        let pointer = built(self.builder.build_int_to_ptr(
            self.int(operands[0])?,
            self.context.ptr_type(AddressSpace::default()),
            "",
        ))?;
        let narrow = |index: usize| -> Result<IntValue<'ctx>, String> {
            let word = self.int(operands[index])?;
            if natural == 8 {
                Ok(word)
            } else {
                built(self.builder.build_int_truncate(word, ty, ""))
            }
        };
        let widen = |value: IntValue<'ctx>| -> Result<Option<IntValue<'ctx>>, String> {
            if natural == 8 {
                Ok(Some(value))
            } else {
                built(
                    self.builder
                        .build_int_z_extend(value, self.context.i64_type(), ""),
                )
                .map(Some)
            }
        };
        let problem = |error: &'static str| move |_| error.to_string();
        match access {
            MemoryAccess::Read | MemoryAccess::VolatileRead | MemoryAccess::AtomicLoad => {
                let loaded = built(self.builder.build_load(ty, pointer, ""))?;
                let instruction = loaded
                    .as_instruction_value()
                    .ok_or("a memory read is not an instruction")?;
                match access {
                    MemoryAccess::Read => {
                        instruction
                            .set_alignment(1)
                            .map_err(problem("a read takes an alignment"))?;
                    }
                    MemoryAccess::VolatileRead => {
                        instruction
                            .set_alignment(natural)
                            .map_err(problem("a read takes an alignment"))?;
                        instruction
                            .set_volatile(true)
                            .map_err(problem("a read can be volatile"))?;
                    }
                    _ => {
                        instruction
                            .set_alignment(natural)
                            .map_err(problem("a read takes an alignment"))?;
                        instruction
                            .set_atomic_ordering(ORDER)
                            .map_err(problem("a read can be atomic"))?;
                    }
                }
                widen(loaded.into_int_value())
            }
            MemoryAccess::Write | MemoryAccess::VolatileWrite | MemoryAccess::AtomicStore => {
                let stored = built(self.builder.build_store(pointer, narrow(1)?))?;
                match access {
                    MemoryAccess::Write => {
                        stored
                            .set_alignment(1)
                            .map_err(problem("a write takes an alignment"))?;
                    }
                    MemoryAccess::VolatileWrite => {
                        stored
                            .set_alignment(natural)
                            .map_err(problem("a write takes an alignment"))?;
                        stored
                            .set_volatile(true)
                            .map_err(problem("a write can be volatile"))?;
                    }
                    _ => {
                        stored
                            .set_alignment(natural)
                            .map_err(problem("a write takes an alignment"))?;
                        stored
                            .set_atomic_ordering(ORDER)
                            .map_err(problem("a write can be atomic"))?;
                    }
                }
                Ok(None)
            }
            MemoryAccess::AtomicSwap | MemoryAccess::AtomicAdd => {
                let op = if access == MemoryAccess::AtomicSwap {
                    AtomicRMWBinOp::Xchg
                } else {
                    AtomicRMWBinOp::Add
                };
                let previous = built(self.builder.build_atomicrmw(op, pointer, narrow(1)?, ORDER))?;
                widen(previous)
            }
            MemoryAccess::AtomicCompareExchange => {
                let pair = built(self.builder.build_cmpxchg(
                    pointer,
                    narrow(1)?,
                    narrow(2)?,
                    ORDER,
                    ORDER,
                ))?;
                let previous = built(self.builder.build_extract_value(pair, 0, ""))?;
                widen(previous.into_int_value())
            }
            MemoryAccess::FindByte16 => self.find_byte16(pointer, self.int(operands[1])?).map(Some),
            MemoryAccess::WideCopy {
                volatile_read,
                volatile_write,
            } => {
                let dst = built(self.builder.build_int_to_ptr(
                    self.int(operands[1])?,
                    self.context.ptr_type(AddressSpace::default()),
                    "",
                ))?;
                let value = built(
                    self.builder
                        .build_load(self.context.i128_type(), pointer, ""),
                )?;
                let read = value.as_instruction_value().ok_or("missing wide load")?;
                read.set_alignment(if volatile_read { 16 } else { 1 })
                    .map_err(problem("invalid wide load alignment"))?;
                read.set_volatile(volatile_read)
                    .map_err(problem("invalid wide load volatility"))?;
                let write = built(self.builder.build_store(dst, value))?;
                write
                    .set_alignment(if volatile_write { 16 } else { 1 })
                    .map_err(problem("invalid wide store alignment"))?;
                write
                    .set_volatile(volatile_write)
                    .map_err(problem("invalid wide store volatility"))?;
                Ok(None)
            }
            MemoryAccess::PointerOffset => {
                let displacement = built(self.builder.build_int_mul(
                    self.int(operands[1])?,
                    self.int(operands[2])?,
                    "",
                ))?;
                built(
                    self.builder
                        .build_int_add(self.int(operands[0])?, displacement, ""),
                )
                .map(Some)
            }
            MemoryAccess::Ordered(op, success, failure) => {
                self.ordered_atomic(op, success, failure, width, operands)
            }
            MemoryAccess::Fence => unreachable!("a fence was lowered above"),
        }
    }

    fn int_type(&self, ty: ScalarType) -> IntType<'ctx> {
        match ty {
            ScalarType::I8 => self.context.i8_type(),
            ScalarType::I16 => self.context.i16_type(),
            ScalarType::I32 => self.context.i32_type(),
            _ => self.context.i64_type(),
        }
    }

    fn result_type(&self, inst: &InstIr) -> ScalarType {
        inst.results
            .first()
            .map(|result| self.ir.ty(*result))
            .unwrap_or(ScalarType::I64)
    }

    /// An `i1` flag widened to the `I8` the interface's comparisons yield.
    fn flag(&self, flag: IntValue<'ctx>) -> Result<BasicValueEnum<'ctx>, String> {
        Ok(built(
            self.builder
                .build_int_z_extend(flag, self.context.i8_type(), ""),
        )?
        .into())
    }

    /// Whether an integer is nonzero, as `brif` and `select` test it.
    fn truth(&self, value: Val) -> Result<IntValue<'ctx>, String> {
        let value = self.int(value)?;
        built(self.builder.build_int_compare(
            IntPredicate::NE,
            value,
            value.get_type().const_zero(),
            "",
        ))
    }

    fn trap_block(&mut self) -> Result<BasicBlock<'ctx>, String> {
        if let Some(block) = self.trap_block {
            return Ok(block);
        }
        let resume = self.builder.get_insert_block();
        let block = self.context.append_basic_block(self.function, "trap");
        self.builder.position_at_end(block);
        self.build_trap()?;
        if let Some(resume) = resume {
            self.builder.position_at_end(resume);
        }
        self.trap_block = Some(block);
        Ok(block)
    }

    fn build_trap(&self) -> Result<(), String> {
        let trap = Intrinsic::find("llvm.trap")
            .and_then(|intrinsic| intrinsic.get_declaration(self.object.module, &[]))
            .ok_or_else(|| "LLVM has no `llvm.trap` intrinsic".to_string())?;
        built(self.builder.build_call(trap, &[], ""))?;
        built(self.builder.build_unreachable())?;
        Ok(())
    }

    /// Traps when `condition` holds, as a checked division does.
    fn trap_if(&mut self, condition: IntValue<'ctx>) -> Result<(), String> {
        let trap = self.trap_block()?;
        let resume = self.context.append_basic_block(self.function, "");
        built(
            self.builder
                .build_conditional_branch(condition, trap, resume),
        )?;
        self.builder.position_at_end(resume);
        Ok(())
    }

    fn address(&self, address: Val, offset: i32) -> Result<PointerValue<'ctx>, String> {
        let element = self.ir.value_defs[address.0 as usize]
            .map(|inst| &self.ir.insts[inst as usize].op)
            .and_then(|op| match op {
                Op::Binary(BinaryOp::ElementAddress, base, index) => Some((*base, *index)),
                _ => None,
            });
        let pointer = match element {
            // An element's address is a GEP from the storage's address,
            // which scalar evolution follows through a loop. An integer
            // sum turned into a pointer is opaque to it.
            Some((base, index)) => {
                let base = built(self.builder.build_int_to_ptr(
                    self.int(base)?,
                    self.context.ptr_type(AddressSpace::default()),
                    "",
                ))?;
                // SAFETY: a byte offset from an integer address needs no
                // bounds; the GEP is not `inbounds`.
                built(unsafe {
                    self.builder
                        .build_gep(self.context.i8_type(), base, &[self.int(index)?], "")
                })?
            }
            None => built(self.builder.build_int_to_ptr(
                self.int(address)?,
                self.context.ptr_type(AddressSpace::default()),
                "",
            ))?,
        };
        if offset == 0 {
            return Ok(pointer);
        }
        let offset = self
            .context
            .i64_type()
            .const_int(offset as i64 as u64, true);
        // SAFETY: a byte offset from an integer address needs no bounds; the
        // GEP is not `inbounds`.
        built(unsafe {
            self.builder
                .build_gep(self.context.i8_type(), pointer, &[offset], "")
        })
    }

    fn pointer_to_int(&self, pointer: PointerValue<'ctx>) -> Result<BasicValueEnum<'ctx>, String> {
        Ok(built(
            self.builder
                .build_ptr_to_int(pointer, self.context.i64_type(), ""),
        )?
        .into())
    }

    fn branch_args(&self, target: Blk, args: &[Val]) -> Result<(), String> {
        let current = self
            .builder
            .get_insert_block()
            .ok_or_else(|| "the LLVM builder has no block".to_string())?;
        let phis = self
            .phis
            .get(&target.0)
            .ok_or_else(|| format!("block{} has no instructions", target.0))?;
        if phis.len() != args.len() {
            return Err(format!(
                "block{} takes {} arguments, not {}",
                target.0,
                phis.len(),
                args.len()
            ));
        }
        for (phi, arg) in phis.iter().zip(args) {
            let arg = self.value(*arg)?;
            phi.add_incoming(&[(&arg as &dyn BasicValue<'ctx>, current)]);
        }
        Ok(())
    }

    fn call_results(
        &mut self,
        inst: &InstIr,
        call: inkwell::values::CallSiteValue<'ctx>,
    ) -> Result<(), String> {
        let returned = call.try_as_basic_value();
        match inst.results.as_slice() {
            [] => Ok(()),
            [single] => match returned.basic() {
                Some(value) => {
                    self.values[single.0 as usize] = Some(value);
                    Ok(())
                }
                None => Err("a call that returns a value returned none".to_string()),
            },
            many => {
                let Some(BasicValueEnum::StructValue(returned)) = returned.basic() else {
                    return Err("a call that returns many values returned no struct".to_string());
                };
                for (index, result) in many.iter().enumerate() {
                    let value =
                        built(self.builder.build_extract_value(returned, index as u32, ""))?;
                    self.values[result.0 as usize] = Some(value);
                }
                Ok(())
            }
        }
    }

    fn lower_inst(&mut self, inst: &InstIr) -> Result<(), String> {
        let context = self.context;
        match &inst.op {
            Op::InlineAsm(asm, inputs) => self.lower_inline_asm(inst, asm, inputs)?,
            Op::Nop => {}
            Op::Copy(value) => {
                let value = self.value(*value)?;
                self.define(inst, value);
            }
            Op::Iconst(0) if matches!(self.result_type(inst), ScalarType::OverAligned { .. }) => {
                self.define(
                    inst,
                    basic_type(context, self.result_type(inst)).const_zero(),
                );
            }
            Op::Iconst(0) if matches!(self.result_type(inst), ScalarType::Inline { .. }) => {
                self.define(
                    inst,
                    basic_type(context, self.result_type(inst)).const_zero(),
                );
            }
            Op::ArrayBorrow(value, _) => {
                self.define(inst, self.value(*value)?);
            }
            Op::VarAddr(var) => {
                let (slot, _) = self.vars[&var.0];
                let address = self.pointer_to_int(slot)?;
                self.define(inst, address);
            }
            Op::Iconst(constant) => {
                let ty = self.int_type(self.result_type(inst));
                self.define(inst, ty.const_int(*constant as u64, false).into());
            }
            Op::Fconst(constant) => {
                let value = match self.result_type(inst) {
                    ScalarType::F32 => context.f32_type().const_float(*constant),
                    _ => context.f64_type().const_float(*constant),
                };
                self.define(inst, value.into());
            }
            Op::Unary(op, operand) => {
                let value = self.lower_unary(*op, self.result_type(inst), *operand)?;
                self.define(inst, value);
            }
            Op::IntegerBits(method, kind, word, count) => {
                let value = self.lower_integer_bits(*method, *kind, *word, *count)?;
                self.define(inst, value.into());
            }
            Op::Binary(op, left, right) => {
                let right = self.value(*right)?;
                let value = self.lower_binary(*op, self.value(*left)?, right)?;
                self.define(inst, value);
            }
            Op::BinaryImm(op, left, imm) => {
                let left = self.int(*left)?;
                let right = left.get_type().const_int(*imm as u64, false);
                let value = self.lower_binary(*op, left.into(), right.into())?;
                self.define(inst, value);
            }
            Op::Icmp(cond, left, right) => {
                let compared = built(self.builder.build_int_compare(
                    int_predicate(*cond),
                    self.int(*left)?,
                    self.int(*right)?,
                    "",
                ))?;
                let value = self.flag(compared)?;
                self.define(inst, value);
            }
            Op::IcmpImm(cond, left, imm) => {
                let left = self.int(*left)?;
                let right = left.get_type().const_int(*imm as u64, false);
                let compared =
                    built(
                        self.builder
                            .build_int_compare(int_predicate(*cond), left, right, ""),
                    )?;
                let value = self.flag(compared)?;
                self.define(inst, value);
            }
            Op::Fcmp(cond, left, right) => {
                let (BasicValueEnum::FloatValue(left), BasicValueEnum::FloatValue(right)) =
                    (self.value(*left)?, self.value(*right)?)
                else {
                    return Err("fcmp needs two floats".to_string());
                };
                let compared = built(self.builder.build_float_compare(
                    float_predicate(*cond),
                    left,
                    right,
                    "",
                ))?;
                let value = self.flag(compared)?;
                self.define(inst, value);
            }
            Op::Select(condition, if_true, if_false) => {
                let condition = self.truth(*condition)?;
                let value = built(self.builder.build_select(
                    condition,
                    self.value(*if_true)?,
                    self.value(*if_false)?,
                    "",
                ))?;
                self.define(inst, value);
            }
            Op::Overflow(op, left, right) => {
                let left = self.int(*left)?;
                let intrinsic = Intrinsic::find(op.intrinsic())
                    .and_then(|intrinsic| {
                        intrinsic.get_declaration(self.object.module, &[left.get_type().into()])
                    })
                    .ok_or_else(|| format!("LLVM has no `{}` intrinsic", op.intrinsic()))?;
                let call = built(self.builder.build_call(
                    intrinsic,
                    &[left.into(), self.int(*right)?.into()],
                    "",
                ))?;
                let Some(BasicValueEnum::StructValue(pair)) = call.try_as_basic_value().basic()
                else {
                    return Err("an overflow intrinsic returned no pair".to_string());
                };
                let result = built(self.builder.build_extract_value(pair, 0, ""))?;
                let overflow = built(self.builder.build_extract_value(pair, 1, ""))?;
                let overflow = self.flag(overflow.into_int_value())?;
                self.values[inst.results[0].0 as usize] = Some(result);
                self.values[inst.results[1].0 as usize] = Some(overflow);
            }
            Op::Load(kind, flags, address, offset) => {
                let ty = self.result_type(inst);
                let pointer = self.address(*address, *offset)?;
                let loaded_ty = match kind {
                    LoadKind::Plain => ty,
                    LoadKind::Uload8 | LoadKind::Sload8 => ScalarType::I8,
                    LoadKind::Uload16 | LoadKind::Sload16 => ScalarType::I16,
                    LoadKind::Uload32 | LoadKind::Sload32 => ScalarType::I32,
                };
                let loaded = built(self.builder.build_load(
                    basic_type(context, loaded_ty),
                    pointer,
                    "",
                ))?;
                if let Some(instruction) = loaded.as_instruction_value() {
                    let _ = instruction.set_alignment(access_alignment(loaded_ty, *flags));
                    self.tag_alias(instruction, flags.alias);
                }
                let value = match kind {
                    LoadKind::Plain => loaded,
                    LoadKind::Uload8 | LoadKind::Uload16 | LoadKind::Uload32 => {
                        built(self.builder.build_int_z_extend(
                            loaded.into_int_value(),
                            self.int_type(ty),
                            "",
                        ))?
                        .into()
                    }
                    LoadKind::Sload8 | LoadKind::Sload16 | LoadKind::Sload32 => {
                        built(self.builder.build_int_s_extend(
                            loaded.into_int_value(),
                            self.int_type(ty),
                            "",
                        ))?
                        .into()
                    }
                };
                self.define(inst, value);
            }
            Op::Memory(access, width, operands) => {
                if let Some(value) = self.memory_access(*access, *width, operands)? {
                    self.define(inst, value.into());
                }
            }
            Op::Store(flags, value, address, offset) => {
                let pointer = self.address(*address, *offset)?;
                let stored = built(self.builder.build_store(pointer, self.value(*value)?))?;
                let _ = stored.set_alignment(access_alignment(self.ir.ty(*value), *flags));
                self.tag_alias(stored, flags.alias);
            }
            Op::StackAddr(slot, offset) => {
                let base = self
                    .slots
                    .get(slot.0 as usize)
                    .copied()
                    .ok_or_else(|| format!("stack slot {} does not exist", slot.0))?;
                let pointer = if *offset == 0 {
                    base
                } else {
                    let offset = context.i64_type().const_int(*offset as i64 as u64, true);
                    // SAFETY: the emitter addresses inside its own slot.
                    built(unsafe {
                        self.builder
                            .build_gep(context.i8_type(), base, &[offset], "")
                    })?
                };
                let value = self.pointer_to_int(pointer)?;
                self.define(inst, value);
            }
            Op::FuncAddr(function) => {
                let handle = self.ir.func_refs[function.0 as usize];
                let pointer = self.object.functions[handle.0 as usize]
                    .as_global_value()
                    .as_pointer_value();
                let value = self.pointer_to_int(pointer)?;
                self.define(inst, value);
            }
            Op::SymbolValue(data) => {
                let handle = self.ir.data_refs[data.0 as usize];
                let pointer = self.object.globals[handle.0 as usize].as_pointer_value();
                let value = self.pointer_to_int(pointer)?;
                self.define(inst, value);
            }
            Op::Call(callee, args) => {
                let handle = self.ir.func_refs[callee.0 as usize];
                let function = self.object.functions[handle.0 as usize];
                let call = built(self.builder.build_call(function, &self.args(args)?, ""))?;
                self.call_results(inst, call)?;
            }
            Op::CallIndirect(signature, callee, args) => {
                let signature = &self.ir.sig_refs[signature.0 as usize];
                let pointer = built(self.builder.build_int_to_ptr(
                    self.int(*callee)?,
                    context.ptr_type(AddressSpace::default()),
                    "",
                ))?;
                let mut arguments = self.args(args)?;
                for (index, indirect) in &signature.indirects {
                    let address = built(self.builder.build_int_to_ptr(
                        self.int(args[*index])?,
                        context.ptr_type(AddressSpace::default()),
                        "",
                    ))?;
                    arguments[*index] = match indirect {
                        Indirect::Aggregate { element, count } => {
                            let array = basic_type(context, *element).array_type(*count);
                            built(self.builder.build_load(array, address, ""))?.into()
                        }
                        _ => address.into(),
                    };
                }
                let call = built(self.builder.build_indirect_call(
                    function_type(context, signature),
                    pointer,
                    &arguments,
                    "",
                ))?;
                for (index, indirect) in &signature.indirects {
                    let (name, size) = match indirect {
                        Indirect::ByValueAligned { size, alignment } => {
                            let location = AttributeLoc::Param(*index as u32);
                            call.add_attribute(
                                location,
                                context.create_type_attribute(
                                    Attribute::get_named_enum_kind_id("byval"),
                                    context.i8_type().array_type(*size).as_any_type_enum(),
                                ),
                            );
                            call.add_attribute(
                                location,
                                context.create_enum_attribute(
                                    Attribute::get_named_enum_kind_id("align"),
                                    u64::from(*alignment),
                                ),
                            );
                            continue;
                        }
                        Indirect::ByValue { size } => ("byval", *size),
                        Indirect::Result { size } => ("sret", *size),
                        Indirect::Aggregate { .. } => continue,
                    };
                    let location = AttributeLoc::Param(*index as u32);
                    call.add_attribute(
                        location,
                        context.create_type_attribute(
                            Attribute::get_named_enum_kind_id(name),
                            context.i8_type().array_type(size).as_any_type_enum(),
                        ),
                    );
                    call.add_attribute(
                        location,
                        context
                            .create_enum_attribute(Attribute::get_named_enum_kind_id("align"), 8),
                    );
                }
                for (index, extension) in signature.extensions.iter().enumerate() {
                    let name = match extension {
                        Extension::None => continue,
                        Extension::Sign => "signext",
                        // RISC-V keeps every 32-bit integer sign-extended
                        // in its register, unsigned ones too.
                        Extension::Zero
                            if self.object.riscv && signature.params[index] == ScalarType::I32 =>
                        {
                            "signext"
                        }
                        Extension::Zero => "zeroext",
                    };
                    call.add_attribute(
                        AttributeLoc::Param(index as u32),
                        context.create_enum_attribute(Attribute::get_named_enum_kind_id(name), 0),
                    );
                }
                self.call_results(inst, call)?;
            }
            Op::UseVar(var) => {
                let (slot, ty) = self
                    .vars
                    .get(&var.0)
                    .copied()
                    .ok_or_else(|| format!("variable {} is not declared", var.0))?;
                let value = built(self.builder.build_load(ty, slot, ""))?;
                self.define(inst, value);
            }
            Op::DefVar(var, value) => {
                if self.is_initial_array_binding(*var, *value) {
                    return Ok(());
                }
                let (slot, _) = self
                    .vars
                    .get(&var.0)
                    .copied()
                    .ok_or_else(|| format!("variable {} is not declared", var.0))?;
                built(self.builder.build_store(slot, self.value(*value)?))?;
            }
            Op::Jump(target, args) => {
                self.branch_args(*target, args)?;
                let branch = built(
                    self.builder
                        .build_unconditional_branch(self.target(*target)?),
                )?;
                self.hint_unroll(branch, inst.block, &[*target]);
            }
            Op::Brif(condition, then_block, then_args, else_block, else_args) => {
                let condition = self.truth(*condition)?;
                let then_target = self.target(*then_block)?;
                let mut else_target = self.target(*else_block)?;
                let current = self
                    .builder
                    .get_insert_block()
                    .ok_or_else(|| "the LLVM builder has no block".to_string())?;
                // A phi tells edges apart by their predecessor, so the second
                // edge to one block with parameters goes through its own block.
                let split_else = then_block == else_block && !else_args.is_empty();
                if split_else {
                    else_target = context.append_basic_block(self.function, "");
                }
                self.branch_args(*then_block, then_args)?;
                if !split_else {
                    self.branch_args(*else_block, else_args)?;
                }
                let branch = built(self.builder.build_conditional_branch(
                    condition,
                    then_target,
                    else_target,
                ))?;
                self.weigh_cold_edges(branch, *then_block, *else_block);
                self.hint_unroll(branch, inst.block, &[*then_block, *else_block]);
                if split_else {
                    self.builder.position_at_end(else_target);
                    self.branch_args(*else_block, else_args)?;
                    built(self.builder.build_unconditional_branch(then_target))?;
                    self.builder.position_at_end(current);
                }
            }
            Op::Return(values) => {
                let values = self.values(values)?;
                match values.as_slice() {
                    [] => built(self.builder.build_return(None))?,
                    [single] => built(self.builder.build_return(Some(single)))?,
                    many => built(self.builder.build_aggregate_return(many))?,
                };
            }
            Op::Trap => self.build_trap()?,
        }
        Ok(())
    }

    /// Marks an access of known memory with type-based alias metadata, so
    /// LLVM knows that accesses of two different classes never overlap. An
    /// access of any memory carries none, so it may overlap every class.
    fn tag_alias(&self, access: InstructionValue<'ctx>, alias: AliasClass) {
        let name = match alias {
            AliasClass::Any => return,
            AliasClass::FrameHeader => "aura frame stack header",
            AliasClass::FrameEntry => "aura frame stack entry",
            AliasClass::BoxAccess => "aura box access code",
            AliasClass::BoxElements => "aura box element address",
            AliasClass::BoxLen => "aura box length",
            AliasClass::BoxRoom => "aura box room",
            AliasClass::ClassFields => "aura class fields",
            AliasClass::ListElements => "aura list elements",
        };
        let zero = self.context.i64_type().const_zero().into();
        let root = self
            .context
            .metadata_node(&[self.context.metadata_string("aura memory").into()]);
        let class = self.context.metadata_node(&[
            self.context.metadata_string(name).into(),
            root.into(),
            zero,
        ]);
        let tag = self
            .context
            .metadata_node(&[class.into(), class.into(), zero]);
        // Only metadata that is not a node fails to attach.
        let attached = access
            .set_metadata(tag, self.context.get_kind_id("tbaa"))
            .is_ok();
        debug_assert!(attached, "alias tags are metadata nodes");
    }

    /// Marks `branch`, which ends block `from`, as a back edge of each
    /// loop to unroll that it closes: a target that heads such a loop and
    /// lies above `from` in the dominator tree. LLVM then unrolls the loop
    /// as many times as the emitter asked, or as many as the loop runs
    /// when it finds that count a smaller constant, which leaves no loop.
    /// Unlike a request to unroll in full, the count bounds what a loop
    /// that runs more often than the emitter expected grows to.
    fn hint_unroll(&self, branch: InstructionValue<'ctx>, from: u32, targets: &[Blk]) {
        use inkwell::llvm_sys::core::{
            LLVMConstInt, LLVMGetMDKindIDInContext, LLVMInt32TypeInContext, LLVMMDNodeInContext2,
            LLVMMDStringInContext2, LLVMMetadataAsValue, LLVMSetMetadata, LLVMValueAsMetadata,
        };
        use inkwell::llvm_sys::debuginfo::{LLVMMetadataReplaceAllUsesWith, LLVMTemporaryMDNode};
        const HINT: &str = "llvm.loop.unroll.count";
        const KIND: &str = "llvm.loop";
        let Some(idom) = &self.unrolled else {
            return;
        };
        let head = targets.iter().find(|target| {
            self.ir.blocks[target.0 as usize].unrolled != 0
                && slow_paths::dominates(idom, target.0, from)
        });
        let Some(head) = head else {
            return;
        };
        let passes = self.ir.blocks[head.0 as usize].unrolled;
        let context = self.context.raw();
        let mut nodes = self.unroll_nodes.borrow_mut();
        // Every back edge of one loop names the same node.
        let node = *nodes.entry(head.0).or_insert_with(|| {
            // SAFETY: the context is live and owns every node made here.
            // The temporary node stands for the loop's own node as its
            // first operand, which is how LLVM tells one loop's node from
            // another's, and replacing it frees it.
            unsafe {
                let own = LLVMTemporaryMDNode(context, std::ptr::null_mut(), 0);
                let count = LLVMConstInt(LLVMInt32TypeInContext(context), u64::from(passes), 0);
                let mut hint = [
                    LLVMMDStringInContext2(context, HINT.as_ptr().cast(), HINT.len()),
                    LLVMValueAsMetadata(count),
                ];
                let hint = LLVMMDNodeInContext2(context, hint.as_mut_ptr(), hint.len());
                let mut operands = [own, hint];
                let node = LLVMMDNodeInContext2(context, operands.as_mut_ptr(), operands.len());
                LLVMMetadataReplaceAllUsesWith(own, node);
                node
            }
        });
        // SAFETY: the branch and the node are live values of the context.
        unsafe {
            let kind = LLVMGetMDKindIDInContext(context, KIND.as_ptr().cast(), KIND.len() as u32);
            LLVMSetMetadata(
                branch.as_value_ref(),
                kind,
                LLVMMetadataAsValue(context, node),
            );
        }
    }

    /// Weighs a branch against the edge to a cold block. A branch whose
    /// edges are both cold, or neither, keeps LLVM's own estimate.
    fn weigh_cold_edges(&self, branch: InstructionValue<'ctx>, then_block: Blk, else_block: Blk) {
        let cold = |block: Blk| self.ir.blocks[block.0 as usize].cold;
        let versioned = |block: Blk| self.ir.blocks[block.0 as usize].versioned;
        let (rare, common) = COLD_BRANCH_WEIGHTS;
        let (then_weight, else_weight) = match (cold(then_block), cold(else_block)) {
            (true, false) => (rare, common),
            (false, true) => (common, rare),
            // The loop as written stays warm: lists in other forms run it.
            _ if versioned(then_block) && !versioned(else_block) => VERSIONED_LOOP_WEIGHTS,
            _ => return,
        };
        let weight = |value: u64| self.context.i32_type().const_int(value, false).into();
        let weights = self.context.metadata_node(&[
            self.context.metadata_string("branch_weights").into(),
            weight(then_weight),
            weight(else_weight),
        ]);
        // Only metadata that is not a node fails to attach.
        let attached = branch
            .set_metadata(weights, self.context.get_kind_id("prof"))
            .is_ok();
        debug_assert!(attached, "branch weights are a metadata node");
    }

    fn target(&self, block: Blk) -> Result<BasicBlock<'ctx>, String> {
        self.blocks
            .get(&block.0)
            .copied()
            .ok_or_else(|| format!("block{} has no instructions", block.0))
    }

    fn lower_unary(
        &self,
        op: UnaryOp,
        ty: ScalarType,
        operand: Val,
    ) -> Result<BasicValueEnum<'ctx>, String> {
        let context = self.context;
        let value = self.value(operand)?;
        let float_type = match ty {
            ScalarType::F32 => context.f32_type(),
            _ => context.f64_type(),
        };
        Ok(match op {
            UnaryOp::Ineg => built(self.builder.build_int_neg(value.into_int_value(), ""))?.into(),
            UnaryOp::Fneg => {
                built(self.builder.build_float_neg(value.into_float_value(), ""))?.into()
            }
            UnaryOp::Fsqrt => {
                let value = value.into_float_value();
                let intrinsic = Intrinsic::find("llvm.sqrt")
                    .and_then(|intrinsic| {
                        intrinsic.get_declaration(self.object.module, &[value.get_type().into()])
                    })
                    .ok_or_else(|| "LLVM has no `llvm.sqrt` intrinsic".to_string())?;
                built(self.builder.build_call(intrinsic, &[value.into()], ""))?
                    .try_as_basic_value()
                    .basic()
                    .ok_or_else(|| "`llvm.sqrt` returned no value".to_string())?
            }
            UnaryOp::Uextend => built(self.builder.build_int_z_extend(
                value.into_int_value(),
                self.int_type(ty),
                "",
            ))?
            .into(),
            UnaryOp::Ireduce => built(self.builder.build_int_truncate(
                value.into_int_value(),
                self.int_type(ty),
                "",
            ))?
            .into(),
            UnaryOp::Bitcast => built(self.builder.build_bit_cast(
                value,
                basic_type(context, ty),
                "",
            ))?,
            UnaryOp::Fpromote => built(self.builder.build_float_ext(
                value.into_float_value(),
                float_type,
                "",
            ))?
            .into(),
            UnaryOp::Fdemote => built(self.builder.build_float_trunc(
                value.into_float_value(),
                float_type,
                "",
            ))?
            .into(),
            UnaryOp::FcvtFromUint => built(self.builder.build_unsigned_int_to_float(
                value.into_int_value(),
                float_type,
                "",
            ))?
            .into(),
            UnaryOp::FcvtFromSint => built(self.builder.build_signed_int_to_float(
                value.into_int_value(),
                float_type,
                "",
            ))?
            .into(),
            UnaryOp::FcvtToUint => built(self.builder.build_float_to_unsigned_int(
                value.into_float_value(),
                self.int_type(ty),
                "",
            ))?
            .into(),
            UnaryOp::FcvtToSint => built(self.builder.build_float_to_signed_int(
                value.into_float_value(),
                self.int_type(ty),
                "",
            ))?
            .into(),
        })
    }

    fn lower_binary(
        &mut self,
        op: BinaryOp,
        left: BasicValueEnum<'ctx>,
        right: BasicValueEnum<'ctx>,
    ) -> Result<BasicValueEnum<'ctx>, String> {
        if let (BasicValueEnum::FloatValue(left), BasicValueEnum::FloatValue(right)) = (left, right)
        {
            let value = match op {
                BinaryOp::Fadd => self.builder.build_float_add(left, right, ""),
                BinaryOp::Fsub => self.builder.build_float_sub(left, right, ""),
                BinaryOp::Fmul => self.builder.build_float_mul(left, right, ""),
                BinaryOp::Fdiv => self.builder.build_float_div(left, right, ""),
                _ => return Err(format!("{op:?} needs integers, not floats")),
            };
            return Ok(built(value)?.into());
        }
        let (BasicValueEnum::IntValue(left), BasicValueEnum::IntValue(right)) = (left, right)
        else {
            return Err(format!("{op:?} needs two integers or two floats"));
        };
        let ty = left.get_type();
        let value = match op {
            BinaryOp::Iadd | BinaryOp::ElementAddress => {
                self.builder.build_int_add(left, right, "")
            }
            BinaryOp::Isub => self.builder.build_int_sub(left, right, ""),
            BinaryOp::Imul => self.builder.build_int_mul(left, right, ""),
            BinaryOp::SmulHigh => {
                debug_assert_eq!(ty.get_bit_width(), 64);
                let wide = self.context.i128_type();
                let x = built(self.builder.build_int_s_extend(left, wide, ""))?;
                let y = built(self.builder.build_int_s_extend(right, wide, ""))?;
                let product = built(self.builder.build_int_mul(x, y, ""))?;
                let high = built(self.builder.build_right_shift(
                    product,
                    wide.const_int(64, false),
                    false,
                    "",
                ))?;
                self.builder.build_int_truncate(high, ty, "")
            }
            BinaryOp::Band => self.builder.build_and(left, right, ""),
            BinaryOp::Bor => self.builder.build_or(left, right, ""),
            BinaryOp::Bxor => self.builder.build_xor(left, right, ""),
            BinaryOp::Ishl => self.builder.build_left_shift(left, right, ""),
            BinaryOp::Ushr => self.builder.build_right_shift(left, right, false, ""),
            BinaryOp::Sshr => self.builder.build_right_shift(left, right, true, ""),
            BinaryOp::Udiv | BinaryOp::Urem => {
                // Division by zero traps. LLVM leaves it undefined.
                let zero = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right,
                    ty.const_zero(),
                    "",
                ))?;
                self.trap_if(zero)?;
                if op == BinaryOp::Udiv {
                    self.builder.build_int_unsigned_div(left, right, "")
                } else {
                    self.builder.build_int_unsigned_rem(left, right, "")
                }
            }
            BinaryOp::Sdiv => {
                // A zero divisor traps, and so does the one quotient that
                // overflows.
                let zero = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right,
                    ty.const_zero(),
                    "",
                ))?;
                let minimum = ty.const_int(1u64 << (ty.get_bit_width() - 1), false);
                let left_minimum =
                    built(
                        self.builder
                            .build_int_compare(IntPredicate::EQ, left, minimum, ""),
                    )?;
                let right_minus_one = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right,
                    ty.const_all_ones(),
                    "",
                ))?;
                let overflow = built(self.builder.build_and(left_minimum, right_minus_one, ""))?;
                let trap = built(self.builder.build_or(zero, overflow, ""))?;
                self.trap_if(trap)?;
                self.builder.build_int_signed_div(left, right, "")
            }
            BinaryOp::Srem => {
                // A zero divisor traps, and `x srem -1` is zero. LLVM leaves
                // both undefined, so -1 becomes 1, which gives the same zero.
                let zero = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right,
                    ty.const_zero(),
                    "",
                ))?;
                self.trap_if(zero)?;
                let minus_one = built(self.builder.build_int_compare(
                    IntPredicate::EQ,
                    right,
                    ty.const_all_ones(),
                    "",
                ))?;
                let divisor =
                    built(
                        self.builder
                            .build_select(minus_one, ty.const_int(1, false), right, ""),
                    )?
                    .into_int_value();
                self.builder.build_int_signed_rem(left, divisor, "")
            }
            BinaryOp::Fadd | BinaryOp::Fsub | BinaryOp::Fmul | BinaryOp::Fdiv => {
                return Err(format!("{op:?} needs floats, not integers"));
            }
        };
        Ok(built(value)?.into())
    }
}

#[path = "native_backend_llvm_asm.rs"]
mod inline_asm;

#[path = "native_backend_x86_kernel.rs"]
mod x86_kernel;

#[path = "native_backend_llvm_selections.rs"]
mod selections;

#[path = "native_backend_llvm_units.rs"]
mod units;

#[path = "native_backend_llvm_dev.rs"]
mod dev;

#[path = "native_backend_llvm_slow_paths.rs"]
mod slow_paths;

#[path = "native_backend_llvm_frame_stacks.rs"]
mod frame_stacks;

#[path = "native_backend_llvm_lanes.rs"]
mod lanes;

#[path = "native_backend_llvm_frame_args.rs"]
mod frame_args;

#[cfg(test)]
#[path = "native_backend_llvm_tests.rs"]
mod tests;

#[path = "native_llvm_atomics.rs"]
mod ordered_atomics;

#[path = "native_llvm_integer_bits.rs"]
mod integer_bits;

/// Supplies wide arithmetic in the target object, with no compiler support library.
fn link_wide_integer_helpers<'ctx>(
    context: &'ctx Context,
    module: &Module<'ctx>,
) -> Result<(), String> {
    use inkwell::memory_buffer::MemoryBuffer;
    let ir = include_str!("freestanding_i128.ll");
    let buffer = MemoryBuffer::create_from_memory_range_copy(ir.as_bytes(), "freestanding_i128");
    let helpers = context
        .create_module_from_ir(buffer)
        .map_err(|e| e.to_string())?;
    helpers.set_triple(&module.get_triple());
    helpers.set_data_layout(&module.get_data_layout());
    module.link_in_module(helpers).map_err(|e| e.to_string())?;
    module
        .get_function(crate::native_codegen::wide_numbers::SYMBOL)
        .expect("linked wide arithmetic function")
        .set_linkage(LlvmLinkage::Internal);
    Ok(())
}

#[path = "native_llvm_fixed_arrays.rs"]
mod fixed_arrays;
