//! The built-in tools, their schemas and what they ask permission for.

use crate::ast::{Demand, Tool};
use crate::calculator;
use crate::patch::Patch;
use crate::paths::{normalize, Pattern};
use crate::schema::Schema;
use crate::text::write_clipped;
use crate::value::{object, Key, Object, Value};
use crate::workspace::{Failure, Fault, Mode, Workspace};
use memchr::memmem::Finder;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::ops::Bound;
use std::rc::Rc;

pub type Table = BTreeMap<Rc<str>, Value>;

/// What the name of a tool stands for.
#[derive(Clone, Debug)]
pub enum ToolKind {
    BuiltIn(BuiltIn),
    Scripted(Rc<Tool>),
}

/// The tools that are always there, in the order of `NAMES`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BuiltIn {
    ReadFile,
    WriteFile,
    ListFiles,
    Search,
    ApplyPatch,
    Calc,
    TableGet,
    TableSet,
    TableAdd,
    TableDelete,
    TableScan,
    Delegate,
}

use BuiltIn::*;

const NAMES: [(&str, BuiltIn); 12] = [
    ("read_file", ReadFile),
    ("write_file", WriteFile),
    ("list_files", ListFiles),
    ("search", Search),
    ("apply_patch", ApplyPatch),
    ("calc", Calc),
    ("table_get", TableGet),
    ("table_set", TableSet),
    ("table_add", TableAdd),
    ("table_delete", TableDelete),
    ("table_scan", TableScan),
    ("delegate", Delegate),
];

impl BuiltIn {
    pub fn find(name: &str) -> Option<BuiltIn> {
        let found = NAMES.iter().find(|(known, _)| *known == name);
        found.map(|(_, tool)| *tool)
    }

    /// The tools on the table are done again in a replay.
    pub fn is_on_table(self) -> bool {
        matches!(
            self,
            TableGet | TableSet | TableAdd | TableDelete | TableScan
        )
    }
}

/// The schemas of the built-in tools, in the order of `NAMES`.
pub struct Toolbox {
    schemas: Vec<(Value, Schema)>,
}

type Entries = Vec<(&'static str, Value)>;

/// An object with its entries put in order.
fn sorted(mut entries: Entries) -> Value {
    entries.sort_by_key(|(name, _)| *name);
    let entries = entries.into_iter();
    let entries = entries.map(|(name, value)| (Key::Fixed(name), value));
    Value::Object(Rc::new(Object::new(entries.collect())))
}

fn typed(kind: &str) -> Entries {
    vec![("type", Value::text(kind))]
}

fn with(mut schema: Entries, name: &'static str, value: Value) -> Entries {
    schema.push((name, value));
    schema
}

fn with_default(schema: Entries, default: Value) -> Entries {
    with(schema, "default", default)
}

fn whole(least: i64, most: Option<i64>, default: i64) -> Entries {
    let schema = with_default(typed("integer"), Value::Int(default));
    let schema = with(schema, "minimum", Value::Int(least));
    match most {
        Some(most) => with(schema, "maximum", Value::Int(most)),
        None => schema,
    }
}

/// The arguments of a tool in the order of the specification's table.
fn arguments(tool: BuiltIn) -> Vec<(&'static str, Entries)> {
    let text = || typed("string");
    let defaulted = |default: &str| with_default(typed("string"), Value::text(default));
    let empty = || with_default(typed("object"), sorted(Vec::new()));
    match tool {
        ReadFile => vec![
            ("path", text()),
            ("start", whole(1, None, 1)),
            ("lines", whole(1, Some(2000), 2000)),
        ],
        WriteFile => {
            let modes = ["create", "replace", "append"].map(Value::text).to_vec();
            let mode = with(defaulted("replace"), "enum", Value::list(modes));
            vec![("path", text()), ("text", text()), ("mode", mode)]
        }
        ListFiles => vec![("path", defaulted(".")), ("match", defaulted("**"))],
        Search => vec![
            ("pattern", with(text(), "minLength", Value::Int(1))),
            ("path", defaulted(".")),
            ("match", defaulted("**")),
            (
                "ignore_case",
                with_default(typed("boolean"), Value::Bool(false)),
            ),
            ("limit", whole(1, Some(1000), 100)),
        ],
        ApplyPatch => vec![("patch", text())],
        Calc => vec![("expression", text()), ("vars", empty())],
        TableSet => vec![("key", text()), ("value", typed("any"))],
        TableAdd => vec![
            ("key", text()),
            ("by", with_default(typed("integer"), Value::Int(1))),
        ],
        TableScan => vec![
            ("prefix", defaulted("")),
            ("limit", whole(1, Some(1000), 100)),
        ],
        Delegate => vec![("plan", text()), ("args", empty())],
        TableGet | TableDelete => vec![("key", text())],
    }
}

fn schema_of(tool: BuiltIn) -> Value {
    let arguments = arguments(tool);
    let required = arguments
        .iter()
        .filter(|(_, schema)| schema.iter().all(|(keyword, _)| *keyword != "default"))
        .map(|(name, _)| Value::text(name))
        .collect();
    let properties = arguments.into_iter();
    let properties = properties.map(|(name, schema)| (name, sorted(schema)));
    object([
        ("additionalProperties", Value::Bool(false)),
        ("properties", sorted(properties.collect())),
        ("required", Value::list(required)),
        ("type", Value::text("object")),
    ])
}

impl Toolbox {
    pub fn new() -> Toolbox {
        let schemas = NAMES.map(|(_, tool)| {
            let shown = schema_of(tool);
            let schema = Schema::read(&shown).expect("the built-in schemas are right");
            (shown, schema)
        });
        Toolbox {
            schemas: schemas.into(),
        }
    }

    pub fn shown(&self, tool: BuiltIn) -> &Value {
        &self.schemas[tool as usize].0
    }

    pub fn schema(&self, tool: BuiltIn) -> &Schema {
        &self.schemas[tool as usize].1
    }
}

fn text_of<'a>(args: &'a Object, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_text).map_or("", |t| t)
}

fn int_of(args: &Object, name: &str) -> i64 {
    args.get(name).and_then(Value::as_int).unwrap_or_default()
}

fn normalized(path: &str) -> Result<Cow<'_, str>, Failure> {
    normalize(path).ok_or_else(|| Failure::new("path", path))
}

/// Asks for all permissions that a call of a built-in tool needs, in order. An error of `ask` ends
/// that.
pub fn demand(
    tool: BuiltIn,
    args: &Object,
    ask: impl Fn(Demand, &str) -> Result<(), Failure>,
) -> Result<(), Failure> {
    match tool {
        ReadFile => ask(Demand::Read, &normalized(text_of(args, "path"))?),
        WriteFile => ask(Demand::Write, &normalized(text_of(args, "path"))?),
        ApplyPatch => {
            let patch = Patch::read(text_of(args, "patch"))?;
            let mut files = patch.files.iter();
            files.try_for_each(|file| ask(Demand::Write, &file.path))
        }
        TableGet | TableSet | TableAdd | TableDelete => ask(Demand::Table, text_of(args, "key")),
        ListFiles | Search | Calc | TableScan | Delegate => Ok(()),
    }
}

/// What a tool gave and its cost in milliseconds.
pub struct Done {
    pub result: Result<Value, Failure>,
    pub cost: i64,
}

/// Does a built-in tool. `may` says what its caller has permission for.
pub fn perform(
    tool: BuiltIn,
    args: &Object,
    workspace: &mut Workspace,
    table: &mut Table,
    may: impl Fn(Demand, &str) -> bool,
) -> io::Result<Done> {
    let base = match tool {
        ReadFile | ListFiles => 2,
        WriteFile => 3,
        Search => 5,
        ApplyPatch => 4,
        _ => 1,
    };
    let result = match tool {
        ReadFile => read_file(args, workspace),
        WriteFile => write_file(args, workspace),
        ListFiles => list_files(args, workspace, may),
        Search => search(args, workspace, may),
        ApplyPatch => apply_patch(args, workspace),
        Calc => {
            let empty = Object::default();
            let variables = args.get("vars").and_then(Value::as_object);
            let expression = text_of(args, "expression");
            calculator::calculate(expression, variables.unwrap_or(&empty))
                .map(|value| (object([("value", Value::Float(value))]), 0))
                .map_err(|detail| Failure::new("calc", detail).into())
        }
        _ => use_table(tool, args, table, may)
            .map(|value| (value, 0))
            .map_err(Fault::from),
    };
    match result {
        Ok((value, more)) => Ok(Done {
            result: Ok(value),
            cost: base + more as i64,
        }),
        Err(Fault::Failed(failure)) => Ok(Done {
            result: Err(failure),
            cost: base,
        }),
        Err(Fault::Io(error)) => Err(error),
    }
}

/// A result with the part of the cost that depends on the work.
type Worked = Result<(Value, usize), Fault>;

fn read_file(args: &Object, workspace: &Workspace) -> Worked {
    let path = normalized(text_of(args, "path"))?;
    let page = workspace.page(&path)?;
    let total = page.lines();
    let from = total.min(usize::try_from(int_of(args, "start") - 1).unwrap_or(0));
    let to = total.min(from + int_of(args, "lines") as usize);
    let result = object([
        ("lines", Value::size(to - from)),
        ("path", Value::text(&path)),
        ("text", Value::text(page.span(from, to))),
        ("total", Value::size(total)),
    ]);
    Ok((result, page.text().len() / 1024))
}

fn write_file(args: &Object, workspace: &mut Workspace) -> Worked {
    let path = normalized(text_of(args, "path"))?;
    let text = text_of(args, "text");
    let mode = match text_of(args, "mode") {
        "create" => Mode::Create,
        "append" => Mode::Append,
        _ => Mode::Replace,
    };
    workspace.write(&path, text, mode)?;
    let result = object([
        ("bytes", Value::size(text.len())),
        ("path", Value::text(&path)),
    ]);
    Ok((result, text.len() / 1024))
}

fn list_files(args: &Object, workspace: &Workspace, may: impl Fn(Demand, &str) -> bool) -> Worked {
    let path = normalized(text_of(args, "path"))?;
    let pattern = Pattern::new(text_of(args, "match"));
    let files: Vec<Value> = workspace
        .pages(&path)?
        .filter(|(file, _)| pattern.matches(file) && may(Demand::Read, file))
        .map(|(file, _)| Value::text(file))
        .collect();
    let count = files.len();
    let result = object([("count", Value::size(count)), ("files", Value::list(files))]);
    Ok((result, count / 16))
}

fn search(args: &Object, workspace: &Workspace, may: impl Fn(Demand, &str) -> bool) -> Worked {
    let ignore_case = args.get("ignore_case").and_then(Value::as_bool) == Some(true);
    let limit = int_of(args, "limit") as usize;
    let wanted = text_of(args, "pattern");
    let wanted = if ignore_case {
        Cow::Owned(wanted.to_ascii_lowercase())
    } else {
        Cow::Borrowed(wanted)
    };
    let finder = Finder::new(wanted.as_bytes());
    let (mut searched, mut count) = (0, 0);
    let (mut files, mut hits) = (Vec::new(), Vec::new());
    let mut clipped = Vec::new();
    let path = normalized(text_of(args, "path"))?;
    let pattern = Pattern::new(text_of(args, "match"));
    for (file, page) in workspace.pages(&path)? {
        if !pattern.matches(file) || !may(Demand::Read, file) {
            continue;
        }
        let text = page.text();
        searched += text.len();
        let bytes = if ignore_case { page.lowered() } else { text }.as_bytes();
        // The line that `start` is in or before.
        let (mut start, mut line) = (0, 0);
        let mut shown = None;
        while let Some(found) = finder.find(&bytes[start..]) {
            let at = start + found;
            let end = memchr::memchr(b'\n', &bytes[at..]).map_or(bytes.len(), |end| at + end);
            if at + wanted.len() > end {
                // It goes over the end of a line, so it is in none.
                break;
            }
            count += 1;
            let shown = shown.get_or_insert_with(|| Value::text(file));
            if hits.len() < limit {
                line += memchr::memchr_iter(b'\n', &bytes[start..at]).count();
                clipped.clear();
                write_clipped(page.line(line), 160, &mut clipped);
                hits.push(object([
                    ("line", Value::size(line + 1)),
                    ("path", shown.clone()),
                    ("text", text_value(&clipped)),
                ]));
                line += 1;
            }
            start = end + 1;
            if start >= bytes.len() {
                break;
            }
        }
        files.extend(shown);
    }
    let result = object([
        ("count", Value::size(count)),
        ("files", Value::list(files)),
        ("hits", Value::list(hits)),
    ]);
    Ok((result, searched / 4096))
}

fn text_value(bytes: &[u8]) -> Value {
    Value::text(std::str::from_utf8(bytes).expect("only texts were added"))
}

fn apply_patch(args: &Object, workspace: &mut Workspace) -> Worked {
    let patch = Patch::read(text_of(args, "patch"))?;
    Ok((patch.apply(workspace)?, 2 * patch.hunks()))
}

fn use_table(
    tool: BuiltIn,
    args: &Object,
    table: &mut Table,
    may: impl Fn(Demand, &str) -> bool,
) -> Result<Value, Failure> {
    let key = args.get("key").and_then(Value::as_text);
    let key = || key.map(Rc::clone).unwrap_or_default();
    Ok(match tool {
        TableGet => {
            let value = table.get(&key());
            object([
                ("found", Value::Bool(value.is_some())),
                ("value", value.cloned().unwrap_or(Value::Null)),
            ])
        }
        TableSet => {
            let value = args.get("value").cloned().unwrap_or(Value::Null);
            let old = table.insert(key(), value);
            object([("old", old.unwrap_or(Value::Null))])
        }
        TableAdd => {
            let old = match table.get(&key()) {
                None => 0,
                Some(Value::Int(old)) => *old,
                Some(_) => return Err(Failure::new("type", &*key())),
            };
            let sum = old
                .checked_add(int_of(args, "by"))
                .ok_or_else(|| Failure::new("overflow", &*key()))?;
            table.insert(key(), Value::Int(sum));
            object([("value", Value::Int(sum))])
        }
        TableDelete => object([("found", Value::Bool(table.remove(&key()).is_some()))]),
        _ => {
            let prefix = text_of(args, "prefix");
            let limit = int_of(args, "limit") as usize;
            let mut count = 0;
            let mut entries = Vec::new();
            for (key, value) in table.range::<str, _>((Bound::Included(prefix), Bound::Unbounded)) {
                if !key.starts_with(prefix) {
                    break;
                }
                if !may(Demand::Table, key) {
                    continue;
                }
                count += 1;
                if entries.len() < limit {
                    let key = Value::Text(Rc::clone(key));
                    entries.push(Value::list(vec![key, value.clone()]));
                }
            }
            object([
                ("count", Value::size(count)),
                ("entries", Value::list(entries)),
            ])
        }
    })
}
