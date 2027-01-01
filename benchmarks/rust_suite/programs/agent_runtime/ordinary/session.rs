//! Runs the statements of a script and prints what they say.

use crate::ast::*;
use crate::binder::{check_ranges, constant};
use crate::engine::{arguments, Counts, Engine, Halt};
use crate::expression_parser::{Parser, Syntax};
use crate::journal::{write_line, Journal, Log, Record};
use crate::lexer::{self, Kind, Token};
use crate::parser::MOST;
use crate::paths::normalize;
use crate::run::{RunStatus, Tree};
use crate::text::{fnv, lines};
use crate::toolbox::Toolbox;
use crate::value::{write_text, Object, Value};
use crate::workspace::{Failure, Fault, Mode, Workspace};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs::{self, File, OpenOptions};
use std::io;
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

pub struct Session {
    logs: PathBuf,
    workspace: Workspace,
    toolbox: Toolbox,
    definitions: Definitions,
    /// All runs by name, with their state unless it was forgotten.
    runs: BTreeMap<String, Option<Tree>>,
    pub totals: Totals,
    pub out: String,
}

fn path_of(path: &str) -> Outcome<String> {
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

    pub fn write_file(&self, path: &str, text: &str) -> Result<(), Fault> {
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
                for record in Log::read(&self.known_log(&name)?)?.records {
                    let own = record.value.get("e").and_then(Value::as_text);
                    if kind.is_none() || kind.as_deref() == own {
                        say!(self.out, "{}", record.text);
                    }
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
                let text = self.tree(&name)?.state_text();
                self.out.push_str(&text);
            }
            Statement::ShowFile(path) => {
                let path = path_of(&path)?;
                let text = self.workspace.text(&path)?;
                let sum = crc32fast::hash(text.as_bytes());
                say!(self.out, "file {path} bytes={} crc={sum:08x}", text.len());
                for line in lines(&text) {
                    say!(self.out, "  {line}");
                }
            }
            Statement::ShowTool(name) => {
                let scripted = self.definitions.tools.get(&name).map(|tool| &tool.shown);
                let schema = scripted
                    .or_else(|| self.toolbox.shown(&name))
                    .ok_or_else(|| format!("unknown tool {name}"))?;
                say!(self.out, "{}", schema.canonical());
            }
            Statement::Forget(name) => {
                self.tree(&name)?;
                self.runs.insert(name, None);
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
            Some(Some(tree)) => Ok(tree),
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
    fn read_start(&self, record: &Object) -> Option<Start> {
        if record.get("e")?.as_text()? != "start" {
            return None;
        }
        let in_range = |value: &Value| value.as_int().filter(|n| (0..=MOST).contains(n));
        let plan = self.definitions.plans.get(record.get("plan")?.as_text()?)?;
        let args = arguments(plan, record.get("args")?.as_object()?).ok()?;
        let read_answer = |answer: &Value| match answer.as_list()? {
            [Value::Text(tool), Value::Bool(yes), after] => Some(Answer {
                tool: tool.clone(),
                yes: *yes,
                after: in_range(after)?,
            }),
            _ => None,
        };
        let answers = record.get("answers")?.as_list()?;
        Some(Start {
            plan: Rc::clone(plan),
            args,
            seed: in_range(record.get("seed")?)?,
            answers: answers.iter().map(read_answer).collect::<Option<_>>()?,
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
        let log = Log::read(&path)?;
        let start = log
            .records
            .first()
            .and_then(|record| self.read_start(&record.value))
            .ok_or_else(|| format!("empty log {name}"))?;
        say!(
            self.out,
            "log {name} records={} dropped={}",
            log.records.len(),
            log.dropped
        );
        let old = log.records;
        let journal = match resume {
            None => Journal::replay(old),
            Some(stop) => {
                if log.dropped > 0 {
                    let file = OpenOptions::new().write(true).open(&path)?;
                    file.set_len(log.good as u64)?;
                }
                Journal::resume(&path, old, stop)?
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
            workspace: &self.workspace,
            journal,
            given: given.into_iter(),
            tree: Tree::new(start.seed, start.answers),
            counts: Counts::default(),
        };
        let halt = engine.run(start.plan, start.args).err();
        let Engine { tree, counts, .. } = engine;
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
            fnv(tree.state_text().as_bytes())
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
                    let args = Value::Object(activity.args.clone()).canonical();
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
        self.runs.insert(name, Some(tree));
        Ok(())
    }

    fn alter(&self, name: &str, number: i64, old: &str, new: &str) -> Outcome {
        let path = self.known_log(name)?;
        let mut log = Log::read(&path)?;
        let record = usize::try_from(number)
            .ok()
            .and_then(|number| log.records.get_mut(number))
            .filter(|record| !old.is_empty() && record.text.contains(old))
            .ok_or_else(|| format!("record {number}"))?;
        record.text = record.text.replacen(old, new, 1);
        let mut bytes = Vec::new();
        for Record { text, .. } in &log.records {
            write_line(text, &mut bytes);
        }
        let all = fs::read(&path)?;
        bytes.extend_from_slice(&all[log.good..]);
        io::Write::write_all(&mut File::create(&path)?, &bytes)?;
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
    let mut out = String::new();
    for message in messages {
        out.push('[');
        out.push_str(message.role.word());
        if !message.name.is_empty() {
            out.push(' ');
            out.push_str(&message.name);
        }
        if !message.ok {
            out.push_str(" error");
        }
        out.push_str("] ");
        write_text(&message.text, &mut out);
        out.push('\n');
    }
    Some(out)
}
