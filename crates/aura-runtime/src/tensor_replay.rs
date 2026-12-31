//! Work that a program asks for again and again with other elements, such
//! as the steps of a language model: `tensor.Replay`.
//!
//! Every step of a model asks for the same operations over tensors of the
//! same shapes. Describing a thousand of them takes the program longer than
//! a GPU needs for a small step. A [`Recorder`] keeps the plan of a step,
//! and where each leaf of it comes from: one of the tensors the program
//! gives a step, or a tensor that is the same in every step, such as a
//! weight. The next step then runs the plan over the new tensors.
//!
//! A step is only kept when nothing in it depends on more than that. The
//! recorder sees the plan twice before it uses it, and does not keep work
//! that ran in parts or that read elements into the program.

use super::*;
use std::collections::VecDeque;
use std::sync::Weak;

/// The most steps one recorder keeps.
const MAX_RECORDS: usize = 256;

thread_local! {
    /// The tensors a program has handed over for the next recorder call.
    static GIVEN: std::cell::RefCell<Vec<TensorValue>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Whether a step is being described that no device has run a part of.
    static WHOLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a step is being described that must stay one plan.
pub(super) fn stays_whole() -> bool {
    WHOLE.with(std::cell::Cell::get)
}

/// Notes that work ran, or that the program read elements: the step being
/// described, if any, is not one plan over its leaves.
pub(super) fn interrupted() {
    WHOLE.with(|whole| whole.set(false));
}

/// Where the memory of a leaf comes from.
enum Source {
    /// The tensor at this place among those the program gives the step.
    Given(usize),
    /// The same memory in every step.
    Same(Storage),
}

impl Source {
    fn is_same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Given(left), Self::Given(right)) => left == right,
            (Self::Same(left), Self::Same(right)) => match (left, right) {
                // A number of an expression is made anew in each step. A
                // longer tensor made anew can hold what differs between
                // steps, so only the same memory counts.
                (Storage::Host(left), Storage::Host(right)) => {
                    left.shares_buffer_with(right) || (left.len() == 1 && same_number(left, right))
                }
                #[cfg(target_os = "linux")]
                (Storage::Cuda(left), Storage::Cuda(right)) => Arc::ptr_eq(left, right),
                #[cfg(target_os = "macos")]
                (Storage::Metal(left), Storage::Metal(right)) => Arc::ptr_eq(left, right),
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                _ => false,
            },
            _ => false,
        }
    }
}

/// Whether two tensors of one element hold the same one.
fn same_number(left: &ArrayValue, right: &ArrayValue) -> bool {
    match (left.value_at_flat(0), right.value_at_flat(0)) {
        (Value::Float(left), Value::Float(right)) => left.to_bits() == right.to_bits(),
        (left, right) => right.eq(&left),
    }
}

/// What a tensor is apart from its elements.
#[derive(Clone, Eq, Hash, PartialEq)]
struct Kind {
    device: TensorDevice,
    dtype: ArrayDType,
    narrow: Option<Narrow>,
    shape: Box<[usize]>,
}

impl Kind {
    fn of(node: &TensorValue) -> Self {
        Self {
            device: node.device(),
            dtype: node.dtype(),
            narrow: node.narrow(),
            shape: node.shape().into(),
        }
    }

    fn filled(&self, storage: Storage) -> TensorValue {
        TensorValue::ready(self.device, self.dtype, self.shape.clone(), storage)
            .narrowed(self.narrow)
    }
}

/// `elements` in the memory of `device`, or `None` for one that reads host
/// memory.
fn settled(
    device: TensorDevice,
    elements: &ArrayValue,
    narrow: Option<Narrow>,
) -> Result<Option<Storage>> {
    let _ = (elements, narrow);
    Ok(match device {
        #[cfg(target_os = "linux")]
        TensorDevice::Cuda => Some(Storage::Cuda(Arc::new(match narrow {
            Some(narrow) => tensor_cuda::Buffer::from_narrow_array(elements, narrow)?,
            None => tensor_cuda::Buffer::from_array(elements)?,
        }))),
        #[cfg(target_os = "macos")]
        TensorDevice::Metal => Some(Storage::Metal(Arc::new(match narrow {
            Some(narrow) => tensor_metal::Buffer::from_narrow_array(elements, narrow)?,
            None => tensor_metal::Buffer::from_array(elements)?,
        }))),
        _ => None,
    })
}

/// A step the recorder has seen.
struct Record {
    plan: Plan,
    sources: Vec<Source>,
    /// For each leaf, whether nothing read it after the step.
    spent: Vec<bool>,
    outputs: Vec<Kind>,
    /// How many of the outputs the program reads.
    reads: usize,
    /// Whether two steps in a row were this one.
    confirmed: bool,
}

impl Record {
    fn is_same_as(&self, other: &Self) -> bool {
        self.plan == other.plan
            && self.spent == other.spent
            && self.outputs == other.outputs
            && self.reads == other.reads
            && self.sources.len() == other.sources.len()
            && self
                .sources
                .iter()
                .zip(&other.sources)
                .all(|(left, right)| left.is_same_as(right))
    }

    /// Moves what is the same in every step into the memory of the GPU. A
    /// run copies the small tensors that are in host memory, and a model
    /// has hundreds of them, such as the scales of its norms.
    fn settle(&mut self) -> Result<()> {
        let device = self.outputs[0].device;
        let leaves = self
            .plan
            .slots
            .iter()
            .filter(|slot| matches!(slot, Slot::Leaf { .. }));
        for (source, slot) in self.sources.iter_mut().zip(leaves) {
            let Slot::Leaf { dtype, .. } = slot else {
                continue;
            };
            if let Source::Same(Storage::Host(elements)) = source {
                if let Some(settled) = settled(device, elements, Narrow::from_code(*dtype))? {
                    *source = Source::Same(settled);
                }
            }
        }
        Ok(())
    }

    /// Runs the step over `given` and gives its outputs. The device goes
    /// on by itself.
    fn run(&self, given: &[TensorValue]) -> Result<VecDeque<TensorValue>> {
        let mut leaves = Vec::with_capacity(self.sources.len());
        let mut spent = Vec::with_capacity(self.sources.len());
        for (source, &was_spent) in self.sources.iter().zip(&self.spent) {
            match source {
                Source::Given(at) => {
                    leaves.push(given[*at].storage()?);
                    // A step writes over a tensor only when the program
                    // has let go of it, as in the step that was recorded.
                    spent.push(was_spent && Arc::strong_count(&given[*at].0) == 1);
                }
                Source::Same(storage) => {
                    leaves.push(storage.clone());
                    spent.push(false);
                }
            }
        }
        let storages = early(|| self.plan.run(self.outputs[0].device, &leaves, &spent))?;
        let outputs: VecDeque<TensorValue> = self
            .outputs
            .iter()
            .zip(storages)
            .map(|(kind, storage)| kind.filled(storage))
            .collect();
        for output in outputs.iter().take(self.reads) {
            read_ahead(output)?;
        }
        Ok(outputs)
    }
}

/// The steps one `tensor.Replay` keeps, and the tensors that wait for the
/// program to take them back.
#[derive(Default)]
pub(super) struct Recorder {
    held: VecDeque<TensorValue>,
    /// The tensors given to the step being described. The recorder does
    /// not hold them, so the step can write over the ones it uses up.
    given: Vec<Weak<TensorNode>>,
    /// What those tensors are.
    kinds: Vec<Kind>,
    /// The steps by their keys and by what the tensors they are given are.
    records: HashMap<(i64, Vec<Kind>), Record>,
}

/// Hands `operand` over to the next recorder call.
pub(super) fn give(operand: &TensorValue) {
    GIVEN.with(|given| given.borrow_mut().push(operand.clone()));
}

fn take_given() -> Vec<TensorValue> {
    GIVEN.with(|given| std::mem::take(&mut *given.borrow_mut()))
}

impl Recorder {
    /// Runs the step kept under `key` over the tensors handed over, and
    /// holds its outputs. When there is none for them, holds the tensors
    /// themselves and gives `false`: the program describes the step.
    pub(super) fn run(&mut self, key: i64) -> Result<bool> {
        let given = take_given();
        self.held.clear();
        self.given.clear();
        for node in &given {
            node.storage()?;
        }
        let step = (key, given.iter().map(Kind::of).collect());
        if let Some(record) = self.records.get(&step).filter(|step| step.confirmed) {
            self.held = record.run(&given)?;
            return Ok(true);
        }
        self.kinds = step.1;
        self.given = given.iter().map(|node| Arc::downgrade(&node.0)).collect();
        self.held = given.into();
        WHOLE.with(|whole| whole.set(true));
        Ok(false)
    }

    /// Runs the step whose outputs were handed over, and holds them. The
    /// program reads the first `reads` of them. The step is kept under
    /// `key` when it can run again over other tensors.
    pub(super) fn record(&mut self, key: i64, reads: usize) -> Result<()> {
        let outputs = take_given();
        let whole = WHOLE.with(|whole| whole.replace(false));
        let inputs = std::mem::take(&mut self.given);
        let step = (key, std::mem::take(&mut self.kinds));
        self.held.clear();
        let Some(first) = outputs.first() else {
            return Ok(());
        };
        let device = first.device();
        let keeps = whole
            && defers(device)
            && inputs.iter().all(|input| {
                input
                    .upgrade()
                    .is_none_or(|node| !TensorValue(node).is_tracked())
            })
            && !TRACKED_WAITS.with(std::cell::Cell::get)
            && DEFERRED.with(|deferred| deferred.borrow().is_empty())
            && outputs
                .iter()
                .all(|node| node.device() == device && !node.is_ready() && !node.is_tracked());
        if keeps {
            let roots: Vec<&TensorValue> = outputs.iter().collect();
            let (plan, storages, held, spent, nodes) = Plan::collect_with_leaves(&roots);
            let made = early(|| plan.run(device, &storages, &spent))?;
            for (node, storage) in roots.iter().copied().chain(&held).zip(made) {
                *node.state() = State::Ready(storage);
            }
            let sources: Vec<Source> = nodes
                .iter()
                .zip(storages)
                .map(|(node, storage)| {
                    let place = inputs
                        .iter()
                        .position(|input| std::ptr::eq(input.as_ptr(), Arc::as_ptr(&node.0)));
                    place.map_or(Source::Same(storage), Source::Given)
                })
                .collect();
            // Work over memory that is used up is another step each time.
            let repeats = sources.iter().zip(&spent).all(|(source, spent)| {
                !spent || matches!(source, Source::Given(_) | Source::Same(Storage::Host(_)))
            });
            if repeats {
                self.keep(
                    step,
                    Record {
                        plan,
                        sources,
                        spent,
                        outputs: outputs.iter().map(Kind::of).collect(),
                        reads,
                        confirmed: false,
                    },
                );
            } else if trace_level() > 0 {
                eprintln!("aura tensor: a step is not kept: it uses up memory of its own");
            }
        } else {
            if trace_level() > 0 {
                eprintln!("aura tensor: a step is not kept: it ran in parts, whole={whole}");
            }
            early(|| evaluate_together(&outputs))?;
        }
        for output in outputs.iter().take(reads) {
            read_ahead(output)?;
        }
        self.held = outputs.into();
        Ok(())
    }

    fn keep(&mut self, step: (i64, Vec<Kind>), record: Record) {
        if let Some(known) = self.records.get_mut(&step) {
            if known.is_same_as(&record) {
                known.confirmed = known.settle().is_ok();
                return;
            }
            if trace_level() > 0 {
                let other = known.sources.iter().zip(&record.sources);
                let other = other.filter(|(left, right)| !left.is_same_as(right));
                eprintln!(
                    "aura tensor: a step differs from the last: plan={} leaves={}",
                    known.plan != record.plan,
                    other.count()
                );
            }
        } else if self.records.len() >= MAX_RECORDS {
            self.records.clear();
        }
        self.records.insert(step, record);
    }

    /// The next tensor the recorder holds, which has the dtype `code`.
    pub(super) fn take(&mut self, code: i64) -> Result<TensorValue> {
        let name = "tensor::Replay.take";
        let node = self
            .held
            .pop_front()
            .ok_or_else(|| tensor_error(name, "has no tensor left to give back"))?;
        if node.code() != code {
            return Err(tensor_error(
                name,
                format!("holds a `Tensor[{}]` next", node.dtype_name()),
            ));
        }
        Ok(node)
    }
}
