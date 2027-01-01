//! The transformer. All tokens of a step go through each matrix together. The
//! parts of a head stand in memory so that sixteen positions of a page are
//! compared with a query at once.

use multiversion::multiversion;

use crate::config::Config;
use crate::fault::{Fault, Result};
use crate::matrix::{in_order, padded, Numbers, Order, Packed, Table};
#[cfg(target_arch = "x86_64")]
use crate::simd::{Avx2, Avx512};
use crate::simd::{Plain, Simd};
use crate::weights::WeightFile;

/// Positions of a request that one page holds.
pub const PAGE: usize = 16;

struct Layer {
    attention_norm: Numbers,
    /// Queries, keys and values in one product, see `Shape`.
    inputs: Packed,
    output: Packed,
    mlp_norm: Numbers,
    /// Both products of the gated layer in one.
    gate_up: Packed,
    down: Packed,
}

/// Where the parts of the heads are in a row of products. The queries and keys
/// have the first numbers of all their pairs, then all the second ones, so that
/// pairs are turned without moving them. Any order of the numbers of a head
/// gives the same scores, if queries and keys share it.
#[derive(Clone, Copy)]
struct Shape {
    heads: usize,
    kv_heads: usize,
    /// Pairs of a head.
    pairs: usize,
    /// The numbers from the first of a pair to its second.
    half: usize,
    /// Where the values start, and the room for those of one head.
    values: usize,
    value: usize,
}

pub struct Model {
    pub config: Config,
    shape: Shape,
    embedding: Numbers,
    layers: Vec<Layer>,
    norm: Numbers,
    head: Packed,
    /// For each position, the cosines for all first numbers of pairs, then the sines.
    turns: Numbers,
}

/// Some tokens of one request that follow each other.
pub struct Run<'a> {
    /// The pages of the request from its start.
    pub pages: &'a [usize],
    /// The position of the first token.
    pub start: usize,
    pub tokens: &'a [u32],
    /// If the scores after the last token are needed.
    pub scored: bool,
}

/// The keys and values of all pages. For each layer, page and head there are
/// the keys, sixteen positions for each number, then the values of each position.
pub struct PageStore {
    numbers: Numbers,
    /// The numbers of one head, and of one page in a layer.
    head: usize,
    page: usize,
    pages: usize,
}

impl PageStore {
    pub fn new(config: &Config, pages: usize) -> Self {
        let head = PAGE * (config.head_size() + padded(config.head_size()));
        let page = head * config.kv_heads;
        Self {
            numbers: Numbers::zeros(page * pages * config.layers),
            head,
            page,
            pages,
        }
    }

    fn start(&self, layer: usize, page: usize, head: usize) -> usize {
        assert!(page < self.pages);
        (layer * self.pages + page) * self.page + head * self.head
    }
}

/// A token of the batch: its request and its position there.
#[derive(Clone, Copy)]
struct Place {
    run: usize,
    position: usize,
}

/// Room for the numbers of a batch, kept from step to step.
#[derive(Default)]
pub struct Room {
    places: Vec<Place>,
    x: Numbers,
    h: Numbers,
    products: Numbers,
    mixed: Numbers,
    weights: Numbers,
    pub scores: Numbers,
}

impl Model {
    pub fn load(file: &WeightFile) -> Result<Self> {
        file.check_tensors()?;
        let config = file.config.clone();
        let (dim, hidden, size) = (config.dim, config.hidden, config.head_size());
        let shape = Shape::new(&config);
        let vector = |name: &str| {
            let numbers = file.numbers(&format!("{name}.weight"))?;
            let mut out = Numbers::zeros(numbers.len());
            out[..numbers.len()].copy_from_slice(&numbers);
            Ok::<_, Fault>(out)
        };
        let table = |name: &str, width| {
            file.numbers(&format!("{name}.weight"))
                .map(|numbers| Table { width, numbers })
        };

        // Scores are divided by the root of the head size. The queries have that already.
        let scale = 1.0 / (size as f32).sqrt();
        let pairs = |heads: usize, side: usize| -> Order {
            (0..heads * size / 2)
                .map(|pair| Some(pair * 2 + side))
                .collect()
        };
        let gap: Order = vec![None; shape.half - (config.heads + config.kv_heads) * size / 2];
        let by_head = |heads: usize| -> Order {
            (0..heads)
                .flat_map(|head| {
                    in_order(size)
                        .into_iter()
                        .map(move |at| Some(head * size + at?))
                })
                .collect()
        };
        let layers = (0..config.layers)
            .map(|layer| {
                let name = |rest: &str| format!("model.layers.{layer}.{rest}");
                let query = table(&name("self_attn.q_proj"), dim)?;
                let key = table(&name("self_attn.k_proj"), dim)?;
                let value = table(&name("self_attn.v_proj"), dim)?;
                let output = table(&name("self_attn.o_proj"), dim)?;
                let gate = table(&name("mlp.gate_proj"), dim)?;
                let up = table(&name("mlp.up_proj"), dim)?;
                let down = table(&name("mlp.down_proj"), hidden)?;
                Ok(Layer {
                    attention_norm: vector(&name("input_layernorm"))?,
                    inputs: Packed::new(
                        &[
                            (&query, pairs(config.heads, 0), scale),
                            (&key, pairs(config.kv_heads, 0), 1.0),
                            (&key, gap.clone(), 1.0),
                            (&query, pairs(config.heads, 1), scale),
                            (&key, pairs(config.kv_heads, 1), 1.0),
                            (&key, gap.clone(), 1.0),
                            (&value, by_head(config.kv_heads), 1.0),
                        ],
                        &in_order(dim),
                    ),
                    output: Packed::new(&[(&output, in_order(dim), 1.0)], &by_head(config.heads)),
                    mlp_norm: vector(&name("post_attention_layernorm"))?,
                    gate_up: Packed::new(
                        &[(&gate, in_order(hidden), 1.0), (&up, in_order(hidden), 1.0)],
                        &in_order(dim),
                    ),
                    down: Packed::new(&[(&down, in_order(dim), 1.0)], &in_order(hidden)),
                })
            })
            .collect::<Result<_>>()?;

        let embedding = file.numbers("model.embed_tokens.weight")?;
        let mut rows = Numbers::zeros(config.vocab * padded(dim));
        for (to, from) in rows
            .chunks_exact_mut(padded(dim))
            .zip(embedding.chunks_exact(dim))
        {
            to[..dim].copy_from_slice(from);
        }
        Ok(Self {
            embedding: rows,
            layers,
            norm: vector("model.norm")?,
            head: Packed::new(
                &[(&table("lm_head", dim)?, in_order(config.vocab), 1.0)],
                &in_order(dim),
            ),
            turns: turns(&config, &shape),
            shape,
            config,
        })
    }

    /// The numbers from one row of scores to the next.
    pub fn score_stride(&self) -> usize {
        self.head.stride()
    }

    /// Works out the tokens and stores their keys and values. `room.scores` gets
    /// a row for each run that is scored, in order.
    pub fn forward(&self, batch: &[Run], store: &mut PageStore, room: &mut Room) {
        for run in batch {
            assert!(
                run.start + run.tokens.len() <= (run.pages.len() * PAGE).min(self.config.context)
            );
            assert!(run
                .tokens
                .iter()
                .all(|&token| (token as usize) < self.config.vocab));
        }
        dispatch(self, batch, store, room);
    }
}

#[multiversion(targets("x86_64+avx512f+avx512dq+avx2+fma", "x86_64+avx2+fma"))]
fn dispatch(model: &Model, batch: &[Run], store: &mut PageStore, room: &mut Room) {
    use multiversion::target::match_target;
    // SAFETY: each version only runs where the processor has its instructions.
    unsafe {
        match_target! {
            "x86_64+avx512f+avx512dq+avx2+fma" => forward::<Avx512>(model, batch, store, room),
            "x86_64+avx2+fma" => forward::<Avx2>(model, batch, store, room),
            _ => forward::<Plain>(model, batch, store, room),
        }
    }
}

#[inline(always)]
unsafe fn forward<S: Simd>(model: &Model, batch: &[Run], store: &mut PageStore, room: &mut Room) {
    let (config, shape) = (&model.config, model.shape);
    let dim = padded(config.dim);
    let hidden = padded(config.hidden);
    let eps = config.norm_eps as f32;
    let Room {
        places,
        x,
        h,
        products,
        mixed,
        weights,
        scores,
    } = room;

    places.clear();
    for (number, run) in batch.iter().enumerate() {
        places.extend(
            (run.start..run.start + run.tokens.len()).map(|position| Place {
                run: number,
                position,
            }),
        );
    }
    let mut rows = places.len();
    let widest = model
        .layers
        .iter()
        .map(|layer| layer.inputs.stride().max(layer.gate_up.stride()));
    x.reserve(rows * dim);
    h.reserve(rows * dim.next_multiple_of(32));
    products.reserve(rows * widest.max().unwrap_or(0));
    mixed.reserve(rows * (shape.heads * shape.value).max(hidden));
    let tokens = batch.iter().flat_map(|run| run.tokens);
    for (to, &token) in x.chunks_exact_mut(dim).zip(tokens) {
        to.copy_from_slice(&model.embedding[token as usize * dim..][..dim]);
    }

    for (index, layer) in model.layers.iter().enumerate() {
        normalize::<S>(x, dim, rows, &layer.attention_norm, config.dim, eps, h);
        layer.inputs.multiply::<S>(h, dim, rows, products);
        let stride = layer.inputs.stride();
        for (row, place) in products.chunks_exact_mut(stride).zip(&*places) {
            let turns = &model.turns[place.position * 2 * shape.half..][..2 * shape.half];
            turn::<S>(row, turns, shape.half);
            let page = batch[place.run].pages[place.position / PAGE];
            store_row(shape, row, store, index, page, place.position % PAGE);
        }
        // After the last keys and values, only the rows with scores go on.
        if index + 1 == model.layers.len() {
            let mut kept = 0;
            for row in 0..rows {
                let Place { run, position } = places[row];
                if !batch[run].scored || position + 1 < batch[run].start + batch[run].tokens.len() {
                    continue;
                }
                places[kept] = places[row];
                x.copy_within(row * dim..(row + 1) * dim, kept * dim);
                products.copy_within(row * stride..(row + 1) * stride, kept * stride);
                kept += 1;
            }
            places.truncate(kept);
            rows = kept;
        }
        attend::<S>(
            shape, places, batch, store, index, products, stride, weights, mixed,
        );
        layer
            .output
            .multiply::<S>(mixed, shape.heads * shape.value, rows, h);
        add::<S>(x, h, dim, layer.output.stride(), rows);

        normalize::<S>(x, dim, rows, &layer.mlp_norm, config.dim, eps, h);
        layer.gate_up.multiply::<S>(h, dim, rows, products);
        let stride = layer.gate_up.stride();
        for row in 0..rows {
            gate::<S>(
                &products[row * stride..],
                hidden,
                &mut mixed[row * hidden..],
            );
        }
        layer.down.multiply::<S>(mixed, hidden, rows, h);
        add::<S>(x, h, dim, layer.down.stride(), rows);
    }

    normalize::<S>(x, dim, rows, &model.norm, config.dim, eps, h);
    scores.reserve(rows * model.head.stride());
    model.head.multiply::<S>(h, dim, rows, scores);
}

impl Shape {
    fn new(config: &Config) -> Self {
        let pairs = config.head_size() / 2;
        let half = padded((config.heads + config.kv_heads) * pairs);
        Self {
            heads: config.heads,
            kv_heads: config.kv_heads,
            pairs,
            half,
            values: 2 * half,
            value: padded(config.head_size()),
        }
    }
}

fn turns(config: &Config, shape: &Shape) -> Numbers {
    let size = config.head_size();
    let speeds: Vec<f64> = (0..shape.pairs)
        .map(|pair| config.rope_base.powf(-2.0 * pair as f64 / size as f64))
        .collect();
    let mut turns = Numbers::zeros(config.context * 2 * shape.half);
    for (position, row) in turns.chunks_exact_mut(2 * shape.half).enumerate() {
        let (cosines, sines) = row.split_at_mut(shape.half);
        for (pair, speed) in speeds.iter().enumerate() {
            let (sine, cosine) = (position as f64 * speed).sin_cos();
            for head in 0..config.heads + config.kv_heads {
                cosines[head * shape.pairs + pair] = cosine as f32;
                sines[head * shape.pairs + pair] = sine as f32;
            }
        }
    }
    turns
}

/// Turns the pairs of the queries and keys in a row.
#[inline(always)]
unsafe fn turn<S: Simd>(row: &mut [f32], turns: &[f32], half: usize) {
    assert!(row.len() >= 2 * half && turns.len() >= 2 * half);
    let (row, turns) = (row.as_mut_ptr(), turns.as_ptr());
    for at in (0..half).step_by(16) {
        let (a, b) = (S::load(row.add(at)), S::load(row.add(half + at)));
        let (cosine, sine) = (S::load(turns.add(at)), S::load(turns.add(half + at)));
        a.mul(cosine).sub(b.mul(sine)).store(row.add(at));
        a.mul_add(sine, b.mul(cosine)).store(row.add(half + at));
    }
}

/// Puts the keys and values of one token in its page.
#[inline(always)]
fn store_row(
    shape: Shape,
    row: &[f32],
    store: &mut PageStore,
    layer: usize,
    page: usize,
    slot: usize,
) {
    for head in 0..shape.kv_heads {
        let start = store.start(layer, page, head);
        let to = &mut store.numbers[start..start + PAGE * (2 * shape.pairs + shape.value)];
        let (keys, values) = to.split_at_mut(PAGE * 2 * shape.pairs);
        let from = (shape.heads + head) * shape.pairs;
        let sides = row[from..from + shape.pairs]
            .iter()
            .chain(&row[shape.half + from..][..shape.pairs]);
        for (to, from) in keys.chunks_exact_mut(PAGE).zip(sides) {
            to[slot] = *from;
        }
        let from = shape.values + head * shape.value;
        values[slot * shape.value..][..shape.value].copy_from_slice(&row[from..from + shape.value]);
    }
}

/// The largest `QUERIES` of all.
const MOST: usize = 12;

/// A query of one head: where its numbers and its result are, and its position.
#[derive(Clone, Copy)]
struct Query {
    from: *const f32,
    to: *mut f32,
    position: usize,
}

/// Mixes the values of all earlier tokens for each token and head.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
unsafe fn attend<S: Simd>(
    shape: Shape,
    places: &[Place],
    batch: &[Run],
    store: &PageStore,
    layer: usize,
    products: &[f32],
    stride: usize,
    weights: &mut Numbers,
    mixed: &mut [f32],
) {
    let group = shape.heads / shape.kv_heads;
    let width = shape.heads * shape.value;
    assert!(products.len() >= places.len() * stride && mixed.len() >= places.len() * width);
    let mut row = 0;
    // The tokens of a request use the same pages, so their queries go together.
    for places in places.chunk_by(|a, b| a.run == b.run) {
        let pages = batch[places[0].run].pages;
        for kv_head in 0..shape.kv_heads {
            let mut queries = [Query {
                from: products.as_ptr(),
                to: mixed.as_mut_ptr(),
                position: 0,
            }; MOST];
            let mut count = 0;
            for (token, place) in places.iter().enumerate() {
                for head in kv_head * group..(kv_head + 1) * group {
                    queries[count] = Query {
                        from: products
                            .as_ptr()
                            .add((row + token) * stride + head * shape.pairs),
                        to: mixed
                            .as_mut_ptr()
                            .add((row + token) * width + head * shape.value),
                        position: place.position,
                    };
                    count += 1;
                    if count == S::QUERIES {
                        attend_queries::<S>(
                            shape,
                            &queries[..count],
                            store,
                            layer,
                            pages,
                            kv_head,
                            weights,
                        );
                        count = 0;
                    }
                }
            }
            attend_queries::<S>(
                shape,
                &queries[..count],
                store,
                layer,
                pages,
                kv_head,
                weights,
            );
        }
        row += places.len();
    }
}

#[inline(always)]
unsafe fn attend_queries<S: Simd>(
    shape: Shape,
    mut queries: &[Query],
    store: &PageStore,
    layer: usize,
    pages: &[usize],
    kv_head: usize,
    room: &mut Numbers,
) {
    // One query alone has a slow chain of sums, so the values are added in
    // more than one sum when there are few.
    while !queries.is_empty() {
        let count = if S::QUERIES == 12 && queries.len() == 12 {
            attend_block::<S, 12, 1>(shape, queries, store, layer, pages, kv_head, room)
        } else if S::QUERIES == 12 && queries.len() >= 8 {
            attend_block::<S, 8, 1>(shape, queries, store, layer, pages, kv_head, room)
        } else if queries.len() >= 4 {
            attend_block::<S, 4, 2>(shape, queries, store, layer, pages, kv_head, room)
        } else if queries.len() >= 2 {
            attend_block::<S, 2, 4>(shape, queries, store, layer, pages, kv_head, room)
        } else {
            attend_block::<S, 1, 4>(shape, queries, store, layer, pages, kv_head, room)
        };
        queries = &queries[count..];
    }
}

/// The products of `N` queries with the keys of a page.
#[inline(always)]
unsafe fn compare<S: Simd, const N: usize>(
    numbers: *const f32,
    keys: *const f32,
    width: usize,
) -> [S; N] {
    let mut sums = [S::splat(0.0); N];
    for at in 0..width {
        let key = S::load(keys.add(at * PAGE));
        for (i, sum) in sums.iter_mut().enumerate() {
            *sum = S::splat(*numbers.add(at * N + i)).mul_add(key, *sum);
        }
    }
    sums
}

/// The first `N` queries, with `SUMS` sums for each vector of a result.
#[inline(always)]
unsafe fn attend_block<S: Simd, const N: usize, const SUMS: usize>(
    shape: Shape,
    queries: &[Query],
    store: &PageStore,
    layer: usize,
    pages: &[usize],
    kv_head: usize,
    room: &mut Numbers,
) -> usize {
    let queries: &[Query; N] = queries.first_chunk().expect("there are enough");
    let last = queries
        .iter()
        .map(|query| query.position)
        .max()
        .unwrap_or(0)
        / PAGE;
    let pages = &pages[..=last];
    let width = 2 * shape.pairs;
    // The numbers of all queries side by side, and for each page the weights of
    // each query, so that the loops need only one address.
    room.reserve((width.next_multiple_of(16) + pages.len() * PAGE) * N);
    let numbers = room.as_mut_ptr();
    let weights = numbers.add(width.next_multiple_of(16) * N);
    for (i, query) in queries.iter().enumerate() {
        for pair in 0..shape.pairs {
            *numbers.add(pair * N + i) = *query.from.add(pair);
            *numbers.add((shape.pairs + pair) * N + i) = *query.from.add(shape.half + pair);
        }
    }

    let mut highest = [S::splat(f32::MIN); N];
    for (number, &page) in pages.iter().enumerate() {
        let keys = store
            .numbers
            .as_ptr()
            .add(store.start(layer, page, kv_head));
        let mut sums = compare::<S, N>(numbers, keys, width);
        for i in 0..N {
            let to = weights.add((number * N + i) * PAGE);
            sums[i].store(to);
            // Later positions don't count.
            let known = queries[i].position + 1;
            if known < (number + 1) * PAGE {
                for slot in known.saturating_sub(number * PAGE)..PAGE {
                    *to.add(slot) = f32::MIN;
                }
                sums[i] = S::load(to);
            }
            highest[i] = highest[i].max(sums[i]);
        }
    }
    let mut totals = [S::splat(0.0); N];
    for highest in &mut highest {
        *highest = S::splat(highest.highest());
    }
    for number in 0..pages.len() {
        for i in 0..N {
            let at = weights.add((number * N + i) * PAGE);
            let weight = S::load(at).sub(highest[i]).exp_low();
            weight.store(at);
            totals[i] = totals[i].add(weight);
        }
    }
    for part in (0..shape.value).step_by(16) {
        let mut sums = [[S::splat(0.0); N]; SUMS];
        for (number, &page) in pages.iter().enumerate() {
            let start = store.start(layer, page, kv_head) + PAGE * width;
            let values = store.numbers.as_ptr().add(start + part);
            let weights = weights.add(number * N * PAGE);
            for slot in 0..PAGE {
                let value = S::load(values.add(slot * shape.value));
                let sums = &mut sums[slot % SUMS];
                for (i, sum) in sums.iter_mut().enumerate() {
                    *sum = S::splat(*weights.add(i * PAGE + slot)).mul_add(value, *sum);
                }
            }
        }
        for i in 0..N {
            let mut total = sums[0][i];
            for sums in &sums[1..] {
                total = total.add(sums[i]);
            }
            total
                .mul(S::splat(1.0 / totals[i].sum()))
                .store(queries[i].to.add(part));
        }
    }
    N
}

/// Gives every row the same size, then scales each number.
#[inline(always)]
unsafe fn normalize<S: Simd>(
    x: &[f32],
    dim: usize,
    rows: usize,
    weights: &[f32],
    size: usize,
    eps: f32,
    out: &mut [f32],
) {
    assert!(x.len() >= rows * dim && out.len() >= rows * dim && weights.len() >= dim);
    for row in 0..rows {
        let (x, out) = (x.as_ptr().add(row * dim), out.as_mut_ptr().add(row * dim));
        let mut sum = S::splat(0.0);
        for at in (0..dim).step_by(16) {
            let x = S::load(x.add(at));
            sum = x.mul_add(x, sum);
        }
        let scale = S::splat(1.0 / (sum.sum() / size as f32 + eps).sqrt());
        for at in (0..dim).step_by(16) {
            S::load(x.add(at))
                .mul(scale)
                .mul(S::load(weights.as_ptr().add(at)))
                .store(out.add(at));
        }
    }
}

/// Adds the rows of `y`, which are `stride` apart, to those of `x`.
#[inline(always)]
unsafe fn add<S: Simd>(x: &mut [f32], y: &[f32], dim: usize, stride: usize, rows: usize) {
    assert!(x.len() >= rows * dim && y.len() >= rows * stride && stride >= dim);
    for row in 0..rows {
        let (x, y) = (x.as_mut_ptr().add(row * dim), y.as_ptr().add(row * stride));
        for at in (0..dim).step_by(16) {
            S::load(x.add(at)).add(S::load(y.add(at))).store(x.add(at));
        }
    }
}

/// The first `hidden` products go through SiLU and scale the others.
#[inline(always)]
unsafe fn gate<S: Simd>(products: &[f32], hidden: usize, out: &mut [f32]) {
    assert!(products.len() >= 2 * hidden && out.len() >= hidden);
    let (products, out) = (products.as_ptr(), out.as_mut_ptr());
    let (zero, one) = (S::splat(0.0), S::splat(1.0));
    for at in (0..hidden).step_by(16) {
        let (gate, up) = (
            S::load(products.add(at)),
            S::load(products.add(hidden + at)),
        );
        gate.div(one.add(zero.sub(gate).exp()))
            .mul(up)
            .store(out.add(at));
    }
}
