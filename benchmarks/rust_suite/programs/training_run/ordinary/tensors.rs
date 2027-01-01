//! Named tensors in the safetensors format.

use std::collections::BTreeMap;

use crate::json::{numbers, quote, Json};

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
        file.extend(tensor.data.iter().flat_map(|value| value.to_le_bytes()));
    }
    file
}

/// The numbers of a file that has just the tensors of `expected`, or `None`.
pub fn read(file: &[u8], expected: &[(String, Vec<usize>)]) -> Option<BTreeMap<String, Vec<f32>>> {
    let (size, rest) = file.split_first_chunk::<8>()?;
    let size = usize::try_from(u64::from_le_bytes(*size))
        .ok()
        .filter(|&size| size <= rest.len())?;
    let (header, data) = rest.split_at(size);
    let header = Json::parse(std::str::from_utf8(header).ok()?)?;
    let header = header
        .as_object()
        .filter(|header| header.len() == expected.len() + 1)?;
    header.get("__metadata__")?;
    let mut expected: Vec<_> = expected.iter().collect();
    expected.sort();
    let mut found = BTreeMap::new();
    let mut start = 0;
    for (name, shape) in expected {
        let fields = header
            .get(name)?
            .as_object()
            .filter(|fields| fields.len() == 3)?;
        let counts = |name: &str| -> Option<Vec<usize>> {
            let items = fields.get(name)?.as_list()?;
            items
                .iter()
                .map(|item| item.as_count().map(|value| value as usize))
                .collect()
        };
        let end = start + 4 * shape.iter().product::<usize>();
        let is_good = fields.get("dtype")?.as_text()? == "F32"
            && counts("shape")? == *shape
            && counts("data_offsets")? == [start, end];
        if !is_good {
            return None;
        }
        let bytes = data.get(start..end)?;
        let values: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect();
        if !values.iter().all(|value| value.is_finite()) {
            return None;
        }
        found.insert(name.clone(), values);
        start = end;
    }
    (start == data.len()).then_some(found)
}
