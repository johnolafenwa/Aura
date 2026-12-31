//! Runs statements against a store and prints what they answer.

use std::collections::HashSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::collection::{Collection, Field, Point, Schema};
use crate::error::{ensure, Fault, Result};
use crate::filter::{passes, Filter};
use crate::journal;
use crate::lexer::Statements;
use crate::math::Fixed;
use crate::operation::Operation;
use crate::parser;
use crate::points::Metric;
use crate::search::Query;
use crate::store::{Store, LOG};
use crate::syntax::{self, NewIndex, NewPoint, OldIndex, Statement};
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
    pub fn run(&mut self, script: &[u8]) -> String {
        let mut output = String::new();
        for tokens in Statements::new(script) {
            let answer = tokens
                .and_then(parser::parse)
                .and_then(|statement| self.execute(statement))
                .unwrap_or_else(|fault| format!("error: {fault}\n"));
            output.push_str(&answer);
        }
        output
    }

    fn execute(&mut self, statement: Statement) -> Result<String> {
        match statement {
            Statement::Reopen => {
                self.store = None;
                let (store, recovery) = Store::open(&self.dir)?;
                self.store = Some(store);
                return Ok(format!(
                    "records={} dropped={}\n",
                    recovery.records, recovery.dropped
                ));
            }
            Statement::Tear { bytes } => {
                journal::tear(&self.dir.join(LOG), bytes as u64)?;
                return Ok("ok\n".to_string());
            }
            Statement::Damage { file, byte } => {
                journal::damage(&self.dir.join(file), byte as u64)?;
                return Ok("ok\n".to_string());
            }
            _ => {}
        }
        execute_open(self.store.as_mut().ok_or(Fault::Closed)?, statement)
    }
}

fn collection<'a>(store: &'a Store, name: &str) -> Result<&'a Collection> {
    store.collections.get(name).ok_or(Fault::NoSuchCollection)
}

/// Runs a statement that needs an open store.
fn execute_open(store: &mut Store, statement: Statement) -> Result<String> {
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
        } => return put(store, &name, points, replace),
        Statement::Update {
            name,
            values,
            filter,
        } => {
            let collection = collection(store, &name)?;
            let values = assignments(&collection.schema, values)?;
            let ids = matching_ids(collection, filter)?;
            let count = ids.len();
            if count > 0 {
                store.commit(&name, Operation::Set(values, ids))?;
            }
            return Ok(format!("updated={count}\n"));
        }
        Statement::Delete { name, filter } => {
            let ids = matching_ids(collection(store, &name)?, filter)?;
            let count = ids.len();
            if count > 0 {
                store.commit(&name, Operation::Delete(ids))?;
            }
            return Ok(format!("deleted={count}\n"));
        }
        Statement::Get { name, id } => return get(collection(store, &name)?, id),
        Statement::Count { name, filter } => {
            let ids = matching_ids(collection(store, &name)?, filter)?;
            return Ok(format!("count={}\n", ids.len()));
        }
        Statement::Search(search) => {
            let collection = collection(store, &search.name)?;
            return Ok(run_search(collection, &Query::plan(collection, search)?));
        }
        Statement::Explain(search) => {
            let collection = collection(store, &search.name)?;
            let query = Query::plan(collection, search)?;
            let estimate = query.estimate.map_or("-".to_string(), |n| n.to_string());
            return Ok(format!(
                "plan={} estimate={estimate} points={}\n",
                query.method.name(),
                collection.len()
            ));
        }
        Statement::Stats { name } => return Ok(stats(&name, collection(store, &name)?)),
        Statement::Collections => {
            if store.collections.is_empty() {
                return Ok("no collections\n".to_string());
            }
            return Ok(store
                .collections
                .iter()
                .map(|(name, collection)| format!("{name} points={}\n", collection.len()))
                .collect());
        }
        Statement::Compact { name } => {
            collection(store, &name)?;
            store.commit(&name, Operation::Compact)?;
            return Ok(format!(
                "slots={}\n",
                collection(store, &name)?.points.len()
            ));
        }
        Statement::Checkpoint => return Ok(format!("bytes={}\n", store.checkpoint()?)),
        Statement::Reopen | Statement::Tear { .. } | Statement::Damage { .. } => {}
    }
    Ok("ok\n".to_string())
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
                collection.field_indexes[field].is_some(),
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
            (
                Operation::DropFieldIndex(field),
                collection.field_indexes[field].is_some(),
            )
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

fn put(store: &mut Store, name: &str, new: Vec<NewPoint>, replace: bool) -> Result<String> {
    let collection = collection(store, name)?;
    let schema = &collection.schema;
    let mut ids = HashSet::with_capacity(new.len());
    let mut updated = 0;
    let mut points = Vec::with_capacity(new.len());
    for point in new {
        let live = collection.slots.contains_key(&point.id);
        ensure(
            ids.insert(point.id) && (replace || !live),
            Fault::DuplicateId,
        )?;
        updated += usize::from(live);
        ensure(point.vector.len() == schema.dim, Fault::Dimension)?;
        let mut values = vec![Value::Null; schema.fields.len()];
        for (field, value) in assignments(schema, point.values)? {
            values[field] = value;
        }
        points.push(Point {
            id: point.id,
            vector: schema.metric.stored(&point.vector)?,
            values,
        });
    }
    let inserted = points.len() - updated;
    store.commit(name, Operation::Put(points))?;
    Ok(if replace {
        format!("inserted={inserted} updated={updated}\n")
    } else {
        format!("inserted={inserted}\n")
    })
}

/// The ids of the live points that match, ascending.
fn matching_ids(collection: &Collection, filter: Option<syntax::Filter>) -> Result<Vec<i64>> {
    let filter = filter
        .map(|filter| Filter::bind(&collection.schema, filter))
        .transpose()?;
    let points = &collection.points;
    let mut ids: Vec<i64> = points
        .live_slots()
        .filter(|slot| passes(filter.as_ref(), collection, *slot))
        .map(|slot| points.ids[slot as usize])
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

/// Writing to a `String` cannot fail.
macro_rules! print {
    ($out:expr, $($arguments:tt)*) => {
        let _ = write!($out, $($arguments)*);
    };
}

fn print_fields(collection: &Collection, slot: u32, fields: &[usize], out: &mut String) {
    for field in fields {
        let name = &collection.schema.fields[*field].name;
        print!(out, " {name}={}", collection.columns[*field].get(slot));
    }
}

fn get(collection: &Collection, id: i64) -> Result<String> {
    let slot = collection.slot(id)?;
    let places = collection.schema.metric.places();
    let components: Vec<String> = collection
        .points
        .vector(slot)
        .iter()
        .map(|x| {
            Fixed {
                value: i64::from(*x),
                places,
            }
            .to_string()
        })
        .collect();
    let mut out = format!("{id} vector=[{}]", components.join(", "));
    let fields: Vec<usize> = (0..collection.columns.len()).collect();
    print_fields(collection, slot, &fields, &mut out);
    out.push('\n');
    Ok(out)
}

fn run_search(collection: &Collection, query: &Query) -> String {
    let mut out = String::new();
    let answers = query.run(collection);
    for (i, found) in answers.iter().enumerate() {
        if answers.len() > 1 {
            print!(out, "query {i}\n");
        }
        for near in found {
            print!(
                out,
                "{} score={}",
                near.id,
                collection.schema.metric.score(near.key)
            );
            print_fields(collection, near.slot, &query.fields, &mut out);
            out.push('\n');
        }
        if found.is_empty() {
            out.push_str("no results\n");
        }
    }
    out
}

fn stats(name: &str, collection: &Collection) -> String {
    let schema = &collection.schema;
    let mut out = String::new();
    print!(
        out,
        "collection={name} dim={} metric={} points={} dead={}\n",
        schema.dim,
        schema.metric.name(),
        collection.len(),
        collection.dead()
    );
    for (i, field) in schema.fields.iter().enumerate() {
        let column = &collection.columns[i];
        let nulls = collection
            .points
            .live_slots()
            .filter(|slot| column.is_null(*slot))
            .count();
        print!(
            out,
            "field={} type={} nulls={nulls}",
            field.name,
            field.kind.name()
        );
        if let Some(index) = &collection.field_indexes[i] {
            print!(out, " values={}", index.len());
        }
        out.push('\n');
    }
    if let Some(hnsw) = &collection.hnsw {
        let nodes = hnsw
            .links
            .iter()
            .filter(|layers| !layers.is_empty())
            .count();
        let links: usize = hnsw
            .links
            .iter()
            .filter_map(|layers| layers.first())
            .map(Vec::len)
            .sum();
        print!(
            out,
            "hnsw m={} ef={} nodes={nodes} top={} links={links}\n",
            hnsw.options.m,
            hnsw.options.ef,
            hnsw.top
        );
    }
    if let Some(ivf) = &collection.ivf {
        let largest = ivf.lists.iter().map(Vec::len).max().unwrap_or(0);
        print!(
            out,
            "ivf lists={} rounds={} largest={largest}\n",
            ivf.lists.len(),
            ivf.options.rounds
        );
    }
    if let Some(quantizer) = &collection.quantizer {
        print!(out, "quantized scale={}\n", quantizer.scale);
    }
    out
}
