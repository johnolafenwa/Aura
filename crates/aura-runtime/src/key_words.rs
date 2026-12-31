//! Keys made of scalars, as words.
//!
//! A tuple of numbers, a class of numbers, and an enum variant without a
//! payload all hash as a few words, whether the key is a boxed value, words
//! in generated code's registers, or bytes in a class's layout. All of them
//! give the same words for equal keys, so any form finds a key stored in
//! any other. Every other key takes the general walk of
//! [`crate::collection_index::hash_value`].

use crate::integer::IntegerRepresentation;
use crate::runtime_value::{Value, DIRECT_RUNTIME_TYPE_FIELD};
use aura_core::layout::{LayoutId, LayoutKind, LayoutTable, ScalarLayout};

/// The most words such a key has.
pub const MAX_KEY_WORDS: usize = 8;

/// How deep the records of such a key nest.
const MAX_KEY_DEPTH: usize = 8;

/// The words of one key.
#[derive(Clone, Copy, Debug)]
pub struct KeyWords {
    words: [i64; MAX_KEY_WORDS],
    len: usize,
    /// Whether a word is NaN, which equals nothing.
    nan: bool,
}

impl KeyWords {
    const fn new() -> Self {
        Self {
            words: [0; MAX_KEY_WORDS],
            len: 0,
            nan: false,
        }
    }

    /// The words of a tuple of scalars generated code holds as `raw`, at
    /// most [`MAX_KEY_WORDS`] of them, of which `is_float` tells the
    /// `float64`s.
    #[inline(always)]
    pub fn of_scalars(raw: &[i64], is_float: impl Fn(usize) -> bool) -> Self {
        let mut words = Self::new();
        for (index, word) in raw.iter().enumerate() {
            let word = if is_float(index) {
                words.float(f64::from_bits(*word as u64))
            } else {
                *word
            };
            assert!(words.push(word), "a key has at most {MAX_KEY_WORDS} words");
        }
        words
    }

    #[inline(always)]
    pub fn words(&self) -> &[i64] {
        &self.words[..self.len]
    }

    /// Whether the keys these are the words of are equal. Both keys have
    /// one layout, so equal words stand for equal scalars.
    #[inline(always)]
    pub fn equals(&self, other: &Self) -> bool {
        if self.nan || other.nan || self.len != other.len {
            return false;
        }
        // Written as a loop, so the few compares are made here.
        for index in 0..self.len.min(MAX_KEY_WORDS) {
            if self.words[index] != other.words[index] {
                return false;
            }
        }
        true
    }

    #[inline(always)]
    fn push(&mut self, word: i64) -> bool {
        if self.len == MAX_KEY_WORDS {
            return false;
        }
        self.words[self.len] = word;
        self.len += 1;
        true
    }

    /// The word of `float`, which marks a key that holds NaN.
    #[inline(always)]
    fn float(&mut self, float: f64) -> i64 {
        self.nan |= float.is_nan();
        float_word(float) as i64
    }

    /// The words of `value`, a tuple, class instance or enum variant, when
    /// it is made of scalars.
    pub fn of(value: &Value) -> Option<Self> {
        let mut words = Self::new();
        (words.add(value, 0) && words.len > 0).then_some(words)
    }

    /// Adds the words of `value`, or returns false when it has none.
    fn add(&mut self, value: &Value, depth: usize) -> bool {
        // A union equals its active member.
        let mut value = value;
        while let Value::Union(union) = value {
            value = &union.payload;
        }
        match value {
            Value::Int(integer) => {
                // Two integers with one word would only share a bucket.
                let word = match integer.representation() {
                    IntegerRepresentation::Signed(wide) => {
                        i64::try_from(wide).or_else(|_| u64::try_from(wide).map(|word| word as i64))
                    }
                    IntegerRepresentation::Unsigned(wide) => {
                        u64::try_from(wide).map(|word| word as i64)
                    }
                };
                word.is_ok_and(|word| self.push(word))
            }
            Value::Bool(flag) => self.push(i64::from(*flag)),
            Value::Float(float) => {
                let word = self.float(*float);
                self.push(word)
            }
            Value::EnumVariant(variant) => {
                variant.payloads.is_empty() && self.push(name_word(&variant.variant_name))
            }
            Value::Tuple(tuple) => {
                depth < MAX_KEY_DEPTH
                    && tuple
                        .elements
                        .iter()
                        .all(|element| self.add(element, depth + 1))
            }
            Value::Instance(instance) => {
                if depth >= MAX_KEY_DEPTH {
                    return false;
                }
                if let Some(typed) = instance.fields.typed() {
                    let plan = typed.layout().key_plan();
                    if let Some(plan) = plan.filter(|plan| depth + plan.depth <= MAX_KEY_DEPTH) {
                        // SAFETY: an instance's block holds its layout.
                        return unsafe { plan.add(self, typed.data()) };
                    }
                }
                instance
                    .fields
                    .iter()
                    .filter(|(name, _)| *name != DIRECT_RUNTIME_TYPE_FIELD)
                    .all(|(_, field)| self.add(&field, depth + 1))
            }
            _ => false,
        }
    }
}

/// The word a `float` key hashes as. `0.0 == -0.0`, so both are zero. NaN
/// never equals anything, so its bits are as good as any word.
#[inline(always)]
pub(crate) fn float_word(float: f64) -> u64 {
    if float == 0.0 {
        0
    } else {
        float.to_bits()
    }
}

/// The word of a variant named `name`: its 64-bit FNV-1a hash. The keyed
/// hash of the whole key follows, and equality compares the names.
fn name_word(name: &str) -> i64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    }) as i64
}

/// One word of a key in a layout: where its bytes lie and what they are.
#[derive(Debug)]
struct KeyLeaf {
    offset: usize,
    kind: LeafKind,
}

#[derive(Debug)]
enum LeafKind {
    Scalar(ScalarLayout),
    /// The tag of an enum whose variants have no payload, of this many
    /// bytes, and each variant's word.
    Tag(u8, Box<[i64]>),
}

/// How to read the words of a class instance, or a tuple, from its bytes.
#[derive(Debug)]
pub struct KeyPlan {
    leaves: Box<[KeyLeaf]>,
    /// How deep its records nest.
    depth: usize,
}

impl KeyPlan {
    /// The plan of the values of `id`, when each one is made of scalars and
    /// has the words [`KeyWords::of`] gives.
    pub(crate) fn of(table: &LayoutTable, id: LayoutId) -> Option<Self> {
        let mut plan = Leaves::default();
        (matches!(table.get(id).kind, LayoutKind::Struct { .. })
            && plan.collect(table, id, 0, 0)
            && !plan.leaves.is_empty())
        .then(|| Self {
            leaves: plan.leaves.into(),
            depth: plan.depth,
        })
    }

    /// Whether equal values have equal bytes, padding aside: no word is a
    /// float.
    pub(crate) fn has_exact_bytes(&self) -> bool {
        self.leaves.iter().all(|leaf| {
            !matches!(
                leaf.kind,
                LeafKind::Scalar(ScalarLayout::Float32 | ScalarLayout::Float64)
            )
        })
    }

    /// The words of the key at `base`.
    ///
    /// # Safety
    ///
    /// `base` holds a live value of the plan's layout.
    #[inline]
    pub unsafe fn words(&self, base: *const u8) -> KeyWords {
        let mut words = KeyWords::new();
        // SAFETY: the caller's contract.
        let added = unsafe { self.add(&mut words, base) };
        debug_assert!(added, "a plan has at most {MAX_KEY_WORDS} words");
        words
    }

    /// Adds the words of the key at `base` to `words`.
    ///
    /// # Safety
    ///
    /// As for [`Self::words`].
    #[inline(always)]
    unsafe fn add(&self, words: &mut KeyWords, base: *const u8) -> bool {
        for leaf in &self.leaves {
            // SAFETY: the caller's contract; a leaf lies inside its value,
            // aligned for its kind.
            let word = unsafe {
                let src = base.add(leaf.offset);
                match &leaf.kind {
                    LeafKind::Scalar(scalar) => match scalar {
                        ScalarLayout::Int64 | ScalarLayout::Uint64 => src.cast::<i64>().read(),
                        ScalarLayout::Int32 => i64::from(src.cast::<i32>().read()),
                        ScalarLayout::Int16 => i64::from(src.cast::<i16>().read()),
                        ScalarLayout::Int8 => i64::from(src.cast::<i8>().read()),
                        ScalarLayout::Uint32 => i64::from(src.cast::<u32>().read()),
                        ScalarLayout::Uint16 => i64::from(src.cast::<u16>().read()),
                        ScalarLayout::Uint8 => i64::from(src.read()),
                        ScalarLayout::Bool => i64::from(src.read() != 0),
                        ScalarLayout::Float64 => words.float(src.cast::<f64>().read()),
                        ScalarLayout::Float32 => words.float(f64::from(src.cast::<f32>().read())),
                        _ => unreachable!("a plan has no wider scalar"),
                    },
                    LeafKind::Tag(width, names) => {
                        names[crate::native_runtime::layout_tag(src, *width)]
                    }
                }
            };
            if !words.push(word) {
                return false;
            }
        }
        true
    }
}

#[derive(Default)]
struct Leaves {
    leaves: Vec<KeyLeaf>,
    depth: usize,
}

impl Leaves {
    /// Adds the leaves of `id` at `offset` in the order [`KeyWords`] visits
    /// them: a tuple's elements in order, and a class's fields by name.
    fn collect(&mut self, table: &LayoutTable, id: LayoutId, offset: usize, depth: usize) -> bool {
        let kind = match &table.get(id).kind {
            LayoutKind::Scalar(
                scalar @ (ScalarLayout::Bool
                | ScalarLayout::Int8
                | ScalarLayout::Int16
                | ScalarLayout::Int32
                | ScalarLayout::Int64
                | ScalarLayout::Uint8
                | ScalarLayout::Uint16
                | ScalarLayout::Uint32
                | ScalarLayout::Uint64
                | ScalarLayout::Float32
                | ScalarLayout::Float64),
            ) => LeafKind::Scalar(*scalar),
            LayoutKind::Tagged {
                enum_name: Some(_),
                tag_width,
                variants,
                ..
            } => {
                let mut words = Vec::with_capacity(variants.len());
                for variant in variants {
                    let word = name_word(&variant.name);
                    // Each word stands for one variant.
                    if !variant.fields.is_empty() || words.contains(&word) {
                        return false;
                    }
                    words.push(word);
                }
                LeafKind::Tag(*tag_width, words.into())
            }
            LayoutKind::Struct { class, fields } => {
                if depth >= MAX_KEY_DEPTH {
                    return false;
                }
                self.depth = self.depth.max(depth + 1);
                let mut order = Vec::<usize>::with_capacity(fields.len());
                for (index, field) in fields.iter().enumerate() {
                    let at = match class {
                        Some(_) => order.partition_point(|other| fields[*other].name < field.name),
                        None => index,
                    };
                    order.insert(at, index);
                }
                return order.into_iter().all(|index| {
                    let field = &fields[index];
                    self.collect(
                        table,
                        field.layout,
                        offset + field.offset as usize,
                        depth + 1,
                    )
                });
            }
            _ => return false,
        };
        self.leaves.push(KeyLeaf { offset, kind });
        self.leaves.len() <= MAX_KEY_WORDS
    }
}
