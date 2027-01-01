//! Converts the weights of a language model from the layout of one library to that of another,
//! and back.
//!
//! Rules give the name of each tensor in both layouts. One layout stores the queries, keys
//! and values of a layer in one matrix, so that matrix is split and joined again. The two
//! layouts also order the rows of queries and keys differently.
use std::collections::BTreeMap;

struct Rng {
    state: i64,
}

impl Rng {
    fn next(&mut self) -> i64 {
        self.state = self.state * 48271 % 2147483647;
        self.state
    }
}

#[derive(PartialEq)]
struct Tensor {
    rows: usize,
    columns: usize,
    values: Vec<f32>,
}

type Model = BTreeMap<String, Tensor>;

/// One part of a joined tensor. The rows of each head are ordered anew unless `heads` is 0.
struct Part {
    name: String,
    rows: usize,
    heads: usize,
}

/// In names, {n} stands for the number of the layer. Without parts, the tensor is dropped.
struct Rule {
    whole: String,
    parts: Vec<Part>,
}

struct Shape {
    layers: usize,
    width: usize,
    heads: usize,
    /// Keys and values have fewer heads than queries.
    shared_heads: usize,
}

const VOCABULARY: usize = 500;

impl Shape {
    fn head_rows(&self) -> usize {
        self.width / self.heads
    }

    fn hidden(&self) -> usize {
        self.width * 3
    }
}

fn rule(whole: &str, parts: &[(&str, usize, usize)]) -> Rule {
    let part = |&(name, rows, heads): &(&str, usize, usize)| Part {
        name: name.to_string(),
        rows,
        heads,
    };
    Rule {
        whole: whole.to_string(),
        parts: parts.iter().map(part).collect(),
    }
}

fn make_rules(shape: &Shape) -> Vec<Rule> {
    let width = shape.width;
    let hidden = shape.hidden();
    let shared = shape.shared_heads * shape.head_rows();
    vec![
        rule(
            "model.embed_tokens.weight",
            &[("tok_embeddings.weight", VOCABULARY, 0)],
        ),
        rule("model.norm.weight", &[("norm.weight", 1, 0)]),
        rule("lm_head.weight", &[("output.weight", VOCABULARY, 0)]),
        rule(
            "model.layers.{n}.self_attn.qkv_proj.weight",
            &[
                ("layers.{n}.attention.wq.weight", width, shape.heads),
                ("layers.{n}.attention.wk.weight", shared, shape.shared_heads),
                ("layers.{n}.attention.wv.weight", shared, 0),
            ],
        ),
        rule(
            "model.layers.{n}.self_attn.o_proj.weight",
            &[("layers.{n}.attention.wo.weight", width, 0)],
        ),
        rule(
            "model.layers.{n}.mlp.gate_up_proj.weight",
            &[
                ("layers.{n}.feed_forward.w1.weight", hidden, 0),
                ("layers.{n}.feed_forward.w3.weight", hidden, 0),
            ],
        ),
        rule(
            "model.layers.{n}.mlp.down_proj.weight",
            &[("layers.{n}.feed_forward.w2.weight", width, 0)],
        ),
        rule(
            "model.layers.{n}.input_layernorm.weight",
            &[("layers.{n}.attention_norm.weight", 1, 0)],
        ),
        rule(
            "model.layers.{n}.post_attention_layernorm.weight",
            &[("layers.{n}.ffn_norm.weight", 1, 0)],
        ),
        rule("model.layers.{n}.self_attn.rotary_emb.inv_freq", &[]),
    ]
}

/// Returns the number that stands for {n}, or nothing when the name does not fit. A pattern
/// without {n} gives an empty text.
fn match_name(pattern: &str, name: &str) -> Option<String> {
    let wanted: Vec<&str> = pattern.split('.').collect();
    let found: Vec<&str> = name.split('.').collect();
    if wanted.len() != found.len() {
        return None;
    }
    let mut number = String::new();
    for (wanted, found) in wanted.iter().zip(&found) {
        if *wanted == "{n}" {
            number = found.to_string();
        } else if wanted != found {
            return None;
        }
    }
    Some(number)
}

/// Copies `part.rows` rows from `first`. One layout keeps pairs of rows of a head side by
/// side, and the other keeps the first of each pair in the upper half.
fn copy_part(target: &mut Vec<f32>, tensor: &Tensor, first: usize, part: &Part, apart: bool) {
    let columns = tensor.columns;
    let mut copy_row = |row: usize| {
        target.extend_from_slice(&tensor.values[row * columns..(row + 1) * columns]);
    };
    if part.heads == 0 {
        for row in 0..part.rows {
            copy_row(first + row);
        }
        return;
    }
    let head_rows = part.rows / part.heads;
    let half = head_rows / 2;
    for head in 0..part.heads {
        let start = first + head * head_rows;
        for row in 0..head_rows {
            if apart {
                copy_row(start + row / 2 + row % 2 * half);
            } else {
                copy_row(start + row % half * 2 + row / half);
            }
        }
    }
}

#[derive(Default)]
struct Converted {
    tensors: Model,
    dropped: usize,
    unknown: usize,
}

/// Cuts a joined tensor into the parts of its rule. `number` is that of its layer.
fn split(result: &mut Converted, tensor: &Tensor, rule: &Rule, number: &str) {
    if rule.parts.is_empty() {
        result.dropped += 1;
    }
    let mut first = 0;
    for part in &rule.parts {
        let mut values = Vec::with_capacity(part.rows * tensor.columns);
        copy_part(&mut values, tensor, first, part, true);
        first += part.rows;
        result.tensors.insert(
            part.name.replace("{n}", number),
            Tensor {
                rows: part.rows,
                columns: tensor.columns,
                values,
            },
        );
    }
}

/// From joined tensors to parts.
fn split_all(model: &Model, rules: &[Rule]) -> Converted {
    let mut result = Converted::default();
    for (name, tensor) in model {
        let found = rules
            .iter()
            .find_map(|rule| Some((rule, match_name(&rule.whole, name)?)));
        if let Some((rule, number)) = found {
            split(&mut result, tensor, rule, &number);
        } else {
            result.unknown += 1;
        }
    }
    result
}

/// The rule for a part and the number of the layer.
fn find_part<'a>(name: &str, rules: &'a [Rule]) -> Option<(&'a Rule, String)> {
    rules.iter().find_map(|rule| {
        let number = rule.parts.iter().find_map(|p| match_name(&p.name, name))?;
        Some((rule, number))
    })
}

/// From parts to joined tensors. A tensor is joined when its first part comes up.
fn join_all(model: &Model, rules: &[Rule]) -> Converted {
    let mut result = Converted::default();
    for (name, tensor) in model {
        let Some((rule, number)) = find_part(name, rules) else {
            result.unknown += 1;
            continue;
        };
        let whole = rule.whole.replace("{n}", &number);
        if result.tensors.contains_key(&whole) {
            continue;
        }
        let mut rows = 0;
        let mut values = Vec::new();
        for part in &rule.parts {
            let Some(tensor) = model.get(&part.name.replace("{n}", &number)) else {
                result.unknown += 1;
                continue;
            };
            copy_part(&mut values, tensor, 0, part, false);
            rows += part.rows;
        }
        let columns = tensor.columns;
        result.tensors.insert(
            whole,
            Tensor {
                rows,
                columns,
                values,
            },
        );
    }
    result
}

fn random_tensor(rows: usize, columns: usize, rng: &mut Rng) -> Tensor {
    let mut values = Vec::with_capacity(rows * columns);
    for _ in 0..rows {
        let start = rng.next() % 100000;
        values.extend((0..columns as i64).map(|column| (start + column) as f32));
    }
    Tensor {
        rows,
        columns,
        values,
    }
}

fn make_model(shape: &Shape, rng: &mut Rng) -> Model {
    let (width, hidden) = (shape.width, shape.hidden());
    let joined = width + 2 * shape.shared_heads * shape.head_rows();
    let mut model = Model::new();
    let mut add = |name: String, rows, columns| {
        model.insert(name, random_tensor(rows, columns, rng));
    };
    add("model.embed_tokens.weight".to_string(), VOCABULARY, width);
    for layer in 0..shape.layers {
        for (name, rows, columns) in [
            ("self_attn.qkv_proj.weight", joined, width),
            ("self_attn.o_proj.weight", width, width),
            ("self_attn.rotary_emb.inv_freq", 1, 16),
            ("mlp.gate_up_proj.weight", 2 * hidden, width),
            ("mlp.down_proj.weight", width, hidden),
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

fn checksum(model: &Model, start: i64) -> i64 {
    let mut sum = start;
    for (name, tensor) in model {
        for byte in name.bytes() {
            sum = (sum * 31 + byte as i64) % 1000000007;
        }
        for value in &tensor.values {
            sum = (sum * 31 + *value as i64) % 1000000007;
        }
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
        let shape = Shape {
            layers,
            width,
            heads,
            shared_heads: (heads >> (i % 3)).max(1),
        };
        let rules = make_rules(&shape);
        let model = make_model(&shape, &mut rng);
        let other = split_all(&model, &rules);
        let back = join_all(&other.tensors, &rules);
        names += model.len() + other.tensors.len();
        dropped += other.dropped;
        unknown += other.unknown + back.unknown;
        same += back
            .tensors
            .iter()
            .filter(|(name, tensor)| model[*name] == **tensor)
            .count();
        sum = checksum(&other.tensors, sum);
    }
    println!(
        "tensor_rename models={models} names={names} dropped={dropped} unknown={unknown} same={same} checksum={sum}"
    );
}
