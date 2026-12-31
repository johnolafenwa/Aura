//! Types, columns and tables.
//!
//! A column is a dense block of values and, if some stage has picked rows from
//! it, the picked row numbers. A dictionary is the same thing: the block holds
//! its entries and the row numbers are the codes. Filters, sorts and joins
//! only change row numbers, and values move when something reads them.

use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Int,
    Dec,
    Date,
    Bool,
    Str,
    Float,
}

impl Type {
    pub fn name(self) -> &'static str {
        match self {
            Type::Int => "int",
            Type::Dec => "dec",
            Type::Date => "date",
            Type::Bool => "bool",
            Type::Str => "str",
            Type::Float => "float",
        }
    }

    pub fn is_number(self) -> bool {
        matches!(self, Type::Int | Type::Dec | Type::Float)
    }
}

/// Owns the bytes of texts. They never move or change while it lives.
#[derive(Default)]
pub struct Arena {
    blocks: RefCell<Vec<Vec<u8>>>,
}

const BLOCK_SIZE: usize = 1 << 16;

impl Arena {
    /// An arena around bytes that are complete.
    pub fn from_bytes(bytes: Vec<u8>) -> Arena {
        Arena {
            blocks: RefCell::new(vec![bytes]),
        }
    }

    /// The bytes given to `from_bytes`.
    pub fn first_block(&self) -> &[u8] {
        let blocks = self.blocks.borrow();
        let block: &[u8] = &blocks[0];
        // SAFETY: a block's allocation stays in place when the list of blocks
        // grows, and nothing writes to bytes that are already in a block.
        unsafe { std::slice::from_raw_parts(block.as_ptr(), block.len()) }
    }

    /// Joins the parts to one text that lives as long as the arena.
    pub fn concat(&self, parts: &[&str]) -> &str {
        let length = parts.iter().map(|part| part.len()).sum();
        self.build(length, |out| {
            parts
                .iter()
                .for_each(|part| out.extend_from_slice(part.as_bytes()))
        })
    }

    /// Leaves out the second of any two quotes.
    pub fn without_doubled_quotes(&self, text: &str) -> &str {
        self.build(text.len(), |out| {
            let mut after_quote = false;
            for byte in text.bytes() {
                after_quote = byte == b'"' && !after_quote;
                if byte != b'"' || after_quote {
                    out.push(byte);
                }
            }
        })
    }

    /// Makes a text of at most `length` bytes. `write` must add UTF-8.
    fn build(&self, length: usize, write: impl FnOnce(&mut Vec<u8>)) -> &str {
        let mut blocks = self.blocks.borrow_mut();
        if blocks
            .last()
            .is_none_or(|block| block.capacity() - block.len() < length)
        {
            blocks.push(Vec::with_capacity(length.max(BLOCK_SIZE)));
        }
        let block = blocks.last_mut().expect("there is a block now");
        let start = block.len();
        write(block);
        let end = block.len();
        assert!(end - start <= length);
        // SAFETY: the block had room, so it did not move, and it will not:
        // later texts go behind this one or into a new block. All writers add
        // whole texts.
        unsafe {
            let bytes = std::slice::from_raw_parts(block.as_ptr().add(start), end - start);
            std::str::from_utf8_unchecked(bytes)
        }
    }

    /// Changes the ASCII letters of a text.
    pub fn ascii_case(&self, text: &str, change: impl Fn(u8) -> u8) -> &str {
        self.build(text.len(), |out| out.extend(text.bytes().map(change)))
    }

    /// Builds an ASCII text of at most `length` bytes.
    pub fn ascii(&self, length: usize, write: impl FnOnce(&mut Vec<u8>)) -> &str {
        let text = self.build(length, write);
        debug_assert!(text.is_ascii());
        text
    }
}

/// Texts that point into arenas, which they keep alive.
#[derive(Default)]
pub struct Texts {
    /// The lifetime is really that of `owners`.
    spans: Vec<&'static str>,
    owners: Vec<Rc<Arena>>,
}

impl Texts {
    /// # Safety
    /// Every span must point into one of the owners.
    pub unsafe fn new(spans: Vec<&str>, owners: Vec<Rc<Arena>>) -> Texts {
        // SAFETY: only the lifetime changes, and `spans()` gives it back no
        // longer than `self`, which holds the owners.
        Texts {
            spans: unsafe { std::mem::transmute::<Vec<&str>, Vec<&'static str>>(spans) },
            owners,
        }
    }

    /// Adds texts that `read` finds in some bytes.
    pub fn add<E>(
        &mut self,
        bytes: Vec<u8>,
        read: impl for<'b> FnOnce(&'b [u8], &mut Vec<&'b str>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.owners.push(Rc::new(Arena::from_bytes(bytes)));
        let arena = &self.owners[self.owners.len() - 1];
        // SAFETY: `read` works for any lifetime, so it can add nothing but
        // parts of the bytes, which the new owner keeps, and static texts.
        let spans = unsafe {
            std::mem::transmute::<&mut Vec<&'static str>, &mut Vec<&str>>(&mut self.spans)
        };
        read(arena.first_block(), spans)
    }

    pub fn spans(&self) -> &[&str] {
        &self.spans
    }

    pub fn owners(&self) -> &[Rc<Arena>] {
        &self.owners
    }
}

pub enum Data {
    /// The values of an `int`, `dec` or `date`.
    Int(Vec<i64>),
    /// 0 or 1.
    Bool(Vec<u8>),
    Float(Vec<f64>),
    Str(Texts),
    /// A column of a stored table that no stage needs, so it was not read.
    Unread,
}

/// A block of values. A null still has some value in `data`.
pub struct Block {
    pub data: Data,
    /// 1 for each row with a value, 0 for each null. `None` without nulls.
    pub valid: Option<Vec<u8>>,
}

impl Block {
    pub fn len(&self) -> usize {
        match &self.data {
            Data::Int(v) => v.len(),
            Data::Bool(v) => v.len(),
            Data::Float(v) => v.len(),
            Data::Str(v) => v.spans.len(),
            Data::Unread => 0,
        }
    }
}

/// Stands for a null in a list of picked rows.
pub const NO_ROW: u32 = u32::MAX;

/// Row numbers of a block, or `NO_ROW`.
pub struct Picked {
    pub rows: Vec<u32>,
    pub has_missing: bool,
}

impl Picked {
    pub fn new(rows: Vec<u32>) -> Rc<Picked> {
        Rc::new(Picked {
            rows,
            has_missing: false,
        })
    }
}

#[derive(Clone)]
pub struct Column {
    pub block: Rc<Block>,
    pub picked: Option<Rc<Picked>>,
}

/// Values that are read in place, were made, or are all the same.
pub enum Slice<'a, T> {
    Same(T),
    Borrowed(&'a [T]),
    Owned(Vec<T>),
}

impl<T: Copy> Slice<'_, T> {
    #[inline(always)]
    pub fn get(&self, index: usize) -> T {
        match self {
            Slice::Same(value) => *value,
            Slice::Borrowed(values) => values[index],
            Slice::Owned(values) => values[index],
        }
    }

    /// The values, unless all are the same.
    pub fn as_slice(&self) -> Option<&[T]> {
        match self {
            Slice::Same(_) => None,
            Slice::Borrowed(values) => Some(values),
            Slice::Owned(values) => Some(values),
        }
    }

    pub fn append_to(&self, out: &mut Vec<T>, count: usize) {
        match self.as_slice() {
            Some(values) => out.extend_from_slice(values),
            None => out.resize(out.len() + count, self.get(0)),
        }
    }

    /// The values themselves, copied only if they must be.
    pub fn to_slice(&self, count: usize) -> std::borrow::Cow<'_, [T]> {
        match self {
            Slice::Same(value) => vec![*value; count].into(),
            Slice::Borrowed(values) => (*values).into(),
            Slice::Owned(values) => values.as_slice().into(),
        }
    }
}

pub enum Values<'a> {
    Int(Slice<'a, i64>),
    Bool(Slice<'a, u8>),
    Float(Slice<'a, f64>),
    Str(Slice<'a, &'a str>),
}

/// The values of some rows, with 1 in `valid` for each that is not null.
pub struct Vector<'a> {
    pub values: Values<'a>,
    pub valid: Option<Slice<'a, u8>>,
}

impl<'a> Vector<'a> {
    pub fn new(values: Values<'a>) -> Self {
        Vector {
            values,
            valid: None,
        }
    }

    #[inline(always)]
    pub fn is_valid(&self, index: usize) -> bool {
        self.valid
            .as_ref()
            .is_none_or(|valid| valid.get(index) != 0)
    }

    pub fn ints(&self) -> &Slice<'a, i64> {
        match &self.values {
            Values::Int(v) => v,
            _ => unreachable!("the types are checked before any row is read"),
        }
    }

    pub fn bools(&self) -> &Slice<'a, u8> {
        match &self.values {
            Values::Bool(v) => v,
            _ => unreachable!("the types are checked before any row is read"),
        }
    }

    pub fn floats(&self) -> &Slice<'a, f64> {
        match &self.values {
            Values::Float(v) => v,
            _ => unreachable!("the types are checked before any row is read"),
        }
    }

    pub fn texts(&self) -> &Slice<'a, &'a str> {
        match &self.values {
            Values::Str(v) => v,
            _ => unreachable!("the types are checked before any row is read"),
        }
    }
}

/// Which rows of a batch of columns to read.
#[derive(Clone, Copy)]
pub enum Rows<'r> {
    Range { start: usize, count: usize },
    These(&'r [u32]),
}

impl Rows<'_> {
    pub fn count(&self) -> usize {
        match self {
            Rows::Range { count, .. } => *count,
            Rows::These(rows) => rows.len(),
        }
    }

    /// The row numbers at some positions of these rows.
    pub fn at(&self, positions: &[u32]) -> Vec<u32> {
        match self {
            Rows::Range { start, .. } => positions.iter().map(|p| *start as u32 + p).collect(),
            Rows::These(rows) => positions.iter().map(|p| rows[*p as usize]).collect(),
        }
    }
}

fn gather<T: Copy>(values: &[T], rows: &[u32], missing: Option<T>) -> Vec<T> {
    match missing {
        None => rows.iter().map(|&row| values[row as usize]).collect(),
        Some(missing) => rows
            .iter()
            .map(|&row| values.get(row as usize).copied().unwrap_or(missing))
            .collect(),
    }
}

impl Block {
    fn range(&self, start: usize, count: usize) -> Vector<'_> {
        let rows = start..start + count;
        let values = match &self.data {
            Data::Int(v) => Values::Int(Slice::Borrowed(&v[rows.clone()])),
            Data::Bool(v) => Values::Bool(Slice::Borrowed(&v[rows.clone()])),
            Data::Float(v) => Values::Float(Slice::Borrowed(&v[rows.clone()])),
            Data::Str(v) => Values::Str(Slice::Borrowed(&v.spans[rows.clone()])),
            Data::Unread => unreachable!("the plan reads every column that a stage uses"),
        };
        Vector {
            values,
            valid: self
                .valid
                .as_ref()
                .map(|valid| Slice::Borrowed(&valid[rows])),
        }
    }

    fn gather(&self, rows: &[u32], has_missing: bool) -> Vector<'_> {
        let values = match &self.data {
            Data::Int(v) => Values::Int(Slice::Owned(gather(v, rows, has_missing.then_some(0)))),
            Data::Bool(v) => Values::Bool(Slice::Owned(gather(v, rows, has_missing.then_some(0)))),
            Data::Float(v) => {
                Values::Float(Slice::Owned(gather(v, rows, has_missing.then_some(0.0))))
            }
            Data::Str(v) => Values::Str(Slice::Owned(gather(
                v.spans(),
                rows,
                has_missing.then_some(""),
            ))),
            Data::Unread => unreachable!("the plan reads every column that a stage uses"),
        };
        let valid = match &self.valid {
            Some(valid) => Some(gather(valid, rows, has_missing.then_some(0))),
            None if has_missing => Some(rows.iter().map(|&row| u8::from(row != NO_ROW)).collect()),
            None => None,
        };
        Vector {
            values,
            valid: valid.map(Slice::Owned),
        }
    }
}

impl Column {
    pub fn new(data: Data, valid: Option<Vec<u8>>) -> Column {
        // Dropping a mask without nulls here keeps every later loop simple.
        let valid = valid.filter(|valid| valid.contains(&0));
        Column {
            block: Rc::new(Block { data, valid }),
            picked: None,
        }
    }

    /// The type, except that an `int` stands for a `dec` or a `date` too.
    pub fn ty(&self) -> Type {
        match &self.block.data {
            Data::Int(_) => Type::Int,
            Data::Bool(_) => Type::Bool,
            Data::Float(_) => Type::Float,
            Data::Str(_) => Type::Str,
            Data::Unread => unreachable!("the plan reads every column that a stage uses"),
        }
    }

    pub fn is_unread(&self) -> bool {
        matches!(self.block.data, Data::Unread)
    }

    pub fn read(&self, rows: Rows) -> Vector<'_> {
        match (&self.picked, rows) {
            (None, Rows::Range { start, count }) => self.block.range(start, count),
            (None, Rows::These(rows)) => self.block.gather(rows, false),
            (Some(picked), Rows::Range { start, count }) => self
                .block
                .gather(&picked.rows[start..start + count], picked.has_missing),
            (Some(picked), Rows::These(rows)) => {
                let rows: Vec<u32> = rows.iter().map(|&row| picked.rows[row as usize]).collect();
                self.block.gather(&rows, picked.has_missing)
            }
        }
    }

    pub fn null_count(&self, rows: usize) -> usize {
        if self.is_unread() || (self.block.valid.is_none() && self.picked.is_none()) {
            return 0;
        }
        let vector = self.read(Rows::Range {
            start: 0,
            count: rows,
        });
        (0..rows).filter(|&row| !vector.is_valid(row)).count()
    }

    /// The same column without values that no row uses, for a table that will
    /// be kept.
    pub fn compact(self, rows: usize) -> Column {
        let sparse = self.picked.as_ref().is_some_and(|picked| {
            // A dictionary is worth keeping.
            !picked.has_missing && self.block.len() > rows / 2
        });
        if !sparse || self.is_unread() {
            return self;
        }
        let values = self.read(Rows::Range {
            start: 0,
            count: rows,
        });
        // SAFETY: the texts come from this column.
        unsafe { Column::from_vector(&values, rows, self.owners()) }
    }

    /// The arenas of a text column.
    pub fn owners(&self) -> &[Rc<Arena>] {
        match &self.block.data {
            Data::Str(texts) => texts.owners(),
            _ => &[],
        }
    }

    /// Copies a vector.
    ///
    /// # Safety
    /// Every text must point into one of the owners.
    unsafe fn from_vector(vector: &Vector, count: usize, owners: &[Rc<Arena>]) -> Column {
        let mut builder = ColumnBuilder::new(&vector.values, count);
        builder.push(vector, count);
        // SAFETY: the caller keeps the promise.
        unsafe { builder.finish(owners.to_vec()) }
    }
}

/// Collects vectors to a column.
pub struct ColumnBuilder<'a> {
    values: BuilderValues<'a>,
    valid: Option<Vec<u8>>,
    count: usize,
    capacity: usize,
}

enum BuilderValues<'a> {
    Int(Vec<i64>),
    Bool(Vec<u8>),
    Float(Vec<f64>),
    Str(Vec<&'a str>),
}

impl<'a> ColumnBuilder<'a> {
    pub fn new(like: &Values, capacity: usize) -> Self {
        let values = match like {
            Values::Int(_) => BuilderValues::Int(Vec::with_capacity(capacity)),
            Values::Bool(_) => BuilderValues::Bool(Vec::with_capacity(capacity)),
            Values::Float(_) => BuilderValues::Float(Vec::with_capacity(capacity)),
            Values::Str(_) => BuilderValues::Str(Vec::with_capacity(capacity)),
        };
        ColumnBuilder {
            values,
            valid: None,
            count: 0,
            capacity,
        }
    }

    pub fn push(&mut self, vector: &Vector<'a>, count: usize) {
        match (&mut self.values, &vector.values) {
            (BuilderValues::Int(out), Values::Int(v)) => v.append_to(out, count),
            (BuilderValues::Bool(out), Values::Bool(v)) => v.append_to(out, count),
            (BuilderValues::Float(out), Values::Float(v)) => v.append_to(out, count),
            (BuilderValues::Str(out), Values::Str(v)) => v.append_to(out, count),
            _ => unreachable!("a column has one type"),
        }
        match (&mut self.valid, &vector.valid) {
            (None, None) => {}
            (Some(all), None) => all.resize(all.len() + count, 1),
            (all, Some(valid)) => {
                let all = all.get_or_insert_with(|| {
                    let mut all = Vec::with_capacity(self.capacity);
                    all.resize(self.count, 1);
                    all
                });
                valid.append_to(all, count);
            }
        }
        self.count += count;
    }

    /// # Safety
    /// Every text that was pushed must point into one of the owners.
    pub unsafe fn finish(self, owners: Vec<Rc<Arena>>) -> Column {
        let data = match self.values {
            BuilderValues::Int(v) => Data::Int(v),
            BuilderValues::Bool(v) => Data::Bool(v),
            BuilderValues::Float(v) => Data::Float(v),
            // SAFETY: the caller keeps the promise.
            BuilderValues::Str(v) => Data::Str(unsafe { Texts::new(v, owners) }),
        };
        Column::new(data, self.valid)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: Type,
}

pub type Schema = Vec<Field>;

/// A table in memory.
pub struct Table {
    pub schema: Schema,
    pub columns: Vec<Column>,
    pub rows: usize,
}
