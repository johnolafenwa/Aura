//! Plans a search and runs it.

use crate::collection::Collection;
use crate::error::{ensure, Fault, Result};
use crate::filter::{matches, Matches};
use crate::mask::Mask;
use crate::points::{offer_list, offer_mask, Near, Nearest};
use crate::quantizer::Slots;
use crate::rows::with_space;
use crate::syntax::{Method, Search, Select, Target};

/// A search whose names, types and limits are checked.
pub struct Query {
    vectors: Vec<Vec<i32>>,
    slots: Mask,
    limit: usize,
    ef: usize,
    probe: usize,
    oversample: usize,
    pub method: Method,
    pub estimate: Option<usize>,
    /// The fields to print.
    pub fields: Vec<usize>,
}

fn within(value: i64, highest: usize) -> Result<usize> {
    usize::try_from(value)
        .ok()
        .filter(|v| (1..=highest).contains(v))
        .ok_or(Fault::Range)
}

impl Query {
    pub fn plan(collection: &Collection, search: Search) -> Result<Query> {
        let limit = within(search.limit, 10_000)?;
        let ef = within(search.ef, 10_000)?;
        let probe = within(search.probe, 65_536)?;
        let oversample = within(search.oversample, 100)?;
        let Matches { slots, estimate } = matches(collection, search.filter.as_ref())?;
        let fields = selected_fields(collection, &search.select)?;
        let vectors = search
            .targets
            .into_iter()
            .map(|target| target_vector(collection, target))
            .collect::<Result<Vec<_>>>()?;
        let method = match search.using {
            Some(method) => {
                ensure(
                    is_available(collection, method, estimate),
                    Fault::NoSuchIndex,
                )?;
                method
            }
            None => choose_method(collection, limit, estimate),
        };
        Ok(Query {
            vectors,
            slots,
            limit,
            ef,
            probe,
            oversample,
            method,
            estimate,
            fields,
        })
    }

    /// The points found for each target, closest first.
    pub fn run(&self, collection: &Collection) -> Vec<Vec<Near>> {
        self.vectors
            .iter()
            .map(|vector| self.find(collection, vector))
            .collect()
    }

    fn find(&self, collection: &Collection, vector: &[i32]) -> Vec<Near> {
        let slots = Slots::Mask(&self.slots);
        match self.method {
            Method::Exact | Method::Filter => self.closest(collection, vector, slots),
            Method::Quantized => self.closest_by_codes(collection, vector, slots),
            Method::Ivf => {
                let Some(ivf) = &collection.ivf else {
                    return Vec::new();
                };
                let slots = ivf.candidates(vector, self.probe, self.limit, &self.slots);
                self.closest_by_codes(collection, vector, Slots::List(&slots))
            }
            Method::Hnsw => {
                let Some(hnsw) = &collection.hnsw else {
                    return Vec::new();
                };
                let query = collection.points.rows.query(vector);
                let width = self.ef.max(self.limit);
                hnsw.search(&collection.points, &query, width, self.limit, &self.slots)
            }
        }
    }

    fn closest(&self, collection: &Collection, vector: &[i32], slots: Slots) -> Vec<Near> {
        let points = &collection.points;
        let query = points.rows.query(vector);
        let mut nearest = Nearest::new(self.limit);
        with_space!(&points.rows, &query, space => match slots {
            Slots::Mask(mask) => offer_mask(space, mask, &points.ids, &mut nearest),
            Slots::List(list) => offer_list(space, list, &points.ids, &mut nearest),
        });
        nearest.into_sorted()
    }

    /// Ranks by codes first if the collection has a quantizer.
    fn closest_by_codes(&self, collection: &Collection, vector: &[i32], slots: Slots) -> Vec<Near> {
        let Some(quantizer) = &collection.quantizer else {
            return self.closest(collection, vector, slots);
        };
        let kept = quantizer.closest(
            collection.schema.metric,
            vector,
            slots,
            &collection.points.ids,
            self.limit * self.oversample,
        );
        self.closest(collection, vector, Slots::List(&kept))
    }
}

fn selected_fields(collection: &Collection, select: &Select) -> Result<Vec<usize>> {
    let names = match select {
        Select::All => return Ok((0..collection.columns.len()).collect()),
        Select::Fields(names) => names,
    };
    let mut fields = Vec::with_capacity(names.len());
    for name in names {
        let field = collection.schema.field(name)?;
        ensure(!fields.contains(&field), Fault::Duplicate)?;
        fields.push(field);
    }
    Ok(fields)
}

fn target_vector(collection: &Collection, target: Target) -> Result<Vec<i32>> {
    match target {
        Target::Id(id) => Ok(collection.points.rows.row(collection.slot(id)?)),
        Target::Vector(mut vector) => {
            ensure(vector.len() == collection.schema.dim, Fault::Dimension)?;
            collection.schema.metric.store(&mut vector)?;
            Ok(vector)
        }
    }
}

fn is_available(collection: &Collection, method: Method, estimate: Option<usize>) -> bool {
    match method {
        Method::Exact => true,
        Method::Quantized => collection.quantizer.is_some(),
        Method::Ivf => collection.ivf.is_some(),
        Method::Hnsw => collection.hnsw.is_some(),
        Method::Filter => estimate.is_some(),
    }
}

fn choose_method(collection: &Collection, limit: usize, estimate: Option<usize>) -> Method {
    let few = (10 * limit).max(collection.len() / 20);
    if estimate.is_some_and(|estimate| estimate <= few) {
        return Method::Filter;
    }
    [Method::Hnsw, Method::Ivf, Method::Quantized]
        .into_iter()
        .find(|method| is_available(collection, *method, estimate))
        .unwrap_or(Method::Exact)
}
