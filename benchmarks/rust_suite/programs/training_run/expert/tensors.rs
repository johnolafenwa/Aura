//! Named tensors in the safetensors format.

use crate::json::{numbers, quote, Json};
use crate::model::Parameter;

/// A tensor to write.
pub struct Tensor<'a> {
    pub name: String,
    pub shape: Vec<usize>,
    pub data: &'a [f32],
}

/// The file of some tensors, which lie in the order of their names.
pub fn write(mut tensors: Vec<Tensor>, step: usize) -> Vec<u8> {
    tensors.sort_by(|a, b| a.name.cmp(&b.name));
    let mut header = format!("{{\"__metadata__\":{{\"format\":\"pt\",\"step\":\"{step}\"}}");
    let mut start = 0;
    for tensor in &tensors {
        let end = start + 4 * tensor.data.len();
        header += &format!(
            ",{}:{{\"data_offsets\":[{start},{end}],\"dtype\":\"F32\",\"shape\":{}}}",
            quote(&tensor.name),
            numbers(&tensor.shape)
        );
        start = end;
    }
    header.push('}');
    while header.len() % 8 != 0 {
        header.push(' ');
    }
    let mut file = Vec::with_capacity(8 + header.len() + start);
    file.extend((header.len() as u64).to_le_bytes());
    file.extend(header.as_bytes());
    for tensor in &tensors {
        let start = file.len();
        file.resize(start + 4 * tensor.data.len(), 0);
        for (bytes, value) in file[start..].chunks_exact_mut(4).zip(tensor.data) {
            bytes.copy_from_slice(&value.to_le_bytes());
        }
    }
    file
}

/// Reads a file that has just the tensors of `parameters`, once for each prefix, into the
/// array that belongs to the prefix. The prefixes must be in the order of the file.
pub fn read(file: &[u8], parameters: &[Parameter], parts: &mut [(&str, Vec<f32>)]) -> Option<()> {
    let (size, rest) = file.split_first_chunk::<8>()?;
    let size = usize::try_from(u64::from_le_bytes(*size))
        .ok()
        .filter(|&size| size <= rest.len())?;
    let (header, data) = rest.split_at(size);
    let header = Json::parse(std::str::from_utf8(header).ok()?)?;
    let count = parts.len() * parameters.len();
    let header = header
        .as_object()
        .filter(|header| header.len() == count + 1)?;
    header.get("__metadata__")?;
    let mut sorted: Vec<&Parameter> = parameters.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut start = 0;
    for (prefix, values) in parts {
        for parameter in &sorted {
            let fields = header.get(&format!("{prefix}{}", parameter.name))?;
            let fields = fields.as_object().filter(|fields| fields.len() == 3)?;
            let has = |name: &str, numbers: &[usize]| {
                let items = fields.get(name).and_then(Json::as_list);
                items.is_some_and(|items| {
                    items.len() == numbers.len()
                        && items
                            .iter()
                            .zip(numbers)
                            .all(|(item, &number)| item.as_count() == Some(number as u64))
                })
            };
            let end = start + 4 * parameter.place.len();
            if fields.get("dtype")?.as_text()? != "F32"
                || !has("shape", &parameter.shape)
                || !has("data_offsets", &[start, end])
            {
                return None;
            }
            let mut largest = 0;
            for (value, bytes) in values[parameter.place.clone()]
                .iter_mut()
                .zip(data.get(start..end)?.chunks_exact(4))
            {
                *value = f32::from_le_bytes(bytes.try_into().unwrap());
                largest = largest.max(value.to_bits() & 0x7fff_ffff);
            }
            // The bits of infinity are above those of all finite numbers.
            if largest >= f32::INFINITY.to_bits() {
                return None;
            }
            start = end;
        }
    }
    (start == data.len()).then_some(())
}
