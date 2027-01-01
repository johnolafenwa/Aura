use super::*;

fn index(key: &str) -> Option<usize> {
    if key.is_empty()
        || (key.len() > 1 && key.starts_with('0'))
        || !key.bytes().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(key.parse().unwrap_or(usize::MAX))
}
impl Vm<'_> {
    pub(super) fn array_ref(&self, id: usize) -> Run<&Vec<Val>> {
        match &self.heap[id] {
            Heap::Array(items) => Ok(items),
            _ => Err(Fault("type")),
        }
    }
    pub(super) fn array_mut(&mut self, id: usize) -> Run<&mut Vec<Val>> {
        match &mut self.heap[id] {
            Heap::Array(items) => Ok(items),
            _ => Err(Fault("type")),
        }
    }
    pub(super) fn ordinary(&self, v: &Val) -> Run<usize> {
        let id = v.id()?;
        ensure(matches!(&self.heap[id], Heap::Object { .. }), "type")?;
        Ok(id)
    }
    pub(super) fn lookup(&self, receiver: &Val, key: &str, own: bool) -> Run<Option<Val>> {
        let mut id = match receiver {
            Str(s) => {
                return Ok(if key == "length" {
                    Some(Num(s.len() as i64))
                } else {
                    index(key)
                        .and_then(|i| s.as_bytes().get(i))
                        .map(|b| string((*b as char).to_string()))
                })
            }
            Object(id) => *id,
            _ => return Err(Fault("type")),
        };
        loop {
            match &self.heap[id] {
                Heap::Object { pairs, proto } => {
                    if let Some((_, value)) = pairs.iter().find(|(k, _)| &**k == key) {
                        return Ok(Some(value.clone()));
                    }
                    if !own {
                        if let Some(parent) = proto {
                            id = *parent;
                            continue;
                        }
                    }
                    return Ok(None);
                }
                Heap::Array(items) => {
                    return Ok(if key == "length" {
                        Some(Num(items.len() as i64))
                    } else {
                        index(key).and_then(|i| items.get(i)).cloned()
                    })
                }
                Heap::Collection { pairs, .. } => {
                    return Ok((key == "size").then_some(Num(pairs.len() as i64)))
                }
                Heap::Pattern(pattern) => {
                    return Ok(match key {
                        "source" => Some(string(pattern.source.clone())),
                        "flags" => Some(string(pattern.flags.clone())),
                        _ => None,
                    })
                }
            }
        }
    }
    pub(super) fn property(&self, receiver: &Val, key: &str) -> Run {
        Ok(self.lookup(receiver, key, false)?.unwrap_or(Undef))
    }
    pub(super) fn put(&mut self, receiver: &Val, key: S, value: Val) -> Run<()> {
        match &mut self.heap[receiver.id()?] {
            Heap::Object { pairs, .. } => {
                if let Some((_, slot)) = pairs.iter_mut().find(|(k, _)| *k == key) {
                    *slot = value
                } else {
                    pairs.push((key, value))
                }
            }
            Heap::Array(items) => {
                if &*key == "length" {
                    items.resize(bounded(value.num()?, 0, 100000)? as usize, Undef)
                } else {
                    let i = index(&key).ok_or(Fault("type"))?;
                    ensure(i < 100000, "range")?;
                    if items.len() <= i {
                        items.resize(i + 1, Undef)
                    }
                    items[i] = value;
                }
            }
            _ => return Err(Fault("type")),
        }
        Ok(())
    }
    pub(super) fn delete(&mut self, receiver: &Val, key: &str) -> Run {
        match &mut self.heap[receiver.id()?] {
            Heap::Object { pairs, .. } => pairs.retain(|(k, _)| &**k != key),
            Heap::Array(items) => {
                if let Some(value) = index(key).and_then(|i| items.get_mut(i)) {
                    *value = Undef
                }
            }
            _ => return Err(Fault("type")),
        }
        Ok(Bool(true))
    }
    pub(super) fn enumerable(&self, receiver: &Val) -> Run<Vec<(S, Val)>> {
        let values = match receiver {
            Str(text) => text.chars().map(|c| string(c.to_string())).collect(),
            Object(id) => match &self.heap[*id] {
                Heap::Array(a) => a.clone(),
                Heap::Object { pairs, .. } => return Ok(pairs.clone()),
                _ => return Ok(vec![]),
            },
            _ => return Err(Fault("type")),
        };
        Ok(values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string().into(), v))
            .collect())
    }
    pub(super) fn iterable(&mut self, value: &Val) -> Run<Vec<Val>> {
        match value {
            Str(text) => Ok(text.chars().map(|c| string(c.to_string())).collect()),
            Object(id) => match &self.heap[*id] {
                Heap::Array(a) => Ok(a.clone()),
                Heap::Collection { pairs, set: true } => {
                    Ok(pairs.iter().map(|(k, _)| k.clone()).collect())
                }
                Heap::Collection { pairs, set: false } => Ok(pairs
                    .clone()
                    .into_iter()
                    .map(|(k, v)| self.array(vec![k, v]))
                    .collect()),
                _ => Err(Fault("type")),
            },
            _ => Err(Fault("type")),
        }
    }
}
