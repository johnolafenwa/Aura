use super::*;
fn upsert(pairs: &mut Vec<(Val, Val)>, key: Val, value: Val) {
    if let Some((_, old)) = pairs.iter_mut().find(|p| p.0 == key) {
        *old = value
    } else {
        pairs.push((key, value))
    }
}
impl Vm<'_> {
    pub(super) fn global(&mut self, name: &str, a: &[Val]) -> Run {
        match name {
            "print" => {
                for (i, value) in a.iter().enumerate() {
                    if i > 0 {
                        self.output.push(' ')
                    }
                    self.output.push_str(&self.text(value));
                }
                self.output.push('\n');
                Ok(Undef)
            }
            "String" | "Number" | "Boolean" => {
                exact(a, 1)?;
                match name {
                    "String" => Ok(string(self.text(&a[0]))),
                    "Number" => Ok(Num(a[0].num()?)),
                    _ => Ok(Bool(a[0].truth())),
                }
            }
            "parseInt" => {
                arity(a, 1, 2)?;
                Ok(Num(parse_number(
                    &self.text(&a[0]),
                    a.get(1).unwrap_or(&Num(10)).num()?,
                )?))
            }
            "Map" | "Set" => {
                arity(a, 0, 1)?;
                let set = name == "Set";
                let mut pairs = Vec::new();
                if let Some(source) = a.first() {
                    if set {
                        for v in self.iterable(source)? {
                            upsert(&mut pairs, v.clone(), v)
                        }
                    } else {
                        for (key, v) in self.entries(source)? {
                            upsert(&mut pairs, key, v)
                        }
                    }
                }
                Ok(self.alloc(Heap::Collection { set, pairs }))
            }
            "RegExp" => {
                arity(a, 1, 2)?;
                let source = self.text(&a[0]);
                let flags = a.get(1).map(|v| self.text(v)).unwrap_or_default();
                Ok(self.alloc(Heap::Pattern(Pattern::new(source, flags)?)))
            }
            _ => Err(Fault("type")),
        }
    }
    fn entries(&self, source: &Val) -> Run<Vec<(Val, Val)>> {
        self.array_ref(source.id()?)?
            .iter()
            .map(|v| match self.array_ref(v.id()?)?.as_slice() {
                [k, v] => Ok((k.clone(), v.clone())),
                _ => Err(Fault("type")),
            })
            .collect()
    }
    pub(super) fn method(&mut self, receiver: Val, key: &str, a: &[Val]) -> Run {
        match receiver {
            Builtin("Object") => self.object_op(key, a),
            Builtin("Math") => math(key, a),
            Builtin("Array") => match key {
                "of" => Ok(self.array(a.to_vec())),
                "from" => {
                    exact(a, 1)?;
                    let values = self.iterable(&a[0])?;
                    Ok(self.array(values))
                }
                "isArray" => {
                    exact(a, 1)?;
                    Ok(Bool(
                        matches!(a[0],Object(id)if matches!(self.heap[id],Heap::Array(_))),
                    ))
                }
                _ => Err(Fault("type")),
            },
            Builtin("JSON") => self.json(key, a),
            Builtin("String") if key == "fromCharCode" => {
                let mut text = String::new();
                for v in a {
                    text.push(bounded(v.num()?, 0, 127)? as u8 as char)
                }
                Ok(string(text))
            }
            Str(s) => self.str_op(s, key, a),
            Num(n) => text::number(n, key, a),
            Object(id) => match &self.heap[id] {
                Heap::Collection { .. } => self.collection(id, key, a),
                Heap::Array(_) => self.array_op(id, key, a),
                Heap::Pattern(_) => self.pattern(id, key, a),
                _ => Err(Fault("type")),
            },
            _ => Err(Fault("type")),
        }
    }
    fn object_op(&mut self, key: &str, a: &[Val]) -> Run {
        match key {
            "keys" | "values" | "entries" => {
                exact(a, 1)?;
                let pairs = self.enumerable(&a[0])?;
                let values = pairs
                    .into_iter()
                    .map(|(k, v)| match key {
                        "keys" => Str(k),
                        "values" => v,
                        _ => self.array(vec![Str(k), v]),
                    })
                    .collect();
                Ok(self.array(values))
            }
            "hasOwn" => {
                exact(a, 2)?;
                Ok(Bool(self.lookup(&a[0], &self.text(&a[1]), true)?.is_some()))
            }
            "create" => {
                exact(a, 1)?;
                let proto = if a[0] == Null {
                    None
                } else {
                    Some(self.ordinary(&a[0])?)
                };
                Ok(self.object(proto))
            }
            "getPrototypeOf" => {
                exact(a, 1)?;
                let Heap::Object { proto, .. } = &self.heap[self.ordinary(&a[0])?] else {
                    unreachable!()
                };
                Ok(proto.map(Object).unwrap_or(Null))
            }
            "assign" => {
                arity(a, 1, usize::MAX)?;
                self.ordinary(&a[0])?;
                for source in &a[1..] {
                    for (k, v) in self.enumerable(source)? {
                        self.put(&a[0], k, v)?
                    }
                }
                Ok(a[0].clone())
            }
            "fromEntries" => {
                exact(a, 1)?;
                let out = self.object(None);
                for (k, v) in self.entries(&a[0])? {
                    self.put(&out, self.key(k), v)?
                }
                Ok(out)
            }
            "groupBy" => {
                exact(a, 2)?;
                let items = self.iterable(&a[0])?;
                self.group_by(items, a[1].callback()?, None)
            }
            _ => Err(Fault("type")),
        }
    }
    fn collection(&mut self, id: usize, key: &str, a: &[Val]) -> Run {
        let Heap::Collection { set, pairs } = &mut self.heap[id] else {
            unreachable!()
        };
        let set = *set;
        match key {
            "clear" => {
                exact(a, 0)?;
                pairs.clear();
                Ok(Undef)
            }
            "delete" | "has" | "get" if key != "get" || !set => {
                exact(a, 1)?;
                let found = pairs.iter().position(|p| p.0 == a[0]);
                if key == "get" {
                    return Ok(found.map(|i| pairs[i].1.clone()).unwrap_or(Undef));
                }
                if key == "delete" {
                    if let Some(i) = found {
                        pairs.remove(i);
                    }
                }
                Ok(Bool(found.is_some()))
            }
            "set" | "add" if (key == "add") == set => {
                exact(a, if set { 1 } else { 2 })?;
                upsert(pairs, a[0].clone(), a[usize::from(!set)].clone());
                Ok(Object(id))
            }
            "keys" | "values" | "entries" => {
                exact(a, 0)?;
                let values = pairs
                    .clone()
                    .into_iter()
                    .map(|(k, v)| match key {
                        "keys" => k,
                        "values" => v,
                        _ => self.array(vec![k, v]),
                    })
                    .collect();
                Ok(self.array(values))
            }
            "forEach" => {
                exact(a, 1)?;
                let f = a[0].callback()?;
                for (k, v) in pairs.clone() {
                    self.call(f, Undef, &[v, k, Object(id)])?;
                }
                Ok(Undef)
            }
            "union"
            | "intersection"
            | "difference"
            | "symmetricDifference"
            | "isSubsetOf"
            | "isSupersetOf"
            | "isDisjointFrom"
                if set =>
            {
                exact(a, 1)?;
                let left = pairs.clone();
                let Heap::Collection {
                    set: true,
                    pairs: right,
                } = &self.heap[a[0].id()?]
                else {
                    return Err(Fault("type"));
                };
                match key {
                    "isSubsetOf" => return Ok(Bool(left.iter().all(|p| right.contains(p)))),
                    "isSupersetOf" => return Ok(Bool(right.iter().all(|p| left.contains(p)))),
                    "isDisjointFrom" => return Ok(Bool(left.iter().all(|p| !right.contains(p)))),
                    _ => {}
                }
                let mut pairs = left
                    .iter()
                    .filter(|p| key == "union" || right.contains(p) == (key == "intersection"))
                    .cloned()
                    .collect::<Vec<_>>();
                if matches!(key, "union" | "symmetricDifference") {
                    pairs.extend(right.iter().filter(|p| !left.contains(p)).cloned())
                }
                Ok(self.alloc(Heap::Collection { set, pairs }))
            }
            _ => Err(Fault("type")),
        }
    }
}
fn math(key: &str, a: &[Val]) -> Run {
    let n = match key {
        "abs" | "sqrt" | "sign" => {
            exact(a, 1)?;
            let n = a[0].num()?;
            match key {
                "sqrt" => n.checked_isqrt().ok_or(Fault("range"))?,
                "abs" => n.abs(),
                _ => n.signum(),
            }
        }
        "pow" => {
            exact(a, 2)?;
            a[0].num()?.pow(bounded(a[1].num()?, 0, 31)? as u32)
        }
        "min" | "max" => {
            arity(a, 1, usize::MAX)?;
            let mut x = a[0].num()?;
            for v in &a[1..] {
                let y = v.num()?;
                x = if key == "min" { x.min(y) } else { x.max(y) }
            }
            x
        }
        _ => return Err(Fault("type")),
    };
    Ok(Num(n))
}
