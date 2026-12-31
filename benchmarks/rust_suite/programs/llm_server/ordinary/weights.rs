//! The safetensors file: reading and checking it, and making one from a seed.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::config::{tensor_plans, Config, Kind};
use crate::fault::{Fault, Result};
use crate::json::{self, Value};
use crate::random::Random;

pub struct Tensor {
    pub shape: Vec<usize>,
    /// The place of its bytes after the header.
    pub start: usize,
    pub end: usize,
}

pub struct WeightFile<'a> {
    pub config: Config,
    pub tensors: BTreeMap<String, Tensor>,
    data: &'a [u8],
}

impl<'a> WeightFile<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self> {
        let (length, rest) = file.split_first_chunk::<8>().ok_or(Fault::Header)?;
        let length = usize::try_from(u64::from_le_bytes(*length)).map_err(|_| Fault::Header)?;
        let (header, data) = rest.split_at_checked(length).ok_or(Fault::Header)?;
        let Some(Value::Object(entries)) = json::parse(header) else {
            return Err(Fault::Header);
        };
        let mut metadata = None;
        let mut tensors = BTreeMap::new();
        for (name, entry) in entries {
            if name == "__metadata__" {
                metadata = Some(entry);
            } else {
                tensors.insert(name, Tensor::from_json(&entry)?);
            }
        }
        check_layout(&tensors, data.len())?;
        let metadata = metadata
            .as_ref()
            .and_then(Value::as_object)
            .ok_or(Fault::Config)?;
        let metadata = metadata
            .iter()
            .map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
            .collect::<Option<_>>()
            .ok_or(Fault::Config)?;
        let config = Config::from_metadata(&metadata)?;
        Ok(Self {
            config,
            tensors,
            data,
        })
    }

    /// Checks that the file has the tensors of its model and no others.
    pub fn check_tensors(&self) -> Result<()> {
        // The number of layers may be large, so this comes before the plans.
        if self.tensors.len() != self.config.layers * 9 + 3 {
            return Err(Fault::Tensor);
        }
        let fits = |name: &str, shape: &[usize]| {
            self.tensors
                .get(name)
                .is_some_and(|tensor| tensor.shape == shape)
        };
        if tensor_plans(&self.config)
            .iter()
            .all(|plan| fits(&plan.name, &plan.shape))
        {
            Ok(())
        } else {
            Err(Fault::Tensor)
        }
    }

    pub fn numbers(&self, name: &str) -> Result<Vec<f32>> {
        let tensor = self.tensors.get(name).ok_or(Fault::Tensor)?;
        let numbers: Vec<f32> = self.data[tensor.start..tensor.end]
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().expect("4 bytes")))
            .collect();
        if numbers.iter().all(|number| number.is_finite()) {
            Ok(numbers)
        } else {
            Err(Fault::Tensor)
        }
    }
}

impl Tensor {
    fn from_json(entry: &Value) -> Result<Self> {
        let sizes = |name: &str, least: i64| -> Result<Vec<usize>> {
            entry
                .get(name)
                .as_array()
                .ok_or(Fault::Header)?
                .iter()
                .map(|item| {
                    item.as_i64()
                        .filter(|&size| size >= least)
                        .map(|size| size as usize)
                })
                .collect::<Option<_>>()
                .ok_or(Fault::Header)
        };
        let shape = sizes("shape", 1)?;
        let &[start, end] = &sizes("data_offsets", 0)?[..] else {
            return Err(Fault::Header);
        };
        let dtype = entry.get("dtype").as_str().ok_or(Fault::Header)?;
        if start > end {
            return Err(Fault::Header);
        }
        if dtype != "F32" {
            return Err(Fault::Dtype);
        }
        let bytes = shape
            .iter()
            .try_fold(4usize, |bytes, &size| bytes.checked_mul(size));
        if bytes != Some(end - start) {
            return Err(Fault::Layout);
        }
        Ok(Self { shape, start, end })
    }
}

/// The tensors must fill the data without gaps or overlaps.
fn check_layout(tensors: &BTreeMap<String, Tensor>, length: usize) -> Result<()> {
    let mut places: Vec<_> = tensors
        .values()
        .map(|tensor| (tensor.start, tensor.end))
        .collect();
    places.sort_unstable();
    let mut at = 0;
    for (start, end) in places {
        if start != at {
            return Err(Fault::Layout);
        }
        at = end;
    }
    if at == length {
        Ok(())
    } else {
        Err(Fault::Layout)
    }
}

pub struct MadeModel {
    pub file: Vec<u8>,
    pub tensors: usize,
    pub parameters: usize,
}

pub fn make(config: &Config, seed: u64) -> MadeModel {
    let mut random = Random::new(seed);
    let mut made = BTreeMap::new();
    let mut parameters = 0;
    for plan in tensor_plans(config) {
        let count: usize = plan.shape.iter().product();
        let width = config.dim;
        let mut bytes = Vec::with_capacity(count * 4);
        for place in 0..count {
            let m = random.below(16_385) as f32 - 8192.0;
            let number = match plan.kind {
                Kind::Norm => 1.0 + m * 2f32.powi(-16),
                Kind::Shifted(shift) => m * 2f32.powi(-13 - shift),
                Kind::Head => head_number(config, place / width, m),
            };
            bytes.extend_from_slice(&number.to_le_bytes());
        }
        parameters += count;
        made.insert(plan.name, (plan.shape, bytes));
    }

    let mut header = metadata_json(config);
    let mut start = 0;
    for (name, (shape, bytes)) in &made {
        let end = start + bytes.len();
        header.push(',');
        json::write_string(&mut header, name);
        let shape = joined(shape, ",");
        let _ = write!(
            header,
            ":{{\"data_offsets\":[{start},{end}],\"dtype\":\"F32\",\"shape\":[{shape}]}}"
        );
        start = end;
    }
    header.push('}');
    while !header.len().is_multiple_of(8) {
        header.push(' ');
    }
    let mut file = (header.len() as u64).to_le_bytes().to_vec();
    file.extend_from_slice(header.as_bytes());
    for (_, bytes) in made.values() {
        file.extend_from_slice(bytes);
    }
    MadeModel {
        file,
        tensors: made.len(),
        parameters,
    }
}

/// A number of `lm_head.weight`. Rows of long tokens have larger numbers, and
/// the row of the token that ends an answer has the largest.
fn head_number(config: &Config, row: usize, m: f32) -> f32 {
    let shift = crate::config::shift(config.dim);
    if row < 256 {
        m * 2f32.powi(-13 - shift)
    } else if row + 4 == config.vocab {
        3.0 * m * 2f32.powi(-13 - (shift - 1))
    } else {
        m * 2f32.powi(-13 - (shift - 2))
    }
}

/// The start of the header, without the bracket that ends it.
fn metadata_json(config: &Config) -> String {
    let mut fields: BTreeMap<&str, String> = config
        .sizes()
        .into_iter()
        .map(|(name, size)| (name, size.to_string()))
        .collect();
    fields.insert("name", config.name.clone());
    fields.insert("rope_base", "10000.0".into());
    fields.insert("norm_eps", "0.00001".into());
    fields.insert("format", "pt".into());
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("\"{name}\":{}", json::quoted(value)))
        .collect();
    format!("{{\"__metadata__\":{{{}}}", fields.join(","))
}

pub fn joined<T: ToString>(items: &[T], separator: &str) -> String {
    items
        .iter()
        .map(T::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}
