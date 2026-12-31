//! Converts the weights of a language model from the layout of one library to that of another,
//! and back.
//!
//! The end of a name leads to its rule through a table, instead of a search through all
//! rules. Parts point into the first model unless their rows are in another order, and the
//! way back is compared row by row without a copy.
use hashbrown::HashMap;
use std::array::from_fn;
use std::borrow::Cow;

const VOCABULARY: usize = 500;
const LANES: usize = 16;
const MODULUS: u64 = 1000000007;

struct Rng {
    state: u64,
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

struct Tensor {
    name: String,
    columns: usize,
    values: Vec<f32>,
}

/// One part of a joined tensor. The rows of each head are ordered anew unless `heads` is 0.
struct Part {
    end: &'static str,
    rows: usize,
    heads: usize,
}

/// The ends of names, after the number of the layer if there is one. Without parts, the
/// tensor is dropped.
struct Rule {
    whole: &'static str,
    parts: Vec<Part>,
}

struct Piece<'a> {
    name: String,
    /// The place of the joined tensor in the first model.
    source: usize,
    /// The first row of this part there.
    first: usize,
    heads: usize,
    values: Cow<'a, [f32]>,
}

fn make_rules(width: usize, heads: usize, shared_heads: usize) -> Vec<Rule> {
    let shared = shared_heads * (width / heads);
    let part = |end, rows, heads| Part { end, rows, heads };
    let rule = |whole, parts| Rule { whole, parts };
    vec![
        rule(
            "model.embed_tokens.weight",
            vec![part("tok_embeddings.weight", VOCABULARY, 0)],
        ),
        rule("model.norm.weight", vec![part("norm.weight", 1, 0)]),
        rule("lm_head.weight", vec![part("output.weight", VOCABULARY, 0)]),
        rule(
            "self_attn.qkv_proj.weight",
            vec![
                part("attention.wq.weight", width, heads),
                part("attention.wk.weight", shared, shared_heads),
                part("attention.wv.weight", shared, 0),
            ],
        ),
        rule(
            "self_attn.o_proj.weight",
            vec![part("attention.wo.weight", width, 0)],
        ),
        rule(
            "mlp.gate_up_proj.weight",
            vec![
                part("feed_forward.w1.weight", width * 3, 0),
                part("feed_forward.w3.weight", width * 3, 0),
            ],
        ),
        rule(
            "mlp.down_proj.weight",
            vec![part("feed_forward.w2.weight", width, 0)],
        ),
        rule(
            "input_layernorm.weight",
            vec![part("attention_norm.weight", 1, 0)],
        ),
        rule(
            "post_attention_layernorm.weight",
            vec![part("ffn_norm.weight", 1, 0)],
        ),
        rule("self_attn.rotary_emb.inv_freq", vec![]),
    ]
}

/// Cuts "`start`number.end" into the number and the end.
fn cut_name<'a>(name: &'a str, start: &str) -> (&'a str, &'a str) {
    let layer = name.strip_prefix(start);
    layer
        .and_then(|rest| rest.split_once('.'))
        .unwrap_or(("", name))
}

/// Where the row that belongs at `row` lies, when pairs of rows are to be set apart.
fn pair_row(row: usize, head_rows: usize) -> usize {
    let (head, row) = (row / head_rows, row % head_rows);
    head * head_rows + row / 2 + row % 2 * (head_rows / 2)
}

/// Cuts every joined tensor into parts and returns them with the counts of dropped and
/// unknown tensors.
fn split_all<'a>(model: &'a [Tensor], rules: &[Rule]) -> (Vec<Piece<'a>>, usize, usize) {
    let table: HashMap<&str, &Rule> = rules.iter().map(|rule| (rule.whole, rule)).collect();
    let mut pieces = Vec::with_capacity(model.len() * 2);
    let (mut dropped, mut unknown) = (0, 0);
    for (source, tensor) in model.iter().enumerate() {
        let (number, end) = cut_name(&tensor.name, "model.layers.");
        let Some(rule) = table.get(end) else {
            unknown += 1;
            continue;
        };
        dropped += rule.parts.is_empty() as usize;
        let mut first = 0;
        for part in &rule.parts {
            let columns = tensor.columns;
            let values = &tensor.values[first * columns..][..part.rows * columns];
            // Parts without heads keep their order.
            let values = if let Some(head_rows) = part.rows.checked_div(part.heads) {
                let mut ordered = Vec::with_capacity(values.len());
                for row in 0..part.rows {
                    let from = pair_row(row, head_rows);
                    ordered.extend_from_slice(&values[from * columns..][..columns]);
                }
                Cow::Owned(ordered)
            } else {
                Cow::Borrowed(values)
            };
            let name = if number.is_empty() {
                part.end.to_string()
            } else {
                ["layers.", number, ".", part.end].concat()
            };
            pieces.push(Piece {
                name,
                source,
                first,
                heads: part.heads,
                values,
            });
            first += part.rows;
        }
    }
    (pieces, dropped, unknown)
}

/// How many joined tensors come out the same when all parts go back to their places.
fn count_same(model: &[Tensor], pieces: &[Piece]) -> usize {
    let mut found = vec![0; model.len()];
    for piece in pieces {
        let tensor = &model[piece.source];
        let columns = tensor.columns;
        let rows = piece.values.len() / columns;
        let old = &tensor.values[piece.first * columns..][..piece.values.len()];
        let same = if piece.heads == 0 {
            // The part points at these numbers.
            true
        } else {
            let mut new = piece.values.chunks_exact(columns).enumerate();
            new.all(|(row, new)| {
                let from = pair_row(row, rows / piece.heads);
                new == &old[from * columns..][..columns]
            })
        };
        if same {
            found[piece.source] += piece.values.len();
        }
    }
    let sizes = model.iter().map(|tensor| tensor.values.len());
    sizes
        .zip(found)
        .filter(|(size, found)| size == found)
        .count()
}

fn random_tensor(name: String, rows: usize, columns: usize, rng: &mut Rng) -> Tensor {
    let mut values = Vec::with_capacity(rows * columns);
    for _ in 0..rows {
        let start = (rng.next() % 100000) as i32;
        values.extend((0..columns as i32).map(|column| (start + column) as f32));
    }
    Tensor {
        name,
        columns,
        values,
    }
}

fn make_model(layers: usize, width: usize, joined: usize, rng: &mut Rng) -> Vec<Tensor> {
    let mut model = Vec::with_capacity(layers * 7 + 3);
    let mut add = |name, rows, columns| model.push(random_tensor(name, rows, columns, rng));
    add("model.embed_tokens.weight".to_string(), VOCABULARY, width);
    for layer in 0..layers {
        for (name, rows, columns) in [
            ("self_attn.qkv_proj.weight", joined, width),
            ("self_attn.o_proj.weight", width, width),
            ("self_attn.rotary_emb.inv_freq", 1, 16),
            ("mlp.gate_up_proj.weight", 6 * width, width),
            ("mlp.down_proj.weight", width, 3 * width),
            ("input_layernorm.weight", 1, width),
            ("post_attention_layernorm.weight", 1, width),
        ] {
            add(format!("model.layers.{layer}.{name}"), rows, columns);
        }
    }
    add("model.norm.weight".to_string(), 1, width);
    add("lm_head.weight".to_string(), VOCABULARY, width);
    model
}

/// `powers` are those of 31, highest first.
#[inline(always)]
fn add_values(mut sum: u64, values: &[f32], powers: &[u32; LANES]) -> u64 {
    let step = powers[0] as u64 * 31 % MODULUS;
    let (blocks, rest) = values.as_chunks::<LANES>();
    for block in blocks {
        // SAFETY: the numbers are whole and below 200000.
        let numbers: [u32; LANES] =
            from_fn(|i| unsafe { block[i].to_int_unchecked::<i32>() } as u32);
        let products: [u64; LANES] = from_fn(|i| numbers[i] as u64 * powers[i] as u64);
        sum = (sum * step + products.iter().sum::<u64>()) % MODULUS;
    }
    for value in rest {
        sum = (sum * 31 + *value as u64) % MODULUS;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn add_values_avx2(sum: u64, values: &[f32], powers: &[u32; LANES]) -> u64 {
    add_values(sum, values, powers)
}

fn checksum(pieces: &[Piece], start: u64) -> u64 {
    let power = |i: usize| (0..i).fold(1, |power, _| power * 31 % MODULUS) as u32;
    let powers = from_fn(|i| power(LANES - 1 - i));
    let mut sum = start;
    for piece in pieces {
        for byte in piece.name.bytes() {
            sum = (sum * 31 + byte as u64) % MODULUS;
        }
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU has AVX2.
            sum = unsafe { add_values_avx2(sum, &piece.values, &powers) };
            continue;
        }
        sum = add_values(sum, &piece.values, &powers);
    }
    sum
}

fn main() {
    let args: Vec<usize> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let (models, layers, width) = (args[0], args[1], args[2]);
    let mut rng = Rng { state: 322 };
    let (mut names, mut dropped, mut unknown, mut same) = (0, 0, 0, 0);
    let mut sum = 0;
    for i in 0..models {
        let heads = width / 16;
        let shared_heads = (heads >> (i % 3)).max(1);
        let rules = make_rules(width, heads, shared_heads);
        let joined = width + 2 * shared_heads * (width / heads);
        let model = make_model(layers, width, joined, &mut rng);
        let (mut pieces, without_parts, without_rule) = split_all(&model, &rules);
        names += model.len() + pieces.len();
        dropped += without_parts;
        unknown += without_rule;
        same += count_same(&model, &pieces);
        pieces.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        sum = checksum(&pieces, sum);
    }
    println!(
        "tensor_rename models={models} names={names} dropped={dropped} unknown={unknown} same={same} checksum={sum}"
    );
}
