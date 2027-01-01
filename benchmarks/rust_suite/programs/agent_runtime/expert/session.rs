//! Runs the statements of a script and prints what they say.

use crate::ast::*;
use crate::binder::{check_ranges, constant};
use crate::engine::{arguments, Counts, Engine};
use crate::evaluate::Parsed;
use crate::expression_parser::{Parser, Syntax};
use crate::journal::{entries, Halt, Journal, Known, Log};
use crate::lexer::{self, Kind, Token};
use crate::parser::MOST;
use crate::paths::normalize;
use crate::run::{RunStatus, Tree};
use crate::text::{fnv, lines};
use crate::toolbox::{BuiltIn, Toolbox};
use crate::value::{into_text, write_text, Value};
use crate::workspace::{Failure, Fault, Mode, Workspace};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Why a statement failed.
enum Problem {
    Message(String),
    Io(io::Error),
}

impl From<String> for Problem {
    fn from(message: String) -> Problem {
        Problem::Message(message)
    }
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Problem {
        Problem::Io(error)
    }
}

impl From<Fault> for Problem {
    fn from(fault: Fault) -> Problem {
        match fault {
            Fault::Failed(Failure { kind, detail }) => Problem::Message(format!("{kind} {detail}")),
            Fault::Io(error) => Problem::Io(error),
        }
    }
}

type Outcome<T = ()> = Result<T, Problem>;

#[derive(Default)]
pub struct Totals {
    pub runs: usize,
    pub records: usize,
    pub counts: Counts,
    pub chunks: i64,
    pub tokens: i64,
}

/// A run that there was.
struct Past {
    /// Its state, unless it was forgotten.
    tree: Option<Tree>,
    known: Known,
}

pub struct Session {
    logs: PathBuf,
    workspace: Workspace,
    toolbox: Toolbox,
    definitions: Definitions,
    runs: BTreeMap<String, Past>,
    pub totals: Totals,
    pub out: String,
}

fn path_of(path: &str) -> Outcome<Cow<'_, str>> {
    normalize(path).ok_or_else(|| Problem::Message(format!("path {path}")))
}

/// Writes a line of the output. Writing to a string does not fail.
macro_rules! say {
    ($out:expr, $($part:tt)*) => {
        writeln!($out, $($part)*).expect("writing to a string")
    };
}

/// Makes an empty folder where there may be a full one.
fn make_empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => fs::create_dir(folder),
    }
}

/// The start of a run as its log has it: the plan, the arguments, the seed and the answers.
struct Start {
    plan: Rc<Plan>,
    args: Vec<Value>,
    seed: i64,
    answers: Vec<Answer>,
}

impl Session {
    pub fn new(folder: &Path) -> io::Result<Session> {
        let workspace = folder.join("workspace");
        let logs = folder.join("logs");
        make_empty(&workspace)?;
        make_empty(&logs)?;
        Ok(Session {
            logs,
            workspace: Workspace::new(workspace),
            toolbox: Toolbox::new(),
            definitions: Definitions::default(),
            runs: BTreeMap::new(),
            totals: Totals::default(),
            out: String::new(),
        })
    }

    pub fn write_file(&mut self, path: &str, text: &str) -> Result<(), Fault> {
        self.workspace.write(path, text, Mode::Replace)
    }

    pub fn log_path(&self, name: &str) -> PathBuf {
        self.logs.join(format!("{name}.log"))
    }

    /// Runs a script. Fails only when a file operation does.
    pub fn run_script(&mut self, source: &str) -> io::Result<()> {
        let tokens = match lexer::tokens(source) {
            Ok(tokens) => tokens,
            Err(line) => {
                say!(self.out, "error: line {line}: syntax");
                return Ok(());
            }
        };
        let last_line = 1 + source.matches('\n').count();
        let mut at = 0;
        while at < tokens.len() {
            let mut parser = Parser::new(&tokens, at, last_line);
            match parser.statement() {
                Err(Syntax(line)) => say!(self.out, "error: line {line}: syntax"),
                Ok(statement) => match self.execute(statement) {
                    Ok(()) => {}
                    Err(Problem::Message(message)) => {
                        say!(self.out, "error: line {}: {message}", tokens[at].line);
                    }
                    Err(Problem::Io(error)) => return Err(error),
                },
            }
            at = end_of_statement(&tokens, at);
        }
        Ok(())
    }

    fn execute(&mut self, statement: Statement) -> Outcome {
        match statement {
            Statement::Model(model, ranges) => self.definitions.add_model(model, &ranges)?,
            Statement::Tool(tool, ranges) => self.definitions.add_tool(tool, &ranges)?,
            Statement::Agent(agent, ranges) => self.definitions.add_agent(agent, &ranges)?,
            Statement::Plan(plan, ranges) => self.definitions.add_plan(plan, &ranges)?,
            Statement::File(path, text) => self.write_file(&path_of(&path)?, &text)?,
            Statement::Remove(path) => self.workspace.remove(&path_of(&path)?)?,
            Statement::Eval(mut expr) => say!(self.out, "{}", constant(&mut expr)?.canonical()),
            Statement::Run {
                plan,
                args,
                name,
                seed,
                stop,
                answers,
                ranges,
            } => {
                let start = self.check_run(&plan, args, &name, &ranges, seed, answers)?;
                let journal = Journal::create(&self.log_path(&name), size_of(stop))?;
                self.go(name, start, journal, Vec::new())?;
            }
            Statement::Resume {
                name,
                stop,
                answers,
                ranges,
            } => {
                check_ranges(&ranges)?;
                self.go_again(name, Some(size_of(stop)), answers)?;
            }
            Statement::Replay(name) => self.go_again(name, None, Vec::new())?,
            Statement::Tear(name, count) => {
                let file = OpenOptions::new()
                    .write(true)
                    .open(self.known_log(&name)?)?;
                let length = file.metadata()?.len();
                file.set_len(length.saturating_sub(count as u64))?;
            }
            Statement::Alter {
                name,
                record,
                old,
                new,
            } => self.alter(&name, record, &old, &new)?,
            Statement::ShowLog(name, kind) => {
                for record in self.read_log(&name)?.of_kind(kind.as_deref()) {
                    self.out.push_str(record);
                    self.out.push('\n');
                }
            }
            Statement::ShowTable(name) => {
                let mut text = String::new();
                for (key, value) in &self.tree(&name)?.table {
                    say!(text, "{key} {}", value.canonical());
                }
                self.out.push_str(&text);
            }
            Statement::ShowMessages(name, step, item) => {
                let text = messages_text(self.tree(&name)?, &step, item)
                    .ok_or_else(|| format!("unknown step {step}"))?;
                self.out.push_str(&text);
            }
            Statement::ShowState(name) => {
                let text = self.tree(&name)?.state_text(&self.definitions);
                self.out.push_str(&into_text(text));
            }
            Statement::ShowFile(path) => {
                let path = path_of(&path)?;
                let text = self.workspace.page(&path).map_err(Fault::from)?.text();
                let sum = crc32fast::hash(text.as_bytes());
                say!(self.out, "file {path} bytes={} crc={sum:08x}", text.len());
                for line in lines(text) {
                    say!(self.out, "  {line}");
                }
            }
            Statement::ShowTool(name) => {
                let scripted = self.definitions.tools.get(&name).map(|tool| &tool.shown);
                let schema = scripted
                    .or_else(|| BuiltIn::find(&name).map(|tool| self.toolbox.shown(tool)))
                    .ok_or_else(|| format!("unknown tool {name}"))?;
                say!(self.out, "{}", schema.canonical());
            }
            Statement::Forget(name) => {
                if let Some(Past { tree, .. }) = self.runs.get_mut(&name) {
                    if tree.take().is_some() {
                        return Ok(());
                    }
                }
                return Err(Problem::Message(format!("unknown run {name}")));
            }
            Statement::Totals => {
                let Totals {
                    runs,
                    records,
                    counts,
                    chunks,
                    tokens,
                } = &self.totals;
                say!(
                    self.out,
                    "runs={runs} records={records} tools={} models={} chunks={chunks} tokens={tokens}",
                    counts.tools,
                    counts.models
                );
            }
        }
        Ok(())
    }

    /// The state of a run that is in memory.
    fn tree(&self, name: &str) -> Outcome<&Tree> {
        match self.runs.get(name) {
            Some(Past {
                tree: Some(tree), ..
            }) => Ok(tree),
            _ => Err(Problem::Message(format!("unknown run {name}"))),
        }
    }

    /// The log of a run that there was.
    fn known_log(&self, name: &str) -> Outcome<PathBuf> {
        if !self.runs.contains_key(name) {
            return Err(Problem::Message(format!("unknown run {name}")));
        }
        Ok(self.log_path(name))
    }

    fn read_log(&self, name: &str) -> Outcome<Log> {
        let path = self.known_log(name)?;
        Ok(Log::read(&path, &self.runs[name].known)?)
    }

    fn check_run(
        &self,
        plan: &str,
        mut args: Expr,
        name: &str,
        ranges: &[Range],
        seed: i64,
        answers: Vec<Answer>,
    ) -> Outcome<Start> {
        let plan = self
            .definitions
            .plans
            .get(plan)
            .ok_or_else(|| format!("unknown plan {plan}"))?;
        let Value::Object(given) = constant(&mut args)? else {
            return Err(Problem::Message("expression type".to_string()));
        };
        if self.runs.contains_key(name) {
            return Err(Problem::Message(format!("duplicate run {name}")));
        }
        check_ranges(ranges)?;
        let args = arguments(plan, &given).map_err(|detail| format!("arguments {detail}"))?;
        Ok(Start {
            plan: Rc::clone(plan),
            args,
            seed,
            answers,
        })
    }

    /// The start that the first record of a log says, if it is one that can be run.
    fn read_start(&self, record: &str) -> Option<Start> {
        let wanted = ["answers", "args", "e", "plan", "seed"];
        let [answers, args, kind, plan, seed] = entries(record, wanted);
        if &**kind?.as_text()? != "start" {
            return None;
        }
        let in_range = |value: &Value| value.as_int().filter(|n| (0..=MOST).contains(n));
        let plan = self.definitions.plans.get(&**plan?.as_text()?)?;
        let args = arguments(plan, args?.as_object()?).ok()?;
        let read_answer = |answer: &Value| match answer.as_list()? {
            [Value::Text(tool), Value::Bool(yes), after] => Some(Answer {
                tool: tool.to_string(),
                yes: *yes,
                after: in_range(after)?,
            }),
            _ => None,
        };
        let answers = answers?;
        let answers = answers.as_list()?.iter().map(read_answer);
        Some(Start {
            plan: Rc::clone(plan),
            args,
            seed: in_range(&seed?)?,
            answers: answers.collect::<Option<_>>()?,
        })
    }

    /// Replays a log. With `resume`, which may have a limit, goes on where it ends.
    fn go_again(
        &mut self,
        name: String,
        resume: Option<Option<usize>>,
        answers: Vec<(i64, bool)>,
    ) -> Outcome {
        let path = self.known_log(&name)?;
        let log = self.read_log(&name)?;
        let start = log
            .get(0)
            .and_then(|record| self.read_start(record))
            .ok_or_else(|| format!("empty log {name}"))?;
        say!(
            self.out,
            "log {name} records={} dropped={}",
            log.len(),
            log.dropped
        );
        let journal = match resume {
            None => Journal::replay(log),
            Some(stop) => {
                if log.dropped > 0 {
                    let file = OpenOptions::new().write(true).open(&path)?;
                    file.set_len(log.good as u64)?;
                }
                Journal::resume(&path, log, stop)?
            }
        };
        self.go(name, start, journal, answers)
    }

    /// Runs and prints how it ended.
    fn go(
        &mut self,
        name: String,
        start: Start,
        journal: Journal,
        given: Vec<(i64, bool)>,
    ) -> Outcome {
        let mut engine = Engine {
            definitions: &self.definitions,
            toolbox: &self.toolbox,
            workspace: &mut self.workspace,
            journal,
            given: given.into_iter(),
            tree: Tree::new(start.seed, start.answers),
            counts: Counts::default(),
            parsed: Parsed::default(),
        };
        let halt = engine.run(start.plan, start.args).err();
        engine.journal.flush()?;
        engine.tree.records = engine.journal.count;
        let Engine {
            tree,
            counts,
            journal,
            ..
        } = engine;
        let first = &tree.runs[0];
        let status = match &halt {
            None if first.status == RunStatus::Done => "done",
            None => "failed",
            Some(Halt::Stopped) => "stopped",
            Some(Halt::Diverged) => "diverged",
            Some(Halt::Waiting) => "waiting",
            Some(Halt::Io(error)) => return Err(io::Error::from(error.kind()).into()),
        };
        say!(
            self.out,
            "{name} {status} time={} steps={} tokens={} records={} state={:016x}",
            tree.clock,
            first.steps_used,
            first.tokens_used,
            tree.records,
            fnv(&tree.state_text(&self.definitions))
        );
        match halt {
            None => match &first.error {
                None => say!(self.out, "  result {}", first.result.canonical()),
                Some(error) => say!(
                    self.out,
                    "  error {} {}: {}",
                    error.failure.kind,
                    error.step,
                    error.failure.detail
                ),
            },
            Some(Halt::Waiting) => {
                for (id, activity) in tree.open_approvals() {
                    let args = activity.args.canonical();
                    say!(self.out, "  approve {id} {} {args}", activity.tool);
                }
            }
            Some(Halt::Diverged) => say!(self.out, "  record {}", tree.records),
            Some(_) => {}
        }
        self.totals.runs += 1;
        self.totals.records += tree.records;
        self.totals.counts.tools += counts.tools;
        self.totals.counts.models += counts.models;
        self.totals.chunks += tree.chunks;
        self.totals.tokens += first.tokens_used;
        let known = journal.known();
        let tree = Some(tree);
        self.runs.insert(name, Past { tree, known });
        Ok(())
    }

    fn alter(&mut self, name: &str, number: i64, old: &str, new: &str) -> Outcome {
        let path = self.known_log(name)?;
        let log = self.read_log(name)?;
        let (number, text) = usize::try_from(number)
            .ok()
            .and_then(|number| Some((number, log.get(number)?)))
            .filter(|(_, text)| !old.is_empty() && text.contains(old))
            .ok_or_else(|| format!("record {number}"))?;
        let mut bytes = log.with(number, &text.replacen(old, new, 1));
        let all = fs::read(&path)?;
        bytes.extend_from_slice(&all[log.good..]);
        File::create(&path)?.write_all(&bytes)?;
        if let Some(past) = self.runs.get_mut(name) {
            past.known.clear();
        }
        Ok(())
    }
}

fn size_of(stop: Option<i64>) -> Option<usize> {
    stop.map(|stop| stop as usize)
}

/// The place after the next `;` that is outside all brackets.
fn end_of_statement(tokens: &[Token], start: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(start) {
        match token.kind {
            Kind::Symbol("(" | "[" | "{") => depth += 1,
            Kind::Symbol(")" | "]" | "}") => depth = depth.saturating_sub(1),
            Kind::Symbol(";") if depth == 0 => return at + 1,
            _ => {}
        }
    }
    tokens.len()
}

/// The messages of an item of a step of the first run.
fn messages_text(tree: &Tree, step: &str, item: i64) -> Option<String> {
    let run = tree.runs.first()?;
    let state = &run.steps[run.plan.step(step)?];
    let activity = *state.activities.get(usize::try_from(item).ok()?)?;
    let messages = &tree.activities[activity].messages;
    if messages.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for message in messages {
        let name = message.name.as_deref().unwrap_or_default();
        let space = if name.is_empty() { "" } else { " " };
        let error = if message.ok { "" } else { " error" };
        for part in ["[", message.role.word(), space, name, error, "] "] {
            out.extend_from_slice(part.as_bytes());
        }
        write_text(&message.text, &mut out);
        out.push(b'\n');
    }
    Some(into_text(out))
}
