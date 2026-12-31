//! Runs the kernels `tensor_metal_codegen.rs` writes.
//!
//! A plan's kernels are started and not waited for. Each group of them
//! goes to the GPU as one command buffer with a number, and memory carries
//! the number of the last one that uses it. A read of a tensor waits for
//! that number, so a program can start the next step of a model while it
//! reads the last.
//!
//! The kernels of a command buffer run at once unless one reads what an
//! earlier one writes, or writes what an earlier one uses.

use super::super::tensor_codegen::tensor_metal_codegen::{self, Kernel, MetalProgram};
use super::super::tensor_codegen::{finished_buffers, Action, Onto, BLOCK_THREADS};
use super::super::{trace_gap, trace_level};
use super::*;
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_char, CString};

/// The shim's `AuraLaunch`.
#[repr(C)]
struct Launch {
    pipeline: *mut c_void,
    groups: u64,
    threads: u64,
    first: u32,
    count: u32,
    waits: u32,
    unused: u32,
}

extern "C" {
    fn aura_metal_kernels(untested: i32) -> i32;
    fn aura_metal_library(source: *const c_char, text: *mut c_char, room: usize) -> *mut c_void;
    fn aura_metal_pipeline(
        library: *mut c_void,
        name: *const c_char,
        text: *mut c_char,
        room: usize,
    ) -> *mut c_void;
    fn aura_metal_start(
        launches: *const Launch,
        count: u32,
        buffers: *const *mut c_void,
    ) -> *mut c_void;
    fn aura_metal_ended(commands: *mut c_void) -> i32;
    fn aura_metal_finish(
        commands: *mut c_void,
        seconds: *mut f64,
        text: *mut c_char,
        room: usize,
    ) -> i32;
    fn aura_metal_release(object: *mut c_void);
}

/// Whether the device runs Aura's own kernels: an M1 or a later chip.
/// `AURA_TENSOR_METAL_KERNELS=0` leaves their operations to the CPU, and
/// `all` does not ask which chip it is. Neither do the tests, so they run
/// on the virtual GPU of a hosted Mac.
pub(crate) fn has_kernels() -> bool {
    static KERNELS: OnceLock<bool> = OnceLock::new();
    *KERNELS.get_or_init(|| {
        let setting = std::env::var("AURA_TENSOR_METAL_KERNELS").unwrap_or_default();
        // SAFETY: the shim call takes a number and may run on any thread.
        setting != "0"
            && unsafe { aura_metal_kernels(i32::from(cfg!(test) || setting == "all")) } == 1
    })
}

/// Room for the reason the device gives for a failure.
struct Reason([u8; 4096]);

impl Reason {
    fn new() -> Self {
        Self([0; 4096])
    }

    fn parts(&mut self) -> (*mut c_char, usize) {
        (self.0.as_mut_ptr().cast(), self.0.len())
    }

    fn text(&self) -> String {
        let end = self.0.iter().position(|&byte| byte == 0);
        String::from_utf8_lossy(&self.0[..end.unwrap_or(self.0.len())]).into_owned()
    }
}

/// An object of the library this value owns a reference to.
struct Owned(*mut c_void);

// SAFETY: libraries, pipelines and command buffers may be used and
// released on any thread.
unsafe impl Send for Owned {}
// SAFETY: as above.
unsafe impl Sync for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the value owns one reference.
        unsafe { aura_metal_release(self.0) }
    }
}

/// The command buffers under way, in the order they were started.
struct Timeline {
    started: u64,
    running: VecDeque<(u64, Arc<Owned>)>,
    /// Why kernels failed. The memory they should have written is wrong,
    /// so every later read reports it.
    failed: Option<(u64, String)>,
}

/// The number of the last command buffer that ended, with all before it.
static ENDED: AtomicU64 = AtomicU64::new(0);

/// The most command buffers under way. A program that starts work without
/// ever reading a result waits for the oldest.
const MOST_RUNNING: usize = 64;

fn timeline() -> std::sync::MutexGuard<'static, Timeline> {
    static TIMELINE: OnceLock<Mutex<Timeline>> = OnceLock::new();
    TIMELINE
        .get_or_init(|| {
            Mutex::new(Timeline {
                started: 0,
                running: VecDeque::new(),
                failed: None,
            })
        })
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Waits for the oldest command buffer under way when its number is at
/// most `number`. Gives the seconds the GPU spent on it.
fn finish_one(number: u64) -> Option<f64> {
    let (oldest, commands) = {
        let timeline = timeline();
        let (oldest, commands) = timeline.running.front()?;
        if *oldest > number {
            return None;
        }
        (*oldest, Arc::clone(commands))
    };
    // The lock is not held here, so another thread can start work.
    let mut reason = Reason::new();
    let (text, room) = reason.parts();
    let mut seconds = 0.0;
    // SAFETY: the command buffer is alive and `text` has `room` bytes.
    let status = unsafe { aura_metal_finish(commands.0, &mut seconds, text, room) };
    let mut timeline = timeline();
    if timeline
        .running
        .front()
        .is_some_and(|(at, _)| *at == oldest)
    {
        timeline.running.pop_front();
        ENDED.fetch_max(oldest, Ordering::AcqRel);
        if status != 0 && timeline.failed.is_none() {
            timeline.failed = Some((oldest, reason.text()));
        }
    }
    Some(seconds)
}

/// Waits for the command buffer `number` and the ones before it.
pub(super) fn finish(number: u64) -> Result<()> {
    if number > ENDED.load(Ordering::Acquire) {
        while finish_one(number).is_some() {}
    }
    // The lock is taken only once something failed or work is under way.
    match &timeline().failed {
        Some((failed, reason)) if *failed <= number => {
            Err(metal_error(&format!("could not run a kernel: {reason}")))
        }
        _ => Ok(()),
    }
}

/// The number of the last command buffer that ended, without waiting.
pub(super) fn ended() -> u64 {
    loop {
        let oldest = {
            let timeline = timeline();
            match timeline.running.front() {
                // SAFETY: the command buffer is alive.
                Some((oldest, commands)) if unsafe { aura_metal_ended(commands.0) } != 0 => *oldest,
                _ => return ENDED.load(Ordering::Acquire),
            }
        };
        finish_one(oldest);
    }
}

/// The kernels a run needs beside its plan's: a copy, and a buffer of
/// zeros.
const OWN_KERNELS: [(&str, &str); 2] = [
    (
        "aura_copy",
        "kernel void aura_copy(device uint* out, const device uint* in, uint at [[thread_position_in_grid]]) \
         { out[at] = in[at]; }\n",
    ),
    (
        "aura_zero",
        "kernel void aura_zero(device uint* out, uint at [[thread_position_in_grid]]) { out[at] = 0; }\n",
    ),
];

type Pipelines = HashMap<String, Arc<Owned>>;
type Made = Result<Vec<(String, Arc<Owned>)>>;

/// The pipelines made so far, by the name of the kernel, which is made
/// from its text.
fn pipelines() -> std::sync::MutexGuard<'static, Pipelines> {
    static PIPELINES: OnceLock<Mutex<Pipelines>> = OnceLock::new();
    PIPELINES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Compiles the kernels no plan before had.
fn compile(kernels: &[Kernel], made: &mut Pipelines) -> Result<()> {
    let own = OWN_KERNELS.map(|(name, source)| Kernel {
        name: name.to_string(),
        source: source.to_string(),
    });
    let missing: Vec<&Kernel> = own
        .iter()
        .chain(kernels)
        .filter(|kernel| !made.contains_key(&kernel.name))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    // Each thread compiles a library of its own, so the kernels of a
    // model are ready several times sooner.
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 8);
    let share = missing.len().div_ceil(threads);
    let results: Vec<Made> = std::thread::scope(|scope| {
        let workers: Vec<_> = missing
            .chunks(share)
            .map(|kernels| scope.spawn(move || compile_library(kernels)))
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err(metal_error("could not compile a kernel")))
            })
            .collect()
    });
    for result in results {
        made.extend(result?);
    }
    Ok(())
}

fn compile_library(kernels: &[&Kernel]) -> Made {
    let mut source = tensor_metal_codegen::prologue();
    for kernel in kernels {
        source.push_str(&kernel.source);
    }
    let text = |text: &str| CString::new(text).map_err(|_| metal_error("cannot name a kernel"));
    let source = text(&source)?;
    let mut reason = Reason::new();
    let (words, room) = reason.parts();
    // SAFETY: `source` ends in a zero byte and `words` has `room` bytes.
    let library = unsafe { aura_metal_library(source.as_ptr(), words, room) };
    if library.is_null() {
        return Err(metal_error(&format!(
            "could not compile a kernel: {}",
            reason.text()
        )));
    }
    let library = Owned(library);
    kernels
        .iter()
        .map(|kernel| {
            let name = text(&kernel.name)?;
            let mut reason = Reason::new();
            let (words, room) = reason.parts();
            // SAFETY: the library is alive, and the rest is as above.
            let pipeline = unsafe { aura_metal_pipeline(library.0, name.as_ptr(), words, room) };
            if pipeline.is_null() {
                return Err(metal_error(&format!(
                    "could not prepare a kernel: {}\n{}",
                    reason.text(),
                    kernel.source
                )));
            }
            Ok((kernel.name.clone(), Arc::new(Owned(pipeline))))
        })
        .collect()
}

/// A plan ready to run.
struct Compiled {
    metal: MetalProgram,
    finished: Vec<Vec<usize>>,
    /// The pipeline of each action that is a kernel.
    pipelines: Vec<Option<Arc<Owned>>>,
    copy: Arc<Owned>,
    zero: Arc<Owned>,
}

impl Compiled {
    fn new(plan: &Plan, metal: MetalProgram) -> Result<Self> {
        let mut made = pipelines();
        compile(&metal.kernels, &mut made)?;
        Ok(Self {
            finished: finished_buffers(&metal.program, plan),
            pipelines: metal
                .program
                .actions
                .iter()
                .map(|action| match action {
                    Action::Kernel { name, .. } => Some(Arc::clone(&made[name])),
                    _ => None,
                })
                .collect(),
            copy: Arc::clone(&made["aura_copy"]),
            zero: Arc::clone(&made["aura_zero"]),
            metal,
        })
    }
}

/// The plan `plan` ready to run, or `None` when the kernels do not cover
/// it, and whether it was made now.
fn compiled(plan: &Plan) -> Result<(Option<Arc<Compiled>>, bool)> {
    type Plans = HashMap<Plan, Option<Arc<Compiled>>>;
    static COMPILED: OnceLock<Mutex<Plans>> = OnceLock::new();
    let mut plans = COMPILED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = plans.get(plan) {
        return Ok((known.clone(), false));
    }
    if plans.len() >= MAX_COMPILED_PLANS {
        plans.clear();
    }
    let made = match tensor_metal_codegen::generate(plan) {
        Ok(metal) => Some(Arc::new(Compiled::new(plan, metal)?)),
        Err(reason) => {
            if trace_level() > 0 {
                eprintln!("aura tensor: a plan runs on the CPU: {}", reason.message);
            }
            None
        }
    };
    plans.insert(plan.clone(), made.clone());
    COMPILED_PLANS.fetch_add(1, Ordering::Relaxed);
    Ok((made, true))
}

/// The kernels of a first command buffer, which is short so the GPU
/// starts while the rest are listed, and of the ones after it.
const FIRST_LAUNCHES: usize = 48;
const LAUNCHES: usize = 512;

/// The kernels listed for the next command buffer.
#[derive(Default)]
struct Listed {
    launches: Vec<Launch>,
    handles: Vec<*mut c_void>,
    /// What the kernels since the last wait read and write.
    read: HashSet<usize>,
    written: HashSet<usize>,
    /// The memory the kernels use, until they are started.
    used: Vec<Arc<Memory>>,
    /// Memory whose last reader is listed. It can be written again after
    /// the next wait: used sooner, it would make a kernel wait that could
    /// run beside the others.
    leaving: Vec<Arc<Memory>>,
    free: HashMap<usize, Vec<Arc<Memory>>>,
    /// The number of the last command buffer started.
    number: u64,
    began: bool,
}

impl Listed {
    fn waited(&mut self) {
        self.read.clear();
        self.written.clear();
        for memory in self.leaving.drain(..) {
            self.free.entry(memory.room).or_default().push(memory);
        }
    }

    /// Adds a kernel over `writes` and then `reads`. `groups` is zero for
    /// one of `threads` threads.
    fn add(
        &mut self,
        pipeline: &Arc<Owned>,
        (groups, threads): (usize, usize),
        writes: &[&Arc<Memory>],
        reads: &[&Arc<Memory>],
        onto: Option<&Arc<Memory>>,
    ) {
        let key = |memory: &Arc<Memory>| memory.handle as usize;
        let waits = reads
            .iter()
            .copied()
            .chain(onto)
            .any(|memory| self.written.contains(&key(memory)))
            || writes.iter().any(|memory| {
                self.written.contains(&key(memory)) || self.read.contains(&key(memory))
            });
        if waits {
            self.waited();
        }
        let first = self.handles.len() as u32;
        for memory in writes {
            self.written.insert(key(memory));
        }
        for memory in reads {
            self.read.insert(key(memory));
        }
        for &memory in writes.iter().chain(reads) {
            self.handles.push(memory.handle);
            self.used.push(Arc::clone(memory));
        }
        self.launches.push(Launch {
            pipeline: pipeline.0,
            groups: groups as u64,
            threads: threads as u64,
            first,
            count: (writes.len() + reads.len()) as u32,
            waits: u32::from(waits),
            unused: 0,
        });
    }

    /// Memory for a kernel to write.
    fn memory(&mut self, bytes: usize) -> Result<Arc<Memory>> {
        let room = bytes.max(1).next_multiple_of(ROOM);
        if let Some(memory) = self.free.get_mut(&room).and_then(Vec::pop) {
            return Ok(memory);
        }
        Memory::new(bytes, false)
    }

    /// Starts the listed kernels.
    fn start(&mut self) -> Result<()> {
        if self.launches.is_empty() {
            return Ok(());
        }
        {
            let mut timeline = timeline();
            // SAFETY: every launch names a pipeline and buffers that are
            // alive, and `first` and `count` are inside `handles`.
            let commands = unsafe {
                aura_metal_start(
                    self.launches.as_ptr(),
                    self.launches.len() as u32,
                    self.handles.as_ptr(),
                )
            };
            if commands.is_null() {
                return Err(metal_error("could not start a kernel"));
            }
            timeline.started += 1;
            self.number = timeline.started;
            let number = self.number;
            timeline
                .running
                .push_back((number, Arc::new(Owned(commands))));
        }
        for memory in self.used.drain(..) {
            memory.last.fetch_max(self.number, Ordering::AcqRel);
        }
        self.launches.clear();
        self.handles.clear();
        self.began = true;
        // Command buffers that share memory run in order.
        self.waited();
        let oldest = {
            let timeline = timeline();
            (timeline.running.len() > MOST_RUNNING).then(|| timeline.running[0].0)
        };
        if let Some(oldest) = oldest {
            finish_one(oldest);
        }
        Ok(())
    }

    fn is_full(&self) -> bool {
        self.launches.len() >= if self.began { LAUNCHES } else { FIRST_LAUNCHES }
    }
}

/// What a kernel computes, for the trace.
fn label(source: &str) -> &'static str {
    [
        ("aura_coded_lines<", "packed lines"),
        ("aura_lines<", "lines"),
        ("aura_tiles<", "tiles"),
        ("aura_unpacked<", "packed rows"),
        ("aura_pick ", "sample"),
        ("AURA_LANES(", "attention"),
        ("spans", "join spans"),
        ("page", "write pages"),
        ("AURA_SHARED", "lane"),
    ]
    .into_iter()
    .find(|(word, _)| source.contains(word))
    .map_or("map", |(_, label)| label)
}

/// Writes what each kind of kernel took, and the slowest kernels.
fn print_times(times: &[(&'static str, String, f64)]) {
    let mut kinds: HashMap<&str, (usize, f64)> = HashMap::new();
    for (label, _, seconds) in times {
        let kind = kinds.entry(label).or_default();
        kind.0 += 1;
        kind.1 += seconds;
    }
    let mut kinds: Vec<_> = kinds.into_iter().collect();
    kinds.sort_by(|left, right| right.1 .1.total_cmp(&left.1 .1));
    for (label, (count, seconds)) in kinds {
        eprintln!("aura tensor:   {:8.3}ms {label} x{count}", seconds * 1000.0);
    }
    let mut slowest: Vec<_> = times.iter().collect();
    if trace_level() < 3 {
        slowest.sort_by(|left, right| right.2.total_cmp(&left.2));
        slowest.truncate(8);
    }
    for (label, name, seconds) in slowest {
        eprintln!("aura tensor:     {:8.3}ms {label} {name}", seconds * 1000.0);
    }
}

/// Starts `plan` over `leaves` and gives the memory of its outputs, or
/// `None` when the kernels do not cover the plan.
pub(crate) fn run(plan: &Plan, leaves: &[Storage], spent: &[bool]) -> Result<Option<Vec<Storage>>> {
    let trace = trace_level();
    let host = if trace > 0 { trace_gap() } else { 0.0 };
    let (Some(compiled), new) = compiled(plan)? else {
        return Ok(None);
    };
    let build = if trace > 0 { trace_gap() } else { 0.0 };
    let program = &compiled.metal.program;
    let mut buffers: Vec<Option<Arc<Buffer>>> = vec![None; program.buffers];
    // Whether nothing outside this run holds the memory of a buffer. For
    // a leaf that is its tensor and the list given here.
    let mut owned = vec![true; program.buffers];
    let mut waiting = leaves.iter().zip(spent);
    for (index, slot) in plan.slots.iter().enumerate() {
        let Slot::Leaf { dtype, shape } = slot else {
            continue;
        };
        let (leaf, spent) = waiting
            .next()
            .ok_or_else(|| metal_error("received fewer leaves than the plan expects"))?;
        let narrow = Narrow::from_code(*dtype);
        let expected = match (narrow, ArrayDType::from_code(*dtype)) {
            (Some(_), _) => checked_array_element_count(shape)?.checked_mul(2),
            (None, Some(dtype)) => Some(super::super::checked_tensor_byte_len(shape, dtype)?.1),
            (None, None) => None,
        };
        let buffer = match leaf {
            Storage::Metal(buffer) => {
                owned[index] = *spent
                    && Arc::strong_count(buffer) == 2
                    && Arc::strong_count(&buffer.memory) == 1;
                Arc::clone(buffer)
            }
            // A leaf in host memory is copied to a buffer for this run.
            Storage::Host(elements) => Arc::new(match narrow {
                Some(narrow) => Buffer::from_narrow_array(elements, narrow)?,
                None => Buffer::from_array(elements)?,
            }),
        };
        if Some(buffer.bytes) != expected {
            return Err(metal_error(
                "received a leaf of another size than its shape",
            ));
        }
        buffers[index] = Some(buffer);
    }
    if waiting.next().is_some() {
        return Err(metal_error("received more leaves than the plan expects"));
    }
    let mut listed = Listed::default();
    let mut times: Vec<(&'static str, String, f64)> = Vec::new();
    let timed = trace == 1 || trace == 3;
    let held = |buffers: &[Option<Arc<Buffer>>], index: usize| -> Arc<Buffer> {
        Arc::clone(
            buffers[index]
                .as_ref()
                .expect("an action reads buffers made before it"),
        )
    };
    let words = |bytes: usize| (0, bytes.div_ceil(4));
    for (index, action) in program.actions.iter().enumerate() {
        match action {
            Action::Alias { output, input } => {
                buffers[*output] = Some(held(&buffers, *input));
                owned[*output] = false;
            }
            Action::Matmul { .. } => unreachable!("a product is a kernel on Metal"),
            Action::Kernel {
                name,
                output,
                bytes,
                threads,
                inputs,
                clear,
                more,
                onto,
            } => {
                let pipeline = compiled.pipelines[index]
                    .as_ref()
                    .expect("a kernel has a pipeline");
                // The buffer the kernel writes: a new one, the one it
                // changes when nothing reads that again, or a copy of it.
                let new = |memory| {
                    Arc::new(Buffer {
                        memory,
                        bytes: *bytes,
                    })
                };
                let (made, over) = match onto {
                    Some(Onto { buffer, taken }) => {
                        let from = held(&buffers, *buffer);
                        if *taken && owned[*buffer] {
                            (from, true)
                        } else {
                            let made = listed.memory(*bytes)?;
                            listed.add(
                                &compiled.copy,
                                words(*bytes),
                                &[&made],
                                &[&from.memory],
                                None,
                            );
                            (new(made), true)
                        }
                    }
                    None => (new(listed.memory(*bytes)?), false),
                };
                if *clear {
                    listed.add(&compiled.zero, words(*bytes), &[&made.memory], &[], None);
                }
                let mut writes = vec![made];
                for &(_, bytes) in more {
                    writes.push(Arc::new(Buffer {
                        memory: listed.memory(bytes)?,
                        bytes,
                    }));
                }
                let reads: Vec<Arc<Buffer>> =
                    inputs.iter().map(|&input| held(&buffers, input)).collect();
                listed.add(
                    pipeline,
                    (threads.div_ceil(BLOCK_THREADS), 0),
                    &writes
                        .iter()
                        .map(|buffer| &buffer.memory)
                        .collect::<Vec<_>>(),
                    &reads
                        .iter()
                        .map(|buffer| &buffer.memory)
                        .collect::<Vec<_>>(),
                    (over || *clear).then_some(&writes[0].memory),
                );
                let places = std::iter::once(*output).chain(more.iter().map(|(other, _)| *other));
                for (place, buffer) in places.zip(writes) {
                    buffers[place] = Some(buffer);
                }
                if timed {
                    listed.start()?;
                    let mut seconds = 0.0;
                    while let Some(last) = finish_one(listed.number) {
                        seconds = last;
                    }
                    let kernel = compiled
                        .metal
                        .kernels
                        .iter()
                        .find(|kernel| kernel.name == *name)
                        .expect("an action names a kernel of its program");
                    times.push((
                        label(&kernel.source),
                        format!("{} {threads} threads", &name[..13.min(name.len())]),
                        seconds,
                    ));
                }
            }
        }
        for &buffer in &compiled.finished[index] {
            // Memory a tensor or another buffer of the run holds stays.
            if let Some(Ok(buffer)) = buffers[buffer].take().map(Arc::try_unwrap) {
                listed.leaving.push(buffer.memory);
            }
        }
        if listed.is_full() {
            listed.start()?;
        }
    }
    listed.start()?;
    if trace > 0 {
        eprintln!(
            "aura tensor: program={host:.2}ms metal kernels={} new={new} build={build:.2}ms start={:.2}ms",
            program.actions.len(),
            trace_gap()
        );
        print_times(&times);
    }
    Ok(Some(
        plan.outputs
            .iter()
            .map(|&output| Storage::Metal(held(&buffers, output)))
            .collect(),
    ))
}
