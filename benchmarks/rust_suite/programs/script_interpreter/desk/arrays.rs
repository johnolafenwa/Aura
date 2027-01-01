use super::*;

pub(super) fn relative(i: i64, len: usize) -> i64 {
    if i < 0 {
        i + len as i64
    } else {
        i
    }
}
pub(super) fn pos(arg: Option<&Val>, len: usize, default: usize) -> Run<usize> {
    let Some(v) = arg else { return Ok(default) };
    Ok(relative(v.num()?, len).clamp(0, len as i64) as usize)
}
impl Vm<'_> {
    pub(super) fn group_by(&mut self, items: Vec<Val>, f: usize, array: Option<usize>) -> Run {
        let obj = self.object(None);
        for (i, value) in items.into_iter().enumerate() {
            let mut args = vec![value.clone(), Num(i as i64)];
            if let Some(id) = array {
                args.push(Object(id))
            }
            let result = self.call(f, Undef, &args)?;
            let key = self.key(result);
            match self.lookup(&obj, &key, true)? {
                Some(Object(id)) => self.array_mut(id)?.push(value),
                _ => {
                    let list = self.array(vec![value]);
                    self.put(&obj, key, list)?
                }
            }
        }
        Ok(obj)
    }
    fn flatten(&self, out: &mut Vec<Val>, value: &Val, depth: i64) {
        if depth > 0 {
            if let Object(id) = value {
                if let Heap::Array(items) = &self.heap[*id] {
                    for item in items {
                        self.flatten(out, item, depth - 1)
                    }
                    return;
                }
            }
        }
        out.push(value.clone())
    }
    pub(super) fn array_op(&mut self, id: usize, key: &str, a: &[Val]) -> Run {
        let arr = self.array_ref(id)?;
        let n = arr.len();
        match key {
            "push" | "unshift" => {
                ensure(a.len() + n <= 100000, "range")?;
                let arr = self.array_mut(id)?;
                if key == "push" {
                    arr.extend_from_slice(a)
                } else {
                    arr.splice(0..0, a.iter().cloned());
                }
                Ok(Num(arr.len() as i64))
            }
            "pop" | "shift" => {
                exact(a, 0)?;
                let arr = self.array_mut(id)?;
                Ok(if n == 0 {
                    Undef
                } else if key == "shift" {
                    arr.remove(0)
                } else {
                    arr.pop().unwrap()
                })
            }
            "reverse" => {
                exact(a, 0)?;
                self.array_mut(id)?.reverse();
                Ok(Object(id))
            }
            "join" => {
                arity(a, 0, 1)?;
                let sep = a
                    .first()
                    .map(|v| self.text(v))
                    .unwrap_or_else(|| ",".into());
                Ok(string(self.join(arr, &sep)))
            }
            "slice" => {
                arity(a, 0, 2)?;
                let start = pos(a.first(), n, 0)?;
                let end = pos(a.get(1), n, n)?;
                Ok(self.array(arr[start..end.max(start)].to_vec()))
            }
            "concat" => {
                let mut out = arr.clone();
                for v in a {
                    self.flatten(&mut out, v, 1)
                }
                Ok(self.array(out))
            }
            "fill" => {
                arity(a, 1, 3)?;
                let start = pos(a.get(1), n, 0)?;
                let end = pos(a.get(2), n, n)?;
                self.array_mut(id)?[start..end.max(start)].fill(a[0].clone());
                Ok(Object(id))
            }
            "splice" | "toSpliced" => {
                arity(a, 2, usize::MAX)?;
                let start = pos(a.first(), n, 0)?;
                let count = a[1].num()?.clamp(0, (n - start) as i64) as usize;
                ensure(n - count + a.len() - 2 <= 100000, "range")?;
                let values = a[2..].iter().cloned();
                let span = start..start + count;
                let out = if key == "splice" {
                    self.array_mut(id)?.splice(span, values).collect()
                } else {
                    let mut clone = arr.clone();
                    clone.splice(span, values);
                    clone
                };
                Ok(self.array(out))
            }
            "at" | "with" => {
                exact(a, if key == "at" { 1 } else { 2 })?;
                let i = relative(a[0].num()?, n) as usize;
                if key == "at" {
                    return Ok(arr.get(i).cloned().unwrap_or(Undef));
                }
                ensure(i < n, "range")?;
                let mut copy = arr.clone();
                copy[i] = a[1].clone();
                Ok(self.array(copy))
            }
            "includes" | "indexOf" | "lastIndexOf" => {
                arity(a, 1, 2)?;
                let found = if key == "lastIndexOf" {
                    let end = if let Some(v) = a.get(1) {
                        relative(v.num()?, n).clamp(-1, n as i64 - 1) + 1
                    } else {
                        n as i64
                    };
                    arr[..end as usize].iter().rposition(|v| v == &a[0])
                } else {
                    let start = pos(a.get(1), n, 0)?;
                    arr[start..]
                        .iter()
                        .position(|v| v == &a[0])
                        .map(|i| i + start)
                };
                Ok(if key == "includes" {
                    Bool(found.is_some())
                } else {
                    Num(found.map_or(-1, |i| i as i64))
                })
            }
            "toReversed" => {
                exact(a, 0)?;
                Ok(self.array(arr.iter().rev().cloned().collect()))
            }
            "sort" | "toSorted" => {
                arity(a, 0, 1)?;
                let mut items = arr.clone();
                if let Some(v) = a.first() {
                    let f = v.callback()?;
                    let mut failure = None;
                    items.sort_by(|x, y| {
                        if failure.is_some() {
                            return std::cmp::Ordering::Equal;
                        }
                        match self
                            .call(f, Undef, &[x.clone(), y.clone()])
                            .and_then(|v| v.num())
                        {
                            Ok(n) => n.cmp(&0),
                            Err(e) => {
                                failure = Some(e);
                                std::cmp::Ordering::Equal
                            }
                        }
                    });
                    if let Some(e) = failure {
                        return Err(e);
                    }
                } else {
                    items.sort_by_cached_key(|v| self.text(v))
                }
                if key == "sort" {
                    *self.array_mut(id)? = items;
                    Ok(Object(id))
                } else {
                    Ok(self.array(items))
                }
            }
            "flat" => {
                arity(a, 0, 1)?;
                let depth = bounded(a.first().unwrap_or(&Num(1)).num()?, 0, 16)?;
                let mut out = vec![];
                for v in arr {
                    self.flatten(&mut out, v, depth)
                }
                Ok(self.array(out))
            }
            "reduce" | "reduceRight" => {
                arity(a, 1, 2)?;
                let f = a[0].callback()?;
                let mut acc = a.get(1).cloned();
                let items = arr.clone();
                for step in 0..n {
                    let i = if key == "reduce" { step } else { n - 1 - step };
                    let v = items[i].clone();
                    acc = Some(match acc {
                        None => v,
                        Some(prev) => self.call(f, Undef, &[prev, v, Num(i as i64), Object(id)])?,
                    });
                }
                acc.ok_or(Fault("empty"))
            }
            "groupBy" => {
                exact(a, 1)?;
                self.group_by(arr.clone(), a[0].callback()?, Some(id))
            }
            "map" | "flatMap" | "filter" | "forEach" | "some" | "every" | "find" | "findLast"
            | "findIndex" | "findLastIndex" => {
                exact(a, 1)?;
                let f = a[0].callback()?;
                let items = arr.clone();
                let mut out = vec![];
                for step in 0..n {
                    let i = if key.starts_with("findLast") {
                        n - 1 - step
                    } else {
                        step
                    };
                    let v = &items[i];
                    let result = self.call(f, Undef, &[v.clone(), Num(i as i64), Object(id)])?;
                    let yes = result.truth();
                    match key {
                        "map" => out.push(result),
                        "flatMap" => self.flatten(&mut out, &result, 1),
                        "filter" if yes => out.push(v.clone()),
                        "some" if yes => return Ok(Bool(true)),
                        "every" if !yes => return Ok(Bool(false)),
                        "find" | "findLast" if yes => return Ok(v.clone()),
                        "findIndex" | "findLastIndex" if yes => return Ok(Num(i as i64)),
                        _ => {}
                    }
                }
                Ok(match key {
                    "map" | "flatMap" | "filter" => self.array(out),
                    "some" | "every" => Bool(key == "every"),
                    "findIndex" | "findLastIndex" => Num(-1),
                    _ => Undef,
                })
            }
            _ => Err(Fault("type")),
        }
    }
}
