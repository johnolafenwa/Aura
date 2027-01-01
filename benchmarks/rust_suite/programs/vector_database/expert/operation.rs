//! The changes that the log records, and how they are applied.

use std::collections::BTreeMap;

use crate::bytes::{Decoder, Encoder};
use crate::collection::{Collection, Field, NewPoints, Schema};
use crate::error::{ensure, Fault, Result};
use crate::hnsw::HnswOptions;
use crate::ivf::IvfOptions;
use crate::points::Metric;
use crate::value::{FieldType, Value};

pub type Collections = BTreeMap<String, Collection>;

#[derive(Debug)]
pub enum Operation {
    CreateCollection(Schema),
    DropCollection,
    CreateFieldIndex(usize),
    CreateHnsw(HnswOptions),
    CreateIvf(IvfOptions),
    CreateQuantized,
    DropFieldIndex(usize),
    DropHnsw,
    DropIvf,
    DropQuantized,
    Put(NewPoints),
    /// Fields with their new values, and ascending ids.
    Set(Vec<(usize, Value)>, Vec<i64>),
    /// Ascending ids.
    Delete(Vec<i64>),
    Compact,
}

impl Operation {
    /// The body of a record.
    pub fn encode(&self, name: &str) -> Vec<u8> {
        let mut out = Encoder::default();
        let mut start = |code| {
            out.u8(code);
            out.string(name);
        };
        match self {
            Operation::CreateCollection(schema) => {
                start(1);
                encode_schema(schema, &mut out);
            }
            Operation::DropCollection => start(2),
            Operation::CreateFieldIndex(field) => {
                start(3);
                out.varint(*field as u64);
            }
            Operation::CreateHnsw(options) => {
                start(4);
                encode_hnsw_options(*options, &mut out);
            }
            Operation::CreateIvf(options) => {
                start(5);
                encode_ivf_options(*options, &mut out);
            }
            Operation::CreateQuantized => start(6),
            Operation::DropFieldIndex(field) => {
                start(7);
                out.u8(0);
                out.varint(*field as u64);
            }
            Operation::DropHnsw => {
                start(7);
                out.u8(1);
            }
            Operation::DropIvf => {
                start(7);
                out.u8(2);
            }
            Operation::DropQuantized => {
                start(7);
                out.u8(3);
            }
            Operation::Put(points) => {
                start(8);
                out.varint(points.ids.len() as u64);
                let vectors = points.components.chunks_exact(points.dim());
                let fields = points.values.len() / points.ids.len();
                let mut values = points.values.iter();
                for (id, vector) in points.ids.iter().zip(vectors) {
                    out.varint(*id as u64);
                    out.vector(vector);
                    values
                        .by_ref()
                        .take(fields)
                        .for_each(|value| value.encode(&mut out));
                }
            }
            Operation::Set(values, ids) => {
                start(9);
                out.varint(values.len() as u64);
                for (field, value) in values {
                    out.varint(*field as u64);
                    value.encode(&mut out);
                }
                out.ascending(ids.iter().map(|id| *id as u64));
            }
            Operation::Delete(ids) => {
                start(10);
                out.ascending(ids.iter().map(|id| *id as u64));
            }
            Operation::Compact => start(11),
        }
        out.data
    }

    /// Reads the body of a record. The operation that it gives applies to
    /// these collections.
    pub fn decode(body: &[u8], collections: &Collections) -> Result<(String, Operation)> {
        let mut input = Decoder::new(body);
        let code = input.u8()?;
        let name = input.string()?.to_string();
        if code == 1 {
            ensure(!collections.contains_key(&name), Fault::Corrupt)?;
            let schema = decode_schema(&mut input)?;
            input.finish()?;
            return Ok((name, Operation::CreateCollection(schema)));
        }
        let collection = collections.get(&name).ok_or(Fault::Corrupt)?;
        let operation = decode_change(code, &mut input, collection)?;
        input.finish()?;
        Ok((name, operation))
    }

    /// Makes the change. The names, fields and ids in it exist.
    pub fn apply(self, name: &str, collections: &mut Collections) -> Result<()> {
        match self {
            Operation::CreateCollection(schema) => {
                collections.insert(name.to_string(), Collection::new(schema));
                return Ok(());
            }
            Operation::DropCollection => {
                collections.remove(name);
                return Ok(());
            }
            _ => {}
        }
        let collection = collections.get_mut(name).ok_or(Fault::NoSuchCollection)?;
        match self {
            Operation::CreateCollection(_) | Operation::DropCollection => {}
            Operation::CreateFieldIndex(field) => collection.indexed[field] = true,
            Operation::CreateHnsw(options) => collection.create_hnsw(options),
            Operation::CreateIvf(options) => collection.create_ivf(options),
            Operation::CreateQuantized => collection.create_quantizer(),
            Operation::DropFieldIndex(field) => collection.indexed[field] = false,
            Operation::DropHnsw => collection.hnsw = None,
            Operation::DropIvf => collection.ivf = None,
            Operation::DropQuantized => collection.quantizer = None,
            Operation::Put(points) => collection.put(points),
            Operation::Set(values, ids) => {
                for id in ids {
                    let slot = collection.slot(id)?;
                    for (field, value) in &values {
                        collection.columns[*field].set(slot, value);
                    }
                }
            }
            Operation::Delete(ids) => ids.into_iter().for_each(|id| collection.delete(id)),
            Operation::Compact => collection.compact(),
        }
        Ok(())
    }
}

fn decode_change(code: u8, input: &mut Decoder, collection: &Collection) -> Result<Operation> {
    let fields = &collection.schema.fields;
    let field = |input: &mut Decoder| -> Result<usize> {
        let field = input.varint()?;
        ensure(field < fields.len() as u64, Fault::Corrupt)?;
        Ok(field as usize)
    };
    let value = |input: &mut Decoder, kind| -> Result<Value> {
        let value = Value::decode(input)?;
        ensure(value.fits(kind), Fault::Corrupt)?;
        Ok(value)
    };
    let live_ids = |input: &mut Decoder| -> Result<Vec<i64>> {
        let ids = input.ascending(1 << 63)?;
        ids.into_iter()
            .map(|id| {
                collection
                    .slot(id as i64)
                    .map(|_| id as i64)
                    .map_err(|_| Fault::Corrupt)
            })
            .collect()
    };
    let (operation, applies) = match code {
        2 => (Operation::DropCollection, true),
        3 => {
            let field = field(input)?;
            (
                Operation::CreateFieldIndex(field),
                !collection.indexed[field],
            )
        }
        4 => (
            Operation::CreateHnsw(decode_hnsw_options(input)?),
            collection.hnsw.is_none(),
        ),
        5 => (
            Operation::CreateIvf(decode_ivf_options(input)?),
            collection.ivf.is_none(),
        ),
        6 => (Operation::CreateQuantized, collection.quantizer.is_none()),
        7 => match input.u8()? {
            0 => {
                let field = field(input)?;
                (Operation::DropFieldIndex(field), collection.indexed[field])
            }
            1 => (Operation::DropHnsw, collection.hnsw.is_some()),
            2 => (Operation::DropIvf, collection.ivf.is_some()),
            3 => (Operation::DropQuantized, collection.quantizer.is_some()),
            _ => return Err(Fault::Corrupt),
        },
        8 => {
            let count = input.count()?;
            ensure(count > 0, Fault::Corrupt)?;
            let dim = collection.schema.dim;
            let mut points = NewPoints::default();
            for _ in 0..count {
                points
                    .ids
                    .push(i64::try_from(input.varint()?).map_err(|_| Fault::Corrupt)?);
                input.vector_into(dim, &mut points.components)?;
                for field in fields {
                    points.values.push(value(input, field.kind)?);
                }
            }
            (Operation::Put(points), true)
        }
        9 => {
            let count = input.count()?;
            let values = (0..count)
                .map(|_| {
                    let field = field(input)?;
                    Ok((field, value(input, fields[field].kind)?))
                })
                .collect::<Result<Vec<_>>>()?;
            (Operation::Set(values, live_ids(input)?), true)
        }
        10 => (Operation::Delete(live_ids(input)?), true),
        11 => (Operation::Compact, true),
        _ => return Err(Fault::Corrupt),
    };
    ensure(applies, Fault::Corrupt)?;
    Ok(operation)
}

pub fn encode_schema(schema: &Schema, out: &mut Encoder) {
    out.u16(schema.dim as u16);
    out.u8(schema.metric.code());
    out.varint(schema.fields.len() as u64);
    for field in &schema.fields {
        out.string(&field.name);
        out.u8(field.kind.code());
    }
}

pub fn decode_schema(input: &mut Decoder) -> Result<Schema> {
    let dim = usize::from(input.u16()?);
    let metric = Metric::from_code(input.u8()?).ok_or(Fault::Corrupt)?;
    let count = input.count()?;
    let fields = (0..count)
        .map(|_| {
            let name = input.string()?.to_string();
            let kind = FieldType::from_code(input.u8()?).ok_or(Fault::Corrupt)?;
            Ok(Field { name, kind })
        })
        .collect::<Result<Vec<_>>>()?;
    let schema = Schema {
        dim,
        metric,
        fields,
    };
    schema.check().map_err(|_| Fault::Corrupt)?;
    Ok(schema)
}

pub fn encode_hnsw_options(options: HnswOptions, out: &mut Encoder) {
    out.varint(u64::from(options.m));
    out.varint(u64::from(options.ef));
    out.varint(u64::from(options.seed));
}

pub fn decode_hnsw_options(input: &mut Decoder) -> Result<HnswOptions> {
    let options = HnswOptions {
        m: small(input)?,
        ef: small(input)?,
        seed: small(input)?,
    };
    ensure(options.in_range(), Fault::Corrupt)?;
    Ok(options)
}

pub fn encode_ivf_options(options: IvfOptions, out: &mut Encoder) {
    out.varint(u64::from(options.lists));
    out.varint(u64::from(options.rounds));
}

pub fn decode_ivf_options(input: &mut Decoder) -> Result<IvfOptions> {
    let options = IvfOptions {
        lists: small(input)?,
        rounds: small(input)?,
    };
    ensure(options.in_range(), Fault::Corrupt)?;
    Ok(options)
}

/// A varint of at most 32 bits.
pub fn small(input: &mut Decoder) -> Result<u32> {
    u32::try_from(input.varint()?).map_err(|_| Fault::Corrupt)
}
