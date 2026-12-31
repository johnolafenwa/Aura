//! The kernels of the operations on a paged cache. The ones that write
//! and read pages are the same text on CUDA and Metal.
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
template <> __device__ __forceinline__ void aura_read<2, aura_b>(const aura_b* from, float* to) {
    aura_pair(*(const unsigned int*)from, to);
}
template <> __device__ __forceinline__ void aura_read<4, aura_b>(const aura_b* from, float* to) {
    const uint2 bits = *(const uint2*)from;
    aura_pair(bits.x, to);
    aura_pair(bits.y, to + 2);
}
#endif
"#;

/// What the kernel that picks tokens calls. Thread zero of a block runs
/// the functions that take the whole of the block's memory.
pub(crate) const SAMPLE_PREAMBLE: &str = r#"struct AuraPick {
    float height;
    int token, step, cut;
    unsigned long long total;
    unsigned int counts[1024];
    unsigned long long odds[1024];
};
AURA_INLINE void aura_best(AuraPick* pick, const float* heights, const int* tokens) {
    int at = -1;
    for (int t = 0; t < 256; t++) {
        if (tokens[t] < 0) continue;
        if (at < 0 || heights[t] > heights[at] || (heights[t] == heights[at] && tokens[t] < tokens[at])) at = t;
    }
    pick->height = at < 0 ? 0.0f / 1.0f : heights[at];
    pick->token = at < 0 ? 0 : tokens[at];
    pick->cut = 1048575;
}
AURA_INLINE int aura_far(float best, float score, float temperature) {
    const float steps = (best - score) / temperature * 32768.0f;
    return steps < 1048575.0f ? (int)steps : 1048575;
}
AURA_INLINE unsigned long long aura_odds(float best, float score, float temperature) {
    const float odds = expf(-((best - score) / temperature)) * 1099511627776.0f;
    return odds == odds ? (unsigned long long)odds : 0ULL;
}
AURA_INLINE void aura_by_count(AuraPick* pick, const unsigned int* counts, const unsigned long long* odds, unsigned long long most) {
    unsigned long long sum = 0;
    int step = 0;
    while (step < 1023 && sum + counts[step] < most) sum += counts[step++];
    pick->step = step;
    pick->total = sum;
}
AURA_INLINE void aura_cut_count(AuraPick* pick, unsigned long long* odds, unsigned long long most) {
    unsigned long long sum = pick->total;
    int part = 0;
    while (part < 1023 && sum + pick->counts[part] < most) sum += pick->counts[part++];
    pick->cut = pick->step * 1024 + part;
    unsigned long long kept = 0;
    for (int b = 0; b <= part; b++) kept += pick->odds[b];
    odds[pick->step] = kept;
    for (int b = pick->step + 1; b < 1024; b++) odds[b] = 0;
}
AURA_INLINE void aura_by_odds(AuraPick* pick, const unsigned long long* odds, double share) {
    unsigned long long total = 0, sum = 0;
    for (int b = 0; b < 1024; b++) total += odds[b];
    const unsigned long long wanted = (unsigned long long)((double)total * share);
    int step = 0;
    while (step < 1023 && sum + odds[step] < wanted) sum += odds[step++];
    pick->step = step;
    pick->total = wanted - (sum < wanted ? sum : wanted);
}
AURA_INLINE void aura_cut_odds(AuraPick* pick) {
    unsigned long long sum = 0;
    int part = 0;
    while (part < 1023 && (sum += pick->odds[part]) < pick->total) part++;
    if (sum == 0 && pick->total == 0) part = 0;
    const int cut = pick->step * 1024 + part;
    if (cut < pick->cut) pick->cut = cut;
}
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
            "AURA_KERNEL void k{slot}(AURA_MEMORY {ty}* out{parameters} AURA_PLACE) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (j >= {threads}LL) return;\n    \
             const AURA_MEMORY int* token = p{table} + (j / {entry}) * {TOKEN_ENTRIES};\n    \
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
            "AURA_KERNEL void k{slot}s(AURA_MEMORY float* out{parameters} AURA_PLACE) {{\n    \
             AURA_WARP\n    \
             const int group = blockIdx.x % {groups};\n    \
             const int item = (blockIdx.x / {groups}) * {WARPS} + warp;\n    \
             if (item >= {spans}) return;\n    \
             const AURA_MEMORY int* span = p{table} + {first_span} + item * {SPAN_ENTRIES};\n    \
             const int token = span[0], first = span[1], count = span[2];\n    \
             if (count <= 0) return;\n    \
             const AURA_MEMORY int* pages = p{table} + {first_page} + (long long)p{table}[token * {TOKEN_ENTRIES}] * {row} + first;\n    \
             const int left = p{table}[token * {TOKEN_ENTRIES} + 1] + 1 - first * {page_tokens};\n    \
             AURA_LANES(float, query, {shared} * {each});\n    \
             AURA_LANES(float, mixed, {shared} * {each});\n    \
             float best[{shared}], mass[{shared}];\n    \
             AURA_UNROLL for (int r = 0; r < {shared}; r++) {{ best[r] = -3.4028234e38f; mass[r] = 0.0f; }}\n    \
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
             AURA_UNROLL for (int c = 0; c < {each}; c++) sum = fmaf(AURA_OWN(query)[r * {each} + c], held[c], sum);\n                    \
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
             AURA_UNROLL for (int r = 0; r < {shared}; r++) AURA_UNROLL for (int c = 0; c < {each}; c++) AURA_OWN(mixed)[r * {each} + c] = fmaf(weights[j * {shared} + r], held[c], AURA_OWN(mixed)[r * {each} + c]);\n            \
             }}\n        \
             }}\n    \
             }}\n    \
             AURA_MEMORY float* to = out + ((long long)item * {groups} + group) * {shared} * {record};\n    \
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
            "AURA_KERNEL void k{slot}(AURA_MEMORY {ty}* out, const AURA_MEMORY int* table, const AURA_MEMORY float* in AURA_PLACE) {{\n    \
             long long j = (long long)blockIdx.x * blockDim.x + threadIdx.x;\n    \
             if (j >= {count}LL) return;\n    \
             const AURA_MEMORY int* token = table + (j / {all}) * {TOKEN_ENTRIES};\n    \
             const int spans = token[3];\n    \
             if (spans <= 0) {{ out[j] = ({ty})0.0f; return; }}\n    \
             const int at = (int)(j % {width}) + 2;\n    \
             const AURA_MEMORY float* from = in + ((long long)token[2] * {heads} + j / {width} % {heads}) * {record};\n    \
             float top = from[0];\n    \
             for (int k = 1; k < spans; k++) top = fmaxf(top, from[(long long)k * {step}]);\n    \
             float mass = 0.0f, mixed = 0.0f;\n    \
             for (int k = 0; k < spans; k++) {{\n        \
             const AURA_MEMORY float* span = from + (long long)k * {step};\n        \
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

    /// The kernel that picks a token for each row of scores: one block of
    /// threads for a row. It reads the row once for the best score, and
    /// again to count the tokens at each distance from it when the row
    /// limits its choice: first by 1024 wide steps of distance, then
    /// inside the step a limit falls in.
    pub(super) fn sample(&mut self, slot: usize, inputs: &[usize]) -> Result<()> {
        let &[scores, floats, integers] = inputs else {
            unreachable!("a pick has three operands")
        };
        let leaves = self.emit_operands(slot, inputs)?;
        let (parameters, arguments) = self.signature(&leaves);
        let &[rows, width] = self.shape(scores) else {
            unreachable!("scores have two axes")
        };
        let score = self
            .element(slot, scores, "(row * WIDTH + i)", &arguments)
            .replace("WIDTH", &format!("{width}LL"));
        writeln!(
            self.source,
            "AURA_INLINE float s{slot}(long long row, int i{parameters}) {{ return (float){score}; }}\n\
             #define AURA_SCORE(I) s{slot}(row, I{arguments})\n\
             extern \"C\" __global__ void k{slot}(long long* out{parameters}) {{\n    \
             AURA_LANE\n    \
             const long long row = blockIdx.x;\n    \
             if (row >= {rows}) return;\n    \
             const int width = {width};\n    \
             const float temperature = p{floats}[row * 2], top_p = p{floats}[row * 2 + 1];\n    \
             const long long top_k = p{integers}[row * 3];\n    \
             const long long seed = p{integers}[row * 3 + 1], place = p{integers}[row * 3 + 2];\n    \
             AURA_SHARED float heights[256];\n    \
             AURA_SHARED int tokens[256];\n    \
             AURA_SHARED unsigned int counts[1024];\n    \
             AURA_SHARED unsigned long long odds[1024];\n    \
             AURA_SHARED AuraPick pick;\n    \
             AURA_PHASE({{ int token = -1; float most = 0.0f;\n        \
             for (int i = t; i < width; i += 256) {{ const float x = AURA_SCORE(i); if (x == x && (token < 0 || x > most)) {{ most = x; token = i; }} }}\n        \
             heights[t] = most; tokens[t] = token; }})\n    \
             AURA_PHASE(if (t == 0) aura_best(&pick, heights, tokens))\n    \
             const float best = pick.height;\n    \
             if (!(temperature > 0.0f) || !(best - best == 0.0f)) {{ AURA_LAST(if (t == 0) out[row] = pick.token) return; }}\n    \
             const bool by_count = top_k > 0 && top_k < width, by_odds = top_p < 1.0f;\n    \
             if (by_count || by_odds) {{\n        \
             AURA_PHASE(for (int b = t; b < 1024; b += 256) {{ counts[b] = 0; odds[b] = 0; }})\n        \
             AURA_PHASE(for (int i = t; i < width; i += 256) {{ const float x = AURA_SCORE(i); const int b = aura_far(best, x, temperature) >> 10;\n            \
             atomicAdd(&counts[b], 1u); atomicAdd(&odds[b], aura_odds(best, x, temperature)); }})\n        \
             if (by_count) {{\n            \
             AURA_PHASE(if (t == 0) aura_by_count(&pick, counts, odds, (unsigned long long)top_k))\n            \
             AURA_PHASE(if (t < 256) for (int b = t; b < 1024; b += 256) {{ pick.counts[b] = 0; pick.odds[b] = 0; }})\n            \
             AURA_PHASE(for (int i = t; i < width; i += 256) {{ const float x = AURA_SCORE(i); const int far = aura_far(best, x, temperature);\n                \
             if (far >> 10 == pick.step) {{ atomicAdd(&pick.counts[far & 1023], 1u); atomicAdd(&pick.odds[far & 1023], aura_odds(best, x, temperature)); }} }})\n            \
             AURA_PHASE(if (t == 0) aura_cut_count(&pick, odds, (unsigned long long)top_k))\n        \
             }}\n        \
             if (by_odds) {{\n            \
             AURA_PHASE(if (t == 0) aura_by_odds(&pick, odds, (double)fmaxf(top_p, 0.0f)))\n            \
             AURA_PHASE(for (int b = t; b < 1024; b += 256) pick.odds[b] = 0;)\n            \
             AURA_PHASE(for (int i = t; i < width; i += 256) {{ const float x = AURA_SCORE(i); const int far = aura_far(best, x, temperature);\n                \
             if (far >> 10 == pick.step && far <= pick.cut) atomicAdd(&pick.odds[far & 1023], aura_odds(best, x, temperature)); }})\n            \
             AURA_PHASE(if (t == 0) aura_cut_odds(&pick))\n        \
             }}\n    \
             }}\n    \
             const int cut = pick.cut;\n    \
             const long long mixed = (long long)aura_bits(seed, (unsigned long long)place);\n    \
             AURA_PHASE({{ int token = -1; float most = 0.0f;\n        \
             for (int i = t; i < width; i += 256) {{ const float x = AURA_SCORE(i);\n            \
             if (aura_far(best, x, temperature) > cut) continue;\n            \
             const double part = ((double)(aura_bits(mixed, (unsigned long long)i) >> 11) + 0.5) * 1.1102230246251565e-16;\n            \
             const float height = (x - best) / temperature - logf(-log1pf(-(float)part));\n            \
             if (height == height && (token < 0 || height > most)) {{ most = height; token = i; }} }}\n        \
             heights[t] = most; tokens[t] = token; }})\n    \
             AURA_PHASE(if (t == 0) aura_best(&pick, heights, tokens))\n    \
             AURA_LAST(if (t == 0) out[row] = pick.token)\n}}\n\
             #undef AURA_SCORE"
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

/// The helpers a plan with paged operations or picks of tokens needs
/// beside the others.
pub(crate) fn preamble(slots: &[Slot]) -> String {
    let sampled = slots.iter().any(|slot| {
        matches!(
            slot,
            Slot::Step {
                operation: super::Operation::Sample,
                ..
            }
        )
    });
    let sampling = if sampled { SAMPLE_PREAMBLE } else { "" };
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
        return sampling.to_string();
    }
    let brain = slots.iter().any(|slot| match slot {
        Slot::Leaf { dtype, .. } | Slot::Step { dtype, .. } => dtype_of(*dtype) == Kind::Bfloat16,
    });
    format!(
        "{sampling}{PREAMBLE}{}",
        if brain { BRAIN_PREAMBLE } else { "" }
    )
}
