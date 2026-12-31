//! A collection: its points, their fields and its indexes.

use hashbrown::HashMap;

use crate::column::Column;
use crate::error::{ensure, Fault, Result};
use crate::hnsw::{Hnsw, HnswOptions};
use crate::ivf::{Ivf, IvfOptions};
use crate::points::{Metric, Points};
use crate::quantizer::Quantizer;
use crate::value::{FieldType, Value};

pub const LARGEST_DIM: usize = 2048;
pub const MOST_FIELDS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: FieldType,
}

#[derive(Clone, Debug)]
pub struct Schema {
    pub dim: usize,
    pub metric: Metric,
    pub fields: Vec<Field>,
}

impl Schema {
    pub fn check(&self) -> Result<()> {
        ensure((1..=LARGEST_DIM).contains(&self.dim), Fault::Range)?;
        ensure(self.fields.len() <= MOST_FIELDS, Fault::Range)?;
        for (i, field) in self.fields.iter().enumerate() {
            let repeated = self.fields[..i]
                .iter()
                .any(|other| other.name == field.name);
            ensure(field.name != "id" && !repeated, Fault::Duplicate)?;
        }
        Ok(())
    }

    pub fn field(&self, name: &str) -> Result<usize> {
        self.fields
            .iter()
            .position(|field| field.name == name)
            .ok_or(Fault::NoSuchField)
    }
}

/// New points, one after the other.
#[derive(Debug, Default)]
pub struct NewPoints {
    pub ids: Vec<i64>,
    /// The components of all vectors, in the stored form.
    pub components: Vec<i32>,
    /// For each point a value for each field.
    pub values: Vec<Value>,
}

impl NewPoints {
    /// The number of components of each vector. There is at least one.
    pub fn dim(&self) -> usize {
        self.components.len() / self.ids.len()
    }
}

pub struct Collection {
    pub schema: Schema,
    pub points: Points,
    /// The live slot of each id.
    pub slots: HashMap<i64, u32>,
    pub columns: Vec<Column>,
    /// Whether each field has an index.
    pub indexed: Vec<bool>,
    pub quantizer: Option<Quantizer>,
    pub ivf: Option<Ivf>,
    pub hnsw: Option<Hnsw>,
}

impl Collection {
    pub fn new(schema: Schema) -> Collection {
        Collection {
            points: Points::new(schema.metric, schema.dim),
            slots: HashMap::new(),
            columns: schema
                .fields
                .iter()
                .map(|field| Column::new(field.kind))
                .collect(),
            indexed: vec![false; schema.fields.len()],
            quantizer: None,
            ivf: None,
            hnsw: None,
            schema,
        }
    }

    /// The number of live points.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn dead(&self) -> usize {
        self.points.len() - self.slots.len()
    }

    pub fn slot(&self, id: i64) -> Result<u32> {
        self.slots.get(&id).copied().ok_or(Fault::NoSuchPoint)
    }

    /// Adds points. A live point with the id of a new one dies.
    pub fn put(&mut self, new: NewPoints) {
        let mut components = new.components;
        let mut values = new.values.into_iter();
        for (id, vector) in new
            .ids
            .into_iter()
            .zip(components.chunks_exact_mut(self.schema.dim))
        {
            self.delete(id);
            let slot = self.points.push(id, vector);
            self.slots.insert(id, slot);
            self.columns
                .iter_mut()
                .zip(&mut values)
                .for_each(|(column, value)| column.push(value));
            if let Some(ivf) = &mut self.ivf {
                ivf.add(slot, vector);
            }
            if let Some(hnsw) = &mut self.hnsw {
                hnsw.add(&self.points, slot);
            }
            if let Some(quantizer) = &mut self.quantizer {
                quantizer.add(vector);
            }
        }
    }

    pub fn delete(&mut self, id: i64) {
        let Some(slot) = self.slots.remove(&id) else {
            return;
        };
        self.columns
            .iter_mut()
            .for_each(|column| column.set(slot, &Value::Null));
        self.points.live.set(slot, false);
        if let Some(ivf) = &mut self.ivf {
            ivf.remove(slot);
        }
    }

    pub fn create_quantizer(&mut self) {
        self.quantizer = Some(Quantizer::build(&self.points.rows, &self.points.live));
    }

    pub fn create_ivf(&mut self, options: IvfOptions) {
        self.ivf = Some(Ivf::build(options, &self.points.rows, &self.points.live));
    }

    pub fn create_hnsw(&mut self, options: HnswOptions) {
        self.hnsw = Some(Hnsw::build(options, &self.points));
    }

    /// Drops the dead slots, orders the others by id and builds every index
    /// again.
    pub fn compact(&mut self) {
        let mut live: Vec<(i64, u32)> = self.slots.iter().map(|(id, slot)| (*id, *slot)).collect();
        live.sort_unstable();
        let mut points = Points::new(self.schema.metric, self.schema.dim);
        points.rows.reserve(live.len());
        let mut row = Vec::new();
        for (id, slot) in &live {
            row.clear();
            self.points.rows.extend_row(*slot, &mut row);
            points.push(*id, &row);
        }
        self.points = points;
        self.slots = live
            .iter()
            .zip(0..)
            .map(|((id, _), slot)| (*id, slot))
            .collect();
        let kept: Vec<u32> = live.iter().map(|(_, slot)| *slot).collect();
        self.columns
            .iter_mut()
            .for_each(|column| *column = column.select(&kept));
        if self.quantizer.is_some() {
            self.create_quantizer();
        }
        if let Some(ivf) = &self.ivf {
            self.create_ivf(ivf.options);
        }
        if let Some(hnsw) = &self.hnsw {
            self.create_hnsw(hnsw.options);
        }
    }
}
