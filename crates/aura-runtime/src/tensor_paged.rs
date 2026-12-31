//! The operations of a key-value cache that lives in pages, for language
//! models that serve many requests at once.
//!
//! A cache is a `[pages, heads, page_tokens, width]` tensor. Each request
//! owns a row of the page table, which names the pages that hold its
//! tokens in order. A step takes a flat list of tokens from any number of
//! requests, and one [`Table`] says where each of them belongs.
//!
//! [`Paged::Write`] gives the cache with the entries of the step's tokens
//! in place. It is an operation like any other, so the cache it was given
//! is unchanged for whoever still holds it. A device writes into the same
//! memory when nobody does.
//!
//! [`Paged::Attend`] is the attention of each token to its request's
//! tokens up to itself, read from the pages.

use super::*;

/// The entries of a step's table for each token: its row of the page
/// table, or -1 for a token that only fills the batch, its place in its
/// request, its first span, and how many spans it has.
pub(crate) const TOKEN_ENTRIES: usize = 4;

/// The entries of each span: its token, the first of the row's pages it
/// covers, and how many.
pub(crate) const SPAN_ENTRIES: usize = 3;

/// The sizes of a step's table: an `int32` tensor of the entries of each
/// token, then of each span, then the page table by rows, with -1 past
/// the end of a row. The spans divide the pages a token reads into parts
/// that a GPU reads side by side. They change no result.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct Table {
    pub(crate) tokens: usize,
    pub(crate) spans: usize,
    pub(crate) rows: usize,
    pub(crate) pages_per_row: usize,
}

impl Table {
    /// How many entries the table has.
    fn len(&self) -> Option<usize> {
        let tokens = self.tokens.checked_mul(TOKEN_ENTRIES)?;
        let spans = self.spans.checked_mul(SPAN_ENTRIES)?;
        let pages = self.rows.checked_mul(self.pages_per_row)?;
        tokens.checked_add(spans)?.checked_add(pages)
    }

    /// The entry the spans start at.
    pub(crate) fn first_span(&self) -> usize {
        self.tokens * TOKEN_ENTRIES
    }

    /// The entry the pages start at.
    pub(crate) fn first_page(&self) -> usize {
        self.first_span() + self.spans * SPAN_ENTRIES
    }
}

/// An operation on a paged cache, with the sizes of the table that is
/// its last operand.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Paged {
    /// The cache, the `[tokens, heads, width]` entries, the table.
    Write(Table),
    /// The `[tokens, query_heads, width]` queries, the cache of the keys,
    /// the cache of the values, the table.
    Attend(Table),
}

impl Paged {
    pub(crate) fn table(&self) -> Table {
        match self {
            Self::Write(table) | Self::Attend(table) => *table,
        }
    }

    /// Checks the operands and gives the shape of the result.
    pub(crate) fn result_shape(&self, shapes: &[&[usize]]) -> Result<Vec<usize>> {
        let name = match self {
            Self::Write(_) => "tensor::write_pages",
            Self::Attend(_) => "tensor::paged_attention",
        };
        let wrong =
            |what: &str| tensor_error(name, format!("expects {what}, found shapes {shapes:?}"));
        let table = self.table();
        let (values, cache) = match self {
            Self::Write(_) => (shapes[1], shapes[0]),
            Self::Attend(_) => (shapes[0], shapes[1]),
        };
        let (&[tokens, heads, width], &[_, cached, _, cached_width]) = (values, cache) else {
            return Err(wrong(
                "tokens of three axes and a cache of four: pages, heads, page tokens and width",
            ));
        };
        if tokens != table.tokens
            || shapes[shapes.len() - 1].iter().product::<usize>() != table.len().unwrap_or(0)
        {
            return Err(wrong("the tokens the page table was made for"));
        }
        if width != cached_width {
            return Err(wrong("one width"));
        }
        match self {
            Self::Write(_) if heads != cached => Err(wrong("one number of heads")),
            Self::Write(_) => Ok(cache.to_vec()),
            Self::Attend(_) if shapes[1] != shapes[2] => Err(wrong("keys and values of one shape")),
            Self::Attend(_) if cached == 0 || !heads.is_multiple_of(cached) => Err(wrong(
                "a number of query heads that is a multiple of the cache's heads",
            )),
            Self::Attend(_) => Ok(values.to_vec()),
        }
    }

    /// The result by definition: what every device computes.
    pub(crate) fn apply(&self, inputs: &[&ArrayValue]) -> Result<ArrayValue> {
        let shapes: Vec<&[usize]> = inputs.iter().map(|input| &*input.shape).collect();
        let shape = self.result_shape(&shapes)?;
        let table = inputs[inputs.len() - 1].elements()?;
        let ArrayStorage::Int32(table) = &*table else {
            return Err(tensor_error("tensor", "expects an int32 page table"));
        };
        let sizes = self.table();
        let row = |token: usize| table[token * TOKEN_ENTRIES];
        let position = |token: usize| table[token * TOKEN_ENTRIES + 1].max(0) as usize;
        let page_tokens = inputs[usize::from(matches!(self, Self::Attend(_)))].shape[2];
        let pages = inputs[usize::from(matches!(self, Self::Attend(_)))].shape[0];
        // The page that holds place `position` of the row of `token`.
        let page = |token: usize, position: usize| -> Result<usize> {
            let at = position / page_tokens;
            (at < sizes.pages_per_row)
                .then(|| table[sizes.first_page() + row(token) as usize * sizes.pages_per_row + at])
                .and_then(|page| usize::try_from(page).ok())
                .filter(|&page| page < pages)
                .ok_or_else(|| tensor_error("tensor", "was given a token outside its row's pages"))
        };
        match self {
            Self::Write(_) => {
                let cache = inputs[0].elements()?;
                let values = inputs[1].elements()?;
                let (ArrayStorage::Float32(cache), ArrayStorage::Float32(values)) =
                    (&*cache, &*values)
                else {
                    return Err(only_float32());
                };
                let (heads, width) = (shape[1], shape[3]);
                let mut made = try_array_buffer(cache.len(), "tensor::write_pages result")?;
                made.extend_from_slice(cache);
                for token in (0..sizes.tokens).filter(|&token| row(token) >= 0) {
                    let place = position(token);
                    let page = page(token, place)?;
                    for head in 0..heads {
                        let to =
                            ((page * heads + head) * page_tokens + place % page_tokens) * width;
                        let from = (token * heads + head) * width;
                        made[to..to + width].copy_from_slice(&values[from..from + width]);
                    }
                }
                ArrayValue::new(
                    shape.into(),
                    ArrayStorage::Float32(made.into_boxed_slice().into()),
                )
            }
            Self::Attend(_) => {
                let (queries, keys, values) = (
                    inputs[0].elements()?,
                    inputs[1].elements()?,
                    inputs[2].elements()?,
                );
                let (
                    ArrayStorage::Float32(queries),
                    ArrayStorage::Float32(keys),
                    ArrayStorage::Float32(values),
                ) = (&*queries, &*keys, &*values)
                else {
                    return Err(only_float32());
                };
                let (heads, width) = (shape[1], shape[2]);
                let cached = inputs[1].shape[1];
                let scale = 1.0 / (width as f32).sqrt();
                let mut made = try_array_buffer(queries.len(), "tensor::paged_attention result")?;
                made.resize(queries.len(), 0.0_f32);
                let mut scores = Vec::new();
                for token in (0..sizes.tokens).filter(|&token| row(token) >= 0) {
                    for head in 0..heads {
                        let at = (token * heads + head) * width;
                        let query = &queries[at..at + width];
                        let start = |place: usize| -> Result<usize> {
                            let group = page(token, place)? * cached + head / (heads / cached);
                            Ok((group * page_tokens + place % page_tokens) * width)
                        };
                        scores.clear();
                        for place in 0..=position(token) {
                            let key = &keys[start(place)?..][..width];
                            let score: f32 = query.iter().zip(key).map(|(q, k)| q * k).sum();
                            scores.push(score * scale);
                        }
                        let top = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                        let mut total = 0.0;
                        for score in &mut scores {
                            *score = (*score - top).exp();
                            total += *score;
                        }
                        let out = &mut made[at..at + width];
                        for (place, weight) in scores.iter().enumerate() {
                            let value = &values[start(place)?..][..width];
                            for (sum, value) in out.iter_mut().zip(value) {
                                *sum += weight / total * value;
                            }
                        }
                    }
                }
                ArrayValue::new(
                    shape.into(),
                    ArrayStorage::Float32(made.into_boxed_slice().into()),
                )
            }
        }
    }
}

fn only_float32() -> Diagnostic {
    tensor_error(
        "tensor",
        "expects a paged cache of 16-bit floats or float32",
    )
}

thread_local! {
    /// The operands a program set aside for the next paged operation,
    /// which takes more tensors than a host call does.
    static OPERANDS: std::cell::RefCell<Vec<TensorValue>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Sets `operand` aside for the next [`operate_paged`].
pub(super) fn set_aside(operand: &TensorValue) {
    OPERANDS.with(|operands| operands.borrow_mut().push(operand.clone()));
}

/// Runs paged operation `code` over the operands set aside and `last`,
/// the step's table.
pub(super) fn operate_paged(code: i64, last: &TensorValue, sizes: [i64; 6]) -> Result<Value> {
    let mut operands = OPERANDS.with(|operands| std::mem::take(&mut *operands.borrow_mut()));
    operands.push(last.clone());
    let size = |at: usize| {
        usize::try_from(sizes[at]).map_err(|_| tensor_error("tensor", "was given a negative size"))
    };
    let table = Table {
        tokens: size(0)?,
        spans: size(1)?,
        rows: size(2)?,
        pages_per_row: size(3)?,
    };
    let (paged, count) = if code == 0 {
        (Paged::Write(table), 3)
    } else {
        (Paged::Attend(table), 4)
    };
    if operands.len() != count || last.dtype() != ArrayDType::Int32 {
        return Err(tensor_error(
            "tensor",
            "was given the wrong operands for a paged cache",
        ));
    }
    if let Some(other) = operands
        .iter()
        .find(|operand| operand.device() != last.device())
    {
        return Err(tensor_error(
            "tensor",
            format!(
                "expects tensors on one device, found {} and {}",
                other.device().name(),
                last.device().name()
            ),
        ));
    }
    let shapes: Vec<&[usize]> = operands.iter().map(TensorValue::shape).collect();
    paged.result_shape(&shapes)?;
    // The table's page numbers were checked against these two.
    let cache = shapes[usize::from(code != 0)];
    if cache[0] < size(4)? || cache[2] != size(5)? {
        return Err(tensor_error(
            "tensor",
            format!(
                "expects a cache of at least {} pages of {} tokens, found shape {cache:?}",
                sizes[4], sizes[5]
            ),
        ));
    }
    operate(
        Operation::Paged(paged),
        &operands.iter().collect::<Vec<_>>(),
    )
}

/// Picks a token for each row of the scores set aside, by the `float32`
/// parameters set aside after them and `integers`.
pub(super) fn operate_sample(integers: &TensorValue) -> Result<Value> {
    let mut operands = OPERANDS.with(|operands| std::mem::take(&mut *operands.borrow_mut()));
    operands.push(integers.clone());
    let [scores, floats, _] = &operands[..] else {
        return Err(tensor_error(
            "tensor::sample",
            "was given the wrong operands",
        ));
    };
    if scores.dtype() != ArrayDType::Float32
        || floats.code() != ArrayDType::Float32 as i64
        || integers.dtype() != ArrayDType::Int64
        || operands
            .iter()
            .any(|operand| operand.device() != integers.device())
    {
        return Err(tensor_error(
            "tensor::sample",
            "expects float32 or 16-bit float scores, float32 and int64 parameters, all on one device",
        ));
    }
    let shapes: Vec<&[usize]> = operands.iter().map(TensorValue::shape).collect();
    tensor_sample::result_shape(&shapes)?;
    operate(Operation::Sample, &operands.iter().collect::<Vec<_>>())
}
