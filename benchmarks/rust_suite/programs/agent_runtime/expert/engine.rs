//! Runs plans by the rules of the specification's section 11.

use crate::ast::*;
use crate::conversation::{self, compact, Message, Role};
use crate::evaluate::{self, evaluate, evaluate_bool, write_display, Parsed, Scope};
use crate::journal::{entries, Halt, Journal, Record};
use crate::paths;
use crate::reply::{self, Call};
use crate::run::*;
use crate::text::{self, Divisor, Generator};
use crate::toolbox::{self, BuiltIn, Done, ToolKind, Toolbox};
use crate::value::{into_text, object, write_entries, Key, Object, Value};
use crate::workspace::{Failure, Workspace};
use std::io::Write;
use std::rc::Rc;

/// How many runs a run can be inside of.
const DEEPEST: usize = 3;
const MOST_COST: i64 = 1_000_000_000;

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
    pub workspace: &'a mut Workspace,
    pub journal: Journal,
    /// The answers that `resume` gives, as id and answer.
    pub given: std::vec::IntoIter<(i64, bool)>,
    pub tree: Tree,
    pub counts: Counts,
    pub parsed: Parsed,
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
    let mut args = Vec::with_capacity(plan.parameters.len() + plan.steps.len());
    for parameter in &plan.parameters {
        let value = given.get(&parameter.name).or(parameter.value.as_ref());
        let value = value.ok_or_else(|| format!("missing {}", parameter.name))?;
        if !parameter.kind.fits(value) {
            return Err(format!("type {}", parameter.name));
        }
        args.push(value.clone());
    }
    for (name, _) in &given.entries {
        if plan.parameters.iter().all(|p| *p.name != **name) {
            return Err(format!("unknown {}", &**name));
        }
    }
    Ok(args)
}

/// The scope of the expressions of a plan outside an item.
fn plan_scope<'a>(run: &'a Run, locals: &'a [Value], parsed: &'a Parsed) -> Scope<'a> {
    Scope {
        shared: &run.values,
        locals,
        parsed,
    }
}

/// What the record of a tool or model says of its result, its cost, and a model's `completion`.
fn recorded(record: &str, kind: &str, good: &'static str) -> Option<(Done, Option<Value>)> {
    let wanted = ["e", "ok", good, "error", "detail", "cost", "completion"];
    let [own, ok, value, error, detail, cost, completion] = entries(record, wanted);
    if &**own?.as_text()? != kind {
        return None;
    }
    let result = if ok?.as_bool()? {
        Ok(value?)
    } else {
        Err(Failure {
            kind: error?.as_text()?.to_string().into(),
            detail: detail?.as_text()?.to_string(),
        })
    };
    let cost = cost?.as_int()?;
    (0..=MOST_COST)
        .contains(&cost)
        .then_some((Done { result, cost }, completion))
}

/// A model's reply or error, its cost and the tokens of the reply.
struct Spoken {
    reply: Result<Rc<str>, Failure>,
    cost: i64,
    completion: i64,
}

fn recorded_reply(record: &str) -> Option<Spoken> {
    let (Done { result, cost }, completion) = recorded(record, "model", "reply")?;
    let reply = match result {
        Ok(reply) => Ok(Rc::clone(reply.as_text()?)),
        Err(failure) => Err(failure),
    };
    let completion = completion?.as_int()?;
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
            self.journal.check_stop()?;
            let [by, kind, id, yes] = entries(record, ["by", "e", "id", "yes"]);
            let is_answer =
                kind == Some(Value::text("answer")) && by == Some(Value::text("person"));
            let id = id.and_then(|id| id.as_int());
            let yes = yes.and_then(|yes| yes.as_bool());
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
        let run = tree.runs.len();
        let begun = Run::new(id, Rc::clone(&plan), args, parent, tree.clock);
        tree.runs.push(begun);
        let begun = &tree.runs[run];
        let mut record = self.journal.record()?;
        record.word("agent", &plan.agent);
        if parent.is_none() {
            let answer = |a: &Answer| {
                Value::list(vec![
                    Value::text(&a.tool),
                    Value::Bool(a.yes),
                    Value::Int(a.after),
                ])
            };
            let answers = tree.answers.iter().map(answer).collect();
            Value::list(answers).write_canonical(record.entry("answers"));
        }
        let mut shown: Vec<(Key, Value)> = plan
            .parameters
            .iter()
            .zip(&begun.values)
            .map(|(parameter, value)| (Key::Shared(Rc::clone(&parameter.name)), value.clone()))
            .collect();
        shown.sort_by(|(a, _), (b, _)| (**a).cmp(b));
        write_entries(&shown, record.entry("args"));
        record.kind("start");
        record.number();
        record.word("plan", &plan.name);
        record.word("r", &begun.id);
        if parent.is_none() {
            record.int("seed", tree.seed);
        }
        record.int("t", tree.clock);
        record.end()?;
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
            let scope = plan_scope(state, &[], &self.parsed);
            let result = evaluate(&plan.result, scope);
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
        let scope = plan_scope(state, &[], &self.parsed);
        let opened = match &step.when {
            None => Ok(true),
            Some(when) => evaluate_bool(when, scope),
        };
        // The items, or nothing when the step is skipped.
        let items = opened.and_then(|open| match &step.each {
            _ if !open => Ok(None),
            None => Ok(Some(vec![Value::Null])),
            Some(each) => match evaluate(&each.list, scope)? {
                Value::List(list) => Ok(Some(match Rc::try_unwrap(list) {
                    Ok(list) => list.items,
                    Err(list) => list.items.clone(),
                })),
                _ => Err(evaluate::Error::Type),
            },
        });
        match items {
            Err(error) => self.fail_step(run, index, error.into()),
            Ok(None) => self.settle_step(run, index, StepStatus::Skipped, Value::Null),
            Ok(Some(items)) if items.is_empty() => {
                self.settle_step(run, index, StepStatus::Done, Value::list(items))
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
        let state = &mut self.tree.runs[run];
        state.steps[step].status = status;
        let sum = value.with_canonical(crc32fast::hash);
        state.set_value(step, value);
        let mut record = self.journal.record()?;
        write!(record.entry("crc"), "\"{sum:08x}\"").expect("writing to memory");
        record.kind("step");
        record.number();
        record.word("r", &state.id);
        record.word("status", status.word());
        record.word("step", &state.plan.steps[step].name);
        record.int("t", self.tree.clock);
        record.end()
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
        let agent = step.done_by.clone().expect("the binder set it");
        let activity = self.tree.activities.len();
        let state = &mut self.tree.runs[run];
        let item = state.steps[index].activities.len();
        state.steps[index].activities.push(activity);
        state.active += 1;
        self.tree
            .activities
            .push(Activity::new(run, index, item, agent));

        let state = &self.tree.runs[run];
        let locals = state.locals(index, item);
        let scope = plan_scope(state, &locals, &self.parsed);
        if let Action::Ask(prompt, _) = &step.action {
            let mut out = Vec::with_capacity(256);
            return match write_display(prompt, scope, &mut out) {
                Ok(()) => {
                    self.start_conversation(activity, step.continues, Rc::from(into_text(out)));
                    self.turn(activity)
                }
                Err(error) => self.fail(activity, error.into()),
            };
        }
        let (Action::Set(expr)
        | Action::Call(_, expr)
        | Action::Ask(expr, _)
        | Action::Run(_, expr)) = &step.action;
        let value = match evaluate(expr, scope) {
            Ok(value) => value,
            Err(error) => return self.fail(activity, error.into()),
        };
        match (&step.action, value) {
            (Action::Set(_), value) => self.finish(activity, value, false),
            (Action::Call(tool, _), args @ Value::Object(_)) => self.request(activity, tool, args),
            (Action::Run(..), args @ Value::Object(_)) => {
                self.tree.activities[activity].args = args;
                self.child(activity)
            }
            _ => self.fail(activity, wrong_type()),
        }
    }

    fn start_conversation(&mut self, activity: usize, continues: Option<usize>, prompt: Rc<str>) {
        let run = self.tree.activities[activity].run;
        let earlier = continues.and_then(|step| self.tree.runs[run].steps[step].activities.first());
        let mut messages = match earlier {
            Some(&earlier) => self.tree.activities[earlier].messages.clone(),
            None => Vec::new(),
        };
        let activity = &mut self.tree.activities[activity];
        if messages.is_empty() && !activity.agent.system.is_empty() {
            let system = Rc::clone(&activity.agent.system);
            messages.push(Message::new(Role::System, system));
        }
        messages.push(Message::new(Role::User, Rc::clone(&prompt)));
        activity.messages = messages;
        activity.prompt = prompt;
    }

    /// The tool and its arguments with defaults if the call may be done, else the first problem.
    fn check_request(
        &self,
        activity: usize,
        tool: &str,
        args: &Value,
    ) -> Result<(Usable, Value), Failure> {
        let agent = &self.tree.activities[activity].agent;
        let denied = |what: &str, name: &str| Failure::new("denied", format!("{what} {name}"));
        let usable = agent.can_use.iter().find(|known| *known.name == *tool);
        let usable = usable.ok_or_else(|| denied("tool", tool))?;
        let schema = match &usable.kind {
            ToolKind::BuiltIn(tool) => self.toolbox.schema(*tool),
            ToolKind::Scripted(tool) => &tool.checked,
        };
        let checked = schema.check(args);
        let checked = checked.map_err(|detail| Failure::new("arguments", detail))?;
        let Value::Object(args) = &checked else {
            return Err(wrong_type());
        };
        if let ToolKind::BuiltIn(tool) = usable.kind {
            toolbox::demand(tool, args, |kind, path| {
                if may(&self.tree, activity, kind, path) {
                    Ok(())
                } else {
                    Err(denied(kind.word(), path))
                }
            })?;
            if tool == BuiltIn::Delegate {
                let plan = args.get("plan").and_then(Value::as_text);
                let plan = plan.map_or("", |plan| plan);
                if !agent.plans.iter().any(|known| known == plan) {
                    return Err(denied("plan", plan));
                }
            }
        }
        Ok((usable.clone(), checked))
    }

    fn request(&mut self, activity: usize, tool: &str, args: Value) -> Flow {
        let (usable, args) = match self.check_request(activity, tool, &args) {
            Ok(found) => found,
            Err(failure) => return self.refuse(activity, Rc::from(tool), failure),
        };
        let state = &mut self.tree.activities[activity];
        state.tool = usable.name;
        state.kind = Some(usable.kind);
        state.args = args;
        if !usable.needs_approval {
            return self.execute(activity);
        }
        self.tree.approvals += 1;
        let id = self.tree.approvals;
        state.approval = id;
        let state = &self.tree.activities[activity];
        let (step, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        state.args.write_kept(record.entry("args"));
        record.kind("ask");
        record.int("id", id);
        record.number();
        record.word("r", run);
        record.word("step", step);
        record.int("t", self.tree.clock);
        record.word("tool", &state.tool);
        record.end()?;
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

    fn refuse(&mut self, activity: usize, tool: Rc<str>, failure: Failure) -> Flow {
        let (step, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        record.text("detail", &failure.detail);
        record.kind("refuse");
        record.word("error", &failure.kind);
        record.number();
        record.word("r", run);
        record.word("step", step);
        record.int("t", self.tree.clock);
        record.text("tool", &tool);
        record.end()?;
        self.tree.activities[activity].tool = tool;
        self.settle(activity, Err(failure))
    }

    fn decide(&mut self, activity: usize, yes: bool, by: &str) -> Flow {
        let Activity { approval, .. } = self.tree.activities[activity];
        self.tree.waiting.remove(&approval);
        let (_, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        record.word("by", by);
        record.kind("answer");
        record.int("id", approval);
        record.number();
        record.word("r", run);
        record.int("t", self.tree.clock);
        record.bool("yes", yes);
        record.end()?;
        if yes {
            return self.execute(activity);
        }
        let tool = self.tree.activities[activity].tool.to_string();
        self.settle(activity, Err(Failure::new("refused", tool)))
    }

    /// The time limit of the activity's step.
    fn timeout(&self, activity: usize) -> Option<i64> {
        let activity = &self.tree.activities[activity];
        self.tree.runs[activity.run].plan.steps[activity.step].timeout
    }

    fn execute(&mut self, activity: usize) -> Flow {
        let kind = self.tree.activities[activity].kind.clone();
        let kind = kind.expect("a tool was asked for");
        if matches!(kind, ToolKind::BuiltIn(BuiltIn::Delegate)) {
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
        let done = match self.take_tool(&kind)? {
            Some(done) => done,
            None => {
                let limit = self.timeout(activity).filter(|_| !is_ask);
                self.perform(activity, &kind)?.within(limit)
            }
        };
        let state = &self.tree.activities[activity];
        let (step, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        state.args.write_canonical(record.entry("args"));
        record.int("attempt", attempt);
        record.int("cost", done.cost);
        write_error(&mut record, "tool", &done.result);
        record.number();
        record.bool("ok", done.result.is_ok());
        if let Ok(value) = &done.result {
            value.write_kept(record.entry("out"));
        }
        record.word("r", run);
        record.word("step", step);
        record.int("t", self.tree.clock);
        record.word("tool", &state.tool);
        record.end()?;
        self.tree
            .queue(activity, done.cost, Next::Settle(done.result));
        Ok(())
    }

    /// What the log says that a tool did, if it is not used up. Counts a scripted tool.
    fn take_tool(&mut self, kind: &ToolKind) -> Flow<Option<Done>> {
        self.journal.check_stop()?;
        let done = match self.journal.next() {
            Some(record) => Some(recorded(record, "tool", "out").ok_or(Halt::Diverged)?.0),
            None => None,
        };
        Ok(match kind {
            ToolKind::BuiltIn(tool) => done.filter(|_| !tool.is_on_table()),
            ToolKind::Scripted(tool) => {
                count_call(&mut self.tree.tool_calls, tool.id);
                done
            }
        })
    }

    /// Does the activity's tool.
    fn perform(&mut self, activity: usize, kind: &ToolKind) -> Flow<Done> {
        self.journal.flush()?;
        self.counts.tools += 1;
        let state = &self.tree.activities[activity];
        match kind {
            ToolKind::Scripted(tool) => {
                let calls = self.tree.tool_calls[tool.id];
                let result = if calls <= tool.fail {
                    Err(Failure {
                        kind: tool.error.clone().into(),
                        detail: format!("call {calls}"),
                    })
                } else {
                    let shared = &[state.args.clone(), Value::Int(calls)];
                    let scope = Scope {
                        shared,
                        locals: &[],
                        parsed: &self.parsed,
                    };
                    evaluate(&tool.result, scope).map_err(Failure::from)
                };
                let cost = tool.latency;
                Ok(Done { result, cost })
            }
            ToolKind::BuiltIn(tool) => {
                let args = state.args.clone();
                let args = args.as_object().ok_or(Halt::Diverged)?;
                let mut table = std::mem::take(&mut self.tree.table);
                let tree = &self.tree;
                let may = |kind: Demand, path: &str| may(tree, activity, kind, path);
                let done = toolbox::perform(*tool, args, self.workspace, &mut table, may);
                self.tree.table = table;
                Ok(done?)
            }
        }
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
                ("detail", Value::text(&failure.detail)),
                ("error", Value::text(&failure.kind)),
            ])
        });
        let state = &mut self.tree.activities[activity];
        let limit = state.agent.clip as usize;
        let text = value.with_canonical(|text| {
            if text.len() <= limit {
                return Rc::from(as_text(text));
            }
            let mut out = Vec::with_capacity(limit + 32);
            text::write_clipped(as_text(text), limit, &mut out);
            Rc::from(into_text(out))
        });
        state
            .messages
            .push(Message::of_tool(Rc::clone(&state.tool), text, ok));
        self.next(activity)
    }

    fn retry_or_fail(&mut self, activity: usize, failure: Failure) -> Flow {
        let state = &self.tree.activities[activity];
        let attempts = state.attempts;
        let step = &self.tree.runs[state.run].plan.steps[state.step];
        let passes = matches!(&*failure.kind, "unavailable" | "timeout" | "overloaded");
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
        let (step, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        record.int("attempt", attempts);
        record.kind("retry");
        record.number();
        record.word("r", run);
        record.word("step", step);
        record.int("t", self.tree.clock);
        record.int("wait", wait);
        record.end()?;
        self.tree.queue(activity, wait, next);
        Ok(())
    }

    /// Starts the run that the activity is for.
    fn child(&mut self, activity: usize) -> Flow {
        let state = &self.tree.activities[activity];
        let above = &self.tree.runs[state.run];
        let empty = Object::default();
        let args = state.args.as_object().unwrap_or(&empty);
        let (plan, given) = match &above.plan.steps[state.step].action {
            Action::Run(plan, _) => (plan.as_str(), args),
            _ => (
                args.get("plan").and_then(Value::as_text).map_or("", |p| p),
                args.get("args")
                    .and_then(Value::as_object)
                    .unwrap_or(&empty),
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
            let (step, run) = names(&self.tree, activity);
            let mut record = self.journal.record()?;
            record.int("after", done.after);
            record.int("before", done.before);
            record.int("dropped", done.dropped as i64);
            record.kind("compact");
            record.number();
            record.word("r", run);
            record.word("step", step);
            record.int("t", self.tree.clock);
            record.end()?;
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
        let (step, run) = names(&self.tree, activity);
        let mut record = self.journal.record()?;
        record.int("attempt", state.attempts);
        record.int("completion", spoken.completion);
        record.int("cost", spoken.cost);
        write_error(&mut record, "model", &spoken.reply);
        record.number();
        record.bool("ok", spoken.reply.is_ok());
        record.int("prompt", prompt);
        record.word("r", run);
        if let Ok(reply) = &spoken.reply {
            record.text("reply", reply);
        }
        record.word("step", step);
        record.int("t", self.tree.clock);
        record.int("turn", state.turns);
        record.end()?;
        self.tree
            .queue(activity, spoken.cost, Next::Hear(spoken.reply));
        Ok(())
    }

    /// Lets the model of the activity's agent reply, or takes its reply from the log.
    fn ask_model(&mut self, activity: usize) -> Flow<Spoken> {
        self.journal.check_stop()?;
        let from_log = match self.journal.next() {
            Some(record) => Some(recorded_reply(record).ok_or(Halt::Diverged)?),
            None => None,
        };
        let state = &mut self.tree.activities[activity];
        let agent = Rc::clone(&state.agent);
        let model = agent.talks_to.as_ref().expect("agents have a model");
        let calls = count_call(&mut self.tree.model_calls, model.id);
        state.model_call = calls;
        if let Some(spoken) = from_log {
            return Ok(spoken);
        }
        self.journal.flush()?;
        self.counts.models += 1;
        let reply = if model.overload > 0 && calls % model.overload == 0 {
            Err(Failure::new("overloaded", format!("call {calls}")))
        } else {
            reply(model, state, calls, &self.parsed).map_err(Failure::from)
        };
        let completion = reply.as_deref().map_or(0, crate::bytes::tokens);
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
    fn hear(&mut self, activity: usize, reply: Result<Rc<str>, Failure>) -> Flow {
        let reply = match reply {
            Ok(reply) => reply,
            Err(failure) => return self.retry_or_fail(activity, failure),
        };
        let state = &mut self.tree.activities[activity];
        let model = state.agent.talks_to.as_ref();
        let model = model.expect("agents have a model");
        let mut generator = Generator::new((model.seed * 7919 + state.model_call) % 2147483646 + 1);
        // The reply comes in pieces of random sizes.
        let size = Divisor::new(model.chunk);
        let mut arrived = 0;
        while arrived < reply.len() {
            arrived += 1 + size.rest(generator.next()) as usize;
            self.tree.chunks += 1;
        }
        let (text, calls) = reply::read(&reply);
        state.messages.push(Message::new(Role::Assistant, reply));
        state.calls += calls.len();
        if calls.is_empty() {
            let value = object([
                ("calls", Value::size(state.calls)),
                ("text", Value::text(&text)),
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
                self.refuse(activity, Rc::from("?"), Failure::new("malformed", detail))
            }
            Some(Call::Tool { name, args }) => self.request(activity, &name, args),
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
                Value::list(results)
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
        let mut locals = run_state.locals(step, item);
        locals[2] = object([
            ("detail", Value::text(&failure.detail)),
            ("kind", Value::text(&failure.kind)),
        ]);
        match evaluate(handler, plan_scope(run_state, &locals, &self.parsed)) {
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
        match &result {
            Ok(value) => {
                state.status = RunStatus::Done;
                state.result = value.clone();
            }
            Err(failure) => {
                state.status = RunStatus::Failed;
                state.error = Some(RunError {
                    failure: failure.clone(),
                    step: step.to_string(),
                });
            }
        }
        let parent = state.parent;
        let mut record = self.journal.record()?;
        write_error(&mut record, "end", &result);
        record.number();
        record.word("r", &state.id);
        if let Ok(value) = &result {
            value.write_kept(record.entry("result"));
        }
        record.word("status", state.status.word());
        if result.is_err() {
            record.word("step", step);
        }
        record.int("t", self.tree.clock);
        record.end()?;
        match parent {
            Some(activity) if self.tree.is_alive(activity) => self.settle(activity, result),
            _ => Ok(()),
        }
    }
}

/// The name of the activity's step and the id of its run.
fn names(tree: &Tree, activity: usize) -> (&str, &str) {
    let activity = &tree.activities[activity];
    let run = &tree.runs[activity.run];
    (&run.plan.steps[activity.step].name, &run.id)
}

/// Writes the entries `detail`, `e` and `error`, of which only `e` is there without an error.
fn write_error<T>(record: &mut Record, kind: &'static str, result: &Result<T, Failure>) {
    match result {
        Ok(_) => record.kind(kind),
        Err(failure) => {
            record.text("detail", &failure.detail);
            record.kind(kind);
            record.text("error", &failure.kind);
        }
    }
}

/// Whether the activity's agent may do it, and those of all activities it is under.
fn may(tree: &Tree, activity: usize, kind: Demand, path: &str) -> bool {
    let mut next = Some(activity);
    while let Some(at) = next {
        let activity = &tree.activities[at];
        if !paths::allows(&activity.agent, kind, path) {
            return false;
        }
        next = tree.runs[activity.run].parent;
    }
    true
}

fn as_text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("canonical text is UTF-8")
}

/// What the script lets a model say.
fn reply(
    model: &Model,
    activity: &Activity,
    calls: i64,
    parsed: &Parsed,
) -> Result<Rc<str>, evaluate::Error> {
    let last = activity.messages.last().expect("a prompt was added");
    let shared = &[
        object([
            ("name", last.name()),
            ("ok", Value::Bool(last.ok)),
            ("role", Value::text(last.role.word())),
            ("text", Value::Text(Rc::clone(&last.text))),
        ]),
        Value::Text(Rc::clone(&activity.prompt)),
        Value::Int(activity.turns),
        Value::Int(calls),
    ];
    let scope = Scope {
        shared,
        locals: &[],
        parsed,
    };
    let mut chosen = model.otherwise.as_ref();
    for (condition, reply) in &model.rules {
        if evaluate_bool(condition, scope)? {
            chosen = Some(reply);
            break;
        }
    }
    let mut out = Vec::with_capacity(1024);
    if let Some(reply) = chosen {
        write_display(reply, scope, &mut out)?;
    }
    Ok(Rc::from(into_text(out)))
}
