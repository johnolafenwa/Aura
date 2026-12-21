//! `aura repl` (ADR-0304): an interactive session that checks and runs each
//! input as part of one growing program.
//!
//! The session is a source file kept in memory: the imports, then the
//! declarations, then the statements that ran without error, in the order
//! they were typed. Each new input is checked against the whole session and
//! run through the MIR runtime. Earlier statements run again with their
//! output hidden, so their bindings exist for the new input, and only the
//! new input's output is shown. A bare expression prints its value.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use aura_compiler::ast::Stmt;
use aura_compiler::{Diagnostic, Result as AuraResult};

use crate::render_error;

/// An input that is neither Aura code nor a command the REPL knows.
const INVALID_INPUT: &str = "AU1231";

/// Marks where the new input's output begins. Everything printed before it
/// comes from replayed statements.
const OUTPUT_MARKER: &str = "\u{1}aura-repl-output\u{1}";

const HELP: &str = "\
Type Aura code to check and run it. A bare expression prints its value.
A line ending in `:` starts a block; finish it with an empty line.

Commands:
  :help           show this help
  :show           print the session as one source file
  :undo           drop the last declaration or statement
  :reset          start an empty session
  :load <file>    add a file's imports, declarations and statements
  :type <expr>    show the type of an expression without running it
  :quit           leave (also :q, :exit, or end of input)
";

#[derive(Clone, Debug, PartialEq, Eq)]
enum EntryKind {
    Import,
    /// A declaration and the names it binds.
    Item(Vec<String>),
    Statement,
}

#[derive(Clone, Debug)]
struct Entry {
    kind: EntryKind,
    text: String,
}

/// What the REPL holds between inputs.
pub struct Session {
    entries: Vec<Entry>,
    path: PathBuf,
}

/// The result of one input.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Text the new input printed.
    pub output: String,
    /// Rendered diagnostics, empty when the input succeeded.
    pub errors: String,
    /// Whether the REPL should stop.
    pub quit: bool,
}

impl Outcome {
    fn error(text: String) -> Self {
        Self {
            errors: text,
            ..Self::default()
        }
    }

    fn output(text: impl Into<String>) -> Self {
        Self {
            output: text.into(),
            ..Self::default()
        }
    }
}

impl Session {
    /// An empty session whose program sits at `path`: imports of sibling
    /// modules and the package resolve from there.
    pub fn new(path: PathBuf) -> Self {
        Self {
            entries: Vec::new(),
            path,
        }
    }

    /// The session as one source file, with `extra` statements after the
    /// output marker.
    fn program(&self, extra: Option<&str>) -> String {
        let mut text = String::new();
        for kind in [EntryKind::Import, EntryKind::Item(Vec::new())] {
            for entry in &self.entries {
                let same = matches!(
                    (&kind, &entry.kind),
                    (EntryKind::Import, EntryKind::Import)
                        | (EntryKind::Item(_), EntryKind::Item(_))
                );
                if same {
                    text.push_str(&entry.text);
                    ensure_newline(&mut text);
                }
            }
        }
        // A leading statement keeps a typed `x = 1` an ordinary binding: a
        // name assigned above the first statement would be a constant.
        text.push_str("pass\n");
        for entry in &self.entries {
            if entry.kind == EntryKind::Statement {
                text.push_str(&entry.text);
                ensure_newline(&mut text);
            }
        }
        if let Some(extra) = extra {
            text.push_str(&format!("print({OUTPUT_MARKER:?})\n"));
            text.push_str(extra);
            ensure_newline(&mut text);
        }
        text
    }

    fn render(&self, program: &str, error: &Diagnostic) -> String {
        let mut error = error.clone();
        // The session file does not exist; name it `<repl>`.
        let session_file = self.path.file_name().and_then(|name| name.to_str());
        if error
            .render_path
            .as_deref()
            .is_some_and(|path| session_file.is_some_and(|file| path.ends_with(file)))
        {
            error.render_path = None;
            error.render_source = None;
        }
        format!("{}\n", render_error("<repl>", program, &error))
    }

    fn check(&self, program: &str) -> AuraResult<()> {
        aura_compiler::check_path_with_source(&self.path, program).map(|_| ())
    }

    /// Runs `program` and returns what it printed after the marker.
    fn run(&self, program: &str) -> (String, AuraResult<()>) {
        let captured = Arc::new(Mutex::new(String::new()));
        let sink_buffer = Arc::clone(&captured);
        let sink: aura_compiler::StdoutSink = Arc::new(move |chunk: &str| {
            if let Ok(mut buffer) = sink_buffer.lock() {
                buffer.push_str(chunk);
            }
        });
        let result = aura_compiler::run_path_with_source_and_stdout_sink(&self.path, program, sink)
            .map(|_| ());
        let printed = captured.lock().map(|text| text.clone()).unwrap_or_default();
        let shown = match printed.find(OUTPUT_MARKER) {
            Some(index) => {
                let rest = &printed[index + OUTPUT_MARKER.len()..];
                rest.strip_prefix('\n').unwrap_or(rest).to_string()
            }
            None => String::new(),
        };
        (shown, result)
    }

    /// Handles one complete input: a command or Aura code.
    pub fn eval(&mut self, input: &str) -> Outcome {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Outcome::default();
        }
        if let Some(command) = trimmed.strip_prefix(':') {
            return self.command(command);
        }
        self.code(input)
    }

    fn command(&mut self, command: &str) -> Outcome {
        let (name, argument) = match command.split_once(char::is_whitespace) {
            Some((name, argument)) => (name, argument.trim()),
            None => (command, ""),
        };
        match name {
            "help" | "h" | "?" => Outcome::output(HELP),
            "quit" | "q" | "exit" => Outcome {
                quit: true,
                ..Outcome::default()
            },
            "show" => Outcome::output(self.program(None)),
            "reset" => {
                self.entries.clear();
                Outcome::default()
            }
            "undo" => {
                if self.entries.pop().is_none() {
                    Outcome::output("nothing to undo\n")
                } else {
                    Outcome::default()
                }
            }
            "load" if !argument.is_empty() => match std::fs::read_to_string(argument) {
                Ok(text) => self.code(&text),
                Err(error) => Outcome::error(format!("could not read `{argument}`: {error}\n")),
            },
            "type" if !argument.is_empty() => self.type_of(argument),
            _ => {
                let error =
                    Diagnostic::coded(INVALID_INPUT, format!("unknown REPL command `:{command}`"))
                        .with_help("type `:help` for the commands");
                Outcome::error(self.render("", &error))
            }
        }
    }

    /// The type of an expression, from the editor analysis of a program
    /// that binds it.
    fn type_of(&self, expression: &str) -> Outcome {
        let binding = "__repl_type";
        let statement = format!("{binding} = {expression}\n");
        let program = self.program(Some(&statement));
        if let Err(error) = self.check(&program) {
            return Outcome::error(self.render(&program, &error));
        }
        let analysis = aura_compiler::analyze_path_source(&self.path, &program);
        let prefix = format!("```aura\nbinding {binding}: ");
        let ty = analysis
            .occurrences
            .iter()
            .find_map(|occurrence| occurrence.hover.strip_prefix(&prefix))
            .and_then(|rest| rest.split('\n').next())
            .unwrap_or("unknown");
        Outcome::output(format!("{ty}\n"))
    }

    fn code(&mut self, input: &str) -> Outcome {
        let source = format!("{}\n", input.trim_end());
        let module = match aura_compiler::parse_source(&source) {
            Ok(module) => module,
            Err(error) => return Outcome::error(self.render(&source, &error)),
        };
        let mut imports = Vec::new();
        let mut items = Vec::new();
        let mut statements = Vec::new();
        // Split the input back into its parts by line, so each keeps its
        // own text in the session.
        let lines = source.lines().collect::<Vec<_>>();
        let mut starts: Vec<(usize, EntryKind)> = Vec::new();
        for import in &module.imports {
            starts.push((import.span.line, EntryKind::Import));
        }
        // A typed `x = 1` parses as a module constant; in the session it
        // runs as a statement after the others.
        for constant in &module.constants {
            starts.push((constant.span.line, EntryKind::Statement));
        }
        for item in &module.items {
            let line = item_start_line(item);
            if line == 0 || item.name().starts_with("__") {
                continue;
            }
            starts.push((line, EntryKind::Item(vec![item.name().to_string()])));
        }
        for stmt in &module.top_level_stmts {
            starts.push((stmt_line(stmt), EntryKind::Statement));
        }
        starts.sort_by_key(|(line, _)| *line);
        starts.dedup_by_key(|(line, _)| *line);
        for (index, (line, kind)) in starts.iter().enumerate() {
            let end = starts
                .get(index + 1)
                .map_or(lines.len(), |(next, _)| next - 1);
            // Comments and decorators above a declaration belong to it.
            let mut begin = line - 1;
            while begin > 0 && lines[begin - 1].trim_start().starts_with('@') {
                begin -= 1;
            }
            let text = lines[begin..end].join("\n");
            let entry = Entry {
                kind: kind.clone(),
                text,
            };
            match kind {
                EntryKind::Import => imports.push(entry),
                EntryKind::Item(_) => items.push(entry),
                EntryKind::Statement => statements.push(entry),
            }
        }

        let saved = self.entries.clone();
        for entry in imports.iter().chain(&items) {
            if let EntryKind::Item(names) = &entry.kind {
                // A new declaration replaces an earlier one of the same name.
                self.entries.retain(|old| match &old.kind {
                    EntryKind::Item(old_names) => {
                        !old_names.iter().any(|name| names.contains(name))
                    }
                    _ => true,
                });
            } else if self
                .entries
                .iter()
                .any(|old| old.text.trim() == entry.text.trim())
            {
                continue;
            }
            self.entries.push(entry.clone());
        }

        if statements.is_empty() {
            let program = self.program(None);
            if let Err(error) = self.check(&program) {
                let rendered = self.render(&program, &error);
                self.entries = saved;
                return Outcome::error(rendered);
            }
            return Outcome::default();
        }

        let typed = statements
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        // A lone expression prints its value, unless it has none to print.
        let echo = match (
            module.constants.is_empty(),
            module.top_level_stmts.as_slice(),
        ) {
            (true, [Stmt::Expr(expr)]) if !expr.discarded => {
                Some(format!("print({})", typed.trim()))
            }
            _ => None,
        };
        if let Some(echo) = &echo {
            let program = self.program(Some(echo));
            if self.check(&program).is_ok() && !self.returns_none(typed.trim()) {
                let (output, result) = self.run(&program);
                return match result {
                    Ok(()) => {
                        // Replays keep any change the expression made.
                        self.entries.push(Entry {
                            kind: EntryKind::Statement,
                            text: format!("_ = {}", typed.trim()),
                        });
                        Outcome::output(output)
                    }
                    Err(error) => {
                        self.entries = saved;
                        Outcome {
                            output,
                            errors: self.render(&program, &error),
                            quit: false,
                        }
                    }
                };
            }
        }
        let program = self.program(Some(&typed));
        let (output, result) = self.run(&program);
        match result {
            Ok(()) => {
                self.entries.extend(statements);
                Outcome::output(output)
            }
            Err(error) => {
                let errors = self.render(&program, &error);
                self.entries = saved;
                Outcome {
                    output,
                    errors,
                    quit: false,
                }
            }
        }
    }

    /// Whether `expression` has type `None`, such as a call to a function
    /// that returns nothing: printing it would only print `None`.
    fn returns_none(&self, expression: &str) -> bool {
        matches!(self.type_of(expression), Outcome { ref output, ref errors, .. } if errors.is_empty() && output.trim() == "None")
    }
}

fn ensure_newline(text: &mut String) {
    if !text.ends_with('\n') {
        text.push('\n');
    }
}

fn stmt_line(stmt: &Stmt) -> usize {
    let span = match stmt {
        Stmt::Assign(stmt) => stmt.span,
        Stmt::View(stmt) => stmt.span,
        Stmt::Destructure(stmt) => stmt.span,
        Stmt::Pass(stmt) => stmt.span,
        Stmt::Assert(stmt) => stmt.span,
        Stmt::Return(stmt) => stmt.span,
        Stmt::If(stmt) => stmt.span,
        Stmt::Match(stmt) => stmt.span,
        Stmt::For(stmt) => stmt.span,
        Stmt::With(stmt) => stmt.span,
        Stmt::While(stmt) => stmt.span,
        Stmt::Break(stmt) => stmt.span,
        Stmt::Continue(stmt) => stmt.span,
        Stmt::Expr(stmt) => stmt.span,
    };
    span.line
}

fn item_start_line(item: &aura_compiler::ast::Item) -> usize {
    use aura_compiler::ast::Item;
    let span = match item {
        Item::TypeAlias(item) => item.span,
        Item::Class(item) => item.span,
        Item::Enum(item) => item.span,
        Item::ExternFunction(item) => item.span,
        Item::ExternOpaqueClass(item) => item.span,
        Item::Function(item) => item.span,
        Item::Trait(item) => item.span,
        Item::Impl(item) => item.span,
    };
    span.line
}

/// Whether `text` needs more lines: an open bracket or triple-quoted
/// string, or a block that the user has not ended with an empty line.
pub fn needs_more(text: &str) -> bool {
    let mut depth = 0i32;
    let mut chars = text.chars().peekable();
    let mut quote: Option<(char, bool)> = None;
    while let Some(ch) = chars.next() {
        if let Some((open, triple)) = quote {
            if ch == '\\' {
                chars.next();
            } else if ch == open {
                if !triple {
                    quote = None;
                } else if chars.peek() == Some(&open) {
                    chars.next();
                    if chars.peek() == Some(&open) {
                        chars.next();
                        quote = None;
                    }
                }
            } else if ch == '\n' && !triple {
                quote = None;
            }
            continue;
        }
        match ch {
            '#' => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                }
            }
            '"' | '\'' => {
                let triple = {
                    let mut lookahead = chars.clone();
                    lookahead.next() == Some(ch) && lookahead.next() == Some(ch)
                };
                if triple {
                    chars.next();
                    chars.next();
                }
                quote = Some((ch, triple));
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    if depth > 0 || quote.is_some_and(|(_, triple)| triple) {
        return true;
    }
    let lines = text.lines().collect::<Vec<_>>();
    let opens_block = lines.iter().any(|line| {
        let code = line.split('#').next().unwrap_or("").trim_end();
        code.ends_with(':') || code.trim_start().starts_with('@')
    });
    opens_block && !text.ends_with("\n\n") && !text.trim().starts_with(':')
}

/// Runs `aura repl` and returns its exit status. Reading from a pipe gives
/// no prompts, and the status is 1 when any input failed.
pub fn run(args: Vec<String>) -> i32 {
    let mut load = None;
    let mut args = args.into_iter();
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--load" => match args.next() {
                Some(path) => load = Some(path),
                None => {
                    eprintln!("aura repl: `--load` needs a file");
                    return 2;
                }
            },
            _ => {
                eprintln!("aura repl: unknown option `{argument}`");
                eprintln!("usage: aura repl [--load <file.au>]");
                return 2;
            }
        }
    }
    let directory = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut session = Session::new(directory.join("__aura_repl__.au"));
    let interactive = io::stdin().is_terminal();
    let mut failed = false;
    let report = |outcome: &Outcome, failed: &mut bool| {
        if !outcome.output.is_empty() {
            print!("{}", outcome.output);
            if !outcome.output.ends_with('\n') {
                println!();
            }
            let _ = io::stdout().flush();
        }
        if !outcome.errors.is_empty() {
            eprint!("{}", outcome.errors);
            *failed = true;
        }
    };
    if let Some(path) = load {
        let outcome = session.eval(&format!(":load {path}"));
        report(&outcome, &mut failed);
    }
    if interactive {
        println!(
            "Aura {} REPL. Type :help for help, :quit to leave.",
            env!("CARGO_PKG_VERSION")
        );
    }
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut buffer = String::new();
    loop {
        if interactive {
            print!("{}", if buffer.is_empty() { ">>> " } else { "... " });
            let _ = io::stdout().flush();
        }
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(error)) => {
                eprintln!("aura repl: could not read input: {error}");
                return 1;
            }
            None => {
                if !buffer.trim().is_empty() {
                    let outcome = session.eval(&buffer);
                    report(&outcome, &mut failed);
                }
                if interactive {
                    println!();
                }
                break;
            }
        };
        if buffer.is_empty() && line.trim().is_empty() {
            continue;
        }
        buffer.push_str(&line);
        buffer.push('\n');
        if needs_more(&buffer) && !(line.trim().is_empty() && buffer_closed(&buffer)) {
            continue;
        }
        let input = std::mem::take(&mut buffer);
        let outcome = session.eval(&input);
        report(&outcome, &mut failed);
        if outcome.quit {
            break;
        }
    }
    i32::from(failed && !interactive)
}

/// Whether the brackets and strings in `text` are closed, so an empty line
/// ends the input.
fn buffer_closed(text: &str) -> bool {
    let without_blank = text.trim_end_matches('\n').to_string() + "\n\n";
    !needs_more(&without_blank)
}

#[cfg(test)]
#[path = "repl_command_tests.rs"]
mod tests;
