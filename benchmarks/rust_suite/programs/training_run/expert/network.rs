//! The way of one window through the model and back. Windows go one after the other, so that all
//! that belongs to one stays in the cache, and their gradients add up in one long array.

use std::ops::Range;

use crate::kernels::{self as k, Base, Rows, Side, Size, BLOCK};
use crate::loader::Batch;
use crate::model::{Model, Sizes};
use crate::random::MODULUS;
use crate::simd::Level;

/// The places of a weight and of the bias after it.
#[derive(Debug, Clone)]
struct Pair {
    weight: Range<usize>,
    bias: Range<usize>,
}

/// The places of the parameters of one block.
#[derive(Debug, Clone)]
struct Block {
    norm1: Pair,
    mix: Pair,
    join: Pair,
    norm2: Pair,
    widen: Pair,
    narrow: Pair,
}

/// Where each parameter is, as `model::parameters` lays them out.
#[derive(Debug, Clone)]
struct Places {
    tokens: Range<usize>,
    positions: Range<usize>,
    blocks: Vec<Block>,
    norm: Pair,
    head: Range<usize>,
}

impl Places {
    fn new(sizes: &Sizes) -> Places {
        let mut end = 0;
        let mut next = |size: usize| {
            end += size;
            end - size..end
        };
        let Sizes {
            vocabulary,
            width,
            hidden,
            ..
        } = *sizes;
        let tokens = next(vocabulary * width);
        let positions = next(sizes.context * width);
        let mut pair = |weight: usize, bias: usize| Pair {
            weight: next(weight),
            bias: next(bias),
        };
        let blocks = (0..sizes.layers).map(|_| Block {
            norm1: pair(width, width),
            mix: pair(width * 3 * width, 3 * width),
            join: pair(width * width, width),
            norm2: pair(width, width),
            widen: pair(width * hidden, hidden),
            narrow: pair(hidden * width, width),
        });
        let blocks = blocks.collect();
        let norm = pair(width, width);
        let head = if sizes.tied {
            tokens.clone()
        } else {
            next(vocabulary * width)
        };
        Places {
            tokens,
            positions,
            blocks,
            norm,
            head,
        }
    }
}

/// The transposes of the weights, for the way back and for the scores.
#[derive(Debug, Default)]
pub struct Turned {
    blocks: Vec<[Vec<f32>; 4]>,
    head: Vec<f32>,
}

impl Turned {
    pub fn renew(&mut self, level: Level, sizes: &Sizes, values: &[f32]) {
        let places = Places::new(sizes);
        let turn = |place: &Range<usize>, columns: usize, to: &mut Vec<f32>| {
            to.resize(place.len(), 0.0);
            k::turn(level, &values[place.clone()], columns, columns, to);
        };
        self.blocks.resize_with(sizes.layers, Default::default);
        for (block, [mix, join, widen, narrow]) in places.blocks.iter().zip(&mut self.blocks) {
            turn(&block.mix.weight, 3 * sizes.width, mix);
            turn(&block.join.weight, sizes.width, join);
            turn(&block.widen.weight, sizes.hidden, widen);
            turn(&block.narrow.weight, sizes.width, narrow);
        }
        turn(&places.head, sizes.width, &mut self.head);
    }
}

/// Rows with a mean of 0 and a variance of 1, and what each was multiplied by.
#[derive(Debug, Default)]
struct Normal {
    rows: Vec<f32>,
    inverse: Vec<f32>,
}

/// What the way back through a block needs from the way there.
#[derive(Debug, Default)]
struct Kept {
    normal1: Normal,
    ready1: Vec<f32>,
    /// Queries, keys and values.
    parts: Vec<f32>,
    /// The keys and the values with a row for each column.
    turned_keys: Vec<f32>,
    turned_values: Vec<f32>,
    /// A square for each head, with its lower triangle in use.
    shares: Vec<f32>,
    mixed: Vec<f32>,
    weights1: Vec<f32>,
    normal2: Normal,
    ready2: Vec<f32>,
    active: Vec<f32>,
    steep: Vec<f32>,
    weights2: Vec<f32>,
}

/// The memory for windows of one length.
#[derive(Debug)]
pub struct Workspace {
    places: Places,
    length: usize,
    x: Vec<f32>,
    out: Vec<f32>,
    weights: Vec<f32>,
    kept: Vec<Kept>,
    normal: Normal,
    ready: Vec<f32>,
    pub scores: Vec<f32>,
    slope: Vec<f32>,
    square: Vec<f32>,
    parts_slope: Vec<f32>,
    hidden_slope: Vec<f32>,
}

/// How numbers are dropped in one window.
struct Dropping {
    /// The generator before the first number of the window.
    states: Vec<u64>,
    limit: u32,
    kept: f32,
}

fn normal(rows: usize, width: usize) -> Normal {
    Normal {
        rows: vec![0.0; rows * width],
        inverse: vec![0.0; rows],
    }
}

impl Workspace {
    pub fn new(sizes: &Sizes, length: usize) -> Workspace {
        let Sizes {
            width,
            heads,
            hidden,
            vocabulary,
            ..
        } = *sizes;
        let wide = || vec![0.0; length * width];
        let kept = (0..sizes.layers).map(|_| Kept {
            normal1: normal(length, width),
            ready1: wide(),
            parts: vec![0.0; length * 3 * width],
            turned_keys: wide(),
            turned_values: wide(),
            shares: vec![0.0; heads * length * length],
            mixed: wide(),
            weights1: wide(),
            normal2: normal(length, width),
            ready2: wide(),
            active: vec![0.0; length * hidden],
            steep: vec![0.0; length * hidden],
            weights2: wide(),
        });
        Workspace {
            places: Places::new(sizes),
            length,
            x: wide(),
            out: wide(),
            weights: wide(),
            kept: kept.collect(),
            normal: normal(length, width),
            ready: wide(),
            scores: vec![0.0; length * vocabulary],
            slope: wide(),
            square: vec![0.0; length * length],
            parts_slope: vec![0.0; length * 3 * width],
            hidden_slope: vec![0.0; length * hidden],
        }
    }
}

/// `x W + b` for rows of `x`.
fn linear(level: Level, x: &[f32], depth: usize, values: &[f32], pair: &Pair, out: &mut [f32]) {
    let columns = pair.bias.len();
    let size = Size {
        rows: x.len() / depth,
        depth,
        columns,
    };
    let weight = Rows {
        data: &values[pair.weight.clone()],
        row: columns,
    };
    let bias = &values[pair.bias.clone()];
    k::product(
        level,
        size,
        Side {
            data: x,
            row: depth,
            column: 1,
        },
        weight,
        Base::Row(bias),
        out,
        columns,
    );
}

/// Adds the slopes of a linear layer's weight and bias.
fn linear_slopes(
    level: Level,
    x: &[f32],
    depth: usize,
    slope: &[f32],
    pair: &Pair,
    slopes: &mut [f32],
) {
    let columns = pair.bias.len();
    let size = Size {
        rows: depth,
        depth: x.len() / depth,
        columns,
    };
    let turned = Side {
        data: x,
        row: 1,
        column: depth,
    };
    let rows = Rows {
        data: slope,
        row: columns,
    };
    k::product(
        level,
        size,
        turned,
        rows,
        Base::Old,
        &mut slopes[pair.weight.clone()],
        columns,
    );
    k::add_rows(level, slope, &mut slopes[pair.bias.clone()]);
}

/// The slope of a linear layer's input, from the transpose of its weight.
fn linear_back(
    level: Level,
    slope: &[f32],
    depth: usize,
    turned: &[f32],
    columns: usize,
    out: &mut [f32],
) {
    let size = Size {
        rows: slope.len() / depth,
        depth,
        columns,
    };
    let side = Side {
        data: slope,
        row: depth,
        column: 1,
    };
    k::product(
        level,
        size,
        side,
        Rows {
            data: turned,
            row: columns,
        },
        Base::Zero,
        out,
        columns,
    );
}

fn normalize(
    level: Level,
    x: &[f32],
    values: &[f32],
    pair: &Pair,
    normal: &mut Normal,
    out: &mut [f32],
) {
    let (scale, offset) = (&values[pair.weight.clone()], &values[pair.bias.clone()]);
    k::normalize(
        level,
        x,
        scale,
        offset,
        &mut normal.rows,
        &mut normal.inverse,
        out,
    );
}

fn normalize_back(
    level: Level,
    slope: &[f32],
    normal: &Normal,
    values: &[f32],
    pair: &Pair,
    slopes: &mut [f32],
    x_slope: &mut [f32],
) {
    // The bias lies right after the weight.
    let (scale_slope, offset_slope) =
        slopes[pair.weight.start..pair.bias.end].split_at_mut(pair.weight.len());
    let scale = &values[pair.weight.clone()];
    k::normalize_back(
        level,
        slope,
        &normal.rows,
        &normal.inverse,
        scale,
        scale_slope,
        offset_slope,
        x_slope,
    );
}

/// `out = a b` for a square `a` whose numbers above the diagonal count as 0, or its transpose.
/// `side` is the first of `columns` columns of rows that are `row` numbers apart.
struct Triangle<'a> {
    level: Level,
    square: &'a [f32],
    length: usize,
    columns: usize,
}

impl Triangle<'_> {
    fn times(&self, side: &[f32], side_row: usize, out: &mut [f32], row: usize) {
        for start in (0..self.length).step_by(BLOCK) {
            let end = self.length.min(start + BLOCK);
            let size = Size {
                rows: end - start,
                depth: end,
                columns: self.columns,
            };
            let square = Side {
                data: &self.square[start * self.length..],
                row: self.length,
                column: 1,
            };
            let side = Rows {
                data: side,
                row: side_row,
            };
            k::product(
                self.level,
                size,
                square,
                side,
                Base::Zero,
                &mut out[start * row..],
                row,
            );
        }
    }

    fn turned_times(&self, side: &[f32], side_row: usize, out: &mut [f32], row: usize) {
        for start in (0..self.length).step_by(BLOCK) {
            let end = self.length.min(start + BLOCK);
            let size = Size {
                rows: end - start,
                depth: self.length - start,
                columns: self.columns,
            };
            let square = Side {
                data: &self.square[start * self.length + start..],
                row: 1,
                column: self.length,
            };
            let side = Rows {
                data: &side[start * side_row..],
                row: side_row,
            };
            k::product(
                self.level,
                size,
                square,
                side,
                Base::Zero,
                &mut out[start * row..],
                row,
            );
        }
    }
}

/// The lower triangle of `a bᵀ`, where `b` comes as its transpose with rows of `length`.
fn triangle_of(
    level: Level,
    a: Side,
    depth: usize,
    turned: &[f32],
    length: usize,
    out: &mut [f32],
) {
    for start in (0..length).step_by(BLOCK) {
        let end = length.min(start + BLOCK);
        // Whole vectors take no longer than their parts.
        let size = Size {
            rows: end - start,
            depth,
            columns: length.min(end.next_multiple_of(16)),
        };
        let side = Side {
            data: &a.data[start * a.row..],
            ..a
        };
        k::product(
            level,
            size,
            side,
            Rows {
                data: turned,
                row: length,
            },
            Base::Zero,
            &mut out[start * length..],
            length,
        );
    }
}

fn root_scale(size: usize) -> f32 {
    (1.0 / (size as f64).sqrt()) as f32
}

/// Mixes the tokens of a window head by head.
fn attention(level: Level, sizes: &Sizes, length: usize, kept: &mut Kept) {
    let Sizes { width, heads, .. } = *sizes;
    let size = width / heads;
    let row = 3 * width;
    let parts = &kept.parts;
    k::turn(level, &parts[width..], row, width, &mut kept.turned_keys);
    for (head, square) in kept.shares.chunks_exact_mut(length * length).enumerate() {
        let queries = Side {
            data: &parts[head * size..],
            row,
            column: 1,
        };
        triangle_of(
            level,
            queries,
            size,
            &kept.turned_keys[head * size * length..],
            length,
            square,
        );
        k::shares(level, square, length, root_scale(size));
        let triangle = Triangle {
            level,
            square,
            length,
            columns: size,
        };
        triangle.times(
            &parts[2 * width + head * size..],
            row,
            &mut kept.mixed[head * size..],
            width,
        );
    }
}

/// The slopes of queries, keys and values from those of what `attention` made.
fn attention_back(
    level: Level,
    sizes: &Sizes,
    length: usize,
    kept: &mut Kept,
    slope: &[f32],
    square: &mut [f32],
    out: &mut [f32],
) {
    let Sizes { width, heads, .. } = *sizes;
    let size = width / heads;
    let row = 3 * width;
    let parts = &kept.parts;
    k::turn(
        level,
        &parts[2 * width..],
        row,
        width,
        &mut kept.turned_values,
    );
    for (head, shares) in kept.shares.chunks_exact(length * length).enumerate() {
        let start = head * size;
        let slopes = Side {
            data: &slope[start..],
            row: width,
            column: 1,
        };
        triangle_of(
            level,
            slopes,
            size,
            &kept.turned_values[start * length..],
            length,
            square,
        );
        k::shares_back(level, square, shares, length, root_scale(size));
        let fits = Triangle {
            level,
            square,
            length,
            columns: size,
        };
        fits.times(&parts[width + start..], row, &mut out[start..], row);
        fits.turned_times(&parts[start..], row, &mut out[width + start..], row);
        let shares = Triangle {
            level,
            square: shares,
            length,
            columns: size,
        };
        shares.turned_times(&slope[start..], width, &mut out[2 * width + start..], row);
    }
}

impl Model {
    /// The scores of one window, in the workspace.
    pub fn scores(&self, inputs: &[u16], work: &mut Workspace) {
        self.forward(inputs, work, None);
    }

    fn forward(&self, inputs: &[u16], work: &mut Workspace, dropping: Option<&Dropping>) {
        let (level, values, sizes) = (self.level, &self.values[..], &self.sizes);
        let Sizes {
            width,
            hidden,
            vocabulary,
            ..
        } = *sizes;
        let Workspace {
            places,
            length,
            x,
            out,
            kept,
            normal,
            ready,
            scores,
            ..
        } = work;
        assert!(inputs.len() == *length);
        let drop = |operation: usize, weights: &mut [f32]| {
            let Some(how) = dropping else { return false };
            k::dropout(level, how.states[operation], how.limit, how.kept, weights);
            true
        };
        let tokens = &values[places.tokens.clone()];
        for ((row, position), &token) in x
            .chunks_exact_mut(width)
            .zip(values[places.positions.clone()].chunks_exact(width))
            .zip(inputs)
        {
            let start = usize::from(token) * width;
            let meaning = &tokens[start..start + width];
            for i in 0..width {
                row[i] = meaning[i] + position[i];
            }
        }
        if drop(0, &mut work.weights) {
            k::multiply(level, x, &work.weights);
        }
        for (layer, (block, kept)) in places.blocks.iter().zip(kept).enumerate() {
            normalize(
                level,
                x,
                values,
                &block.norm1,
                &mut kept.normal1,
                &mut kept.ready1,
            );
            linear(
                level,
                &kept.ready1,
                width,
                values,
                &block.mix,
                &mut kept.parts,
            );
            attention(level, sizes, *length, kept);
            linear(level, &kept.mixed, width, values, &block.join, out);
            if drop(1 + 2 * layer, &mut kept.weights1) {
                k::add_product(level, x, out, &kept.weights1);
            } else {
                k::add(level, x, out);
            }
            normalize(
                level,
                x,
                values,
                &block.norm2,
                &mut kept.normal2,
                &mut kept.ready2,
            );
            linear(
                level,
                &kept.ready2,
                width,
                values,
                &block.widen,
                &mut kept.active,
            );
            k::activate(level, sizes.activation, &mut kept.active, &mut kept.steep);
            linear(level, &kept.active, hidden, values, &block.narrow, out);
            if drop(2 + 2 * layer, &mut kept.weights2) {
                k::add_product(level, x, out, &kept.weights2);
            } else {
                k::add(level, x, out);
            }
        }
        normalize(level, x, values, &places.norm, normal, ready);
        linear_back(level, ready, width, &self.turned.head, vocabulary, scores);
    }

    /// Adds the slopes of all parameters, from those of the scores.
    fn backward(&self, inputs: &[u16], work: &mut Workspace, slopes: &mut [f32], is_dropped: bool) {
        let (level, values, sizes) = (self.level, &self.values[..], &self.sizes);
        let Sizes {
            width,
            hidden,
            vocabulary,
            ..
        } = *sizes;
        let Workspace {
            places,
            length,
            x,
            out,
            kept,
            normal,
            ready,
            scores,
            slope,
            ..
        } = work;
        let head = &places.head;
        let size = Size {
            rows: vocabulary,
            depth: *length,
            columns: width,
        };
        let turned = Side {
            data: scores,
            row: 1,
            column: vocabulary,
        };
        k::product(
            level,
            size,
            turned,
            Rows {
                data: ready,
                row: width,
            },
            Base::Old,
            &mut slopes[head.clone()],
            width,
        );
        linear_back(level, scores, vocabulary, &values[head.clone()], width, out);
        slope.fill(0.0);
        normalize_back(level, out, normal, values, &places.norm, slopes, slope);
        for ((block, kept), [mix, join, widen, narrow]) in places
            .blocks
            .iter()
            .zip(kept)
            .zip(&self.turned.blocks)
            .rev()
        {
            let changed: &[f32] = if is_dropped {
                k::multiply_to(level, slope, &kept.weights2, x);
                x
            } else {
                slope
            };
            linear_slopes(level, &kept.active, hidden, changed, &block.narrow, slopes);
            linear_back(
                level,
                changed,
                width,
                narrow,
                hidden,
                &mut work.hidden_slope,
            );
            k::multiply(level, &mut work.hidden_slope, &kept.steep);
            linear_slopes(
                level,
                &kept.ready2,
                width,
                &work.hidden_slope,
                &block.widen,
                slopes,
            );
            linear_back(level, &work.hidden_slope, hidden, widen, width, out);
            normalize_back(
                level,
                out,
                &kept.normal2,
                values,
                &block.norm2,
                slopes,
                slope,
            );

            let changed: &[f32] = if is_dropped {
                k::multiply_to(level, slope, &kept.weights1, x);
                x
            } else {
                slope
            };
            linear_slopes(level, &kept.mixed, width, changed, &block.join, slopes);
            linear_back(level, changed, width, join, width, out);
            attention_back(
                level,
                sizes,
                *length,
                kept,
                out,
                &mut work.square,
                &mut work.parts_slope,
            );
            linear_slopes(
                level,
                &kept.ready1,
                width,
                &work.parts_slope,
                &block.mix,
                slopes,
            );
            linear_back(level, &work.parts_slope, 3 * width, mix, width, out);
            normalize_back(
                level,
                out,
                &kept.normal1,
                values,
                &block.norm1,
                slopes,
                slope,
            );
        }
        if is_dropped {
            k::multiply(level, slope, &work.weights);
        }
        let rows = slope.chunks_exact(width);
        k::add(
            level,
            &mut slopes[places.positions.clone()][..rows.len() * width],
            slope,
        );
        for (row, &token) in rows.zip(inputs) {
            let start = places.tokens.start + usize::from(token) * width;
            for (sum, change) in slopes[start..start + width].iter_mut().zip(row) {
                *sum += change;
            }
        }
    }

    /// Adds the gradients of the mean loss of a batch times `share`, and returns that loss.
    pub fn gradients(
        &mut self,
        batch: &Batch,
        is_training: bool,
        share: f64,
        work: &mut Workspace,
        slopes: &mut [f32],
    ) -> f64 {
        let is_dropped = is_training && self.sizes.dropout > 0.0;
        let length = work.length;
        let numbers = length * self.sizes.width;
        let operations = 1 + 2 * self.sizes.layers;
        let factor = (share / batch.targets.len() as f64) as f32;
        let mut loss = 0.0;
        let windows = batch
            .inputs
            .chunks_exact(length)
            .zip(batch.targets.chunks_exact(length));
        for (window, (inputs, targets)) in windows.enumerate() {
            // Each operation takes its numbers for all windows before the next one does.
            let start = |operation| {
                self.dropping
                    .state_after((operation * batch.windows + window) * numbers)
            };
            let dropping = is_dropped.then(|| Dropping {
                states: (0..operations).map(start).collect(),
                limit: drop_limit(self.sizes.dropout),
                kept: (1.0 / (1.0 - self.sizes.dropout)) as f32,
            });
            self.forward(inputs, work, dropping.as_ref());
            loss += k::losses(
                self.level,
                &mut work.scores,
                self.sizes.vocabulary,
                targets,
                factor,
            );
            self.backward(inputs, work, slopes, is_dropped);
        }
        if is_dropped {
            self.dropping = crate::random::Rng::from_state(
                self.dropping
                    .state_after(operations * batch.windows * numbers),
            );
        }
        loss / batch.targets.len() as f64
    }

    /// The sum of the losses of a batch, and how many targets have the highest score.
    pub fn evaluate(&self, batch: &Batch, work: &mut Workspace) -> (f64, usize) {
        let (mut loss, mut right) = (0.0, 0);
        let length = work.length;
        for (inputs, targets) in batch
            .inputs
            .chunks_exact(length)
            .zip(batch.targets.chunks_exact(length))
        {
            self.forward(inputs, work, None);
            for (row, &target) in work.scores.chunks_exact(self.sizes.vocabulary).zip(targets) {
                right += usize::from(highest(row) == usize::from(target));
            }
            loss += k::losses(
                self.level,
                &mut work.scores,
                self.sizes.vocabulary,
                targets,
                1.0,
            );
        }
        (loss, right)
    }
}

/// The place of the highest number, the first of equal ones.
pub fn highest(numbers: &[f32]) -> usize {
    let best = numbers
        .iter()
        .fold(f32::NEG_INFINITY, |a, &b| if b > a { b } else { a });
    numbers
        .iter()
        .position(|&number| number == best)
        .unwrap_or(0)
}

/// The first state whose number between 0 and 1 is not below a chance.
fn drop_limit(chance: f64) -> u32 {
    let is_kept = |state: u64| state as f64 / MODULUS as f64 >= chance;
    let mut limit = ((chance * MODULUS as f64) as u64).saturating_sub(2);
    while !is_kept(limit) {
        limit += 1;
    }
    limit as u32
}

/// The keys and values of the tokens so far, for a window that grows token by token.
#[derive(Debug)]
pub struct Growing {
    work: Workspace,
    /// For each layer, a row for each column and a place in it for each token.
    keys: Vec<Vec<f32>>,
    values: Vec<Vec<f32>>,
    shares: Vec<f32>,
    length: usize,
}

impl Growing {
    pub fn new(sizes: &Sizes) -> Growing {
        let table = || vec![vec![0.0; sizes.width * sizes.context]; sizes.layers];
        Growing {
            work: Workspace::new(sizes, 1),
            keys: table(),
            values: table(),
            shares: vec![0.0; sizes.context],
            length: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.length
    }

    /// The scores after the last token.
    pub fn scores(&self) -> &[f32] {
        &self.work.scores
    }

    /// Adds a token, which must fit in the context.
    pub fn add(&mut self, model: &Model, token: u16) {
        let (level, values, sizes) = (model.level, &model.values[..], &model.sizes);
        let Sizes {
            width,
            heads,
            hidden,
            vocabulary,
            context,
            ..
        } = *sizes;
        let place = self.length;
        assert!(place < context);
        self.length += 1;
        let size = width / heads;
        let Workspace {
            places,
            x,
            out,
            kept,
            normal,
            ready,
            scores,
            ..
        } = &mut self.work;
        let start = places.tokens.start + usize::from(token) * width;
        let position = places.positions.start + place * width;
        for i in 0..width {
            x[i] = values[start + i] + values[position + i];
        }
        for (layer, (block, kept)) in places.blocks.iter().zip(kept).enumerate() {
            normalize(
                level,
                x,
                values,
                &block.norm1,
                &mut kept.normal1,
                &mut kept.ready1,
            );
            linear(
                level,
                &kept.ready1,
                width,
                values,
                &block.mix,
                &mut kept.parts,
            );
            let (keys, table) = (&mut self.keys[layer], &mut self.values[layer]);
            for i in 0..width {
                keys[i * context + place] = kept.parts[width + i];
            }
            table[place * width..][..width].copy_from_slice(&kept.parts[2 * width..]);
            for head in 0..heads {
                let start = head * size;
                let shares = &mut self.shares[..=place];
                let queries = Side {
                    data: &kept.parts[start..],
                    row: width,
                    column: 1,
                };
                let columns = Size {
                    rows: 1,
                    depth: size,
                    columns: place + 1,
                };
                let keys = Rows {
                    data: &keys[start * context..],
                    row: context,
                };
                k::product(level, columns, queries, keys, Base::Zero, shares, place + 1);
                k::share(level, shares, root_scale(size));
                let columns = Size {
                    rows: 1,
                    depth: place + 1,
                    columns: size,
                };
                let shares = Side {
                    data: shares,
                    row: place + 1,
                    column: 1,
                };
                let table = Rows {
                    data: &table[start..],
                    row: width,
                };
                k::product(
                    level,
                    columns,
                    shares,
                    table,
                    Base::Zero,
                    &mut kept.mixed[start..],
                    width,
                );
            }
            linear(level, &kept.mixed, width, values, &block.join, out);
            k::add(level, x, out);
            normalize(
                level,
                x,
                values,
                &block.norm2,
                &mut kept.normal2,
                &mut kept.ready2,
            );
            linear(
                level,
                &kept.ready2,
                width,
                values,
                &block.widen,
                &mut kept.active,
            );
            k::activate(level, sizes.activation, &mut kept.active, &mut kept.steep);
            linear(level, &kept.active, hidden, values, &block.narrow, out);
            k::add(level, x, out);
        }
        normalize(level, x, values, &places.norm, normal, ready);
        linear_back(level, ready, width, &model.turned.head, vocabulary, scores);
    }
}
