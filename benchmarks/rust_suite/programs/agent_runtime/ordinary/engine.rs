//! Runs plans by the rules of the specification's section 11.

use crate::ast::*;
use crate::conversation::{self, compact, Message, Role};
use crate::evaluate::{self, evaluate, evaluate_bool};
use crate::journal::{Journal, Written};
use crate::paths;
use crate::reply::{Call, ReplyReader};
use crate::run::*;
use crate::text::{self, Generator};
use crate::toolbox::{self, Done, Toolbox, DELEGATE};
use crate::value::{object, Object, Value};
use crate::workspace::{Failure, Workspace};
use std::io;
use std::rc::Rc;

/// How many runs a run can be inside of.
const DEEPEST: usize = 3;
const MOST_COST: i64 = 1_000_000_000;

/// Why a run goes no further, though it has not ended.
#[derive(Debug)]
pub enum Halt {
    Stopped,
    Diverged,
    Waiting,
    Io(io::Error),
}

impl From<io::Error> for Halt {
    fn from(error: io::Error) -> Halt {
        Halt::Io(error)
    }
}

type Flow<T = ()> = Result<T, Halt>;

/// What running did with the world, for the totals.
#[derive(Default)]
pub struct Counts {
    pub tools: i64,
    pub models: i64,
}

pub struct Engine<'a> {
    pub definitions: &'a Definitions,
    pub toolbox: &'a Toolbox,
    pub workspace: &'a Workspace,
    pub journal: Journal,
    /// The answers that `resume` gives, as id and answer.
    pub given: std::vec::IntoIter<(i64, bool)>,
    pub tree: Tree,
    pub counts: Counts,
}

impl From<evaluate::Error> for Failure {
    fn from(error: evaluate::Error) -> Failure {
        Failure::new("expression", error.word())
    }
}

/// The error of what took longer than its limit.
fn late(limit: i64) -> Failure {
    Failure::new("timeout", format!("{limit} ms"))
}

impl Done {
    /// The same, or an error if it took longer than a limit.
    fn within(self, limit: Option<i64>) -> Done {
        match limit {
            Some(limit) if limit < self.cost => Done {
                result: Err(late(limit)),
                cost: limit,
            },
            _ => self,
        }
    }
}

fn wrong_type() -> Failure {
    evaluate::Error::Type.into()
}

/// The arguments of a plan in the order of its parameters, with defaults.
pub fn arguments(plan: &Plan, given: &Object) -> Result<Vec<Value>, String> {
    let mut args = Vec::new();
    for parameter in &plan.parameters {
        let value = given.get(&parameter.name).or(parameter.value.as_ref());
        let value = value.ok_or_else(|| format!("missing {}", parameter.name))?;
        if !parameter.kind.fits(value) {
            return Err(format!("type {}", parameter.name));
        }
        args.push(value.clone());
    }
    for name in given.keys() {
        if plan.parameters.iter().all(|p| p.name != *name) {
            return Err(format!("unknown {name}"));
        }
    }
    Ok(args)
}

/// The entries `ok` and `out` or `error` and `detail`.
fn outcome<const N: usize>(
    entries: [(&'static str, Value); N],
    good: &'static str,
    result: &Result<Value, Failure>,
) -> Vec<(&'static str, Value)> {
    let mut entries = entries.to_vec();
    entries.push(("ok", Value::Bool(result.is_ok())));
    match result {
        Ok(value) => entries.push((good, value.clone())),
        Err(failure) => {
            entries.push(("error", Value::text(&failure.kind)));
            entries.push(("detail", Value::text(&failure.detail)));
        }
    }
    entries
}

/// What a record of a tool or model says of its result, and its cost.
fn recorded(record: &Object, kind: &str, good: &str) -> Option<Done> {
    if record.get("e")?.as_text()? != kind {
        return None;
    }
    let result = if record.get("ok")?.as_bool()? {
        Ok(record.get(good)?.clone())
    } else {
        Err(Failure::new(
            record.get("error")?.as_text()?,
            record.get("detail")?.as_text()?,
        ))
    };
    let cost = record.get("cost")?.as_int()?;
    (0..=MOST_COST)
        .contains(&cost)
        .then_some(Done { result, cost })
}

/// A model's reply or error, its cost and the tokens of the reply.
struct Spoken {
    reply: Result<String, Failure>,
    cost: i64,
    completion: i64,
}

fn recorded_reply(record: &Object) -> Option<Spoken> {
    let Done { result, cost } = recorded(record, "model", "reply")?;
    let reply = match result {
        Ok(reply) => Ok(reply.as_text()?.to_string()),
        Err(failure) => Err(failure),
    };
    let completion = record.get("completion")?.as_int()?;
    (0..=MOST_COST).contains(&completion).then_some(Spoken {
        reply,
        cost,
        completion,
    })
}

impl Engine<'_> {
    /// Runs a plan until the first run has ended or something halts it.
    pub fn run(&mut self, plan: Rc<Plan>, args: Vec<Value>) -> Flow {
        self.begin(plan, args, None)?;
        while self.tree.runs[0].status == RunStatus::Running {
            match self.tree.wake_next() {
                Some(activity) => self.wake(activity)?,
                None => self.ask_person()?,
            }
        }
        Ok(())
    }

    /// Only approvals are left: takes the next answer of a person.
    fn ask_person(&mut self) -> Flow {
        let waiting = |tree: &Tree, id: i64| {
            let found = tree.waiting.get(&id).copied();
            found.filter(|&activity| tree.is_alive(activity))
        };
        if let Some(record) = self.journal.next() {
            if self.journal.is_stopped() {
                return Err(Halt::Stopped);
            }
            let id = record.get("id").and_then(Value::as_int);
            let yes = record.get("yes").and_then(Value::as_bool);
            let is_answer = record.get("e").and_then(Value::as_text) == Some("answer")
                && record.get("by").and_then(Value::as_text) == Some("person");
            let activity = id.and_then(|id| waiting(&self.tree, id));
            return match (activity, yes) {
                (Some(activity), Some(yes)) if is_answer => self.decide(activity, yes, "person"),
                _ => Err(Halt::Diverged),
            };
        }
        for (id, yes) in self.given.by_ref() {
            if let Some(activity) = waiting(&self.tree, id) {
                return self.decide(activity, yes, "person");
            }
        }
        Err(Halt::Waiting)
    }

    fn write(
        &mut self,
        kind: &str,
        run: usize,
        entries: impl IntoIterator<Item = (&'static str, Value)>,
    ) -> Flow {
        let mut record: Object = entries
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        record.insert("n".to_string(), Value::size(self.journal.count));
        record.insert("t".to_string(), Value::Int(self.tree.clock));
        record.insert("e".to_string(), Value::text(kind));
        record.insert("r".to_string(), Value::text(&self.tree.runs[run].id));
        let written = self.journal.write(record)?;
        self.tree.records = self.journal.count;
        match written {
            Written::Added => Ok(()),
            Written::Stopped => Err(Halt::Stopped),
            Written::Different => Err(Halt::Diverged),
        }
    }

    /// Writes a record that has a `step` entry.
    fn write_for<const N: usize>(
        &mut self,
        kind: &str,
        activity: usize,
        entries: [(&'static str, Value); N],
    ) -> Flow {
        let Activity { run, step, .. } = self.tree.activities[activity];
        let name = Value::text(&self.tree.runs[run].plan.steps[step].name);
        self.write(kind, run, entries.into_iter().chain([("step", name)]))
    }

    fn begin(&mut self, plan: Rc<Plan>, args: Vec<Value>, parent: Option<usize>) -> Flow {
        let tree = &mut self.tree;
        let id = match parent {
            None => "0".to_string(),
            Some(activity) => {
                let above = &mut tree.runs[tree.activities[activity].run];
                above.children += 1;
                format!("{}.{}", above.id, above.children)
            }
        };
        let names = plan.parameters.iter().map(|p| p.name.clone());
        let shown = Value::Object(names.zip(args.iter().cloned()).collect());
        let mut entries = vec![
            ("plan", Value::text(&plan.name)),
            ("args", shown),
            ("agent", Value::text(&plan.agent)),
        ];
        if parent.is_none() {
            let answer = |a: &Answer| {
                Value::List(vec![
                    Value::text(&a.tool),
                    Value::Bool(a.yes),
                    Value::Int(a.after),
                ])
            };
            let answers = tree.answers.iter().map(answer).collect();
            entries.push(("seed", Value::Int(tree.seed)));
            entries.push(("answers", Value::List(answers)));
        }
        let run = tree.runs.len();
        tree.runs.push(Run::new(id, plan, args, parent, tree.clock));
        self.write("start", run, entries)?;
        self.advance(run)
    }

    fn is_running(&self, run: usize) -> bool {
        self.tree.runs[run].status == RunStatus::Running
    }

    /// Opens the steps that can be and starts their items, then ends the run if all is done.
    fn advance(&mut self, run: usize) -> Flow {
        if self.tree.runs[run].advancing {
            return Ok(());
        }
        self.tree.runs[run].advancing = true;
        let plan = Rc::clone(&self.tree.runs[run].plan);
        let mut changed = true;
        while changed && self.is_running(run) {
            changed = false;
            for (index, step) in plan.steps.iter().enumerate() {
                let state = &self.tree.runs[run];
                let ready = |&other: &usize| state.steps[other].status.is_settled();
                if state.steps[index].status == StepStatus::Waiting
                    && step.waits_for.iter().all(ready)
                {
                    self.open(run, index)?;
                    changed = true;
                }
                while self.can_start(run, index) {
                    self.start(run, index)?;
                    changed = true;
                }
                if !self.is_running(run) {
                    break;
                }
            }
        }
        self.tree.runs[run].advancing = false;
        let state = &self.tree.runs[run];
        if state.status == RunStatus::Running
            && state.steps.iter().all(|step| step.status.is_settled())
        {
            let result = evaluate(&plan.result, &PlanScope::new(state));
            return self.end(run, result.map_err(Failure::from), "return");
        }
        Ok(())
    }

    fn can_start(&self, run: usize, step: usize) -> bool {
        let run = &self.tree.runs[run];
        let state = &run.steps[step];
        let lanes = run.plan.steps[step].each.as_ref().map_or(1, |e| e.lanes);
        run.status == RunStatus::Running
            && state.status == StepStatus::Open
            && state.activities.len() < state.items.len()
            && run.active < run.plan.parallel
            && state.running() < lanes
    }

    fn open(&mut self, run: usize, index: usize) -> Flow {
        let state = &self.tree.runs[run];
        let step = &state.plan.steps[index];
        let scope = PlanScope::new(state);
        let opened = match &step.when {
            None => Ok(true),
            Some(when) => evaluate_bool(when, &scope),
        };
        // The items, or nothing when the step is skipped.
        let items = opened.and_then(|open| match &step.each {
            _ if !open => Ok(None),
            None => Ok(Some(vec![Value::Null])),
            Some(each) => match evaluate(&each.list, &scope)? {
                Value::List(items) => Ok(Some(items)),
                _ => Err(evaluate::Error::Type),
            },
        });
        match items {
            Err(error) => self.fail_step(run, index, error.into()),
            Ok(None) => self.settle_step(run, index, StepStatus::Skipped, Value::Null),
            Ok(Some(items)) if items.is_empty() => {
                self.settle_step(run, index, StepStatus::Done, Value::List(items))
            }
            Ok(Some(items)) => {
                let state = &mut self.tree.runs[run].steps[index];
                state.status = StepStatus::Open;
                state.results = vec![Value::Null; items.len()];
                state.items = items;
                Ok(())
            }
        }
    }

    fn settle_step(&mut self, run: usize, step: usize, status: StepStatus, value: Value) -> Flow {
        let sum = crc32fast::hash(value.canonical().as_bytes());
        let state = &mut self.tree.runs[run].steps[step];
        state.status = status;
        state.value = value;
        let name = Value::text(&self.tree.runs[run].plan.steps[step].name);
        let entries = [
            ("step", name),
            ("status", Value::text(status.word())),
            ("crc", Value::Text(format!("{sum:08x}"))),
        ];
        self.write("step", run, entries)
    }

    /// The step fails and its run with it.
    fn fail_step(&mut self, run: usize, step: usize, failure: Failure) -> Flow {
        let state = &mut self.tree.runs[run];
        state.steps[step].status = StepStatus::Failed;
        let name = state.plan.steps[step].name.clone();
        self.end(run, Err(failure), &name)
    }

    /// Begins the next item of a step.
    fn start(&mut self, run: usize, index: usize) -> Flow {
        let plan = Rc::clone(&self.tree.runs[run].plan);
        let step = &plan.steps[index];
        let agent = step.agent.as_ref().unwrap_or(&plan.agent);
        let agent = Rc::clone(&self.definitions.agents[agent]);
        let activity = self.tree.activities.len();
        let state = &mut self.tree.runs[run];
        let item = state.steps[index].activities.len();
        state.steps[index].activities.push(activity);
        state.active += 1;
        self.tree
            .activities
            .push(Activity::new(run, index, item, agent));

        let scope = PlanScope::with_item(&self.tree.runs[run], index, item);
        let (Action::Set(expr)
        | Action::Call(_, expr)
        | Action::Ask(expr, _)
        | Action::Run(_, expr)) = &step.action;
        let value = match evaluate(expr, &scope) {
            Ok(value) => value,
            Err(error) => return self.fail(activity, error.into()),
        };
        match (&step.action, value) {
            (Action::Set(_), value) => self.finish(activity, value, false),
            (Action::Ask(..), value) => {
                self.start_conversation(activity, step.continues, value.display());
                self.turn(activity)
            }
            (Action::Call(tool, _), Value::Object(args)) => self.request(activity, tool, args),
            (Action::Run(..), Value::Object(args)) => {
                self.tree.activities[activity].args = args;
                self.child(activity)
            }
            _ => self.fail(activity, wrong_type()),
        }
    }

    fn start_conversation(&mut self, activity: usize, continues: Option<usize>, prompt: String) {
        let run = self.tree.activities[activity].run;
        let earlier = continues.and_then(|step| self.tree.runs[run].steps[step].activities.first());
        let mut messages = match earlier {
            Some(&earlier) => self.tree.activities[earlier].messages.clone(),
            None => Vec::new(),
        };
        let activity = &mut self.tree.activities[activity];
        if messages.is_empty() && !activity.agent.system.is_empty() {
            let system = activity.agent.system.clone();
            messages.push(Message::new(Role::System, "", system, true));
        }
        messages.push(Message::new(Role::User, "", prompt.clone(), true));
        activity.messages = messages;
        activity.prompt = prompt;
    }

    /// Whether the activity's agent may do it, and those of all activities it is under.
    fn may(&self, activity: usize, kind: Demand, path: &str) -> bool {
        let mut next = Some(activity);
        while let Some(at) = next {
            let activity = &self.tree.activities[at];
            if !paths::allows(&activity.agent, kind, path) {
                return false;
            }
            next = self.tree.runs[activity.run].parent;
        }
        true
    }

    /// The arguments with defaults if the call may be done, else the first problem.
    fn check_request(&self, activity: usize, tool: &str, args: Object) -> Result<Object, Failure> {
        let agent = &self.tree.activities[activity].agent;
        let denied = |what: &str, name: &str| Failure::new("denied", format!("{what} {name}"));
        if !agent.tools.iter().any(|known| known == tool) {
            return Err(denied("tool", tool));
        }
        let schema = match self.toolbox.schema(tool) {
            Some(schema) => schema,
            None => &self.definitions.tools[tool].checked,
        };
        let checked = schema.check(Value::Object(args));
        let args = match checked.map_err(|detail| Failure::new("arguments", detail))? {
            Value::Object(args) => args,
            _ => return Err(wrong_type()),
        };
        for (kind, path) in toolbox::demands(tool, &args)? {
            if !self.may(activity, kind, &path) {
                return Err(denied(kind.word(), &path));
            }
        }
        if tool == DELEGATE {
            let plan = args["plan"].as_text().unwrap_or_default();
            if !agent.plans.iter().any(|known| known == plan) {
                return Err(denied("plan", plan));
            }
        }
        Ok(args)
    }

    fn request(&mut self, activity: usize, tool: &str, args: Object) -> Flow {
        self.tree.activities[activity].tool = tool.to_string();
        let args = match self.check_request(activity, tool, args) {
            Ok(args) => args,
            Err(failure) => return self.refuse(activity, tool, failure),
        };
        let state = &mut self.tree.activities[activity];
        state.args = args;
        if !state.agent.approve.iter().any(|known| known == tool) {
            return self.execute(activity);
        }
        let args = Value::Object(state.args.clone());
        self.tree.approvals += 1;
        let id = self.tree.approvals;
        state.approval = id;
        let entries = [
            ("id", Value::Int(id)),
            ("tool", Value::text(tool)),
            ("args", args),
        ];
        self.write_for("ask", activity, entries)?;
        let answers = &self.tree.answers;
        match answers.iter().find(|a| a.tool == "all" || a.tool == tool) {
            Some(answer) => {
                let (after, yes) = (answer.after, answer.yes);
                self.tree.queue(activity, after, Next::Decide(yes));
            }
            None => drop(self.tree.waiting.insert(id, activity)),
        }
        Ok(())
    }

    fn refuse(&mut self, activity: usize, tool: &str, failure: Failure) -> Flow {
        let entries = [
            ("tool", Value::text(tool)),
            ("error", Value::text(&failure.kind)),
            ("detail", Value::text(&failure.detail)),
        ];
        self.write_for("refuse", activity, entries)?;
        self.settle(activity, Err(failure))
    }

    fn decide(&mut self, activity: usize, yes: bool, by: &str) -> Flow {
        let Activity { run, approval, .. } = self.tree.activities[activity];
        self.tree.waiting.remove(&approval);
        let entries = [
            ("id", Value::Int(approval)),
            ("yes", Value::Bool(yes)),
            ("by", Value::text(by)),
        ];
        self.write("answer", run, entries)?;
        if yes {
            return self.execute(activity);
        }
        let tool = self.tree.activities[activity].tool.clone();
        self.settle(activity, Err(Failure::new("refused", tool)))
    }

    /// The time limit of the activity's step.
    fn timeout(&self, activity: usize) -> Option<i64> {
        let activity = &self.tree.activities[activity];
        self.tree.runs[activity.run].plan.steps[activity.step].timeout
    }

    fn execute(&mut self, activity: usize) -> Flow {
        if self.tree.activities[activity].tool == DELEGATE {
            return self.child(activity);
        }
        if !self.budget(activity, 0)? {
            return Ok(());
        }
        let is_ask = self.tree.is_ask(activity);
        let state = &mut self.tree.activities[activity];
        state.attempts += 1;
        let attempt = if is_ask { 1 } else { state.attempts };
        self.spend(activity, 1, 0);
        let done = match self.take_tool(activity)? {
            Some(done) => done,
            None => {
                let limit = self.timeout(activity).filter(|_| !is_ask);
                self.perform(activity)?.within(limit)
            }
        };
        let state = &self.tree.activities[activity];
        let entries = [
            ("tool", Value::text(&state.tool)),
            ("args", Value::Object(state.args.clone())),
            ("attempt", Value::Int(attempt)),
            ("cost", Value::Int(done.cost)),
        ];
        let step = Value::text(&self.tree.runs[state.run].plan.steps[state.step].name);
        let mut entries = outcome(entries, "out", &done.result);
        entries.push(("step", step));
        self.write("tool", state.run, entries)?;
        self.tree
            .queue(activity, done.cost, Next::Settle(done.result));
        Ok(())
    }

    /// What the log says that the activity's tool did, if it is not used up. Counts a scripted
    /// tool.
    fn take_tool(&mut self, activity: usize) -> Flow<Option<Done>> {
        if self.journal.is_stopped() {
            return Err(Halt::Stopped);
        }
        let done = match self.journal.next() {
            Some(record) => Some(recorded(record, "tool", "out").ok_or(Halt::Diverged)?),
            None => None,
        };
        let tool = &self.tree.activities[activity].tool;
        if self.definitions.tools.contains_key(tool) {
            *self.tree.tool_calls.entry(tool.clone()).or_default() += 1;
        }
        Ok(done.filter(|_| !toolbox::is_on_table(tool)))
    }

    /// Does the activity's tool.
    fn perform(&mut self, activity: usize) -> Flow<Done> {
        self.counts.tools += 1;
        let state = &self.tree.activities[activity];
        if let Some(tool) = self.definitions.tools.get(&state.tool) {
            let calls = self.tree.tool_calls[&state.tool];
            let result = if calls <= tool.fail {
                Err(Failure::new(&tool.error, format!("call {calls}")))
            } else {
                let scope = [Value::Object(state.args.clone()), Value::Int(calls)];
                evaluate(&tool.result, scope.as_slice()).map_err(Failure::from)
            };
            let cost = tool.latency;
            return Ok(Done { result, cost });
        }
        let mut table = std::mem::take(&mut self.tree.table);
        let state = &self.tree.activities[activity];
        let may = |kind: Demand, path: &str| self.may(activity, kind, path);
        let done = toolbox::perform(&state.tool, &state.args, self.workspace, &mut table, &may);
        self.tree.table = table;
        Ok(done?)
    }

    /// Goes on with the result of a request or a child.
    fn settle(&mut self, activity: usize, result: Result<Value, Failure>) -> Flow {
        if !self.tree.is_ask(activity) {
            return match result {
                Ok(value) => self.finish(activity, value, false),
                Err(failure) => self.retry_or_fail(activity, failure),
            };
        }
        let ok = result.is_ok();
        let value = result.unwrap_or_else(|failure| {
            object([
                ("detail", Value::Text(failure.detail)),
                ("error", Value::Text(failure.kind)),
            ])
        });
        let state = &mut self.tree.activities[activity];
        let text = text::clip(&value.canonical(), state.agent.clip as usize);
        let message = Message::new(Role::Tool, &state.tool, text, ok);
        state.messages.push(message);
        self.next(activity)
    }

    fn retry_or_fail(&mut self, activity: usize, failure: Failure) -> Flow {
        let state = &self.tree.activities[activity];
        let attempts = state.attempts;
        let step = &self.tree.runs[state.run].plan.steps[state.step];
        let passes = matches!(
            failure.kind.as_str(),
            "unavailable" | "timeout" | "overloaded"
        );
        if !passes || attempts > step.retry {
            return self.fail(activity, failure);
        }
        let mut wait = step.backoff.min(step.most);
        for _ in 1..attempts {
            wait = (wait * step.factor).min(step.most);
            if wait == step.most || wait == 0 || step.factor == 1 {
                break;
            }
        }
        let next = match step.action {
            Action::Ask(..) => Next::Speak,
            Action::Run(..) => Next::Child,
            _ => Next::Execute,
        };
        wait += self.tree.generator.below(wait / 4 + 1);
        let entries = [
            ("attempt", Value::Int(attempts)),
            ("wait", Value::Int(wait)),
        ];
        self.write_for("retry", activity, entries)?;
        self.tree.queue(activity, wait, next);
        Ok(())
    }

    /// Starts the run that the activity is for.
    fn child(&mut self, activity: usize) -> Flow {
        let state = &self.tree.activities[activity];
        let above = &self.tree.runs[state.run];
        let empty = Object::new();
        let (plan, given) = match &above.plan.steps[state.step].action {
            Action::Run(plan, _) => (plan.as_str(), &state.args),
            _ => (
                state.args["plan"].as_text().unwrap_or_default(),
                state.args["args"].as_object().unwrap_or(&empty),
            ),
        };
        if self.tree.line(state.run).count() > DEEPEST {
            let failure = Failure::new("depth", DEEPEST.to_string());
            return self.settle(activity, Err(failure));
        }
        let plan = Rc::clone(&self.definitions.plans[plan]);
        match arguments(&plan, given) {
            Err(detail) => self.settle(activity, Err(Failure::new("arguments", detail))),
            Ok(args) => {
                self.tree.activities[activity].attempts += 1;
                self.begin(plan, args, Some(activity))
            }
        }
    }

    fn turn(&mut self, activity: usize) -> Flow {
        let state = &mut self.tree.activities[activity];
        state.turns += 1;
        if state.turns > state.agent.turns {
            let failure = Failure::new("turns", state.agent.turns.to_string());
            return self.fail(activity, failure);
        }
        state.attempts = 0;
        self.speak(activity)
    }

    /// Asks the model for a reply.
    fn speak(&mut self, activity: usize) -> Flow {
        let state = &mut self.tree.activities[activity];
        let agent = Rc::clone(&state.agent);
        let compaction = compact(
            &mut state.messages,
            agent.memory,
            agent.keep as usize,
            agent.summary as usize,
        );
        if let Some(done) = compaction {
            let entries = [
                ("dropped", Value::size(done.dropped)),
                ("before", Value::Int(done.before)),
                ("after", Value::Int(done.after)),
            ];
            self.write_for("compact", activity, entries)?;
        }
        let prompt = conversation::cost(&self.tree.activities[activity].messages);
        if !self.budget(activity, prompt)? {
            return Ok(());
        }
        self.tree.activities[activity].attempts += 1;
        self.spend(activity, 1, 0);
        let spoken = self.ask_model(activity)?;
        self.spend(activity, 0, prompt + spoken.completion);
        let state = &self.tree.activities[activity];
        let entries = [
            ("turn", Value::Int(state.turns)),
            ("attempt", Value::Int(state.attempts)),
            ("prompt", Value::Int(prompt)),
            ("completion", Value::Int(spoken.completion)),
            ("cost", Value::Int(spoken.cost)),
        ];
        let step = Value::text(&self.tree.runs[state.run].plan.steps[state.step].name);
        let mut entries = outcome(entries, "reply", &spoken.reply.clone().map(Value::Text));
        entries.push(("step", step));
        self.write("model", state.run, entries)?;
        self.tree
            .queue(activity, spoken.cost, Next::Hear(spoken.reply));
        Ok(())
    }

    /// Lets the model of the activity's agent reply, or takes its reply from the log.
    fn ask_model(&mut self, activity: usize) -> Flow<Spoken> {
        if self.journal.is_stopped() {
            return Err(Halt::Stopped);
        }
        let from_log = match self.journal.next() {
            Some(record) => Some(recorded_reply(record).ok_or(Halt::Diverged)?),
            None => None,
        };
        let state = &mut self.tree.activities[activity];
        let name = state.agent.model.as_ref().expect("agents have a model");
        let model = &self.definitions.models[name];
        let count = self.tree.model_calls.entry(name.clone()).or_default();
        *count += 1;
        let calls = *count;
        state.model_call = calls;
        if let Some(spoken) = from_log {
            return Ok(spoken);
        }
        self.counts.models += 1;
        let reply = if model.overload > 0 && calls % model.overload == 0 {
            Err(Failure::new("overloaded", format!("call {calls}")))
        } else {
            reply(model, state, calls).map_err(Failure::from)
        };
        let completion = reply.as_deref().map_or(0, text::tokens);
        let cost = model.latency + completion * model.rate;
        if let Some(limit) = self.timeout(activity).filter(|&limit| limit < cost) {
            return Ok(Spoken {
                reply: Err(late(limit)),
                cost: limit,
                completion: 0,
            });
        }
        Ok(Spoken {
            reply,
            cost,
            completion,
        })
    }

    /// Goes on with what the model said.
    fn hear(&mut self, activity: usize, reply: Result<String, Failure>) -> Flow {
        let reply = match reply {
            Ok(reply) => reply,
            Err(failure) => return self.retry_or_fail(activity, failure),
        };
        let state = &mut self.tree.activities[activity];
        let name = state.agent.model.as_ref().expect("agents have a model");
        let model = &self.definitions.models[name];
        let mut generator = Generator::new((model.seed * 7919 + state.model_call) % 2147483646 + 1);
        let mut reader = ReplyReader::new();
        let mut rest = reply.as_bytes();
        while !rest.is_empty() {
            let size = 1 + generator.below(model.chunk) as usize;
            let (piece, after) = rest.split_at(size.min(rest.len()));
            reader.read(piece);
            rest = after;
            self.tree.chunks += 1;
        }
        let (text, calls) = reader.finish();
        state
            .messages
            .push(Message::new(Role::Assistant, "", reply, true));
        state.calls += calls.len();
        if calls.is_empty() {
            let value = object([
                ("calls", Value::size(state.calls)),
                ("text", Value::Text(text)),
                ("turns", Value::Int(state.turns)),
            ]);
            return self.finish(activity, value, false);
        }
        state.pending = calls.into();
        self.next(activity)
    }

    /// Goes on with the next call of a reply, or with the next turn.
    fn next(&mut self, activity: usize) -> Flow {
        let state = &mut self.tree.activities[activity];
        match state.pending.pop_front() {
            None => self.turn(activity),
            Some(Call::Malformed(detail)) => {
                state.tool = "?".to_string();
                self.refuse(activity, "?", Failure::new("malformed", detail))
            }
            Some(Call::Tool {
                name,
                args: Value::Object(args),
            }) => self.request(activity, &name, args),
            Some(Call::Tool { .. }) => unreachable!("a call's body starts with a brace"),
        }
    }

    fn wake(&mut self, activity: usize) -> Flow {
        let state = &mut self.tree.activities[activity];
        match std::mem::replace(&mut state.next, Next::Nothing) {
            Next::Settle(result) => self.settle(activity, result),
            Next::Hear(reply) => self.hear(activity, reply),
            Next::Decide(yes) => self.decide(activity, yes, "rule"),
            Next::Execute => self.execute(activity),
            Next::Speak => self.speak(activity),
            Next::Child => self.child(activity),
            Next::Nothing => Ok(()),
        }
    }

    /// Whether the budgets of all runs above allow it. If not, that run ends.
    fn budget(&mut self, activity: usize, tokens: i64) -> Flow<bool> {
        let mut under = activity;
        loop {
            let Activity { run, step, .. } = self.tree.activities[under];
            let state = &self.tree.runs[run];
            let limits = state.plan.limits;
            let time = self.tree.clock - state.started;
            let spent = if limits.steps.is_some_and(|most| state.steps_used >= most) {
                Some("steps")
            } else if limits
                .tokens
                .is_some_and(|most| state.tokens_used + tokens > most)
            {
                Some("tokens")
            } else if limits.time.is_some_and(|most| time >= most) {
                Some("time")
            } else {
                None
            };
            if let Some(word) = spent {
                self.fail_step(run, step, Failure::new("budget", word))?;
                return Ok(false);
            }
            match state.parent {
                Some(parent) => under = parent,
                None => return Ok(true),
            }
        }
    }

    /// Adds to the use of the activity's run and of those above it.
    fn spend(&mut self, activity: usize, steps: i64, tokens: i64) {
        let mut next = Some(activity);
        while let Some(activity) = next {
            let run = &mut self.tree.runs[self.tree.activities[activity].run];
            run.steps_used += steps;
            run.tokens_used += tokens;
            next = run.parent;
        }
    }

    /// The activity has ended with a value, `recovered` if that is instead of an error.
    fn finish(&mut self, activity: usize, value: Value, recovered: bool) -> Flow {
        let state = &mut self.tree.activities[activity];
        state.ended = true;
        let (run, index, item) = (state.run, state.step, state.item);
        let state = &mut self.tree.runs[run];
        state.active -= 1;
        let is_single = state.plan.steps[index].each.is_none();
        let step = &mut state.steps[index];
        step.ended += 1;
        step.recovered |= recovered;
        step.results[item] = value;
        if step.ended == step.items.len() {
            let mut results = std::mem::take(&mut step.results);
            let value = if is_single {
                results.pop().unwrap_or(Value::Null)
            } else {
                Value::List(results)
            };
            let status = if step.recovered {
                StepStatus::Recovered
            } else {
                StepStatus::Done
            };
            self.settle_step(run, index, status, value)?;
        }
        self.advance(run)
    }

    fn fail(&mut self, activity: usize, failure: Failure) -> Flow {
        let state = &self.tree.activities[activity];
        let (run, step, item) = (state.run, state.step, state.item);
        let run_state = &self.tree.runs[run];
        let Some(handler) = &run_state.plan.steps[step].error else {
            return self.fail_step(run, step, failure);
        };
        let mut scope = PlanScope::with_item(run_state, step, item);
        scope.inner[2] = object([
            ("detail", Value::Text(failure.detail)),
            ("kind", Value::Text(failure.kind)),
        ]);
        match evaluate(handler, &scope) {
            Ok(value) => self.finish(activity, value, true),
            Err(error) => self.fail_step(run, step, error.into()),
        }
    }

    /// Ends a run and those under it. `step` is the place of an error.
    fn end(&mut self, run: usize, result: Result<Value, Failure>, step: &str) -> Flow {
        for other in run + 1..self.tree.runs.len() {
            let is_under = self.tree.line(other).any(|above| above == run);
            let state = &mut self.tree.runs[other];
            if is_under && state.status == RunStatus::Running {
                state.status = RunStatus::Cancelled;
            }
        }
        let state = &mut self.tree.runs[run];
        let entries = match &result {
            Ok(value) => {
                state.status = RunStatus::Done;
                state.result = value.clone();
                vec![("result", value.clone())]
            }
            Err(failure) => {
                state.status = RunStatus::Failed;
                state.error = Some(RunError {
                    failure: failure.clone(),
                    step: step.to_string(),
                });
                vec![
                    ("error", Value::text(&failure.kind)),
                    ("detail", Value::text(&failure.detail)),
                    ("step", Value::text(step)),
                ]
            }
        };
        let parent = state.parent;
        let status = Value::text(state.status.word());
        self.write("end", run, entries.into_iter().chain([("status", status)]))?;
        match parent {
            Some(activity) if self.tree.is_alive(activity) => self.settle(activity, result),
            _ => Ok(()),
        }
    }
}

/// What the script lets a model say.
fn reply(model: &Model, activity: &Activity, calls: i64) -> Result<String, evaluate::Error> {
    let last = activity.messages.last().expect("a prompt was added");
    let scope = [
        object([
            ("name", Value::text(&last.name)),
            ("ok", Value::Bool(last.ok)),
            ("role", Value::text(last.role.word())),
            ("text", Value::text(&last.text)),
        ]),
        Value::text(&activity.prompt),
        Value::Int(activity.turns),
        Value::Int(calls),
    ];
    for (condition, reply) in &model.rules {
        if evaluate_bool(condition, scope.as_slice())? {
            return Ok(evaluate(reply, scope.as_slice())?.display());
        }
    }
    match &model.otherwise {
        Some(reply) => Ok(evaluate(reply, scope.as_slice())?.display()),
        None => Ok(String::new()),
    }
}
