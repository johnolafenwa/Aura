//! Packed weights: a matrix of 4 to 8 bits an element, for the products
//! of a language model.
//!
//! A packed matrix is a tensor of `int32` words, so it needs no dtype and
//! no kind of memory of its own. [`Layout`] says which words hold what.
//! The formats are those of llama.cpp's GGUF files. Loading a matrix
//! moves its bits into another order and loses none of them: a file keeps
//! each block's scales beside its codes, and a GPU reads faster when all
//! the codes come first, in the order of the elements.
//!
//! Every format gives element `i` as `scale * code - offset`, where the
//! code is an unsigned integer of `bits` bits and the scale and offset
//! belong to a run of elements.

use super::*;

/// Elements in a group, which is what one GPU thread reads at a time.
pub(crate) const GROUP: usize = 32;
/// Elements in a block of the formats whose scales are themselves packed.
pub(crate) const BLOCK: usize = 256;
/// The groups of such a block.
const BLOCK_GROUPS: usize = BLOCK / GROUP;

/// How a packed matrix keeps its elements. The codes are GGUF's.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Format {
    /// Four bits and a half-precision scale for each 32 elements.
    Q4_0 = 2,
    /// Eight bits and a half-precision scale for each 32 elements.
    Q8_0 = 8,
    /// Four bits, and for each 32 elements a six-bit scale and offset.
    Q4K = 12,
    /// Five bits, and for each 32 elements a six-bit scale and offset.
    Q5K = 13,
    /// Six bits, and an eight-bit scale for each 16 elements.
    Q6K = 14,
}

impl Format {
    pub(crate) const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            2 => Self::Q4_0,
            8 => Self::Q8_0,
            12 => Self::Q4K,
            13 => Self::Q5K,
            14 => Self::Q6K,
            _ => return None,
        })
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Q4_0 => "q4_0",
            Self::Q8_0 => "q8_0",
            Self::Q4K => "q4_k",
            Self::Q5K => "q5_k",
            Self::Q6K => "q6_k",
        }
    }

    /// The bits of one code.
    pub(crate) const fn bits(self) -> usize {
        match self {
            Self::Q4_0 | Self::Q4K => 4,
            Self::Q5K => 5,
            Self::Q6K => 6,
            Self::Q8_0 => 8,
        }
    }

    /// The elements of one block of a file, and its bytes.
    pub(crate) const fn file_block(self) -> (usize, usize) {
        match self {
            Self::Q4_0 => (GROUP, 2 + 16),
            Self::Q8_0 => (GROUP, 2 + 32),
            Self::Q4K => (BLOCK, 4 + 12 + 128),
            Self::Q5K => (BLOCK, 4 + 12 + 32 + 128),
            Self::Q6K => (BLOCK, 128 + 64 + 16 + 2),
        }
    }

    /// The words of `low` codes for each group: all eight bits, or the
    /// low four.
    const fn low_words(self) -> usize {
        if matches!(self, Self::Q8_0) {
            8
        } else {
            4
        }
    }

    /// The words of the bits above the low four, for each group.
    const fn high_words(self) -> usize {
        match self {
            Self::Q5K => 1,
            Self::Q6K => 2,
            _ => 0,
        }
    }

    /// Whether 256 elements share a block of packed scales.
    pub(crate) const fn blocked(self) -> bool {
        matches!(self, Self::Q4K | Self::Q5K | Self::Q6K)
    }
}

/// Where the parts of a packed `rows` by `inner` matrix are, in words
/// from its start. Each part holds the rows one after another.
///
/// - `low`: for each group, four words of eight 4-bit codes, or eight
///   words of four 8-bit ones. An element's code is lowest first.
/// - `high`: for each group, the bits above the low four, lowest element
///   first: one bit each in `q5_k`, two in `q6_k`.
/// - `scales`: for each block of `q4_k` and `q5_k`, four words. The first
///   is two halves, the step of the scales and the step of the offsets.
///   Then the eight 6-bit scales are the 48 bits of the second word and
///   the low half of the fourth, and the offsets those of the third word
///   and the high half of the fourth. For each block of `q6_k`, four
///   words of sixteen signed 8-bit scales.
/// - `steps`: halves, two a word. One for each group of `q4_0` and
///   `q8_0`, its scale, and one for each block of `q6_k`, the step of
///   its scales.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Layout {
    pub(crate) format: Format,
    pub(crate) rows: usize,
    pub(crate) inner: usize,
}

impl Layout {
    /// The layout of a `rows` by `inner` matrix, or why there is none.
    pub(crate) fn new(
        format: Format,
        rows: usize,
        inner: usize,
    ) -> std::result::Result<Self, String> {
        let (block, bytes) = format.file_block();
        if rows == 0 || inner == 0 || !inner.is_multiple_of(block) {
            return Err(format!(
                "a `{}` matrix needs rows of a multiple of {block} elements, found shape [{rows}, {inner}]",
                format.name()
            ));
        }
        // The words take a little more room than the file's bytes, so a
        // matrix far below the limit of a buffer has no sum that wraps.
        (inner / block)
            .checked_mul(bytes)
            .and_then(|row| row.checked_mul(rows))
            .filter(|&bytes| bytes <= isize::MAX as usize / 4)
            .ok_or_else(|| format!("a matrix of shape [{rows}, {inner}] is too large"))?;
        Ok(Self {
            format,
            rows,
            inner,
        })
    }

    /// The groups of one row.
    pub(crate) const fn groups(&self) -> usize {
        self.inner / GROUP
    }

    /// The blocks of one row, in a format that has them.
    const fn blocks(&self) -> usize {
        self.inner / BLOCK
    }

    /// The words of each part.
    fn parts(&self) -> [usize; 4] {
        let groups = self.rows * self.groups();
        let blocks = self.rows * self.blocks();
        let (scales, steps) = match self.format {
            Format::Q4_0 | Format::Q8_0 => (0, groups.div_ceil(2)),
            Format::Q4K | Format::Q5K => (4 * blocks, 0),
            Format::Q6K => (4 * blocks, blocks.div_ceil(2)),
        };
        [
            groups * self.format.low_words(),
            // A thread reads four words at a time from an address that
            // is a multiple of them.
            (groups * self.format.high_words()).next_multiple_of(4),
            scales,
            steps,
        ]
    }

    /// The word each part starts at: `low`, `high`, `scales`, `steps`.
    pub(crate) fn starts(&self) -> [usize; 4] {
        let [low, high, scales, _] = self.parts();
        [0, low, low + high, low + high + scales]
    }

    /// The words of the whole matrix.
    pub(crate) fn words(&self) -> usize {
        self.parts().iter().sum()
    }

    /// The bytes of the matrix in a file.
    pub(crate) fn file_bytes(&self) -> usize {
        let (block, bytes) = self.format.file_block();
        self.rows * (self.inner / block) * bytes
    }

    /// The packed words of the matrix whose blocks, as a file has them,
    /// are `bytes`.
    pub(crate) fn pack(&self, bytes: &[u8]) -> std::result::Result<Box<[i32]>, String> {
        if bytes.len() != self.file_bytes() {
            return Err(format!(
                "a `{}` matrix of shape [{}, {}] takes {} bytes, found {}",
                self.format.name(),
                self.rows,
                self.inner,
                self.file_bytes(),
                bytes.len()
            ));
        }
        let mut words = Vec::new();
        words
            .try_reserve_exact(self.words())
            .map_err(|_| "there is not enough memory for a packed matrix".to_string())?;
        words.resize(self.words(), 0_i32);
        let [low, high, scales, _] = self.parts();
        let (low, rest) = words.split_at_mut(low);
        let (high, rest) = rest.split_at_mut(high);
        let (scales, steps) = rest.split_at_mut(scales);
        // The halves of two rows can share a word, so one thread writes
        // them all. They are a small part of the matrix.
        let (block, block_bytes) = self.format.file_block();
        if !steps.is_empty() {
            let at = if self.format == Format::Q6K {
                block_bytes - 2
            } else {
                0
            };
            for (index, block) in bytes.chunks_exact(block_bytes).enumerate() {
                let step = u32::from(u16::from_le_bytes([block[at], block[at + 1]]));
                steps[index / 2] |= (step << (16 * (index % 2))) as i32;
            }
        }
        let threads = array_simd::array_thread_limit()
            .min(bytes.len() / PACK_THREAD_BYTES)
            .clamp(1, self.rows);
        let share = self.rows.div_ceil(threads);
        let groups = block / GROUP;
        let row_blocks = self.inner / block;
        let low_block = groups * self.format.low_words();
        let high_block = groups * self.format.high_words();
        let pack = |bytes: &[u8], low: &mut [i32], high: &mut [i32], scales: &mut [i32]| {
            for (index, block) in bytes.chunks_exact(block_bytes).enumerate() {
                pack_block(
                    self.format,
                    block,
                    &mut low[index * low_block..][..low_block],
                    if high_block == 0 {
                        &mut []
                    } else {
                        &mut high[index * high_block..][..high_block]
                    },
                    if scales.is_empty() {
                        &mut []
                    } else {
                        &mut scales[index * 4..][..4]
                    },
                );
            }
        };
        let run = share * row_blocks;
        std::thread::scope(|scope| {
            let mut high = high.chunks_mut((run * high_block).max(1));
            let mut scales = scales.chunks_mut(run * 4);
            for (bytes, low) in bytes
                .chunks(run * block_bytes)
                .zip(low.chunks_mut(run * low_block))
            {
                let high = high.next().unwrap_or_default();
                let scales = scales.next().unwrap_or_default();
                if threads == 1 {
                    pack(bytes, low, high, scales);
                } else {
                    scope.spawn(move || pack(bytes, low, high, scales));
                }
            }
        });
        Ok(words.into_boxed_slice())
    }

    /// The elements of the packed matrix `words`.
    pub(crate) fn unpack(&self, words: &[i32]) -> std::result::Result<Vec<f32>, String> {
        let count = self.rows * self.inner;
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| "there is not enough memory to unpack a matrix".to_string())?;
        out.resize(count, 0.0);
        self.by_rows(self.rows, count, &mut out, self.inner, |first, out| {
            for (at, out) in out.chunks_exact_mut(self.inner).enumerate() {
                self.unpack_row(words, first + at, out);
            }
        });
        Ok(out)
    }

    /// Writes the elements of row `row` of the packed matrix `words`.
    #[inline(always)]
    fn unpack_row(&self, words: &[i32], row: usize, out: &mut [f32]) {
        let [low, high, scales, steps] = self.starts();
        let half = |index: usize| {
            tensor_kernels::half_to_single(
                (words[steps + index / 2] as u32 >> (16 * (index % 2))) as u16,
            )
        };
        let first = row * self.groups();
        for (at, out) in out.chunks_exact_mut(GROUP).enumerate() {
            let group = first + at;
            let codes = &words[low + group * self.format.low_words()..][..self.format.low_words()];
            let mut code = [0_u8; GROUP];
            if self.format == Format::Q8_0 {
                for (index, code) in code.iter_mut().enumerate() {
                    *code = (codes[index / 4] as u32 >> (8 * (index % 4))) as u8;
                }
            } else {
                for (index, code) in code.iter_mut().enumerate() {
                    *code = (codes[index / 8] as u32 >> (4 * (index % 8))) as u8 & 0xF;
                }
            }
            match self.format {
                Format::Q5K => {
                    let bits = words[high + group] as u32;
                    for (index, code) in code.iter_mut().enumerate() {
                        *code |= ((bits >> index) as u8 & 1) << 4;
                    }
                }
                Format::Q6K => {
                    let bits = &words[high + 2 * group..][..2];
                    for (index, code) in code.iter_mut().enumerate() {
                        *code |= ((bits[index / 16] as u32 >> (2 * (index % 16))) as u8 & 3) << 4;
                    }
                }
                _ => {}
            }
            match self.format {
                Format::Q4_0 | Format::Q8_0 => {
                    let scale = half(group);
                    let middle = (1 << (self.format.bits() - 1)) as f32;
                    for (out, &code) in out.iter_mut().zip(&code) {
                        *out = scale * (f32::from(code) - middle);
                    }
                }
                Format::Q4K | Format::Q5K => {
                    let block = &words[scales + 4 * (group / BLOCK_GROUPS)..][..4];
                    let (scale, offset) = block_scales(block, group % BLOCK_GROUPS);
                    for (out, &code) in out.iter_mut().zip(&code) {
                        *out = scale * f32::from(code) - offset;
                    }
                }
                Format::Q6K => {
                    let block = group / BLOCK_GROUPS;
                    let step = half(block);
                    // Two scales, side by side in one word.
                    let place = group % BLOCK_GROUPS;
                    let pair = words[scales + 4 * block + place / 2] >> (16 * (place % 2));
                    for (side, out) in out.chunks_exact_mut(GROUP / 2).enumerate() {
                        let scale = step * f32::from((pair >> (8 * side)) as i8);
                        for (out, &code) in out.iter_mut().zip(&code[side * GROUP / 2..]) {
                            *out = scale * (f32::from(code) - 32.0);
                        }
                    }
                }
            }
        }
    }

    /// Runs `work` for runs of rows, on as many threads as `cost`
    /// elements of work are worth. Each run gets its first row and its
    /// part of `out`, which has `width` elements for each row.
    fn by_rows(
        &self,
        count: usize,
        cost: usize,
        out: &mut [f32],
        width: usize,
        work: impl Fn(usize, &mut [f32]) + Sync,
    ) {
        let threads = array_simd::array_thread_limit()
            .min(cost / THREAD_ELEMENTS)
            .clamp(1, count.max(1));
        let share = count.div_ceil(threads).max(1);
        if threads == 1 {
            return array_simd::widest(
                #[inline(always)]
                || work(0, out),
            );
        }
        let work = &work;
        std::thread::scope(|scope| {
            for (index, out) in out.chunks_mut(share * width).enumerate() {
                scope.spawn(move || {
                    array_simd::widest(
                        #[inline(always)]
                        || work(index * share, out),
                    );
                });
            }
        });
    }
}

/// The bytes of a file one thread packs at the least.
const PACK_THREAD_BYTES: usize = 1 << 20;
/// The elements one thread unpacks or multiplies at the least.
const THREAD_ELEMENTS: usize = 1 << 19;

/// The scale and the offset of group `place` of the `q4_k` or `q5_k`
/// block whose scales are the four `words`.
#[inline(always)]
fn block_scales(words: &[i32], place: usize) -> (f32, f32) {
    let steps = words[0] as u32;
    let last = words[3] as u32;
    let scales = u64::from(words[1] as u32) | u64::from(last & 0xFFFF) << 32;
    let offsets = u64::from(words[2] as u32) | u64::from(last >> 16) << 32;
    let six = |bits: u64| f32::from((bits >> (6 * place)) as u8 & 0x3F);
    (
        tensor_kernels::half_to_single(steps as u16) * six(scales),
        tensor_kernels::half_to_single((steps >> 16) as u16) * six(offsets),
    )
}

/// Moves one block of a file into the packed order.
fn pack_block(format: Format, block: &[u8], low: &mut [i32], high: &mut [i32], scales: &mut [i32]) {
    // Element `index` has the low code `code`.
    let mut nibble = |index: usize, code: u8| {
        low[index / 8] |= (u32::from(code & 0xF) << (4 * (index % 8))) as i32;
    };
    // The 32 elements of a run and the 32 after it share bytes.
    let mut pairs = |codes: &[u8], run: usize| {
        for (at, bytes) in codes.chunks_exact(run).enumerate() {
            for (index, &byte) in bytes.iter().enumerate() {
                nibble(2 * run * at + index, byte);
                nibble(2 * run * at + run + index, byte >> 4);
            }
        }
    };
    match format {
        Format::Q4_0 => pairs(&block[2..], 16),
        Format::Q8_0 => {
            for (word, bytes) in low.iter_mut().zip(block[2..].chunks_exact(4)) {
                // A signed code plus 128 is the code with its top bit
                // turned over.
                let codes = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                *word = (codes ^ 0x8080_8080) as i32;
            }
        }
        Format::Q4K | Format::Q5K => {
            pack_scales(&block[..16], scales);
            if format == Format::Q5K {
                for (index, &byte) in block[16..48].iter().enumerate() {
                    for (group, word) in high.iter_mut().enumerate() {
                        *word |= ((u32::from(byte) >> group & 1) << index) as i32;
                    }
                }
                pairs(&block[48..], 32);
            } else {
                pairs(&block[16..], 32);
            }
        }
        Format::Q6K => {
            pairs(&block[..128], 64);
            for (half, bytes) in block[128..192].chunks_exact(32).enumerate() {
                for (index, &byte) in bytes.iter().enumerate() {
                    for group in 0..4 {
                        let place = 128 * half + 32 * group + index;
                        high[place / 16] |=
                            ((u32::from(byte) >> (2 * group) & 3) << (2 * (place % 16))) as i32;
                    }
                }
            }
            for (word, bytes) in scales.iter_mut().zip(block[192..208].chunks_exact(4)) {
                *word = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            }
        }
    }
}

/// Packs the sixteen bytes that hold the scales of a `q4_k` or `q5_k`
/// block: two halves, then twelve bytes with the low six bits of four
/// scales and of four offsets in their own bytes, and the rest spread
/// over what is left.
fn pack_scales(bytes: &[u8], words: &mut [i32]) {
    let packed = &bytes[4..16];
    let (mut scales, mut offsets) = (0_u64, 0_u64);
    for place in 0..4 {
        let (scale, offset, both) = (packed[place], packed[4 + place], packed[8 + place]);
        scales |= u64::from(scale & 0x3F) << (6 * place);
        offsets |= u64::from(offset & 0x3F) << (6 * place);
        let later = 6 * (4 + place);
        scales |= u64::from(both & 0xF | scale >> 2 & 0x30) << later;
        offsets |= u64::from(both >> 4 | offset >> 2 & 0x30) << later;
    }
    words[0] = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    words[1] = scales as u32 as i32;
    words[2] = offsets as u32 as i32;
    words[3] = ((scales >> 32) as u32 | ((offsets >> 32) as u32) << 16) as i32;
}

/// What an operation on a packed matrix computes. The matrix is its last
/// operand.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum PackedKind {
    /// The rows of the first operand, `inner` elements each, times the
    /// transpose of the matrix: `rows` elements for each.
    Product,
    /// For each index of the first operand, that row of the matrix.
    Rows,
    /// The whole matrix. It is the only operand.
    Unpack,
}

/// An operation on a packed matrix. `dtype` is the code of the result's
/// dtype, which is a float.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct PackedOp {
    pub(crate) kind: PackedKind,
    pub(crate) layout: Layout,
    pub(crate) dtype: i64,
}

impl PackedOp {
    /// The shape of the result, for a first operand of shape `first`.
    pub(crate) fn shape(&self, first: &[usize]) -> Vec<usize> {
        match self.kind {
            PackedKind::Product => {
                let mut shape = first.to_vec();
                if let Some(last) = shape.last_mut() {
                    *last = self.layout.rows;
                }
                shape
            }
            PackedKind::Rows => first.iter().copied().chain([self.layout.inner]).collect(),
            PackedKind::Unpack => vec![self.layout.rows, self.layout.inner],
        }
    }

    /// The result in host memory, as `float32` elements.
    pub(crate) fn apply(&self, inputs: &[&ArrayValue]) -> Result<ArrayValue> {
        let layout = &self.layout;
        let packed = inputs[inputs.len() - 1].elements()?;
        let ArrayStorage::Int32(words) = &*packed else {
            return Err(packed_error("expects a packed matrix"));
        };
        if words.len() != layout.words() {
            return Err(packed_error("was given words of another matrix"));
        }
        let shape = self.shape(inputs[0].shape.as_ref());
        let count = checked_array_element_count(&shape)?;
        let mut out = try_array_buffer::<f32>(count, "a packed matrix")?;
        out.resize(count, 0.0);
        if count == 0 {
            return ArrayValue::new(shape.into(), ArrayStorage::Float32(out.into()));
        }
        let inner = layout.inner;
        match self.kind {
            PackedKind::Unpack => {
                out = layout.unpack(words).map_err(|error| packed_error(&error))?;
            }
            PackedKind::Rows => {
                let picks = row_indices(inputs[0], layout.rows)?;
                layout.by_rows(picks.len(), count, &mut out, inner, |first, out| {
                    for (out, &row) in out.chunks_exact_mut(inner).zip(&picks[first..]) {
                        layout.unpack_row(words, row, out);
                    }
                });
            }
            PackedKind::Product => {
                let elements = inputs[0].elements()?;
                let ArrayStorage::Float32(x) = &*elements else {
                    return Err(packed_error("multiplies float32 elements"));
                };
                let tokens = x.len() / inner;
                // One row of the matrix gives one element for each token,
                // so the rows run apart and are turned over at the end.
                let mut turned = try_array_buffer::<f32>(count, "a packed product")?;
                turned.resize(count, 0.0);
                let cost = (tokens + 1).saturating_mul(layout.rows * inner);
                layout.by_rows(layout.rows, cost, &mut turned, tokens, |first, out| {
                    let mut row = vec![0.0_f32; inner];
                    for (at, out) in out.chunks_exact_mut(tokens).enumerate() {
                        layout.unpack_row(words, first + at, &mut row);
                        for (out, x) in out.iter_mut().zip(x.chunks_exact(inner)) {
                            *out = dot(&row, x);
                        }
                    }
                });
                for (row, products) in turned.chunks_exact(tokens).enumerate() {
                    for (token, &product) in products.iter().enumerate() {
                        out[token * layout.rows + row] = product;
                    }
                }
            }
        }
        ArrayValue::new(shape.into(), ArrayStorage::Float32(out.into()))
    }
}

/// The sum of the products of two runs of elements, added in lanes.
#[inline(always)]
fn dot(left: &[f32], right: &[f32]) -> f32 {
    let mut lanes = [0.0_f32; GROUP];
    for (left, right) in left.chunks_exact(GROUP).zip(right.chunks_exact(GROUP)) {
        for lane in 0..GROUP {
            lanes[lane] += left[lane] * right[lane];
        }
    }
    lanes.iter().sum()
}

/// The indices of `picks`, each checked to be one of `rows` rows.
fn row_indices(picks: &ArrayValue, rows: usize) -> Result<Vec<usize>> {
    let elements = picks.elements()?;
    let row = |index: i64| {
        usize::try_from(index)
            .ok()
            .filter(|&at| at < rows)
            .ok_or_else(|| {
                Diagnostic::coded(
                    "AU4005",
                    format!("index {index} is out of bounds for a packed matrix of {rows} rows"),
                )
            })
    };
    match &*elements {
        ArrayStorage::Int64(values) => values.iter().map(|&index| row(index)).collect(),
        ArrayStorage::Int32(values) => values.iter().map(|&index| row(index.into())).collect(),
        _ => Err(packed_error("expects integer indices")),
    }
}

fn packed_error(message: &str) -> Diagnostic {
    Diagnostic::coded("AU4007", format!("`tensor.PackedTensor` {message}"))
}

/// The blocks, as a file has them, of a `rows` by `inner` matrix of
/// `float32` elements in a format with one scale for each 32: `q8_0` or
/// `q4_0`. Rounds as llama.cpp does.
pub(crate) fn quantize(
    format: Format,
    elements: &[f32],
) -> std::result::Result<Vec<u8>, &'static str> {
    if format.blocked() {
        return Err("quantizes to `q8_0` and `q4_0` only");
    }
    if elements.iter().any(|element| !element.is_finite()) {
        return Err("expects finite elements");
    }
    let mut bytes = Vec::with_capacity(elements.len() / GROUP * format.file_block().1);
    for group in elements.chunks_exact(GROUP) {
        // The first of the elements furthest from zero.
        let largest = group.iter().fold(0.0_f32, |largest, &element| {
            if element.abs() > largest.abs() {
                element
            } else {
                largest
            }
        });
        let step = if format == Format::Q8_0 {
            largest.abs() / 127.0
        } else {
            largest / -8.0
        };
        let inverse = if step == 0.0 { 0.0 } else { 1.0 / step };
        bytes.extend(tensor_kernels::single_to_half(step).to_le_bytes());
        if format == Format::Q8_0 {
            bytes.extend(
                group
                    .iter()
                    .map(|&element| (element * inverse).round() as i8 as u8),
            );
        } else {
            let code = |element: f32| ((element * inverse + 8.5) as u8).min(15);
            bytes.extend((0..GROUP / 2).map(|at| code(group[at]) | code(group[at + 16]) << 4));
        }
    }
    Ok(bytes)
}
