//! A run and its state: the tree of runs with one clock, one queue and one table.

use crate::ast::{Action, Agent, Answer, Definitions, Plan};
use crate::conversation::{self, Message};
use crate::reply::Call;
use crate::text::Generator;
use crate::toolbox::{Table, ToolKind};
use crate::value::{write_int, write_text, Value};
use crate::workspace::Failure;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, VecDeque};
use std::io::Write;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunStatus {
    Running,
    Done,
    Failed,
    Cancelled,
}

impl RunStatus {
    pub fn word(self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Done => "done",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepStatus {
    Waiting,
    Open,
    Done,
    Recovered,
    Skipped,
    Failed,
}

impl StepStatus {
    pub fn word(self) -> &'static str {
        match self {
            StepStatus::Waiting => "waiting",
            StepStatus::Open => "open",
            StepStatus::Done => "done",
            StepStatus::Recovered => "recovered",
            StepStatus::Skipped => "skipped",
            StepStatus::Failed => "failed",
        }
    }

    pub fn is_settled(self) -> bool {
        matches!(
            self,
            StepStatus::Done | StepStatus::Recovered | StepStatus::Skipped
        )
    }
}

pub struct StepState {
    pub status: StepStatus,
    /// The items to work on, one null when there is no `each`.
    pub items: Vec<Value>,
    /// The activity of each item that has begun, and the values of those that have ended.
    pub activities: Vec<usize>,
    pub results: Vec<Value>,
    pub ended: usize,
    pub recovered: bool,
}

impl StepState {
    fn new() -> StepState {
        StepState {
            status: StepStatus::Waiting,
            items: Vec::new(),
            activities: Vec::new(),
            results: Vec::new(),
            ended: 0,
            recovered: false,
        }
    }

    pub fn running(&self) -> i64 {
        (self.activities.len() - self.ended) as i64
    }
}

/// How a run ended when it did not end as done.
pub struct RunError {
    pub failure: Failure,
    pub step: String,
}

pub struct Run {
    pub id: String,
    pub plan: Rc<Plan>,
    /// The arguments in the order of the parameters, then the values of the steps, which are null
    /// unless the step is done or recovered.
    pub values: Vec<Value>,
    pub parent: Option<usize>,
    pub status: RunStatus,
    pub steps_used: i64,
    pub tokens_used: i64,
    pub started: i64,
    pub steps: Vec<StepState>,
    pub children: usize,
    /// The activities that have begun and not ended.
    pub active: i64,
    pub advancing: bool,
    pub result: Value,
    pub error: Option<RunError>,
}

impl Run {
    pub fn new(
        id: String,
        plan: Rc<Plan>,
        mut values: Vec<Value>,
        parent: Option<usize>,
        now: i64,
    ) -> Run {
        values.resize(values.len() + plan.steps.len(), Value::Null);
        Run {
            id,
            values,
            parent,
            status: RunStatus::Running,
            steps_used: 0,
            tokens_used: 0,
            started: now,
            steps: plan.steps.iter().map(|_| StepState::new()).collect(),
            children: 0,
            active: 0,
            advancing: false,
            result: Value::Null,
            error: None,
            plan,
        }
    }
}

impl Run {
    pub fn set_value(&mut self, step: usize, value: Value) {
        let parameters = self.values.len() - self.steps.len();
        self.values[parameters + step] = value;
    }

    /// The names of the item of a step, `index` and `error`.
    pub fn locals(&self, step: usize, item: usize) -> [Value; 3] {
        let value = self.steps[step].items[item].clone();
        [value, Value::size(item), Value::Null]
    }
}

/// What an activity does when it wakes.
pub enum Next {
    /// It waits for something that is not in the queue.
    Nothing,
    Settle(Result<Value, Failure>),
    Hear(Result<Rc<str>, Failure>),
    Decide(bool),
    Execute,
    Speak,
    Child,
}

/// The work for one item of a step.
pub struct Activity {
    pub run: usize,
    pub step: usize,
    pub item: usize,
    pub agent: Rc<Agent>,
    pub ended: bool,
    pub next: Next,
    pub attempts: i64,
    pub turns: i64,
    /// The tool that is called with its arguments, or the arguments of a child.
    pub tool: Rc<str>,
    /// What the tool is, once it is known that the agent may use it.
    pub kind: Option<ToolKind>,
    pub args: Value,
    pub approval: i64,
    pub prompt: Rc<str>,
    pub messages: Vec<Message>,
    pub pending: VecDeque<Call>,
    /// The calls in all replies.
    pub calls: usize,
    /// The number of the model's attempt that is heard next.
    pub model_call: i64,
}

impl Activity {
    pub fn new(run: usize, step: usize, item: usize, agent: Rc<Agent>) -> Activity {
        Activity {
            run,
            step,
            item,
            agent,
            ended: false,
            next: Next::Nothing,
            attempts: 0,
            turns: 0,
            tool: Rc::default(),
            kind: None,
            args: Value::Null,
            approval: 0,
            prompt: Rc::default(),
            messages: Vec::new(),
            pending: VecDeque::new(),
            calls: 0,
            model_call: 0,
        }
    }
}

/// All that a run started by a statement keeps in memory.
pub struct Tree {
    pub clock: i64,
    /// Times with the number of the entry and its activity. The earliest comes first.
    queue: BinaryHeap<Reverse<(i64, usize, usize)>>,
    queued: usize,
    pub runs: Vec<Run>,
    pub activities: Vec<Activity>,
    pub table: Table,
    /// How often the scripted tools and the models were called, by their numbers.
    pub tool_calls: Vec<i64>,
    pub model_calls: Vec<i64>,
    pub seed: i64,
    pub answers: Vec<Answer>,
    pub generator: Generator,
    /// The last id of an approval, and the activities that wait for a person.
    pub approvals: i64,
    pub waiting: BTreeMap<i64, usize>,
    pub chunks: i64,
    pub records: usize,
}

impl Tree {
    pub fn new(seed: i64, answers: Vec<Answer>) -> Tree {
        Tree {
            clock: 0,
            queue: BinaryHeap::new(),
            queued: 0,
            runs: Vec::new(),
            activities: Vec::new(),
            table: Table::new(),
            tool_calls: Vec::new(),
            model_calls: Vec::new(),
            seed,
            answers,
            generator: Generator::new(seed % 2147483646 + 1),
            approvals: 0,
            waiting: BTreeMap::new(),
            chunks: 0,
            records: 0,
        }
    }

    /// Wakes the activity after a time.
    pub fn queue(&mut self, activity: usize, wait: i64, next: Next) {
        self.activities[activity].next = next;
        self.queue
            .push(Reverse((self.clock + wait, self.queued, activity)));
        self.queued += 1;
    }

    /// The next activity that is alive. The clock moves to its time.
    pub fn wake_next(&mut self) -> Option<usize> {
        while let Some(Reverse((time, _, activity))) = self.queue.pop() {
            if self.is_alive(activity) {
                self.clock = time;
                return Some(activity);
            }
        }
        None
    }

    pub fn is_alive(&self, activity: usize) -> bool {
        let activity = &self.activities[activity];
        !activity.ended && self.runs[activity.run].status == RunStatus::Running
    }

    /// The run and those it is under, from the inside out.
    pub fn line(&self, run: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(run), |&run| {
            self.runs[run]
                .parent
                .map(|activity| self.activities[activity].run)
        })
    }

    pub fn is_ask(&self, activity: usize) -> bool {
        let activity = &self.activities[activity];
        let step = &self.runs[activity.run].plan.steps[activity.step];
        matches!(step.action, Action::Ask(..))
    }

    /// The approvals that wait, by id.
    pub fn open_approvals(&self) -> impl Iterator<Item = (i64, &Activity)> {
        self.waiting
            .iter()
            .filter(|(_, &activity)| self.is_alive(activity))
            .map(|(&id, &activity)| (id, &self.activities[activity]))
    }

    /// The text that says all about the state.
    pub fn state_text(&self, definitions: &Definitions) -> Vec<u8> {
        let mut out = Vec::with_capacity(4096);
        self.write_state(definitions, &mut out)
            .expect("writing to memory");
        out
    }

    fn write_state(&self, definitions: &Definitions, out: &mut Vec<u8>) -> std::io::Result<()> {
        writeln!(
            out,
            "clock {} records {} chunks {} approvals {} generator {}",
            self.clock, self.records, self.chunks, self.approvals, self.generator.state
        )?;
        for run in &self.runs {
            writeln!(
                out,
                "run {} {} {} steps {} tokens {}",
                run.id,
                run.plan.name,
                run.status.word(),
                run.steps_used,
                run.tokens_used
            )?;
            let values = &run.values[run.values.len() - run.steps.len()..];
            for ((step, state), value) in run.plan.steps.iter().zip(&run.steps).zip(values) {
                for part in ["step ", &step.name, " ", state.status.word(), " "] {
                    out.extend_from_slice(part.as_bytes());
                }
                value.write_canonical(out);
                out.push(b'\n');
                for (item, &activity) in state.activities.iter().enumerate() {
                    let messages = &self.activities[activity].messages;
                    if !messages.is_empty() {
                        writeln!(
                            out,
                            "messages {} {item} {} {} {:016x}",
                            step.name,
                            messages.len(),
                            conversation::cost(messages),
                            conversation::fingerprint(messages)
                        )?;
                    }
                }
            }
        }
        let mut write_calls = |kind: &str, name: &str, calls: Option<&i64>| {
            if let Some(&calls) = calls.filter(|calls| **calls > 0) {
                for part in [kind, name, " "] {
                    out.extend_from_slice(part.as_bytes());
                }
                write_int(calls, out);
                out.push(b'\n');
            }
        };
        for (name, tool) in &definitions.tools {
            write_calls("tool ", name, self.tool_calls.get(tool.id));
        }
        for (name, model) in &definitions.models {
            write_calls("model ", name, self.model_calls.get(model.id));
        }
        for (key, value) in &self.table {
            out.extend_from_slice(b"table ");
            write_text(key, out);
            out.push(b' ');
            value.write_canonical(out);
            out.push(b'\n');
        }
        Ok(())
    }
}

/// Counts a call of the tool or model with a number.
pub fn count_call(calls: &mut Vec<i64>, id: usize) -> i64 {
    if calls.len() <= id {
        calls.resize(id + 1, 0);
    }
    calls[id] += 1;
    calls[id]
}
