//! Plans a search and runs it.

use crate::collection::Collection;
use crate::error::{ensure, Fault, Result};
use crate::filter::{passes, Filter};
use crate::nearest::Nearest;
use crate::points::Near;
use crate::syntax::{self, Method, Select, Target};

/// A search whose names, types and limits are checked.
pub struct Query {
    vectors: Vec<Vec<i32>>,
    filter: Option<Filter>,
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
    pub fn plan(collection: &Collection, search: syntax::Search) -> Result<Query> {
        let limit = within(search.limit, 10_000)?;
        let ef = within(search.ef, 10_000)?;
        let probe = within(search.probe, 65_536)?;
        let oversample = within(search.oversample, 100)?;
        let schema = &collection.schema;
        let filter = search
            .filter
            .map(|filter| Filter::bind(schema, filter))
            .transpose()?;
        let fields = selected_fields(collection, &search.select)?;
        let vectors = search
            .targets
            .iter()
            .map(|target| target_vector(collection, target))
            .collect::<Result<Vec<_>>>()?;
        let estimate = filter
            .as_ref()
            .and_then(|filter| filter.estimate(collection));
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
            filter,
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
        let points = &collection.points;
        let matches = |slot: &u32| passes(self.filter.as_ref(), collection, *slot);
        match self.method {
            Method::Exact => self.closest(collection, vector, points.live_slots().filter(matches)),
            Method::Filter => {
                let slots = self
                    .filter
                    .as_ref()
                    .and_then(|filter| filter.candidates(collection));
                let slots = slots.unwrap_or_default().into_iter().filter(matches);
                self.closest(collection, vector, slots)
            }
            Method::Quantized => {
                self.closest_by_codes(collection, vector, points.live_slots().filter(matches))
            }
            Method::Ivf => {
                let Some(ivf) = &collection.ivf else {
                    return Vec::new();
                };
                let slots = ivf.candidates(points, vector, self.probe, self.limit, |slot| {
                    points.is_live(slot) && matches(&slot)
                });
                self.closest_by_codes(collection, vector, slots.into_iter())
            }
            Method::Hnsw => {
                let Some(hnsw) = &collection.hnsw else {
                    return Vec::new();
                };
                let width = self.ef.max(self.limit);
                let mut found = hnsw.search(points, vector, width, |slot| matches(&slot));
                found.truncate(self.limit);
                found
            }
        }
    }

    fn closest(
        &self,
        collection: &Collection,
        vector: &[i32],
        slots: impl Iterator<Item = u32>,
    ) -> Vec<Near> {
        let mut nearest = Nearest::new(self.limit);
        nearest.extend(slots.map(|slot| collection.points.near(vector, slot)));
        nearest.into_sorted()
    }

    /// Ranks by codes first if the collection has a quantizer.
    fn closest_by_codes(
        &self,
        collection: &Collection,
        vector: &[i32],
        slots: impl Iterator<Item = u32>,
    ) -> Vec<Near> {
        let Some(quantizer) = &collection.quantizer else {
            return self.closest(collection, vector, slots);
        };
        let query = quantizer.encode(vector);
        let mut nearest = Nearest::new(self.limit * self.oversample);
        nearest.extend(slots.map(|slot| quantizer.near(&collection.points, &query, slot)));
        let kept = nearest.into_sorted().into_iter().map(|near| near.slot);
        self.closest(collection, vector, kept)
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

fn target_vector(collection: &Collection, target: &Target) -> Result<Vec<i32>> {
    match target {
        Target::Id(id) => Ok(collection.points.vector(collection.slot(*id)?).to_vec()),
        Target::Vector(counts) => {
            ensure(counts.len() == collection.schema.dim, Fault::Dimension)?;
            collection.schema.metric.stored(counts)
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
