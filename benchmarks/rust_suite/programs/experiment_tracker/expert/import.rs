//! Reads runs from JSON and CSV.

use crate::ast::State;
use crate::error::{Fault, Result};
use crate::json::{Json, Kind, Value};
use crate::lexer::is_name;
use crate::number::{signed_units, whole_value};
use crate::points::{Points, NAN};
use crate::value::Literal;
use std::collections::BTreeMap;

pub const MAX_RUN_NAME: usize = 200;

/// A run from a file.
pub struct NewRun {
    pub name: String,
    pub state: State,
    /// The position of an earlier run of the file.
    pub parent: Option<usize>,
    pub created: u64,
    /// Not used while it is running.
    pub ended: u64,
    pub params: BTreeMap<String, Literal>,
    pub tags: BTreeMap<String, String>,
    pub metrics: BTreeMap<String, Points>,
}

fn check_run_name(name: &str) -> Result<()> {
    if name.len() > MAX_RUN_NAME {
        return Err(Fault::Range);
    }
    Ok(())
}

/// The runs of a JSON file. Times that it leaves out are `clock`.
pub fn from_json(data: &[u8], clock: u64) -> Result<Vec<NewRun>> {
    let json = Json::parse(data)?;
    let items = json
        .root()
        .get("runs")
        .filter(|runs| runs.kind() == Kind::Array);
    let mut runs = Vec::new();
    for item in items.ok_or(Fault::Type)?.items() {
        let run = json_run(item, &runs, clock)?;
        runs.push(run);
    }
    Ok(runs)
}

fn json_run(item: Value, earlier: &[NewRun], clock: u64) -> Result<NewRun> {
    // Nothing is found under a key when the item is no object.
    let given = |key: &str| item.get(key).filter(|value| value.kind() != Kind::Null);
    let name = json_text(item.get("name").ok_or(Fault::Type)?)?;
    check_run_name(name)?;
    let state = match item.get("state") {
        None => State::Finished,
        Some(name) => State::from_name(json_text(name)?).ok_or(Fault::Type)?,
    };
    let parent = match given("parent") {
        None => None,
        Some(value) => {
            let position = json_whole(value)? as usize;
            let parent = earlier.get(position).ok_or(Fault::Type)?;
            if state == State::Running && parent.state != State::Running {
                return Err(Fault::State);
            }
            Some(position)
        }
    };
    let created = item.get("created").map_or(Ok(clock), json_whole)?;
    let ended = match given("ended") {
        None => created,
        Some(_) if state == State::Running => return Err(Fault::Type),
        Some(value) => json_whole(value)?,
    };
    if ended < created {
        return Err(Fault::Order);
    }
    let params = json_map(item.get("params"), json_param)?;
    let tags = json_map(item.get("tags"), |value| {
        json_text(value).map(str::to_string)
    })?;
    let mut metrics = json_map(item.get("metrics"), json_points)?;
    metrics.retain(|_, points| !points.is_empty());
    Ok(NewRun {
        name: name.to_string(),
        state,
        parent,
        created,
        ended,
        params,
        tags,
        metrics,
    })
}

/// Reads an object whose keys are names.
fn json_map<T>(json: Option<Value>, read: fn(Value) -> Result<T>) -> Result<BTreeMap<String, T>> {
    let Some(json) = json else {
        return Ok(BTreeMap::new());
    };
    if json.kind() != Kind::Object {
        return Err(Fault::Type);
    }
    let named = json.pairs().map(|(name, value)| {
        if !is_name(name) {
            return Err(Fault::Type);
        }
        Ok((name.to_string(), read(value)?))
    });
    named.collect()
}

fn json_whole(json: Value) -> Result<u64> {
    if json.kind() != Kind::Number || !json.text().bytes().all(|b| b.is_ascii_digit()) {
        return Err(Fault::Type);
    }
    whole_value(json.text().as_bytes())
}

fn json_units(text: &str) -> Result<i64> {
    signed_units(text).unwrap_or(Err(Fault::Type))
}

fn json_param(json: Value) -> Result<Literal> {
    match json.kind() {
        Kind::Number => json_units(json.text()).map(Literal::Number),
        Kind::Text => Ok(Literal::Text(json.text().to_string())),
        Kind::True => Ok(Literal::Bool(true)),
        Kind::False => Ok(Literal::Bool(false)),
        _ => Err(Fault::Type),
    }
}

fn json_text(json: Value<'_>) -> Result<&str> {
    match json.kind() {
        Kind::Text => Ok(json.text()),
        _ => Err(Fault::Type),
    }
}

fn json_points(json: Value) -> Result<Points> {
    if let Some(points) = json.points() {
        return Ok(points.clone());
    }
    if json.kind() != Kind::Array {
        return Err(Fault::Type);
    }
    let mut points = Points::default();
    for item in json.items() {
        let mut parts = item.items();
        let (Some(step), Some(value), None) = (parts.next(), parts.next(), parts.next()) else {
            return Err(Fault::Type);
        };
        if item.kind() != Kind::Array {
            return Err(Fault::Type);
        }
        let step = json_whole(step)?;
        let value = match value.kind() {
            Kind::Null => NAN,
            Kind::Number => json_units(value.text())?,
            _ => return Err(Fault::Type),
        };
        if points.steps.last().is_some_and(|last| *last >= step) {
            return Err(Fault::Order);
        }
        points.push(step, value);
    }
    Ok(points)
}

/// A field of a CSV record.
#[derive(Clone, PartialEq)]
struct Field {
    text: String,
    quoted: bool,
}

/// What a column of a CSV file is for.
enum Column {
    Name,
    State,
    Param(String),
    Tag(String),
    Metric(String),
    Other,
}

impl Column {
    fn from_name(name: &str) -> Result<Column> {
        let known = |rest: &str| is_name(rest).then(|| rest.to_string()).ok_or(Fault::Type);
        if let Some(rest) = name.strip_prefix("param.") {
            return known(rest).map(Column::Param);
        }
        if let Some(rest) = name.strip_prefix("tag.") {
            return known(rest).map(Column::Tag);
        }
        if let Some(rest) = name.strip_prefix("metric.") {
            return known(rest).map(Column::Metric);
        }
        Ok(match name {
            "name" => Column::Name,
            "state" => Column::State,
            _ => Column::Other,
        })
    }
}

/// The runs of a CSV file, all at the time `clock`.
pub fn from_csv(data: &[u8], clock: u64) -> Result<Vec<NewRun>> {
    let text = std::str::from_utf8(data).map_err(|_| Fault::Syntax)?;
    let records = csv_records(text)?;
    let (names, records) = records.split_first().ok_or(Fault::Syntax)?;
    if records.iter().any(|record| record.len() != names.len()) {
        return Err(Fault::Syntax);
    }
    let position = |name: &str| names.iter().position(|field| field.text == name);
    if names
        .iter()
        .enumerate()
        .any(|(i, field)| position(&field.text) != Some(i))
    {
        return Err(Fault::Duplicate);
    }
    let name = position("name").ok_or(Fault::Type)?;
    let state = position("state");
    let columns: Vec<Column> = names
        .iter()
        .map(|f| Column::from_name(&f.text))
        .collect::<Result<_>>()?;
    let runs = records
        .iter()
        .map(|record| csv_run(record, &columns, name, state, clock));
    runs.collect()
}

fn csv_run(
    record: &[Field],
    columns: &[Column],
    name: usize,
    state: Option<usize>,
    clock: u64,
) -> Result<NewRun> {
    let given = |field: &Field| !field.text.is_empty() || field.quoted;
    let name = Some(&record[name])
        .filter(|field| given(field))
        .ok_or(Fault::Type)?;
    check_run_name(&name.text)?;
    let state = match state
        .map(|position| &record[position])
        .filter(|field| given(field))
    {
        Some(field) => State::from_name(&field.text).ok_or(Fault::Type)?,
        None => State::Finished,
    };
    if state == State::Running {
        return Err(Fault::Type);
    }
    let mut run = NewRun {
        name: name.text.clone(),
        state,
        parent: None,
        created: clock,
        ended: clock,
        params: BTreeMap::new(),
        tags: BTreeMap::new(),
        metrics: BTreeMap::new(),
    };
    for (field, column) in record.iter().zip(columns).filter(|(field, _)| given(field)) {
        match column {
            Column::Param(name) => {
                run.params.insert(name.clone(), csv_param(field)?);
            }
            Column::Tag(name) => {
                run.tags.insert(name.clone(), field.text.clone());
            }
            Column::Metric(name) => {
                let value = match field.text.as_str() {
                    "nan" => None,
                    text => Some(json_units(text)?),
                };
                run.metrics.insert(name.clone(), Points::one(0, value));
            }
            Column::Name | Column::State | Column::Other => {}
        }
    }
    Ok(run)
}

fn csv_param(field: &Field) -> Result<Literal> {
    if !field.quoted {
        if let Ok(value) = field.text.parse() {
            return Ok(Literal::Bool(value));
        }
        if let Some(units) = signed_units(&field.text) {
            return units.map(Literal::Number);
        }
    }
    Ok(Literal::Text(field.text.clone()))
}

/// The length of the line ending that `text` starts with.
fn line_end(text: &str) -> Option<usize> {
    if text.starts_with('\n') {
        Some(1)
    } else if text.starts_with("\r\n") {
        Some(2)
    } else {
        None
    }
}

fn csv_records(mut rest: &str) -> Result<Vec<Vec<Field>>> {
    let mut records = Vec::new();
    while !rest.is_empty() {
        if let Some(length) = line_end(rest) {
            rest = &rest[length..];
            continue;
        }
        let mut record = Vec::new();
        loop {
            let (field, after) = csv_field(rest)?;
            record.push(field);
            if let Some(next) = after.strip_prefix(',') {
                rest = next;
                continue;
            }
            rest = match line_end(after) {
                Some(length) => &after[length..],
                None if after.is_empty() => after,
                None => return Err(Fault::Syntax),
            };
            break;
        }
        records.push(record);
    }
    Ok(records)
}

/// Reads a field, and gives what comes after it.
fn csv_field(text: &str) -> Result<(Field, &str)> {
    let Some(mut rest) = text.strip_prefix('"') else {
        let mut ends = text.match_indices([',', '\n']);
        let mut end = ends.next().map_or(text.len(), |(end, _)| end);
        if text[end..].starts_with('\n') && text[..end].ends_with('\r') {
            end -= 1;
        }
        let field = Field {
            text: text[..end].to_string(),
            quoted: false,
        };
        return Ok((field, &text[end..]));
    };
    let mut out = String::new();
    loop {
        let end = rest.find('"').ok_or(Fault::Syntax)?;
        out += &rest[..end];
        rest = &rest[end + 1..];
        match rest.strip_prefix('"') {
            Some(after) => {
                out.push('"');
                rest = after;
            }
            None => break,
        }
    }
    let field = Field {
        text: out,
        quoted: true,
    };
    Ok((field, rest))
}
