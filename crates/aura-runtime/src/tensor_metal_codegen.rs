//! The Metal kernels of a [`Plan`].
//!
//! Elementwise steps, reductions and the kernels of a paged cache are the
//! text `tensor_codegen.rs` writes for CUDA too. The kernels here are the
//! ones a library or other instructions compute there: products of dense
//! and packed matrices, and the pick of a token.
//!
//! A product of a few rows by a matrix is limited by how fast the GPU
//! reads the matrix, so each thread reads whole runs of it. A product of
//! many rows is limited by arithmetic, so it uses the 8 by 8 matrix
//! instructions of the GPU over tiles that the threads of a group share.
//! A packed matrix is never written out as floats: its tiles are decoded
//! as they are read.
//!
//! The layers of a model give the same kernels over and over. Each kernel
//! is cut out with the functions it calls and its names are replaced by
//! numbers in order, so equal kernels are equal texts, and one text is
//! compiled once however many layers and plans use it.
//!
//! Nothing here calls Metal. `tensor_metal_run.rs` does.

use super::super::tensor_quant::{Layout, PackedKind, PackedOp};
use super::super::{Narrow, Operation, Plan, Slot};
use super::{
    c_type, checked_byte_len, checked_mul, kind_bytes, len, Action, Generator, Kind, Program,
    Target, BLOCK_THREADS,
};
use crate::diag::{Diagnostic, Result};
use std::collections::HashMap;
use std::fmt::Write;

/// The most buffers of one kernel. Metal has 31 places for them.
pub(crate) const MOST_POINTERS: usize = 31;

/// The most rows of scores one group of threads counts without its
/// 32-bit sums of 14-bit parts running over.
const MOST_SCORES: usize = 1 << 18;

/// The most products of one kernel whose places follow no rule.
const MOST_PLACES: usize = 1 << 14;

/// What the kernels are written in. A 16-bit element is its bits, so a
/// kernel stores exactly the rounding the CPU device gives. The functions
/// are the precise ones by name: without it Metal takes its fast ones even
/// with safe math, whose `tanh` of a large number is a NaN. The rounding to
/// `bfloat` is Metal's own because the compiler drops a shift from one done
/// on integers.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const DIALECT: &str = r#"#include <metal_stdlib>
using namespace metal;
#define AURA_INLINE static inline __attribute__((always_inline))
#define AURA_KERNEL kernel
#define AURA_MEMORY device
#define AURA_LOCAL threadgroup
#define AURA_SHARED threadgroup
#define AURA_PLACE , uint3 blockIdx [[threadgroup_position_in_grid]], \
    uint aura_lane [[thread_index_in_simdgroup]], uint aura_warp [[simdgroup_index_in_threadgroup]]
#define AURA_UNROLL _Pragma("clang loop unroll(full)")
#define expf precise::exp
#define logf precise::log
#define sinf precise::sin
#define cosf precise::cos
#define tanhf precise::tanh
#define sqrtf precise::sqrt
#define fabsf fabs
#define powf precise::pow
#define fmaf fma
#define fmaxf fmax
#define log1pf aura_log1p
#define erff aura_erf
#define AURA_ELEMENT(NAME, STORE, LOAD) struct NAME { \
    ushort bits; \
    NAME() thread = default; \
    NAME() device = default; \
    NAME() threadgroup = default; \
    NAME(float value) thread : bits(STORE) {} \
    NAME(float value) device : bits(STORE) {} \
    operator float() const thread { return LOAD; } \
    operator float() const device { return LOAD; } \
    operator float() const threadgroup { return LOAD; } \
};
AURA_ELEMENT(aura_h, as_type<ushort>(half(value)), float(as_type<half>(bits)))
AURA_ELEMENT(aura_b, as_type<ushort>(bfloat(value)), float(as_type<bfloat>(bits)))
"#;

/// The functions the kernels call.
pub(crate) const HELPERS: &str = include_str!("tensor_metal_helpers.metal");

/// The text the kernels of a library start with.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn prologue() -> String {
    format!("{DIALECT}{HELPERS}")
}

/// One kernel with the functions it calls.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Kernel {
    /// A name made from the text, so kernels with one name are the same.
    pub(crate) name: String,
    pub(crate) source: String,
}

/// A plan as Metal kernels and the actions that run them. The actions are
/// kernels and aliases only, and `program.source` is empty.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MetalProgram {
    pub(crate) program: Program,
    pub(crate) kernels: Vec<Kernel>,
}

fn unsupported(what: &str) -> Diagnostic {
    Diagnostic::coded(
        "AU4007",
        format!("the metal device has no kernel for {what}"),
    )
}

fn place(value: usize) -> Result<u32> {
    u32::try_from(value).map_err(|_| unsupported("a place past 32 bits"))
}

/// A setting that a run on a new GPU can change to find the best value.
fn setting(name: &str, text: Option<&str>, allowed: &[usize], default: usize) -> usize {
    debug_assert!(allowed.contains(&default), "{name}");
    text.and_then(|text| text.parse().ok())
        .filter(|value| allowed.contains(value))
        .unwrap_or(default)
}

macro_rules! tuned {
    ($(#[$doc:meta])* $function:ident, $name:literal, $allowed:expr, $default:expr) => {
        $(#[$doc])*
        fn $function() -> usize {
            static VALUE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
            *VALUE.get_or_init(|| {
                setting($name, std::env::var($name).ok().as_deref(), $allowed, $default)
            })
        }
    };
}

tuned!(
    /// The most rows a product reads the matrix for in whole lines. A
    /// product of more rows is made in tiles.
    few_rows, "AURA_TENSOR_METAL_FEW", &[0, 1, 2, 3, 4, 5, 6, 7, 8], 3
);
tuned!(
    /// The lines of a dense matrix one group of 32 threads reads.
    dense_lines, "AURA_TENSOR_METAL_DENSE_LINES", &[1, 2, 4, 8], 4
);
tuned!(
    /// The lines of a packed matrix one group of 32 threads reads.
    packed_lines, "AURA_TENSOR_METAL_PACKED_LINES", &[1, 2, 4, 8], 4
);

/// The rows and columns of the tile a group of threads makes, for a
/// product of `rows` rows.
fn tile(rows: usize) -> (usize, usize) {
    match rows {
        0..=8 => (8, 128),
        9..=16 => (16, 128),
        _ => (32, 64),
    }
}

/// How a matrix operand lies in memory: element `k` of line `i` is at
/// `i * line + k * step`.
#[derive(Clone, Copy)]
struct Lines {
    line: usize,
    step: usize,
}

/// One matrix product as this device makes it: `rows` lines of the left
/// matrix by `columns` lines of the right one, both `inner` long.
struct Product<'a> {
    name: String,
    output: usize,
    bytes: usize,
    inputs: [usize; 2],
    /// The C types of the elements of the result and the left operand.
    types: [&'static str; 2],
    rows: usize,
    columns: usize,
    inner: usize,
    /// The elements from one row of the result to the next.
    out_step: usize,
    left: Lines,
    right: Right<'a>,
    /// The first element of each product in the left operand, in the
    /// right one, and in the result.
    starts: [Vec<usize>; 3],
}

enum Right<'a> {
    Dense(Lines, &'static str),
    Packed(&'a Layout),
}

/// The C type of the packed matrix of `layout`.
fn packed_type(layout: &Layout) -> Result<String> {
    place(layout.words())?;
    let [_, high, scales, steps] = layout.starts();
    Ok(format!(
        "aura_coded<{}, {}, {}, {high}, {scales}, {steps}>",
        layout.format as i64, layout.rows, layout.inner
    ))
}

/// The C expression for entry `product` of `starts`, and the table it
/// reads when the entries follow no rule.
fn start_expression(name: &str, starts: &[usize]) -> Result<(String, String)> {
    for &start in starts {
        place(start)?;
    }
    let step = starts
        .get(1)
        .map_or(0, |second| second.wrapping_sub(starts[0]));
    let even = starts
        .windows(2)
        .all(|pair| pair[1].wrapping_sub(pair[0]) == step && pair[1] >= pair[0]);
    if even {
        return Ok((
            String::new(),
            match (starts[0], step) {
                (0, 0) => "0".to_string(),
                (first, 0) => first.to_string(),
                (0, step) => format!("product * {step}"),
                (first, step) => format!("({first} + product * {step})"),
            },
        ));
    }
    if starts.len() > MOST_PLACES {
        return Err(unsupported("so many products at uneven places"));
    }
    let entries: Vec<String> = starts.iter().map(usize::to_string).collect();
    Ok((
        format!(
            "constant uint {name}[{}] = {{{}}};\n",
            starts.len(),
            entries.join(", ")
        ),
        format!("{name}[product]"),
    ))
}

impl Generator<'_> {
    /// The kernels of an operation whose CUDA kernel is not shared.
    pub(super) fn metal_kernels(
        &mut self,
        slot: usize,
        operation: &Operation,
        inputs: &[usize],
    ) -> Result<()> {
        match operation {
            Operation::Packed(op) => self.metal_packed(slot, op, inputs),
            Operation::Sample => self.metal_sample(slot, inputs),
            Operation::Paged(paged) => self.paged(slot, *paged, inputs),
            _ => unreachable!("the other operations share their kernels with CUDA"),
        }
    }

    /// Turns the matrix products among the actions into kernels.
    pub(super) fn metal_products(&mut self) -> Result<()> {
        for index in 0..self.actions.len() {
            let Action::Matmul {
                left,
                right,
                output,
                bytes,
                double,
                narrow,
                rows,
                inner,
                columns,
                pairs,
                swapped,
                spread,
                wide,
            } = &self.actions[index]
            else {
                continue;
            };
            if *double {
                return Err(unsupported("float64"));
            }
            let ty = match narrow {
                Some(Narrow::Half) => c_type(Kind::Float16),
                Some(Narrow::Brain) => c_type(Kind::Bfloat16),
                None => c_type(Kind::Float32),
            };
            let left_step = wide.0.unwrap_or(if swapped.0 { *rows } else { *inner });
            let right_step = wide.1.unwrap_or(if swapped.1 { *inner } else { *columns });
            let lines = |along: bool, step: usize| {
                if along {
                    Lines {
                        line: step,
                        step: 1,
                    }
                } else {
                    Lines { line: 1, step }
                }
            };
            let (out_step, out_starts) = match spread {
                Some((step, starts)) => (*step, starts.clone()),
                None => {
                    let each = checked_mul(*rows, *columns, "matmul result size")?;
                    (*columns, (0..pairs.len()).map(|at| at * each).collect())
                }
            };
            let product = Product {
                name: format!("m{output}"),
                output: *output,
                bytes: *bytes,
                inputs: [*left, *right],
                types: [ty, ty],
                rows: *rows,
                columns: *columns,
                inner: *inner,
                out_step,
                left: lines(!swapped.0, left_step),
                right: Right::Dense(lines(swapped.1, right_step), ty),
                starts: [
                    pairs.iter().map(|pair| pair.0).collect(),
                    pairs.iter().map(|pair| pair.1).collect(),
                    out_starts,
                ],
            };
            self.actions[index] = self.metal_product(&product)?;
        }
        Ok(())
    }

    /// The kernel of `product` and the action that launches it.
    fn metal_product(&mut self, product: &Product) -> Result<Action> {
        let Product {
            name,
            rows,
            columns,
            inner,
            out_step,
            left,
            ..
        } = product;
        let [out_type, left_type] = product.types;
        let (rows, columns, inner, out_step) = (*rows, *columns, *inner, *out_step);
        let count = product.starts[0].len();
        // Every place inside one matrix fits 32 bits.
        let reach = |lines: usize, layout: &Lines| -> Result<u32> {
            place(checked_mul(lines, layout.line, "matmul place")?)?;
            place(checked_mul(inner, layout.step, "matmul place")?)?;
            place(lines * layout.line + inner * layout.step)
        };
        reach(rows, left)?;
        place(checked_mul(rows, out_step, "matmul place")?)?;
        let right_type = match &product.right {
            Right::Dense(lines, ty) => {
                reach(columns, lines)?;
                ty
            }
            Right::Packed(_) => "int",
        };
        let mut tables = String::new();
        let mut starts = Vec::with_capacity(3);
        for (place, letter) in ["a", "b", "c"].into_iter().enumerate() {
            let (table, start) =
                start_expression(&format!("{name}{letter}"), &product.starts[place])?;
            tables.push_str(&table);
            starts.push(start);
        }
        let quarter = |value: usize| value.is_multiple_of(4);
        let in_lines = rows <= few_rows()
            && left.step == 1
            && quarter(left.line)
            && product.starts[0].iter().all(|&start| quarter(start))
            && match &product.right {
                Right::Dense(lines, _) => {
                    lines.step == 1
                        && quarter(lines.line)
                        && inner.is_multiple_of(8)
                        && product.starts[1].iter().all(|&start| quarter(start))
                }
                Right::Packed(_) => true,
            };
        let head = format!(
            "{tables}AURA_KERNEL void {name}(AURA_MEMORY {out_type}* out, const AURA_MEMORY {left_type}* a, \
             const AURA_MEMORY {right_type}* b AURA_PLACE) {{\n"
        );
        let (body, groups) = if in_lines {
            let (each, sums) = match &product.right {
                Right::Dense(lines, _) => (
                    dense_lines(),
                    format!(
                        "aura_lines<{columns}, {rows}, {inner}, {}, {}, R, {rows}>(a + {}, b + {}, row, 0, aura_lane, sums);",
                        left.line, lines.line, starts[0], starts[1]
                    ),
                ),
                Right::Packed(layout) => (
                    packed_lines(),
                    format!(
                        "aura_coded_lines<{}, {columns}, {rows}, {inner}, R, {rows}>(a, (const device uint*)b, row, 0, aura_lane, sums);",
                        packed_type(layout)?
                    ),
                ),
            };
            let per_product = columns.div_ceil(each);
            let items = checked_mul(per_product, count, "matmul groups")?;
            place(items)?;
            (
                format!(
                    "    const uint item = blockIdx.x * 8 + aura_warp;\n    \
                     if (item >= {items}) return;\n    \
                     const uint product = item / {per_product}, row = item % {per_product} * {each};\n    \
                     float sums[{each} * {rows}];\n    \
                     {sums}\n    \
                     aura_write_lines<{columns}, {rows}, {out_step}, {each}, {rows}>(out + {start}, row, 0, aura_lane, sums);\n}}\n",
                    sums = sums.replace(", R, ", &format!(", {each}, ")),
                    start = starts[2],
                ),
                items.div_ceil(BLOCK_THREADS / 32),
            )
        } else {
            let (tall, across) = tile(rows);
            let right = match &product.right {
                Right::Dense(lines, ty) => {
                    format!(
                        "aura_plain<{ty}, {columns}, {inner}, {}, {}>",
                        lines.line, lines.step
                    )
                }
                Right::Packed(layout) => packed_type(layout)?,
            };
            let down = rows.div_ceil(tall);
            let along = columns.div_ceil(across);
            let per_product = checked_mul(down, along, "matmul groups")?;
            let groups = checked_mul(per_product, count, "matmul groups")?;
            place(groups)?;
            (
                format!(
                    "    AURA_SHARED float at[{tall} * 32];\n    \
                     AURA_SHARED float bt[32 * {across}];\n    \
                     AURA_SHARED float ct[{tall} * {across}];\n    \
                     const uint product = blockIdx.x / {per_product}, tile = blockIdx.x % {per_product};\n    \
                     aura_tiles<aura_plain<{left_type}, {rows}, {inner}, {}, {}>, {right}, {rows}, {columns}, {inner}, {out_step}, {tall}, {across}>(\n        \
                     out + {}, a + {}, b + {}, tile / {along} * {tall}, tile % {along} * {across}, aura_lane, aura_warp, at, bt, ct);\n}}\n",
                    left.line, left.step, starts[2], starts[0], starts[1],
                ),
                groups,
            )
        };
        self.source.push_str(&head);
        self.source.push_str(&body);
        Ok(Action::Kernel {
            name: name.clone(),
            output: product.output,
            bytes: product.bytes,
            threads: checked_mul(groups, BLOCK_THREADS, "matmul threads")?,
            inputs: product.inputs.to_vec(),
            clear: false,
            more: Vec::new(),
            onto: None,
        })
    }

    /// The kernel of an operation on a packed matrix.
    fn metal_packed(&mut self, slot: usize, op: &PackedOp, inputs: &[usize]) -> Result<()> {
        let Layout { rows, inner, .. } = op.layout;
        let kind = self.dtype(slot);
        let ty = c_type(kind);
        let count = len(self.shape(inputs[0]))?;
        let bytes = checked_byte_len(len(self.shape(slot))?, kind_bytes(kind), "buffer size")?;
        let from = c_type(self.dtype(inputs[0]));
        if op.kind == PackedKind::Product {
            let action = self.metal_product(&Product {
                name: format!("k{slot}"),
                output: slot,
                bytes,
                inputs: [inputs[0], inputs[1]],
                types: [ty, from],
                rows: count / inner,
                columns: rows,
                inner,
                out_step: rows,
                left: Lines {
                    line: inner,
                    step: 1,
                },
                right: Right::Packed(&op.layout),
                starts: [vec![0], vec![0], vec![0]],
            })?;
            self.actions.push(action);
            return Ok(());
        }
        // One thread writes eight elements.
        let packed = packed_type(&op.layout)?;
        let pieces = inner / 8;
        let lines = if op.kind == PackedKind::Rows {
            count
        } else {
            rows
        };
        let threads = checked_mul(lines, pieces, "packed matrix threads")?;
        place(threads)?;
        place(checked_mul(threads, 8, "packed matrix elements")?)?;
        let (parameter, row) = if op.kind == PackedKind::Rows {
            (
                format!(", const AURA_MEMORY {from}* picks"),
                format!("(long long)picks[j / {pieces}]"),
            )
        } else {
            (String::new(), format!("j / {pieces}"))
        };
        // An index outside the matrix gives zeros. The CPU device reports
        // it.
        writeln!(
            self.source,
            "AURA_KERNEL void k{slot}(AURA_MEMORY {ty}* out{parameter}, const AURA_MEMORY int* w AURA_PLACE) {{\n    \
             const uint j = blockIdx.x * {BLOCK_THREADS} + aura_warp * 32 + aura_lane;\n    \
             if (j >= {threads}) return;\n    \
             const long long row = {row};\n    \
             if (row < 0 || row >= {rows}LL) {{\n        \
             for (int i = 0; i < 8; i++) out[8 * j + i] = ({ty})0.0f;\n        \
             return;\n    \
             }}\n    \
             aura_unpacked<{packed}>(out + 8 * j, (const device uint*)w, (uint)row, j % {pieces}, {inner});\n}}"
        )
        .expect("writing to a string cannot fail");
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes,
            threads,
            inputs: inputs.to_vec(),
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }

    /// The kernel that picks a token for each row of scores, by the steps
    /// of [`Generator::sample`]. The odds are added in three parts, since
    /// the GPU adds only words of 32 bits between threads.
    fn metal_sample(&mut self, slot: usize, inputs: &[usize]) -> Result<()> {
        let &[scores, floats, integers] = inputs else {
            unreachable!("a pick has three operands")
        };
        let leaves = self.emit_operands(slot, inputs)?;
        let (parameters, arguments) = self.signature(&leaves);
        let &[rows, width] = self.shape(scores) else {
            unreachable!("scores have two axes")
        };
        if width > MOST_SCORES {
            return Err(unsupported("so wide a row of scores"));
        }
        let score = self.element(slot, scores, &format!("(row * {width}LL + i)"), &arguments);
        writeln!(
            self.source,
            "AURA_INLINE float s{slot}(long long row, int i{parameters}) {{ return (float){score}; }}\n\
             AURA_KERNEL void k{slot}(AURA_MEMORY long long* out{parameters} AURA_PLACE) {{\n    \
             AURA_SHARED float heights[256];\n    \
             AURA_SHARED int tokens[256];\n    \
             AURA_SHARED atomic_uint counts[1024];\n    \
             AURA_SHARED atomic_uint parts[3072];\n    \
             AURA_SHARED unsigned long long odds[1024];\n    \
             AURA_SHARED aura_pick pick;\n    \
             AURA_LANE\n    \
             const long long row = blockIdx.x;\n    \
             if (row >= {rows}LL) return;\n    \
             const int width = {width};\n    \
             const float temperature = p{floats}[row * 2], top_p = p{floats}[row * 2 + 1];\n    \
             const long long top_k = p{integers}[row * 3];\n    \
             const long long seed = p{integers}[row * 3 + 1], place = p{integers}[row * 3 + 2];\n    \
             int token = -1;\n    \
             float most = 0.0f;\n    \
             for (int i = t; i < width; i += 256) {{\n        \
             const float x = {at};\n        \
             if (x == x && (token < 0 || x > most)) {{ most = x; token = i; }}\n    \
             }}\n    \
             heights[t] = most;\n    \
             tokens[t] = token;\n    \
             AURA_WAIT\n    \
             if (t == 0) aura_best(&pick, heights, tokens);\n    \
             AURA_WAIT\n    \
             const float best = pick.height;\n    \
             if (!(temperature > 0.0f) || !(best - best == 0.0f)) {{\n        \
             if (t == 0) out[row] = pick.token;\n        \
             return;\n    \
             }}\n    \
             const bool by_count = top_k > 0 && top_k < width, by_odds = top_p < 1.0f;\n    \
             if (by_count || by_odds) {{\n        \
             aura_clear(counts, parts, t);\n        \
             AURA_WAIT\n        \
             for (int i = t; i < width; i += 256) {{\n            \
             const float x = {at};\n            \
             aura_count(counts, parts, aura_far(best, x, temperature) >> 10, aura_odds(best, x, temperature));\n        \
             }}\n        \
             AURA_WAIT\n        \
             for (int b = t; b < 1024; b += 256) odds[b] = aura_counted(parts, b);\n        \
             AURA_WAIT\n        \
             if (by_count) {{\n            \
             if (t == 0) aura_by_count(&pick, counts, (unsigned long long)top_k);\n            \
             AURA_WAIT\n            \
             aura_clear(counts, parts, t);\n            \
             AURA_WAIT\n            \
             for (int i = t; i < width; i += 256) {{\n                \
             const float x = {at};\n                \
             const int far = aura_far(best, x, temperature);\n                \
             if (far >> 10 == pick.step) aura_count(counts, parts, far & 1023, aura_odds(best, x, temperature));\n            \
             }}\n            \
             AURA_WAIT\n            \
             if (t == 0) aura_cut_count(&pick, counts, parts, odds, (unsigned long long)top_k);\n            \
             AURA_WAIT\n        \
             }}\n        \
             if (by_odds) {{\n            \
             if (t == 0) aura_by_odds(&pick, odds, fmaxf(top_p, 0.0f));\n            \
             AURA_WAIT\n            \
             aura_clear(counts, parts, t);\n            \
             AURA_WAIT\n            \
             for (int i = t; i < width; i += 256) {{\n                \
             const float x = {at};\n                \
             const int far = aura_far(best, x, temperature);\n                \
             if (far >> 10 == pick.step && far <= pick.cut) aura_count(counts, parts, far & 1023, aura_odds(best, x, temperature));\n            \
             }}\n            \
             AURA_WAIT\n            \
             if (t == 0) aura_cut_odds(&pick, parts);\n            \
             AURA_WAIT\n        \
             }}\n    \
             }}\n    \
             const int cut = pick.cut;\n    \
             const long long mixed = (long long)aura_bits(seed, (unsigned long long)place);\n    \
             token = -1;\n    \
             most = 0.0f;\n    \
             for (int i = t; i < width; i += 256) {{\n        \
             const float x = {at};\n        \
             if (aura_far(best, x, temperature) > cut) continue;\n        \
             const float part = aura_part(aura_bits(mixed, (unsigned long long)i) >> 11);\n        \
             const float height = (x - best) / temperature - logf(-aura_log1p(-part));\n        \
             if (height == height && (token < 0 || height > most)) {{ most = height; token = i; }}\n    \
             }}\n    \
             AURA_WAIT\n    \
             heights[t] = most;\n    \
             tokens[t] = token;\n    \
             AURA_WAIT\n    \
             if (t == 0) {{\n        \
             aura_best(&pick, heights, tokens);\n        \
             out[row] = pick.token;\n    \
             }}\n}}",
            at = format!("s{slot}(row, i{arguments})"),
        )
        .expect("writing to a string cannot fail");
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes: checked_byte_len(rows, 8, "buffer size")?,
            threads: checked_mul(rows, BLOCK_THREADS, "sampling threads")?,
            inputs: leaves,
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }
}

/// The parts of `text`: identifiers, numbers, and what is between them.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut at = 0;
    std::iter::from_fn(move || {
        if at == bytes.len() {
            return None;
        }
        let start = at;
        let inside = word(bytes[at]);
        while at < bytes.len() && word(bytes[at]) == inside {
            at += 1;
        }
        Some(&text[start..at])
    })
}

/// Whether the generators made `name` from the number of a slot.
fn numbered(name: &str) -> bool {
    let bytes = name.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    (bytes[0].is_ascii_alphabetic() && digit(1)) || (name.starts_with("out") && digit(3))
}

/// Metal has no `long long`: its `long` has 64 bits.
fn metal_words(source: &str) -> String {
    let source = source
        .replace("unsigned long long", "ulong")
        .replace("long long", "long");
    tokens(&source)
        .map(|token| {
            let number = token.starts_with(|first: char| first.is_ascii_digit());
            match token.strip_suffix("LL").filter(|_| number) {
                Some(digits) => format!("{digits}L"),
                None => token.to_string(),
            }
        })
        .collect()
}

/// The name a top-level piece of the source defines.
fn defined(piece: &str) -> &str {
    let end = piece.find(['(', '[']).unwrap_or(piece.len());
    piece[..end].rsplit([' ', '*']).next().unwrap_or_default()
}

/// Cuts `source` into kernels, each with the functions and tables it
/// uses, and gives each kernel's own name the name its text has.
fn cut(source: &str) -> (Vec<Kernel>, HashMap<String, String>) {
    let source = metal_words(source);
    let mut pieces: Vec<String> = Vec::new();
    for line in source.lines() {
        let starts = ["AURA_INLINE", "AURA_KERNEL", "constant "]
            .iter()
            .any(|word| line.starts_with(word));
        if starts {
            pieces.push(String::new());
        }
        let piece = pieces
            .last_mut()
            .expect("the source starts with a function");
        piece.push_str(line);
        piece.push('\n');
    }
    let places: HashMap<&str, usize> = pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| (defined(piece), index))
        .collect();
    let mut kernels: Vec<Kernel> = Vec::new();
    let mut names = HashMap::new();
    for (index, piece) in pieces.iter().enumerate() {
        if !piece.starts_with("AURA_KERNEL") {
            continue;
        }
        let mut used = vec![index];
        let mut waiting = vec![index];
        while let Some(at) = waiting.pop() {
            for token in tokens(&pieces[at]) {
                if let Some(&callee) = places.get(token) {
                    if !used.contains(&callee) {
                        used.push(callee);
                        waiting.push(callee);
                    }
                }
            }
        }
        used.sort_unstable();
        let mut renamed: HashMap<&str, String> = HashMap::new();
        renamed.insert(defined(piece), "$".to_string());
        let mut text = String::new();
        for &at in &used {
            for token in tokens(&pieces[at]) {
                if !numbered(token) {
                    text.push_str(token);
                    continue;
                }
                let next = renamed.len();
                let name = renamed.entry(token).or_insert_with(|| {
                    if places.contains_key(token) {
                        format!("$_x{next}")
                    } else {
                        format!("x{next}")
                    }
                });
                text.push_str(name);
            }
        }
        // Two different texts with one hash would be one kernel, so the
        // hash is a long one.
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(text.as_bytes());
        let mut name = String::from("aura_");
        for byte in &digest[..12] {
            write!(name, "{byte:02x}").expect("writing to a string cannot fail");
        }
        names.insert(defined(piece).to_string(), name.clone());
        if !kernels.iter().any(|kernel| kernel.name == name) {
            kernels.push(Kernel {
                source: text.replace('$', &name),
                name,
            });
        }
    }
    (kernels, names)
}

/// Puts the actions of `program` in an order where the ones that wait for
/// the same number of others are beside each other, so the GPU runs them
/// at once.
fn in_waves(program: &mut Program) {
    let mut wave_of_buffer = vec![0_usize; program.buffers];
    let mut readers = vec![0_usize; program.buffers];
    let mut waves = Vec::with_capacity(program.actions.len());
    for action in &program.actions {
        let mut wave = action
            .reads()
            .iter()
            .map(|&buffer| wave_of_buffer[buffer])
            .max()
            .unwrap_or(0);
        if let Action::Kernel {
            onto: Some(onto), ..
        } = action
        {
            // The kernel may write over the memory the others read.
            wave = wave.max(readers[onto.buffer]);
        }
        let (outputs, after) = match action {
            Action::Kernel { output, more, .. } => (
                std::iter::once(*output)
                    .chain(more.iter().map(|(other, _)| *other))
                    .collect(),
                wave + 1,
            ),
            Action::Matmul { output, .. } => (vec![*output], wave + 1),
            // A name for memory that exists waits for nothing more.
            Action::Alias { output, .. } => (vec![*output], wave),
        };
        for output in outputs {
            wave_of_buffer[output] = after;
        }
        for buffer in action.reads() {
            readers[buffer] = readers[buffer].max(wave + 1);
        }
        waves.push(wave);
    }
    let mut order: Vec<usize> = (0..program.actions.len()).collect();
    order.sort_by_key(|&index| {
        let alias = matches!(program.actions[index], Action::Alias { .. });
        (waves[index], !alias, index)
    });
    let mut actions: Vec<Option<Action>> = std::mem::take(&mut program.actions)
        .into_iter()
        .map(Some)
        .collect();
    program.actions = order
        .into_iter()
        .map(|index| actions[index].take().expect("each action runs once"))
        .collect();
}

/// The Metal kernels for `plan` and the actions that run them. An error
/// means the device cannot run the plan and the CPU kernels do.
pub(crate) fn generate(plan: &Plan) -> Result<MetalProgram> {
    let float64 = |slot: &Slot| match slot {
        Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. } => {
            super::dtype_of(*dtype) == Kind::Float64
        }
    };
    if plan.slots.iter().any(float64) {
        return Err(unsupported("float64"));
    }
    let mut program = Generator::new(plan, Target::Metal)?.generate()?;
    let (kernels, names) = cut(&std::mem::take(&mut program.source));
    for action in &mut program.actions {
        if let Action::Kernel {
            name, inputs, more, ..
        } = action
        {
            if 1 + inputs.len() + more.len() > MOST_POINTERS {
                return Err(unsupported("so many operands"));
            }
            *name = names[name].clone();
        }
    }
    in_waves(&mut program);
    Ok(MetalProgram { program, kernels })
}
