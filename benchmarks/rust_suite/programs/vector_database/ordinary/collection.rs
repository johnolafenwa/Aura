//! A collection: its points, their fields and its indexes.

use std::collections::HashMap;

use crate::column::Column;
use crate::error::{ensure, Fault, Result};
use crate::field_index::FieldIndex;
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

#[derive(Clone, Debug)]
pub struct Point {
    pub id: i64,
    /// In the stored form.
    pub vector: Vec<i32>,
    /// One for each field.
    pub values: Vec<Value>,
}

pub struct Collection {
    pub schema: Schema,
    pub points: Points,
    /// The live slot of each id.
    pub slots: HashMap<i64, u32>,
    pub columns: Vec<Column>,
    pub field_indexes: Vec<Option<FieldIndex>>,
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
            field_indexes: schema.fields.iter().map(|_| None).collect(),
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

    /// Adds a point. A live point with the same id dies.
    pub fn put(&mut self, point: Point) {
        self.delete(point.id);
        let slot = self.points.push(point.id, &point.vector);
        self.slots.insert(point.id, slot);
        for ((column, index), value) in self
            .columns
            .iter_mut()
            .zip(&mut self.field_indexes)
            .zip(point.values)
        {
            if let Some(index) = index {
                index.insert(&value, slot);
            }
            column.push(value);
        }
        if let Some(quantizer) = &mut self.quantizer {
            quantizer.add(&point.vector);
        }
        if let Some(ivf) = &mut self.ivf {
            ivf.add(slot, &point.vector);
        }
        if let Some(hnsw) = &mut self.hnsw {
            hnsw.add(&self.points, slot);
        }
    }

    pub fn delete(&mut self, id: i64) {
        let Some(slot) = self.slots.remove(&id) else {
            return;
        };
        for field in 0..self.columns.len() {
            self.set(slot, field, Value::Null);
        }
        self.points.live[slot as usize] = false;
        if let Some(ivf) = &mut self.ivf {
            ivf.remove(slot, self.points.vector(slot));
        }
    }

    /// Changes one field of a live slot.
    pub fn set(&mut self, slot: u32, field: usize, value: Value) {
        if let Some(index) = &mut self.field_indexes[field] {
            index.remove(&self.columns[field].get(slot), slot);
            index.insert(&value, slot);
        }
        self.columns[field].set(slot, value);
    }

    pub fn create_field_index(&mut self, field: usize) {
        let mut index = FieldIndex::default();
        for slot in self.points.live_slots() {
            index.insert(&self.columns[field].get(slot), slot);
        }
        self.field_indexes[field] = Some(index);
    }

    pub fn create_quantizer(&mut self) {
        self.quantizer = Some(Quantizer::build(&self.points));
    }

    pub fn create_ivf(&mut self, options: IvfOptions) {
        self.ivf = Some(Ivf::build(options, &self.points));
    }

    pub fn create_hnsw(&mut self, options: HnswOptions) {
        self.hnsw = Some(Hnsw::build(options, &self.points));
    }

    /// Drops the dead slots, orders the others by id and builds every index
    /// again.
    pub fn compact(&mut self) {
        let mut live: Vec<(i64, u32)> = self.slots.iter().map(|(id, slot)| (*id, *slot)).collect();
        live.sort_unstable();
        let mut compacted = Collection::new(self.schema.clone());
        for (id, slot) in live {
            compacted.put(Point {
                id,
                vector: self.points.vector(slot).to_vec(),
                values: self.columns.iter().map(|column| column.get(slot)).collect(),
            });
        }
        for (field, index) in self.field_indexes.iter().enumerate() {
            if index.is_some() {
                compacted.create_field_index(field);
            }
        }
        if self.quantizer.is_some() {
            compacted.create_quantizer();
        }
        if let Some(ivf) = &self.ivf {
            compacted.create_ivf(ivf.options);
        }
        if let Some(hnsw) = &self.hnsw {
            compacted.create_hnsw(hnsw.options);
        }
        *self = compacted;
    }
}
