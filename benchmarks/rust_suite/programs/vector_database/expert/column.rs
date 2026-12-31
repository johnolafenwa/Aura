//! The values of one field for every slot.

use std::hash::Hash;

use hashbrown::HashMap;

use crate::bytes::{Decoder, Encoder};
use crate::error::{ensure, Fault, Result};
use crate::mask::Mask;
use crate::value::{FieldType, Value};

pub enum Column {
    Int(Numbers),
    /// `bool`, `text` and `tags`.
    Coded(Codes),
}

#[derive(Default)]
pub struct Numbers {
    pub present: Mask,
    /// 0 for a null.
    pub values: Vec<i64>,
}

/// A number for each different value, or set of tags.
pub struct Codes {
    kind: FieldType,
    /// 0 for a null.
    pub codes: Vec<u32>,
    /// The value of each code, a null first.
    pub values: Vec<Value>,
    places: HashMap<Value, u32>,
}

impl Codes {
    fn new(kind: FieldType) -> Codes {
        Codes {
            kind,
            codes: Vec::new(),
            values: vec![Value::Null],
            places: HashMap::new(),
        }
    }

    fn code(&mut self, value: Value) -> u32 {
        if value == Value::Null {
            return 0;
        }
        if let Some(code) = self.places.get(&value) {
            return *code;
        }
        let code = self.values.len() as u32;
        self.values.push(value.clone());
        self.places.insert(value, code);
        code
    }

    pub fn find(&self, value: &Value) -> Option<u32> {
        self.places.get(value).copied()
    }
}

impl Column {
    pub fn new(kind: FieldType) -> Column {
        match kind {
            FieldType::Int => Column::Int(Numbers::default()),
            _ => Column::Coded(Codes::new(kind)),
        }
    }

    /// Adds the value of the next slot, which fits the column's type.
    pub fn push(&mut self, value: Value) {
        match self {
            Column::Int(numbers) => {
                numbers.present.push(value != Value::Null);
                numbers.values.push(number_of(&value));
            }
            Column::Coded(column) => {
                let code = column.code(value);
                column.codes.push(code);
            }
        }
    }

    pub fn set(&mut self, slot: u32, value: &Value) {
        match self {
            Column::Int(numbers) => {
                numbers.present.set(slot, *value != Value::Null);
                numbers.values[slot as usize] = number_of(value);
            }
            Column::Coded(column) => {
                column.codes[slot as usize] = column.code(value.clone());
            }
        }
    }

    pub fn write_value(&self, slot: u32, out: &mut Vec<u8>) {
        match self {
            Column::Int(numbers) => match numbers.present.contains(slot) {
                true => Value::Int(numbers.values[slot as usize]).write(out),
                false => Value::Null.write(out),
            },
            Column::Coded(column) => {
                column.values[column.codes[slot as usize] as usize].write(out);
            }
        }
    }

    pub fn nulls(&self) -> Mask {
        match self {
            Column::Int(numbers) => numbers.present.clone().not(),
            Column::Coded(column) => Mask::of(&column.codes, |code| code == 0),
        }
    }

    /// The number of different values or tags.
    pub fn distinct(&self) -> usize {
        match self {
            Column::Int(numbers) => {
                let mut values: Vec<i64> = numbers
                    .present
                    .iter()
                    .map(|slot| numbers.values[slot as usize])
                    .collect();
                values.sort_unstable();
                values.dedup();
                values.len()
            }
            Column::Coded(column) => {
                let mut used = vec![false; column.values.len()];
                column
                    .codes
                    .iter()
                    .for_each(|code| used[*code as usize] = true);
                let values = column
                    .values
                    .iter()
                    .zip(&used)
                    .skip(1)
                    .filter(|(_, used)| **used);
                if column.kind != FieldType::Tags {
                    return values.count();
                }
                let mut tags: Vec<&String> = values.flat_map(|(value, _)| tags_of(value)).collect();
                tags.sort_unstable();
                tags.dedup();
                tags.len()
            }
        }
    }

    /// A column with some of the slots, in the order given.
    pub fn select(&self, slots: &[u32]) -> Column {
        match self {
            Column::Int(numbers) => {
                let mut chosen = Numbers::default();
                for slot in slots {
                    chosen.present.push(numbers.present.contains(*slot));
                    chosen.values.push(numbers.values[*slot as usize]);
                }
                Column::Int(chosen)
            }
            Column::Coded(column) => Column::Coded(Codes {
                kind: column.kind,
                codes: slots
                    .iter()
                    .map(|slot| column.codes[*slot as usize])
                    .collect(),
                values: column.values.clone(),
                places: column.places.clone(),
            }),
        }
    }

    pub fn encode(&self, out: &mut Encoder) {
        let column = match self {
            Column::Int(numbers) => {
                out.data.extend(numbers.present.bytes());
                numbers.present.iter().for_each(|slot| {
                    out.zigzag(numbers.values[slot as usize]);
                });
                return;
            }
            Column::Coded(column) => column,
        };
        out.data.extend(self.nulls().not().bytes());
        let codes = column.codes.iter().filter(|code| **code != 0);
        if column.kind == FieldType::Bool {
            out.bits(codes.map(|code| column.values[*code as usize] == Value::Bool(true)));
            return;
        }

        // The bytes of each code, made when it is met first. That gives the
        // texts their places.
        let mut dictionary = Dictionary::default();
        let mut encoded: Vec<Vec<u8>> = vec![Vec::new(); column.values.len()];
        let mut places = Vec::with_capacity(column.codes.len());
        for code in codes {
            let bytes = &mut encoded[*code as usize];
            if bytes.is_empty() {
                let mut item = Encoder::default();
                match &column.values[*code as usize] {
                    Value::Tags(tags) => {
                        item.varint(tags.len() as u64);
                        tags.iter()
                            .for_each(|tag| item.varint(dictionary.place(tag)));
                    }
                    Value::Text(text) => item.varint(dictionary.place(text)),
                    _ => {}
                }
                *bytes = item.data;
            }
            places.extend_from_slice(bytes);
        }
        out.varint(dictionary.texts.len() as u64);
        dictionary.texts.iter().for_each(|text| out.string(text));
        out.data.extend_from_slice(&places);
    }

    /// Reads the values of `slots` slots.
    pub fn decode(kind: FieldType, slots: usize, input: &mut Decoder) -> Result<Column> {
        let present = input.bits(slots)?;
        if kind == FieldType::Int {
            let mut values = vec![0; slots];
            for (value, present) in values.iter_mut().zip(&present) {
                if *present {
                    *value = input.zigzag()?;
                }
            }
            return Ok(Column::Int(Numbers {
                present: Mask::from_flags(&present),
                values,
            }));
        }
        let mut column = Codes::new(kind);
        let mut codes = vec![0; slots];
        let slots = codes
            .iter_mut()
            .zip(&present)
            .filter(|(_, present)| **present);
        let slots = slots.map(|(code, _)| code);
        match kind {
            FieldType::Text => {
                let texts = decode_dictionary(input)?;
                let known: Vec<u32> = texts
                    .iter()
                    .map(|text| column.code(Value::Text(text.to_string())))
                    .collect();
                for code in slots {
                    *code = *known.get(input.varint()? as usize).ok_or(Fault::Corrupt)?;
                }
            }
            FieldType::Tags => {
                let texts = decode_dictionary(input)?;
                let mut known = Known::<Vec<usize>>::default();
                let mut places = Vec::new();
                for code in slots {
                    places.clear();
                    for _ in 0..input.count()? {
                        places.push(input.varint()? as usize);
                    }
                    *code = known.code(&places, || {
                        let tags = places
                            .iter()
                            .map(|place| texts.get(*place).map(|text| text.to_string()))
                            .collect::<Option<Vec<String>>>()
                            .ok_or(Fault::Corrupt)?;
                        ensure(tags.is_sorted_by(|a, b| a < b), Fault::Corrupt)?;
                        Ok(column.code(Value::Tags(tags)))
                    })?;
                }
            }
            _ => {
                let count = present.iter().filter(|present| **present).count();
                for (code, flag) in slots.zip(input.bits(count)?) {
                    *code = column.code(Value::Bool(flag));
                }
            }
        }
        column.codes = codes;
        Ok(Column::Coded(column))
    }
}

/// Codes of lists that were met before.
#[derive(Default)]
struct Known<K> {
    codes: HashMap<K, u32>,
}

impl<T: Hash + Eq + Clone> Known<Vec<T>> {
    fn code(&mut self, key: &[T], make: impl FnOnce() -> Result<u32>) -> Result<u32> {
        if let Some(code) = self.codes.get(key) {
            return Ok(*code);
        }
        let code = make()?;
        self.codes.insert(key.to_vec(), code);
        Ok(code)
    }
}

/// Different texts in order of first appearance.
#[derive(Default)]
struct Dictionary<'a> {
    texts: Vec<&'a str>,
    places: HashMap<&'a str, u64>,
}

impl<'a> Dictionary<'a> {
    fn place(&mut self, text: &'a str) -> u64 {
        *self.places.entry(text).or_insert_with(|| {
            self.texts.push(text);
            self.texts.len() as u64 - 1
        })
    }
}

fn decode_dictionary<'a>(input: &mut Decoder<'a>) -> Result<Vec<&'a str>> {
    let count = input.count()?;
    (0..count).map(|_| input.string()).collect()
}

fn number_of(value: &Value) -> i64 {
    if let Value::Int(number) = value {
        *number
    } else {
        0
    }
}

pub fn tags_of(value: &Value) -> &[String] {
    if let Value::Tags(tags) = value {
        tags
    } else {
        &[]
    }
}
