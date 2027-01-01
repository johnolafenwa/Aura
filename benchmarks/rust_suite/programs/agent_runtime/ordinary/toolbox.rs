//! The built-in tools, their schemas and what they ask permission for.

use crate::ast::Demand;
use crate::calculator;
use crate::patch::Patch;
use crate::paths::{matches, normalize};
use crate::schema::Schema;
use crate::text::{clip, lines};
use crate::value::{object, Object, Value};
use crate::workspace::{Failure, Fault, Mode, Workspace};
use std::collections::BTreeMap;
use std::io;

pub const DELEGATE: &str = "delegate";

const NAMES: [&str; 11] = [
    "read_file",
    "write_file",
    "list_files",
    "search",
    "apply_patch",
    "calc",
    "table_get",
    "table_set",
    "table_add",
    "table_delete",
    "table_scan",
];

pub fn is_built_in(name: &str) -> bool {
    NAMES.contains(&name)
}

/// The tools on the table are done again in a replay.
pub fn is_on_table(name: &str) -> bool {
    is_built_in(name) && name.starts_with("table_")
}

/// The schemas of the built-in tools and `delegate`.
pub struct Toolbox {
    schemas: BTreeMap<&'static str, (Value, Schema)>,
}

fn typed(kind: &str) -> Object {
    Object::from([("type".to_string(), Value::text(kind))])
}

fn with(mut schema: Object, entries: &[(&str, Value)]) -> Object {
    for (key, value) in entries {
        schema.insert(key.to_string(), value.clone());
    }
    schema
}

fn with_default(schema: Object, default: Value) -> Object {
    with(schema, &[("default", default)])
}

fn whole(least: i64, most: Option<i64>, default: i64) -> Object {
    let mut schema = with_default(typed("integer"), Value::Int(default));
    schema.insert("minimum".to_string(), Value::Int(least));
    if let Some(most) = most {
        schema.insert("maximum".to_string(), Value::Int(most));
    }
    schema
}

/// The arguments of a tool in the order of the specification's table.
fn arguments(name: &str) -> Vec<(&'static str, Object)> {
    let text = || typed("string");
    let defaulted = |default: &str| with_default(typed("string"), Value::text(default));
    let empty = || with_default(typed("object"), Value::Object(Object::new()));
    match name {
        "read_file" => vec![
            ("path", text()),
            ("start", whole(1, None, 1)),
            ("lines", whole(1, Some(2000), 2000)),
        ],
        "write_file" => {
            let modes = ["create", "replace", "append"].map(Value::text).to_vec();
            let mode = with(defaulted("replace"), &[("enum", Value::List(modes))]);
            vec![("path", text()), ("text", text()), ("mode", mode)]
        }
        "list_files" => vec![("path", defaulted(".")), ("match", defaulted("**"))],
        "search" => vec![
            ("pattern", with(text(), &[("minLength", Value::Int(1))])),
            ("path", defaulted(".")),
            ("match", defaulted("**")),
            (
                "ignore_case",
                with_default(typed("boolean"), Value::Bool(false)),
            ),
            ("limit", whole(1, Some(1000), 100)),
        ],
        "apply_patch" => vec![("patch", text())],
        "calc" => vec![("expression", text()), ("vars", empty())],
        "table_set" => vec![("key", text()), ("value", typed("any"))],
        "table_add" => vec![
            ("key", text()),
            ("by", with_default(typed("integer"), Value::Int(1))),
        ],
        "table_scan" => vec![
            ("prefix", defaulted("")),
            ("limit", whole(1, Some(1000), 100)),
        ],
        DELEGATE => vec![("plan", text()), ("args", empty())],
        _ => vec![("key", text())],
    }
}

fn schema_of(name: &str) -> Value {
    let arguments = arguments(name);
    let required = arguments
        .iter()
        .filter(|(_, schema)| !schema.contains_key("default"))
        .map(|(name, _)| Value::text(*name))
        .collect();
    let properties = arguments
        .into_iter()
        .map(|(name, schema)| (name.to_string(), Value::Object(schema)))
        .collect();
    object([
        ("type", Value::text("object")),
        ("additionalProperties", Value::Bool(false)),
        ("required", Value::List(required)),
        ("properties", Value::Object(properties)),
    ])
}

fn text_of<'a>(args: &'a Object, name: &str) -> &'a str {
    args.get(name).and_then(Value::as_text).unwrap_or_default()
}

fn int_of(args: &Object, name: &str) -> i64 {
    args.get(name).and_then(Value::as_int).unwrap_or_default()
}

fn normalized(path: &str) -> Result<String, Failure> {
    normalize(path).ok_or_else(|| Failure::new("path", path))
}

/// What a call of a built-in tool needs permission for, in order.
pub fn demands(tool: &str, args: &Object) -> Result<Vec<(Demand, String)>, Failure> {
    let path = || normalized(text_of(args, "path"));
    Ok(match tool {
        "read_file" => vec![(Demand::Read, path()?)],
        "write_file" => vec![(Demand::Write, path()?)],
        "apply_patch" => Patch::read(text_of(args, "patch"))?
            .files
            .into_iter()
            .map(|file| (Demand::Write, file.path))
            .collect(),
        "table_get" | "table_set" | "table_add" | "table_delete" => {
            vec![(Demand::Table, text_of(args, "key").to_string())]
        }
        _ => Vec::new(),
    })
}

/// What a tool gave and its cost in milliseconds.
pub struct Done {
    pub result: Result<Value, Failure>,
    pub cost: i64,
}

impl Toolbox {
    pub fn new() -> Toolbox {
        let schemas = NAMES
            .into_iter()
            .chain([DELEGATE])
            .map(|name| {
                let shown = schema_of(name);
                let schema = Schema::read(&shown).expect("the built-in schemas are right");
                (name, (shown, schema))
            })
            .collect();
        Toolbox { schemas }
    }

    pub fn shown(&self, name: &str) -> Option<&Value> {
        self.schemas.get(name).map(|(shown, _)| shown)
    }

    pub fn schema(&self, name: &str) -> Option<&Schema> {
        self.schemas.get(name).map(|(_, schema)| schema)
    }
}

/// Does a built-in tool. `may` says what its caller has permission for.
pub fn perform(
    tool: &str,
    args: &Object,
    workspace: &Workspace,
    table: &mut Object,
    may: &dyn Fn(Demand, &str) -> bool,
) -> io::Result<Done> {
    let base = match tool {
        "read_file" | "list_files" => 2,
        "write_file" => 3,
        "search" => 5,
        "apply_patch" => 4,
        _ => 1,
    };
    let result = match tool {
        "read_file" => read_file(args, workspace),
        "write_file" => write_file(args, workspace),
        "list_files" => list_files(args, workspace, may),
        "search" => search(args, workspace, may),
        "apply_patch" => apply_patch(args, workspace),
        "calc" => {
            let variables = args.get("vars").and_then(Value::as_object);
            let expression = text_of(args, "expression");
            calculator::calculate(expression, variables.unwrap_or(&Object::new()))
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
    let text = workspace.text(&path)?;
    let skipped = usize::try_from(int_of(args, "start") - 1).unwrap_or(0);
    let mut count = 0;
    let mut chosen = String::new();
    for line in text
        .split_inclusive('\n')
        .skip(skipped)
        .take(int_of(args, "lines") as usize)
    {
        chosen.push_str(line);
        count += 1;
    }
    let result = object([
        ("lines", Value::size(count)),
        ("path", Value::Text(path)),
        ("text", Value::Text(chosen)),
        ("total", Value::size(lines(&text).count())),
    ]);
    Ok((result, text.len() / 1024))
}

fn write_file(args: &Object, workspace: &Workspace) -> Worked {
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
        ("path", Value::Text(path)),
    ]);
    Ok((result, text.len() / 1024))
}

/// The files at and below the path that match and that the caller may read.
fn chosen_files(
    args: &Object,
    workspace: &Workspace,
    may: &dyn Fn(Demand, &str) -> bool,
) -> Result<Vec<String>, Fault> {
    let path = normalized(text_of(args, "path"))?;
    let pattern = text_of(args, "match");
    let mut files = workspace.files(&path)?;
    files.retain(|file| matches(pattern, file) && may(Demand::Read, file));
    Ok(files)
}

fn list_files(args: &Object, workspace: &Workspace, may: &dyn Fn(Demand, &str) -> bool) -> Worked {
    let files = chosen_files(args, workspace, may)?;
    let count = files.len();
    let result = object([
        ("count", Value::size(count)),
        (
            "files",
            Value::List(files.into_iter().map(Value::Text).collect()),
        ),
    ]);
    Ok((result, count / 16))
}

fn search(args: &Object, workspace: &Workspace, may: &dyn Fn(Demand, &str) -> bool) -> Worked {
    let ignore_case = args.get("ignore_case").and_then(Value::as_bool) == Some(true);
    let limit = int_of(args, "limit") as usize;
    let mut pattern = text_of(args, "pattern").to_string();
    if ignore_case {
        pattern.make_ascii_lowercase();
    }
    let (mut searched, mut count) = (0, 0);
    let (mut files, mut hits) = (Vec::new(), Vec::new());
    for file in chosen_files(args, workspace, may)? {
        let Some(bytes) = workspace.bytes(&file)? else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        searched += text.len();
        let before = count;
        for (index, line) in lines(&text).enumerate() {
            let found = if ignore_case {
                line.to_ascii_lowercase().contains(&pattern)
            } else {
                line.contains(&pattern)
            };
            if !found {
                continue;
            }
            count += 1;
            if hits.len() < limit {
                hits.push(object([
                    ("line", Value::size(index + 1)),
                    ("path", Value::text(&file)),
                    ("text", Value::Text(clip(line, 160))),
                ]));
            }
        }
        if count > before {
            files.push(Value::Text(file));
        }
    }
    let result = object([
        ("count", Value::size(count)),
        ("files", Value::List(files)),
        ("hits", Value::List(hits)),
    ]);
    Ok((result, searched / 4096))
}

fn apply_patch(args: &Object, workspace: &Workspace) -> Worked {
    let patch = Patch::read(text_of(args, "patch"))?;
    Ok((patch.apply(workspace)?, 2 * patch.hunks()))
}

fn use_table(
    tool: &str,
    args: &Object,
    table: &mut Object,
    may: &dyn Fn(Demand, &str) -> bool,
) -> Result<Value, Failure> {
    let key = text_of(args, "key");
    Ok(match tool {
        "table_get" => {
            let value = table.get(key);
            object([
                ("found", Value::Bool(value.is_some())),
                ("value", value.cloned().unwrap_or(Value::Null)),
            ])
        }
        "table_set" => {
            let value = args.get("value").cloned().unwrap_or(Value::Null);
            let old = table.insert(key.to_string(), value);
            object([("old", old.unwrap_or(Value::Null))])
        }
        "table_add" => {
            let old = match table.get(key) {
                None => 0,
                Some(Value::Int(old)) => *old,
                Some(_) => return Err(Failure::new("type", key)),
            };
            let sum = old
                .checked_add(int_of(args, "by"))
                .ok_or_else(|| Failure::new("overflow", key))?;
            table.insert(key.to_string(), Value::Int(sum));
            object([("value", Value::Int(sum))])
        }
        "table_delete" => object([("found", Value::Bool(table.remove(key).is_some()))]),
        _ => {
            let prefix = text_of(args, "prefix");
            let limit = int_of(args, "limit") as usize;
            let mut count = 0;
            let mut entries = Vec::new();
            for (key, value) in table.range(prefix.to_string()..) {
                if !key.starts_with(prefix) {
                    break;
                }
                if !may(Demand::Table, key) {
                    continue;
                }
                count += 1;
                if entries.len() < limit {
                    entries.push(Value::List(vec![Value::text(key), value.clone()]));
                }
            }
            object([
                ("count", Value::size(count)),
                ("entries", Value::List(entries)),
            ])
        }
    })
}
