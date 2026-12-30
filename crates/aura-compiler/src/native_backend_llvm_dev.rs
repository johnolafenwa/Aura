//! Development objects: the units of a program an edit does not touch keep
//! their objects (ADR-0330).
//!
//! `finish_dev` splits a module by function name into small units, plus one
//! unit that holds every data object. Each unit becomes a module of its
//! own that declares only what it refers to, numbered in the order it
//! refers to it. The unit's key hashes that whole module, so the key covers
//! everything its object depends on, and nothing about the rest of the
//! program: an edit gives a new key to the units whose code it changed.
//!
//! The units run no optimization passes. A function keeps its unit while
//! the program stays within the same power of two of recorded
//! instructions, whatever is added before it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use super::units::{reached_from, Partition};
use super::{
    BlockIr, DataAddress, DataDecl, DataHandle, DataRef, FuncHandle, FuncRef, FunctionDecl,
    FunctionIr, InstIr, Linkage, LlvmModule, Op, SigRef, UNIT_THREAD_STACK,
};
use crate::native_backend::DevObject;

/// The recorded instructions one unit aims for. A smaller unit recompiles
/// faster after an edit, and a larger one costs a first build less.
const DEV_UNIT_WEIGHT: usize = 1_500;

/// The most units of functions a program splits into.
const MAX_DEV_UNITS: usize = 1_024;

/// Changes whenever the same module could give another object: a change to
/// this file's keys. The compiler's own identity is part of every key.
const KEY_FORMAT: &str = "aura-dev-unit-v1";

impl LlvmModule {
    /// The objects of the module's units, in a fixed order. A unit whose
    /// key `held` accepts is not compiled, and its object has no bytes.
    pub(super) fn dev_objects(
        self,
        compiler: &str,
        held: &(dyn Fn(&str) -> bool + Sync),
        threads: usize,
    ) -> Result<Vec<DevObject>, String> {
        let machine = self.target_machine()?;
        let target = format!(
            "{KEY_FORMAT}\0{compiler}\0{}\0{}\0{}\0",
            machine.get_triple().as_str().to_string_lossy(),
            machine.get_cpu().to_string_lossy(),
            machine.get_feature_string().to_string_lossy(),
        );
        drop(machine);
        let units = self.into_dev_units();
        let mut order = (0..units.len()).collect::<Vec<_>>();
        order.sort_by_key(|unit| std::cmp::Reverse(units[*unit].weight()));
        let next = AtomicUsize::new(0);
        let objects = units
            .iter()
            .map(|_| OnceLock::new())
            .collect::<Vec<OnceLock<Result<DevObject, String>>>>();
        let work = || {
            while let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                let unit = &units[index];
                let key = unit.dev_key(&target);
                let object = if held(&key) {
                    Ok(DevObject { key, bytes: None })
                } else {
                    unit.dev_object().map(|bytes| DevObject {
                        key,
                        bytes: Some(bytes),
                    })
                };
                let _ = objects[index].set(object);
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..threads.min(units.len()) {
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

    fn weight(&self) -> usize {
        self.functions
            .iter()
            .map(super::units::function_weight)
            .sum()
    }

    /// The unit's object. Everything it defines is visible to the other
    /// units, and hidden from the finished program's symbols.
    fn dev_object(&self) -> Result<Vec<u8>, String> {
        let machine = self.target_machine()?;
        self.unit_object(&machine, &Partition::shared(self), 0, false)
    }

    /// The module as units that each stand alone: the functions the program
    /// can reach, by a hash of their names, then the data objects
    /// it can reach.
    pub(super) fn into_dev_units(self) -> Vec<Self> {
        // The machine reads a data object that keeps its address, whether
        // the program names it or not.
        let (reached, reached_data) = reached_from(&self, |decl| {
            decl.contents
                .as_ref()
                .is_some_and(|contents| contents.preserve_address)
        });
        let weight = self
            .functions
            .iter()
            .zip(&reached)
            .filter(|(_, reached)| **reached)
            .map(|(decl, _)| super::units::function_weight(decl))
            .sum::<usize>();
        let count = weight
            .div_ceil(DEV_UNIT_WEIGHT)
            .next_power_of_two()
            .min(MAX_DEV_UNITS);
        let Self {
            module_asm,
            mut functions,
            mut data,
            names: _,
            mode,
            freestanding,
        } = self;
        let mut members = vec![Vec::new(); count];
        for (index, decl) in functions.iter().enumerate() {
            if decl.body.is_some() && reached[index] {
                members[name_hash(&decl.name) as usize % count].push(index);
            }
        }
        let bodies = functions
            .iter_mut()
            .map(|decl| decl.body.take())
            .collect::<Vec<_>>();
        let contents = data
            .iter_mut()
            .map(|decl| decl.contents.take())
            .collect::<Vec<_>>();
        let whole = Declarations { functions, data };
        let empty = || Self {
            module_asm: String::new(),
            functions: Vec::new(),
            data: Vec::new(),
            names: HashMap::new(),
            mode,
            freestanding,
        };
        let mut bodies = bodies;
        let mut units = Vec::new();
        for members in members.into_iter().filter(|members| !members.is_empty()) {
            let mut unit = UnitBuilder::new(&whole, empty());
            for index in members {
                let mut body = bodies[index].take().expect("one unit takes a body");
                let handle = unit.function(FuncHandle(index as u32));
                unit.renumber(&mut body);
                let decl = &mut unit.module.functions[handle.0 as usize];
                decl.linkage = whole.functions[index].linkage;
                decl.body = Some(body);
            }
            units.push(unit.module);
        }
        let mut unit = UnitBuilder::new(&whole, empty());
        for (index, contents) in contents.into_iter().enumerate() {
            let Some(mut contents) = contents.filter(|_| reached_data[index]) else {
                continue;
            };
            let handle = unit.data(DataHandle(index as u32));
            for (_, address) in &mut contents.addresses {
                match address {
                    DataAddress::Function(function) => *function = unit.function(*function),
                    DataAddress::Data(data) => *data = unit.data(*data),
                }
            }
            let decl = &mut unit.module.data[handle.0 as usize];
            decl.linkage = whole.data[index].linkage;
            decl.contents = Some(contents);
        }
        unit.module.module_asm = module_asm;
        if !unit.module.data.is_empty() || !unit.module.module_asm.is_empty() {
            units.push(unit.module);
        }
        units
    }

    /// A hash of `target` and of everything lowering reads from the module.
    fn dev_key(&self, target: &str) -> String {
        let Self {
            module_asm,
            functions,
            data,
            names: _,
            mode,
            freestanding,
        } = self;
        let mut key = KeyWriter(Sha256::new());
        key.0.update(target.as_bytes());
        key.write(format_args!("{mode:?} {freestanding:?} {module_asm:?}"));
        for decl in functions {
            let FunctionDecl {
                name,
                linkage,
                signature,
                body,
                read_only,
                inline,
                cold,
                weak_routine,
                machine,
                // Only DWARF reads the source position.
                source: _,
            } = decl;
            key.write(format_args!(
                "\nF {name:?} {linkage:?} {signature:?} {read_only} {inline} {cold} \
                 {weak_routine} {machine:?}"
            ));
            if let Some(body) = body {
                key.body(body);
            }
        }
        for decl in data {
            let DataDecl {
                name,
                linkage,
                writable,
                contents,
            } = decl;
            key.write(format_args!(
                "\nD {name:?} {linkage:?} {writable} {contents:?}"
            ));
        }
        let digest = key.0.finalize();
        digest.iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
    }
}

/// The first eight bytes of the hash of `name`, which place a function.
fn name_hash(name: &str) -> u64 {
    let digest = Sha256::digest(name.as_bytes());
    u64::from_le_bytes(digest[..8].try_into().expect("a digest has 32 bytes"))
}

/// The module's declarations, without bodies and contents.
struct Declarations {
    functions: Vec<FunctionDecl>,
    data: Vec<DataDecl>,
}

/// A unit under construction, which declares what it refers to in the
/// order it does.
struct UnitBuilder<'m> {
    whole: &'m Declarations,
    module: LlvmModule,
    functions: HashMap<u32, FuncHandle>,
    data: HashMap<u32, DataHandle>,
}

impl<'m> UnitBuilder<'m> {
    fn new(whole: &'m Declarations, module: LlvmModule) -> Self {
        Self {
            whole,
            module,
            functions: HashMap::new(),
            data: HashMap::new(),
        }
    }

    /// The unit's handle of `function`, an import until the unit defines it.
    fn function(&mut self, function: FuncHandle) -> FuncHandle {
        let functions = &mut self.module.functions;
        *self.functions.entry(function.0).or_insert_with(|| {
            let decl = &self.whole.functions[function.0 as usize];
            functions.push(FunctionDecl {
                name: decl.name.clone(),
                linkage: Linkage::Import,
                signature: decl.signature.clone(),
                body: None,
                read_only: decl.read_only,
                inline: decl.inline,
                cold: decl.cold,
                weak_routine: decl.weak_routine,
                machine: decl.machine.clone(),
                source: None,
            });
            FuncHandle(functions.len() as u32 - 1)
        })
    }

    /// The unit's handle of `data`, an import until the unit defines it.
    fn data(&mut self, data: DataHandle) -> DataHandle {
        let declared = &mut self.module.data;
        *self.data.entry(data.0).or_insert_with(|| {
            let decl = &self.whole.data[data.0 as usize];
            declared.push(DataDecl {
                name: decl.name.clone(),
                linkage: Linkage::Import,
                writable: decl.writable,
                contents: None,
            });
            DataHandle(declared.len() as u32 - 1)
        })
    }

    /// Gives `body` the unit's handles, and drops each reference no
    /// instruction uses: the emitter imports every function into each body.
    fn renumber(&mut self, body: &mut FunctionIr) {
        let functions = std::mem::take(&mut body.func_refs);
        let data = std::mem::take(&mut body.data_refs);
        let signatures = std::mem::take(&mut body.sig_refs);
        let mut kept_functions = HashMap::new();
        let mut kept_data = HashMap::new();
        let mut kept_signatures = HashMap::new();
        for inst in &mut body.insts {
            match &mut inst.op {
                Op::Call(callee, _) | Op::FuncAddr(callee) => {
                    let handle = functions[callee.0 as usize];
                    *callee = *kept_functions.entry(handle.0).or_insert_with(|| {
                        body.func_refs.push(self.function(handle));
                        FuncRef(body.func_refs.len() as u32 - 1)
                    });
                }
                Op::SymbolValue(target) => {
                    let handle = data[target.0 as usize];
                    *target = *kept_data.entry(handle.0).or_insert_with(|| {
                        body.data_refs.push(self.data(handle));
                        DataRef(body.data_refs.len() as u32 - 1)
                    });
                }
                Op::CallIndirect(signature, ..) => {
                    let from = signature.0;
                    *signature = *kept_signatures.entry(from).or_insert_with(|| {
                        body.sig_refs.push(signatures[from as usize].clone());
                        SigRef(body.sig_refs.len() as u32 - 1)
                    });
                }
                _ => {}
            }
        }
        // Only the optimizer's choices read the copied calls.
        body.copied_calls.clear();
    }
}

/// Hashes what is written to it.
struct KeyWriter(Sha256);

impl std::fmt::Write for KeyWriter {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.update(text.as_bytes());
        Ok(())
    }
}

impl KeyWriter {
    fn write(&mut self, text: std::fmt::Arguments<'_>) {
        let _ = self.write_fmt(text);
    }

    /// Hashes what lowering reads from `body`. Every field is named, so a
    /// new one does not compile until it is hashed or shown not to matter.
    fn body(&mut self, body: &FunctionIr) {
        let FunctionIr {
            signature,
            values,
            value_defs,
            blocks,
            layout,
            insts,
            borrowed_arrays,
            vars,
            slots,
            func_refs,
            data_refs,
            sig_refs,
            params_block,
            // The rest is what the emitter knew while it built the body.
            addressable: _,
            copied_calls: _,
            frame_insts: _,
            frame_continuations: _,
            slow_copy_insts: _,
            select_copies: _,
            select_roots: _,
            settled_selects: _,
            block_copies: _,
            pending_copies: _,
            version_budget: _,
            pending_unroll: _,
            current: _,
            location: _,
            // Only DWARF reads these.
            debug_vars: _,
            debug_records: _,
        } = body;
        let mut text = String::new();
        let _ = write!(
            text,
            "{signature:?} {values:?} {value_defs:?} {layout:?} {borrowed_arrays:?} {vars:?} \
             {slots:?} {func_refs:?} {data_refs:?} {sig_refs:?} {params_block:?}"
        );
        for block in blocks {
            let BlockIr {
                params,
                insts,
                cold,
                versioned,
                unrolled,
                sealed: _,
                in_layout: _,
                version_decision: _,
                predecessors: _,
                complete: _,
                definitions: _,
            } = block;
            let _ = write!(
                text,
                "\nB {params:?} {insts:?} {cold} {versioned} {unrolled}"
            );
        }
        for inst in insts {
            let InstIr {
                op,
                results,
                block: _,
                // Only DWARF reads the position.
                location: _,
            } = inst;
            let _ = match op {
                // Every NaN prints alike, whatever its bits.
                Op::Fconst(value) => write!(text, "\nN {:x}", value.to_bits()),
                op => write!(text, "\n{op:?}"),
            };
            let _ = write!(text, "{results:?}");
        }
        self.0.update(text.as_bytes());
    }
}

#[cfg(test)]
#[path = "native_backend_llvm_dev_tests.rs"]
mod tests;
