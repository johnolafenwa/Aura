//! The CUDA kernels of the operations on a paged cache.
//!
//! Attention over a cache is limited by how fast the GPU reads memory, so
//! its kernel reads each page once for all the query heads that share it,
//! and keeps many reads under way at once. A group of 32 threads, a warp,
//! takes one span of a token's pages for one cached head. Each thread
//! holds the same few elements of every vector, so one load of the warp
//! is one key or one value. The warp folds the pages into a running
//! softmax: the largest score so far, the sum of the weights relative to
//! it, and the weighted sum of the values. A second kernel joins the
//! spans of a token.

use super::tensor_codegen::{
    c_type, checked_byte_len, checked_mul, dtype_of, kind_bytes, len, Action, Generator, Kind,
    Onto, BLOCK_THREADS,
};
use super::tensor_paged::{Paged, SPAN_ENTRIES, TOKEN_ENTRIES};
use super::Slot;
use crate::diag::Result;
use std::fmt::Write;

/// The widest vectors the attention kernel takes: each thread holds a
/// share of them for every query head in registers.
pub(crate) const MAX_WIDTH: usize = 512;

/// The threads of a warp.
const LANES: usize = 32;

/// The warps of a block.
const WARPS: usize = BLOCK_THREADS / LANES;

/// What the attention kernel calls. On the CPU, where a test runs the
/// kernels, thread zero of a warp runs each part for every lane in turn,
/// and a variable that differs between lanes is an array of 32.
pub(crate) const PREAMBLE: &str = r#"#ifdef AURA_HOST_HARNESS
#define AURA_LANES(T, NAME, COUNT) T NAME[32][COUNT]
#define AURA_OWN(NAME) NAME[t]
#define AURA_SAME(NAME) NAME[0]
#define AURA_EACH for (int t = 0; t < 32; t++)
#define AURA_UNROLL
#define AURA_WARP if (threadIdx.x & 31) return; const int warp = threadIdx.x >> 5;
#define AURA_SUM(NAME, COUNT) for (int i = 0; i < COUNT; i++) { \
        float sum = 0.0f; \
        for (int t = 0; t < 32; t++) sum += NAME[t][i]; \
        for (int t = 0; t < 32; t++) NAME[t][i] = sum; \
    }
#else
#define AURA_LANES(T, NAME, COUNT) T NAME[COUNT]
#define AURA_OWN(NAME) NAME
#define AURA_SAME(NAME) NAME
#define AURA_EACH
#define AURA_UNROLL _Pragma("unroll")
#define AURA_WARP const int t = threadIdx.x & 31; const int warp = threadIdx.x >> 5;
#define AURA_SUM(NAME, COUNT) _Pragma("unroll") for (int i = 0; i < COUNT; i++) { \
        float sum = NAME[i]; \
        sum += __shfl_xor_sync(0xffffffffu, sum, 16); \
        sum += __shfl_xor_sync(0xffffffffu, sum, 8); \
        sum += __shfl_xor_sync(0xffffffffu, sum, 4); \
        sum += __shfl_xor_sync(0xffffffffu, sum, 2); \
        sum += __shfl_xor_sync(0xffffffffu, sum, 1); \
        NAME[i] = sum; \
    }
#endif
template <int N, class T> AURA_INLINE void aura_read(const T* from, float* to) {
    AURA_UNROLL for (int i = 0; i < N; i++) to[i] = (float)from[i];
}
"#;

/// One load reads what a thread needs of a vector of `bfloat16`.
pub(crate) const BRAIN_PREAMBLE: &str = r#"#ifndef AURA_HOST_HARNESS
AURA_INLINE void aura_pair(unsigned int bits, float* to) {
    aura_brain_word low, high;
    low.bits = bits << 16;
    high.bits = bits & 0xffff0000u;
    to[0] = low.value;
    to[1] = high.value;
}
template <> AURA_INLINE void aura_read<2, aura_b>(const aura_b* from, float* to) {
    aura_pair(*(const unsigned int*)from, to);
}
template <> AURA_INLINE void aura_read<4, aura_b>(const aura_b* from, float* to) {
    const uint2 bits = *(const uint2*)from;
    aura_pair(bits.x, to);
    aura_pair(bits.y, to + 2);
}
#endif
"#;

impl Generator<'_> {
    /// The kernels of the paged operation `slot`.
    pub(super) fn paged(&mut self, slot: usize, paged: Paged, inputs: &[usize]) -> Result<()> {
        match paged {
            Paged::Write(_) => self.write_pages(slot, paged, inputs),
            Paged::Attend(_) => self.attend_pages(slot, paged, inputs),
        }
    }

    /// One thread writes one element of one entry.
    fn write_pages(&mut self, slot: usize, paged: Paged, inputs: &[usize]) -> Result<()> {
        let &[cache, values, table] = inputs else {
            unreachable!("a write has three operands")
        };
        let leaves = self.emit_operands(slot, &[values, table])?;
        let (parameters, arguments) = self.signature(&leaves);
        let sizes = paged.table();
        let &[_, heads, page_tokens, width] = self.shape(slot) else {
            unreachable!("a cache has four axes")
        };
        let entry = checked_mul(heads, width, "cache entry size")?;
        let threads = checked_mul(sizes.tokens, entry, "cache write size")?;
        let kind = self.dtype(slot);
        let ty = c_type(kind);
        let value = self.element(slot, values, "j", &arguments);
        writeln!(
            self.source,
            "extern \"C\" __global__ void k{slot}({ty}* out{parameters}) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (j >= {threads}LL) return;\n    \
             const int* token = p{table} + (j / {entry}) * {TOKEN_ENTRIES};\n    \
             if (token[0] < 0) return;\n    \
             const long long page = p{table}[{pages} + (long long)token[0] * {row} + token[1] / {page_tokens}];\n    \
             const int head = (int)(j % {entry} / {width});\n    \
             out[((page * {heads} + head) * {page_tokens} + token[1] % {page_tokens}) * {width} + j % {width}] = {value};\n}}",
            pages = sizes.first_page(),
            row = sizes.pages_per_row,
        )
        .expect("writing to a string cannot fail");
        // The memory of the old cache is the new cache's when only this
        // step reads it. The device then checks that no tensor holds it.
        let taken = self.uses(cache) == 1
            && !self.plan.outputs.contains(&cache)
            && matches!(
                &self.plan.slots[cache],
                Slot::Leaf { .. }
                    | Slot::Step {
                        operation: super::Operation::Paged(_) | super::Operation::Expand(_),
                        ..
                    }
            );
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes: checked_byte_len(len(self.shape(slot))?, kind_bytes(kind), "buffer size")?,
            threads,
            inputs: leaves,
            clear: false,
            more: Vec::new(),
            onto: Some(Onto {
                buffer: cache,
                taken,
            }),
        });
        Ok(())
    }

    fn attend_pages(&mut self, slot: usize, paged: Paged, inputs: &[usize]) -> Result<()> {
        let &[query, keys, values, table] = inputs else {
            unreachable!("an attention has four operands")
        };
        let leaves = self.emit_operands(slot, &[query, keys, values, table])?;
        let (parameters, arguments) = self.signature(&leaves);
        let sizes = paged.table();
        let (&[tokens, heads, width], &[_, groups, page_tokens, _]) =
            (self.shape(slot), self.shape(keys))
        else {
            unreachable!("queries have three axes and a cache four")
        };
        let shared = heads / groups;
        // The elements of a vector one thread holds. A width that the
        // lanes do not divide leaves the last lanes with fewer.
        let each = width.div_ceil(LANES);
        let whole = width.is_multiple_of(LANES);
        let scale = 1.0 / (width as f32).sqrt();
        let (cache_type, record) = (c_type(self.dtype(keys)), width + 2);
        let element = self.element(
            slot,
            query,
            &format!("(((long long)token * {heads} + group * {shared} + r) * {width} + lane + c)"),
            &arguments,
        );
        // A read past the end of a vector is left out when the lanes do
        // not divide it.
        let read = |from: &str| {
            if whole {
                format!("aura_read<{each}, {cache_type}>({from}, held);")
            } else {
                format!(
                    "for (int c = 0; c < {each}; c++) held[c] = lane + c < {width} ? (float)({from})[c] : 0.0f;"
                )
            }
        };
        let (read_key, read_value) = (
            read(&format!("p{keys} + start + j * {width} + lane")),
            read(&format!("p{values} + start + j * {width} + lane")),
        );
        let inside = if whole {
            String::new()
        } else {
            format!("if (lane + c < {width}) ")
        };
        let blocks = checked_mul(sizes.spans.div_ceil(WARPS), groups, "attention blocks")?;
        writeln!(
            self.source,
            "extern \"C\" __global__ void k{slot}s(float* out{parameters}) {{\n    \
             AURA_WARP\n    \
             const int group = blockIdx.x % {groups};\n    \
             const int item = (blockIdx.x / {groups}) * {WARPS} + warp;\n    \
             if (item >= {spans}) return;\n    \
             const int* span = p{table} + {first_span} + item * {SPAN_ENTRIES};\n    \
             const int token = span[0], first = span[1], count = span[2];\n    \
             if (count <= 0) return;\n    \
             const int* pages = p{table} + {first_page} + (long long)p{table}[token * {TOKEN_ENTRIES}] * {row} + first;\n    \
             const int left = p{table}[token * {TOKEN_ENTRIES} + 1] + 1 - first * {page_tokens};\n    \
             AURA_LANES(float, query, {shared} * {each});\n    \
             AURA_LANES(float, mixed, {shared} * {each});\n    \
             float best[{shared}], mass[{shared}];\n    \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) {{ best[r] = -INFINITY; mass[r] = 0.0f; }}\n    \
             AURA_EACH {{\n        \
             const int lane = t * {each};\n        \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) AURA_UNROLL for (int c = 0; c < {each}; c++) {{\n            \
             AURA_OWN(query)[r * {each} + c] = 0.0f;\n            \
             AURA_OWN(mixed)[r * {each} + c] = 0.0f;\n            \
             {inside}AURA_OWN(query)[r * {each} + c] = {scale:e}f * (float){element};\n        \
             }}\n    \
             }}\n    \
             for (int page = 0; page < count; page++) {{\n        \
             const long long start = ((long long)pages[page] * {groups} + group) * {page_size}LL;\n        \
             const int held_tokens = left - page * {page_tokens};\n        \
             AURA_LANES(float, scores, {scores});\n        \
             AURA_EACH {{\n            \
             const int lane = t * {each};\n            \
             AURA_UNROLL for (int j = 0; j < {page_tokens}; j++) {{\n                \
             float held[{each}];\n                \
             {read_key}\n                \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) {{\n                    \
             float sum = 0.0f;\n                    \
             AURA_UNROLL for (int c = 0; c < {each}; c++) sum += AURA_OWN(query)[r * {each} + c] * held[c];\n                    \
             AURA_OWN(scores)[j * {shared} + r] = sum;\n                \
             }}\n            \
             }}\n        \
             }}\n        \
             AURA_SUM(scores, {scores})\n        \
             float weights[{scores}], kept[{shared}];\n        \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) {{\n            \
             float top = best[r];\n            \
             AURA_UNROLL for (int j = 0; j < {page_tokens}; j++) if (j < held_tokens) top = fmaxf(top, AURA_SAME(scores)[j * {shared} + r]);\n            \
             kept[r] = expf(best[r] - top);\n            \
             best[r] = top;\n            \
             float sum = mass[r] * kept[r];\n            \
             AURA_UNROLL for (int j = 0; j < {page_tokens}; j++) {{\n                \
             const float weight = j < held_tokens ? expf(AURA_SAME(scores)[j * {shared} + r] - top) : 0.0f;\n                \
             weights[j * {shared} + r] = weight;\n                \
             sum += weight;\n            \
             }}\n            \
             mass[r] = sum;\n        \
             }}\n        \
             AURA_EACH {{\n            \
             const int lane = t * {each};\n            \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) AURA_UNROLL for (int c = 0; c < {each}; c++) AURA_OWN(mixed)[r * {each} + c] *= kept[r];\n            \
             AURA_UNROLL for (int j = 0; j < {page_tokens}; j++) {{\n                \
             float held[{each}];\n                \
             {read_value}\n                \
             AURA_UNROLL for (int c = 0; c < {each}; c++) held[c] = j < held_tokens ? held[c] : 0.0f;\n                \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) AURA_UNROLL for (int c = 0; c < {each}; c++) AURA_OWN(mixed)[r * {each} + c] += weights[j * {shared} + r] * held[c];\n            \
             }}\n        \
             }}\n    \
             }}\n    \
             float* to = out + ((long long)item * {groups} + group) * {shared} * {record};\n    \
             AURA_EACH {{\n        \
             const int lane = t * {each};\n        \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) {{\n            \
             if (t == 0) {{ to[r * {record}] = best[r]; to[r * {record} + 1] = mass[r]; }}\n            \
             AURA_UNROLL for (int c = 0; c < {each}; c++) {inside}to[r * {record} + 2 + lane + c] = AURA_OWN(mixed)[r * {each} + c];\n        \
             }}\n    \
             }}\n}}",
            spans = sizes.spans,
            first_span = sizes.first_span(),
            first_page = sizes.first_page(),
            row = sizes.pages_per_row,
            page_size = page_tokens * width,
            scores = page_tokens * shared,
        )
        .expect("writing to a string cannot fail");
        let spans = self.scratch();
        let records = checked_mul(
            checked_mul(sizes.spans, heads, "attention record size")?,
            record,
            "attention record size",
        )?;
        self.actions.push(Action::Kernel {
            name: format!("k{slot}s"),
            output: spans,
            bytes: checked_byte_len(records, 4, "attention record size")?,
            threads: checked_mul(blocks, BLOCK_THREADS, "attention threads")?,
            inputs: leaves,
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        let ty = c_type(self.dtype(slot));
        let count = len(self.shape(slot))?;
        writeln!(
            self.source,
            "extern \"C\" __global__ void k{slot}({ty}* out, const int* table, const float* in) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (j >= {count}LL) return;\n    \
             const int* token = table + (j / {all}) * {TOKEN_ENTRIES};\n    \
             const int spans = token[3];\n    \
             if (spans <= 0) {{ out[j] = ({ty})0.0f; return; }}\n    \
             const int at = (int)(j % {width}) + 2;\n    \
             const float* from = in + ((long long)token[2] * {heads} + j / {width} % {heads}) * {record};\n    \
             float top = from[0];\n    \
             for (int k = 1; k < spans; k++) top = fmaxf(top, from[(long long)k * {step}]);\n    \
             float mass = 0.0f, mixed = 0.0f;\n    \
             for (int k = 0; k < spans; k++) {{\n        \
             const float* span = from + (long long)k * {step};\n        \
             const float kept = spans == 1 ? 1.0f : expf(span[0] - top);\n        \
             mass += kept * span[1];\n        \
             mixed += kept * span[at];\n    \
             }}\n    \
             out[j] = ({ty})(mixed / mass);\n}}",
            all = heads * width,
            step = heads * record,
        )
        .expect("writing to a string cannot fail");
        debug_assert_eq!(count, tokens * heads * width);
        self.actions.push(Action::Kernel {
            name: format!("k{slot}"),
            output: slot,
            bytes: checked_byte_len(count, kind_bytes(self.dtype(slot)), "buffer size")?,
            threads: count,
            inputs: vec![table, spans],
            clear: false,
            more: Vec::new(),
            onto: None,
        });
        Ok(())
    }

    /// How many operands of the plan's steps `slot` is.
    fn uses(&self, slot: usize) -> usize {
        self.plan
            .slots
            .iter()
            .map(|step| match step {
                Slot::Step { inputs, .. } => inputs.iter().filter(|&&input| input == slot).count(),
                Slot::Leaf { .. } => 0,
            })
            .sum()
    }
}

/// The helpers a plan with paged operations needs beside the others.
pub(crate) fn preamble(slots: &[Slot]) -> String {
    let paged = slots.iter().any(|slot| {
        matches!(
            slot,
            Slot::Step {
                operation: super::Operation::Paged(Paged::Attend(_)),
                ..
            }
        )
    });
    if !paged {
        return String::new();
    }
    let brain = slots.iter().any(|slot| match slot {
        Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. } => dtype_of(*dtype) == Kind::Bfloat16,
    });
    format!("{PREAMBLE}{}", if brain { BRAIN_PREAMBLE } else { "" })
}
