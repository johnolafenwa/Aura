use super::*;
use std::iter::Peekable;
use std::str::Bytes;

pub(super) struct Pattern {
    pub source: String,
    pub flags: String,
    anchored: bool,
    end: bool,
    atoms: Vec<(u128, u8)>,
}
fn bit(c: u8) -> u128 {
    1u128 << c
}
fn bits(test: impl Fn(u8) -> bool) -> u128 {
    (0..=127).filter(|&c| test(c)).fold(0, |b, c| b | bit(c))
}
fn folded(mut mask: u128, ignore_case: bool) -> u128 {
    if ignore_case {
        for b in b'a'..=b'z' {
            let pair = bit(b) | bit(b.to_ascii_uppercase());
            if mask & pair != 0 {
                mask |= pair
            }
        }
    }
    mask
}
fn escape(it: &mut Peekable<Bytes<'_>>) -> Run<u128> {
    let c = it.next().ok_or(Fault("pattern"))?;
    let m = match c {
        b'n' => return Ok(bit(b'\n')),
        b't' => return Ok(bit(b'\t')),
        b'r' => return Ok(bit(b'\r')),
        b'd' | b'D' => bits(|b| b.is_ascii_digit()),
        b'w' | b'W' => bits(|b| b.is_ascii_alphanumeric() || b == b'_'),
        b's' | b'S' => bits(|b| matches!(b, b' ' | b'\n' | b'\t' | b'\r')),
        _ if c.is_ascii_punctuation() => return Ok(bit(c)),
        _ => return Err(Fault("pattern")),
    };
    Ok(if c.is_ascii_uppercase() { !m } else { m })
}
fn endpoint(it: &mut Peekable<Bytes<'_>>) -> Run<u128> {
    match it.next() {
        Some(b'\\') => escape(it),
        Some(b'-' | b']') | None => Err(Fault("pattern")),
        Some(c) => Ok(bit(c)),
    }
}
fn class(it: &mut Peekable<Bytes<'_>>, ignore_case: bool) -> Run<u128> {
    let neg = it.next_if_eq(&b'^').is_some();
    let mut m = 0;
    while it.next_if_eq(&b']').is_none() {
        let a = endpoint(it)?;
        if it.next_if_eq(&b'-').is_some() {
            let b = endpoint(it)?;
            ensure(
                a.is_power_of_two() && b.is_power_of_two() && a <= b,
                "pattern",
            )?;
            for i in a.trailing_zeros()..=b.trailing_zeros() {
                m |= bit(i as u8)
            }
        } else {
            m |= a
        }
    }
    ensure(m != 0, "pattern")?;
    m = folded(m, ignore_case);
    Ok(if neg { !m } else { m })
}
impl Pattern {
    pub(super) fn new(source: String, flags: String) -> Run<Self> {
        ensure(matches!(flags.as_str(), "" | "i"), "pattern")?;
        let ignore_case = flags == "i";
        let mut it = source.bytes().peekable();
        let anchored = it.next_if_eq(&b'^').is_some();
        let mut end = false;
        let mut atoms = vec![];
        while let Some(c) = it.next() {
            let mask = match c {
                b'$' if it.peek().is_none() => {
                    end = true;
                    break;
                }
                b'[' => class(&mut it, ignore_case)?,
                b'\\' => escape(&mut it)?,
                b'.' => !(bit(b'\r') | bit(b'\n')),
                _ if b"^$]?*+(){}|".contains(&c) => return Err(Fault("pattern")),
                _ => bit(c),
            };
            let quant = it.next_if(|b| b"?*+".contains(b)).unwrap_or(0);
            atoms.push((folded(mask, ignore_case), quant));
        }
        Ok(Self {
            source,
            flags,
            anchored,
            end,
            atoms,
        })
    }
    // Row i stores the longest end when the remaining suffix of
    // the expression starts at i. Empty suffixes only obey the end anchor.
    fn ends(&self, text: &str) -> Vec<Option<usize>> {
        let n = text.len();
        let mut row: Vec<_> = (0..=n)
            .map(|i| (!self.end || i == n).then_some(i))
            .collect();
        let mut next = vec![None; n + 1];
        for &(mask, q) in self.atoms.iter().rev() {
            for i in (0..=n).rev() {
                let mut best = if matches!(q, b'?' | b'*') {
                    row[i]
                } else {
                    None
                };
                if i < n && mask & bit(text.as_bytes()[i]) != 0 {
                    best = best.max(row[i + 1]);
                    if matches!(q, b'*' | b'+') {
                        best = best.max(next[i + 1])
                    }
                }
                next[i] = best;
            }
            std::mem::swap(&mut row, &mut next);
        }
        if self.anchored {
            row.truncate(1)
        }
        row
    }
}
impl Vm<'_> {
    pub(super) fn pattern(&mut self, id: usize, key: &str, a: &[Val]) -> Run {
        ensure(matches!(key, "test" | "exec" | "findAll"), "type")?;
        exact(a, 1)?;
        let Heap::Pattern(pattern) = &self.heap[id] else {
            unreachable!()
        };
        let text = self.text(&a[0]);
        let mut matches = pattern
            .ends(&text)
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|j| (i, j)));
        match key {
            "test" => Ok(Bool(matches.next().is_some())),
            "exec" => {
                let Some((i, j)) = matches.next() else {
                    return Ok(Null);
                };
                let out = self.object(None);
                self.put(&out, "match".into(), string(&text[i..j]))?;
                self.put(&out, "index".into(), Num(i as i64))?;
                self.put(&out, "end".into(), Num(j as i64))?;
                Ok(out)
            }
            _ => {
                let mut start = 0;
                let mut out = vec![];
                for (i, j) in matches {
                    if i >= start {
                        out.push(string(&text[i..j]));
                        start = j.max(i + 1);
                    }
                }
                Ok(self.array(out))
            }
        }
    }
}
