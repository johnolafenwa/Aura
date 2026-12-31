//! The transformer. One call works out many tokens of many requests: the matrix
//! products take all of them at once, and attention goes token by token over the
//! pages of its request.

use ndarray::{Array1, Array2, ArrayView1, Axis, Zip};

use crate::config::Config;
use crate::fault::{Fault, Result};
use crate::weights::WeightFile;

/// Positions of a request that one page holds.
pub const PAGE: usize = 16;

struct Layer {
    attention_norm: Array1<f32>,
    query: Array2<f32>,
    key: Array2<f32>,
    value: Array2<f32>,
    output: Array2<f32>,
    mlp_norm: Array1<f32>,
    gate: Array2<f32>,
    up: Array2<f32>,
    down: Array2<f32>,
}

/// All matrices have a row for each number that goes in, so that a batch
/// of rows is multiplied from the left.
pub struct Model {
    pub config: Config,
    /// A row for each token.
    embedding: Array2<f32>,
    layers: Vec<Layer>,
    norm: Array1<f32>,
    head: Array2<f32>,
    /// For each position, the sine and cosine of each pair of a head.
    turns: Vec<Vec<(f32, f32)>>,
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

/// The keys and values of all pages. Each page has them for each layer, with a
/// row for each of its positions.
pub struct PageStore {
    keys: Vec<f32>,
    values: Vec<f32>,
    /// The numbers of one page and layer.
    block: usize,
    layers: usize,
}

impl PageStore {
    pub fn new(config: &Config, pages: usize) -> Self {
        let block = PAGE * config.kv_dim();
        let size = pages * config.layers * block;
        Self {
            keys: vec![0.0; size],
            values: vec![0.0; size],
            block,
            layers: config.layers,
        }
    }

    fn start(&self, page: usize, layer: usize) -> usize {
        (page * self.layers + layer) * self.block
    }

    fn keys(&self, page: usize, layer: usize) -> &[f32] {
        &self.keys[self.start(page, layer)..][..self.block]
    }

    fn values(&self, page: usize, layer: usize) -> &[f32] {
        &self.values[self.start(page, layer)..][..self.block]
    }

    /// Puts the keys and values of one token in their place.
    fn store(&mut self, page: usize, layer: usize, slot: usize, key: &[f32], value: &[f32]) {
        let at = self.start(page, layer) + slot * key.len();
        self.keys[at..at + key.len()].copy_from_slice(key);
        self.values[at..at + value.len()].copy_from_slice(value);
    }
}

impl Model {
    pub fn load(file: &WeightFile) -> Result<Self> {
        file.check_tensors()?;
        let config = file.config.clone();
        let vector = |name: &str| file.numbers(&format!("{name}.weight")).map(Array1::from);
        let table = |name: &str, rows: usize| {
            let numbers = file.numbers(&format!("{name}.weight"))?;
            let width = numbers.len() / rows;
            Array2::from_shape_vec((rows, width), numbers).map_err(|_| Fault::Tensor)
        };
        let matrix = |name: &str, rows| {
            Ok::<_, Fault>(
                table(name, rows)?
                    .reversed_axes()
                    .as_standard_layout()
                    .into_owned(),
            )
        };
        let (dim, kv_dim, hidden) = (config.dim, config.kv_dim(), config.hidden);
        let layers = (0..config.layers)
            .map(|layer| {
                let name = |rest: &str| format!("model.layers.{layer}.{rest}");
                Ok(Layer {
                    attention_norm: vector(&name("input_layernorm"))?,
                    query: matrix(&name("self_attn.q_proj"), dim)?,
                    key: matrix(&name("self_attn.k_proj"), kv_dim)?,
                    value: matrix(&name("self_attn.v_proj"), kv_dim)?,
                    output: matrix(&name("self_attn.o_proj"), dim)?,
                    mlp_norm: vector(&name("post_attention_layernorm"))?,
                    gate: matrix(&name("mlp.gate_proj"), hidden)?,
                    up: matrix(&name("mlp.up_proj"), hidden)?,
                    down: matrix(&name("mlp.down_proj"), dim)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            embedding: table("model.embed_tokens", config.vocab)?,
            layers,
            norm: vector("model.norm")?,
            head: matrix("lm_head", config.vocab)?,
            turns: turns(&config),
            config,
        })
    }

    /// Works out the tokens and stores their keys and values. Gives a row of
    /// scores for each run that is scored, in order.
    pub fn forward(&self, batch: &[Run], store: &mut PageStore) -> Array2<f32> {
        let eps = self.config.norm_eps as f32;
        let tokens: Vec<usize> = batch
            .iter()
            .flat_map(|run| run.tokens)
            .map(|&token| token as usize)
            .collect();
        let mut x = self.embedding.select(Axis(0), &tokens);
        for (place, layer) in self.layers.iter().enumerate() {
            x += &self.attend(
                layer,
                place,
                &normalized(&x, &layer.attention_norm, eps),
                batch,
                store,
            );
            x += &feed_forward(layer, &normalized(&x, &layer.mlp_norm, eps));
        }
        let ends = batch.iter().scan(0, |end, run| {
            *end += run.tokens.len();
            Some(run.scored.then_some(*end - 1))
        });
        let ends: Vec<usize> = ends.flatten().collect();
        normalized(&x.select(Axis(0), &ends), &self.norm, eps).dot(&self.head)
    }

    fn attend(
        &self,
        layer: &Layer,
        place: usize,
        x: &Array2<f32>,
        batch: &[Run],
        store: &mut PageStore,
    ) -> Array2<f32> {
        let mut queries = x.dot(&layer.query);
        let mut keys = x.dot(&layer.key);
        let values = x.dot(&layer.value);
        let positions = || {
            batch.iter().flat_map(|run| {
                (run.start..)
                    .take(run.tokens.len())
                    .map(move |at| (run, at))
            })
        };
        for (row, (run, position)) in positions().enumerate() {
            let turns = &self.turns[position];
            turn(
                queries.row_mut(row).into_slice().expect("rows are slices"),
                turns,
            );
            turn(
                keys.row_mut(row).into_slice().expect("rows are slices"),
                turns,
            );
            let (key, value) = (keys.row(row), values.row(row));
            let page = run.pages[position / PAGE];
            store.store(
                page,
                place,
                position % PAGE,
                as_slice(&key),
                as_slice(&value),
            );
        }
        let mut mixed = Array2::zeros(queries.raw_dim());
        let mut weights = vec![0.0; self.config.context];
        for (row, (run, position)) in positions().enumerate() {
            let mut mixed = mixed.row_mut(row);
            let mixed = mixed.as_slice_mut().expect("rows are slices");
            let pages = &run.pages[..position / PAGE + 1];
            self.attend_token(
                as_slice(&queries.row(row)),
                place,
                pages,
                store,
                &mut weights[..=position],
                mixed,
            );
        }
        mixed.dot(&layer.output)
    }

    /// Mixes the values of all tokens so far for one token, by how well their
    /// keys fit its query. `weights` has room for one number of each.
    fn attend_token(
        &self,
        query: &[f32],
        place: usize,
        pages: &[usize],
        store: &PageStore,
        weights: &mut [f32],
        mixed: &mut [f32],
    ) {
        let (size, kv_dim) = (self.config.head_size(), self.config.kv_dim());
        let shared = self.config.heads / self.config.kv_heads;
        let scale = 1.0 / (size as f32).sqrt();
        let heads = query.chunks_exact(size).zip(mixed.chunks_exact_mut(size));
        for (head, (query, mixed)) in heads.enumerate() {
            let part = head / shared * size..(head / shared + 1) * size;
            for (weights, &page) in weights.chunks_mut(PAGE).zip(pages) {
                let keys = store.keys(page, place).chunks_exact(kv_dim);
                for (weight, key) in weights.iter_mut().zip(keys) {
                    *weight = dot(query, &key[part.clone()]) * scale;
                }
            }
            softmax(weights);
            for (weights, &page) in weights.chunks(PAGE).zip(pages) {
                let values = store.values(page, place).chunks_exact(kv_dim);
                for (weight, value) in weights.iter().zip(values) {
                    for (mixed, value) in mixed.iter_mut().zip(&value[part.clone()]) {
                        *mixed += weight * value;
                    }
                }
            }
        }
    }
}

fn as_slice<'a>(row: &'a ArrayView1<f32>) -> &'a [f32] {
    row.as_slice().expect("rows are slices")
}

fn turns(config: &Config) -> Vec<Vec<(f32, f32)>> {
    let size = config.head_size();
    let speeds: Vec<f64> = (0..size / 2)
        .map(|pair| config.rope_base.powf(-2.0 * pair as f64 / size as f64))
        .collect();
    let turn = |angle: f64| (angle.sin() as f32, angle.cos() as f32);
    (0..config.context)
        .map(|position| {
            speeds
                .iter()
                .map(|speed| turn(position as f64 * speed))
                .collect()
        })
        .collect()
}

/// Turns the pairs of numbers in a row. Each head has the same angles.
fn turn(row: &mut [f32], turns: &[(f32, f32)]) {
    for (pair, &(sin, cos)) in row.chunks_exact_mut(2).zip(turns.iter().cycle()) {
        let (a, b) = (pair[0], pair[1]);
        pair[0] = a * cos - b * sin;
        pair[1] = a * sin + b * cos;
    }
}

/// The sum of products, in eight sums so that the compiler can use vectors.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a_blocks, a_rest) = a.as_chunks::<8>();
    let (b_blocks, b_rest) = b.as_chunks::<8>();
    let mut sums = [0f32; 8];
    for (a, b) in a_blocks.iter().zip(b_blocks) {
        for place in 0..8 {
            sums[place] += a[place] * b[place];
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + rest
}

/// Gives every row the same size, then scales each number.
fn normalized(x: &Array2<f32>, weights: &Array1<f32>, eps: f32) -> Array2<f32> {
    let mut out = x * weights;
    for (mut out, x) in out.rows_mut().into_iter().zip(x.rows()) {
        out /= (x.dot(&x) / x.len() as f32 + eps).sqrt();
    }
    out
}

/// One product goes through SiLU and scales the other.
fn feed_forward(layer: &Layer, x: &Array2<f32>) -> Array2<f32> {
    let mut opened = x.dot(&layer.gate);
    Zip::from(&mut opened)
        .and(&x.dot(&layer.up))
        .for_each(|gate, &up| *gate = *gate / (1.0 + (-*gate).exp()) * up);
    opened.dot(&layer.down)
}

fn softmax(weights: &mut [f32]) {
    let highest = weights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0;
    for weight in weights.iter_mut() {
        *weight = (*weight - highest).exp();
        sum += *weight;
    }
    for weight in weights {
        *weight /= sum;
    }
}
