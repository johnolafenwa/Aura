//! Runs statements against a store and prints what they answer.

use std::path::{Path, PathBuf};

use hashbrown::HashSet;

use crate::collection::{Collection, Field, NewPoints, Schema};
use crate::error::{ensure, Fault, Result};
use crate::filter::matches;
use crate::journal;
use crate::lexer::Statements;
use crate::math::{write_int, Fixed};
use crate::operation::Operation;
use crate::parser;
use crate::points::Metric;
use crate::search::Query;
use crate::store::{Store, LOG};
use crate::syntax::{Filter, NewIndex, NewPoint, OldIndex, Statement};
use crate::value::{FieldType, Value};

pub struct Session {
    dir: PathBuf,
    /// Absent after a `reopen` that failed.
    store: Option<Store>,
}

impl Session {
    pub fn open(dir: &Path) -> Result<Session> {
        let (store, _) = Store::open(dir)?;
        Ok(Session {
            dir: dir.to_path_buf(),
            store: Some(store),
        })
    }

    pub fn store(&self) -> Option<&Store> {
        self.store.as_ref()
    }

    /// Runs every statement of a script and gives all that they print.
    pub fn run(&mut self, script: &[u8]) -> Vec<u8> {
        let mut output = Vec::new();
        for tokens in Statements::new(script) {
            match tokens.and_then(parser::parse) {
                Ok(statement) => output.extend(self.answer(statement)),
                Err(fault) => output.extend(format!("error: {fault}\n").into_bytes()),
            }
        }
        output
    }

    /// Runs one statement and gives what it prints.
    pub fn answer(&mut self, statement: Statement) -> Vec<u8> {
        self.execute(statement)
            .unwrap_or_else(|fault| format!("error: {fault}\n").into_bytes())
    }

    /// Runs an `insert` or `upsert` of points that have a value for each field.
    /// The components are in thousandths.
    pub fn put(&mut self, name: &str, points: NewPoints, replace: bool) -> Vec<u8> {
        let store = self.store.as_mut().ok_or(Fault::Closed);
        store
            .and_then(|store| put(store, name, points, replace))
            .unwrap_or_else(|fault| format!("error: {fault}\n"))
            .into_bytes()
    }

    fn execute(&mut self, statement: Statement) -> Result<Vec<u8>> {
        let text = match statement {
            Statement::Reopen => {
                self.store = None;
                let (store, recovery) = Store::open(&self.dir)?;
                self.store = Some(store);
                format!(
                    "records={} dropped={}\n",
                    recovery.records, recovery.dropped
                )
            }
            Statement::Tear { bytes } => {
                journal::tear(&self.dir.join(LOG), bytes as u64)?;
                "ok\n".to_string()
            }
            Statement::Damage { file, byte } => {
                journal::damage(&self.dir.join(file), byte as u64)?;
                "ok\n".to_string()
            }
            _ => return execute_open(self.store.as_mut().ok_or(Fault::Closed)?, statement),
        };
        Ok(text.into_bytes())
    }
}

fn collection<'a>(store: &'a Store, name: &str) -> Result<&'a Collection> {
    store.collections.get(name).ok_or(Fault::NoSuchCollection)
}

/// Runs a statement that needs an open store.
fn execute_open(store: &mut Store, statement: Statement) -> Result<Vec<u8>> {
    let mut text = "ok\n".to_string();
    match statement {
        Statement::CreateCollection {
            name,
            dim,
            metric,
            fields,
        } => {
            ensure(!store.collections.contains_key(&name), Fault::Exists)?;
            let schema = new_schema(dim, &metric, fields)?;
            store.commit(&name, Operation::CreateCollection(schema))?;
        }
        Statement::DropCollection { name } => {
            collection(store, &name)?;
            store.commit(&name, Operation::DropCollection)?;
        }
        Statement::CreateIndex { name, index } => {
            let operation = create_index(collection(store, &name)?, index)?;
            store.commit(&name, operation)?;
        }
        Statement::DropIndex { name, index } => {
            let operation = drop_index(collection(store, &name)?, index)?;
            store.commit(&name, operation)?;
        }
        Statement::Put {
            name,
            points,
            replace,
        } => {
            let points = resolve(&collection(store, &name)?.schema, points)?;
            text = put(store, &name, points, replace)?;
        }
        Statement::Update {
            name,
            values,
            filter,
        } => {
            let collection = collection(store, &name)?;
            let values = assignments(&collection.schema, values)?;
            let ids = matching_ids(collection, filter.as_ref())?;
            text = format!("updated={}\n", ids.len());
            if !ids.is_empty() {
                store.commit(&name, Operation::Set(values, ids))?;
            }
        }
        Statement::Delete { name, filter } => {
            let ids = matching_ids(collection(store, &name)?, filter.as_ref())?;
            text = format!("deleted={}\n", ids.len());
            if !ids.is_empty() {
                store.commit(&name, Operation::Delete(ids))?;
            }
        }
        Statement::Get { name, id } => return get(collection(store, &name)?, id),
        Statement::Count { name, filter } => {
            let matches = matches(collection(store, &name)?, filter.as_ref())?;
            text = format!("count={}\n", matches.slots.count());
        }
        Statement::Search(search) => {
            let collection = collection(store, &search.name)?;
            return Ok(run_search(collection, &Query::plan(collection, search)?));
        }
        Statement::Explain(search) => {
            let collection = collection(store, &search.name)?;
            let query = Query::plan(collection, search)?;
            let estimate = query.estimate.map_or("-".to_string(), |n| n.to_string());
            let (plan, points) = (query.method.name(), collection.len());
            text = format!("plan={plan} estimate={estimate} points={points}\n");
        }
        Statement::Stats { name } => text = stats(&name, collection(store, &name)?),
        Statement::Collections => {
            let collections = store.collections.iter();
            text = collections
                .map(|(name, c)| format!("{name} points={}\n", c.len()))
                .collect();
            if text.is_empty() {
                text = "no collections\n".to_string();
            }
        }
        Statement::Compact { name } => {
            collection(store, &name)?;
            store.commit(&name, Operation::Compact)?;
            text = format!("slots={}\n", collection(store, &name)?.points.len());
        }
        Statement::Checkpoint => text = format!("bytes={}\n", store.checkpoint()?),
        Statement::Reopen | Statement::Tear { .. } | Statement::Damage { .. } => {}
    }
    Ok(text.into_bytes())
}

fn new_schema(dim: i64, metric: &str, fields: Vec<(String, String)>) -> Result<Schema> {
    let metric = Metric::from_name(metric).ok_or(Fault::Type)?;
    let fields = fields
        .into_iter()
        .map(|(name, kind)| {
            let kind = FieldType::from_name(&kind).ok_or(Fault::Type)?;
            Ok(Field { name, kind })
        })
        .collect::<Result<Vec<_>>>()?;
    let dim = usize::try_from(dim).map_err(|_| Fault::Range)?;
    let schema = Schema {
        dim,
        metric,
        fields,
    };
    schema.check()?;
    Ok(schema)
}

fn create_index(collection: &Collection, index: NewIndex) -> Result<Operation> {
    let (operation, exists) = match index {
        NewIndex::Field(name) => {
            let field = collection.schema.field(&name)?;
            (
                Operation::CreateFieldIndex(field),
                collection.indexed[field],
            )
        }
        NewIndex::Hnsw(options) => {
            ensure(options.in_range(), Fault::Range)?;
            (Operation::CreateHnsw(options), collection.hnsw.is_some())
        }
        NewIndex::Ivf(options) => {
            ensure(options.in_range(), Fault::Range)?;
            (Operation::CreateIvf(options), collection.ivf.is_some())
        }
        NewIndex::Quantized => (Operation::CreateQuantized, collection.quantizer.is_some()),
    };
    ensure(!exists, Fault::Exists)?;
    Ok(operation)
}

fn drop_index(collection: &Collection, index: OldIndex) -> Result<Operation> {
    let (operation, exists) = match index {
        OldIndex::Field(name) => {
            let field = collection.schema.field(&name)?;
            (Operation::DropFieldIndex(field), collection.indexed[field])
        }
        OldIndex::Hnsw => (Operation::DropHnsw, collection.hnsw.is_some()),
        OldIndex::Ivf => (Operation::DropIvf, collection.ivf.is_some()),
        OldIndex::Quantized => (Operation::DropQuantized, collection.quantizer.is_some()),
    };
    ensure(exists, Fault::NoSuchIndex)?;
    Ok(operation)
}

/// Field numbers with values of their types, in the order given.
fn assignments(schema: &Schema, values: Vec<(String, Value)>) -> Result<Vec<(usize, Value)>> {
    let mut found: Vec<(usize, Value)> = Vec::with_capacity(values.len());
    for (name, value) in values {
        let field = schema.field(&name)?;
        ensure(value.fits(schema.fields[field].kind), Fault::Type)?;
        ensure(
            found.iter().all(|(other, _)| *other != field),
            Fault::Duplicate,
        )?;
        found.push((field, value));
    }
    Ok(found)
}

/// Gives each point a value for each field.
fn resolve(schema: &Schema, points: Vec<NewPoint>) -> Result<NewPoints> {
    let mut resolved = NewPoints::default();
    for point in points {
        ensure(point.vector.len() == schema.dim, Fault::Dimension)?;
        let start = resolved.values.len();
        resolved
            .values
            .resize(start + schema.fields.len(), Value::Null);
        for (field, value) in assignments(schema, point.values)? {
            resolved.values[start + field] = value;
        }
        resolved.ids.push(point.id);
        resolved.components.extend(point.vector);
    }
    Ok(resolved)
}

fn put(store: &mut Store, name: &str, mut points: NewPoints, replace: bool) -> Result<String> {
    let collection = collection(store, name)?;
    let live = |id: &&i64| collection.slots.contains_key(*id);
    let updated = points.ids.iter().filter(live).count();
    let different: HashSet<i64> = points.ids.iter().copied().collect();
    ensure(different.len() == points.ids.len(), Fault::DuplicateId)?;
    ensure(replace || updated == 0, Fault::DuplicateId)?;
    let mut vectors = points.components.chunks_exact_mut(collection.schema.dim);
    vectors.try_for_each(|vector| collection.schema.metric.store(vector))?;

    let inserted = points.ids.len() - updated;
    store.commit(name, Operation::Put(points))?;
    Ok(if replace {
        format!("inserted={inserted} updated={updated}\n")
    } else {
        format!("inserted={inserted}\n")
    })
}

/// The ids of the live points that match, ascending.
fn matching_ids(collection: &Collection, filter: Option<&Filter>) -> Result<Vec<i64>> {
    let matches = matches(collection, filter)?;
    let ids = matches
        .slots
        .iter()
        .map(|slot| collection.points.ids[slot as usize]);
    let mut ids: Vec<i64> = ids.collect();
    ids.sort_unstable();
    Ok(ids)
}

fn write_fields(collection: &Collection, slot: u32, fields: &[usize], out: &mut Vec<u8>) {
    for field in fields {
        out.push(b' ');
        out.extend_from_slice(collection.schema.fields[*field].name.as_bytes());
        out.push(b'=');
        collection.columns[*field].write_value(slot, out);
    }
}

fn get(collection: &Collection, id: i64) -> Result<Vec<u8>> {
    let slot = collection.slot(id)?;
    let places = collection.schema.metric.places();
    let mut out = Vec::new();
    write_int(id, &mut out);
    out.extend_from_slice(b" vector=[");
    for (i, x) in collection.points.rows.row(slot).into_iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b", ");
        }
        Fixed {
            value: i64::from(x),
            places,
        }
        .write(&mut out);
    }
    out.push(b']');
    let fields: Vec<usize> = (0..collection.columns.len()).collect();
    write_fields(collection, slot, &fields, &mut out);
    out.push(b'\n');
    Ok(out)
}

fn run_search(collection: &Collection, query: &Query) -> Vec<u8> {
    let mut out = Vec::new();
    let answers = query.run(collection);
    for (i, found) in answers.iter().enumerate() {
        if answers.len() > 1 {
            out.extend_from_slice(b"query ");
            write_int(i as i64, &mut out);
            out.push(b'\n');
        }
        for near in found {
            write_int(near.id, &mut out);
            out.extend_from_slice(b" score=");
            collection.schema.metric.score(near.key).write(&mut out);
            write_fields(collection, near.slot, &query.fields, &mut out);
            out.push(b'\n');
        }
        if found.is_empty() {
            out.extend_from_slice(b"no results\n");
        }
    }
    out
}

fn stats(name: &str, collection: &Collection) -> String {
    let schema = &collection.schema;
    let mut out = format!(
        "collection={name} dim={} metric={} points={} dead={}\n",
        schema.dim,
        schema.metric.name(),
        collection.len(),
        collection.dead()
    );
    for (i, field) in schema.fields.iter().enumerate() {
        let column = &collection.columns[i];
        let nulls = column.nulls().and(&collection.points.live).count();
        out += &format!(
            "field={} type={} nulls={nulls}",
            field.name,
            field.kind.name()
        );
        if collection.indexed[i] {
            out += &format!(" values={}", column.distinct());
        }
        out.push('\n');
    }
    if let Some(hnsw) = &collection.hnsw {
        out += &format!(
            "hnsw m={} ef={} nodes={} top={} links={}\n",
            hnsw.options.m,
            hnsw.options.ef,
            hnsw.nodes(),
            hnsw.top,
            hnsw.lowest_links()
        );
    }
    if let Some(ivf) = &collection.ivf {
        let largest = ivf.lists.iter().map(Vec::len).max().unwrap_or(0);
        let (lists, rounds) = (ivf.lists.len(), ivf.options.rounds);
        out += &format!("ivf lists={lists} rounds={rounds} largest={largest}\n");
    }
    if let Some(quantizer) = &collection.quantizer {
        out += &format!("quantized scale={}\n", quantizer.scale);
    }
    out
}
