use super::*;
use std::fmt::Write;

fn quote(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\0'..='\x1f' => write!(out, "\\u{:04x}", c as u8).unwrap(),
            _ => out.push(c),
        }
    }
    out.push('"')
}
fn omit(v: &Val) -> bool {
    matches!(v, Undef | Val::Function(_) | Builtin(_))
}
impl Vm<'_> {
    fn encode(&self, v: &Val, out: &mut String, path: &mut Vec<usize>) -> Run<()> {
        match v {
            Str(s) => quote(out, s),
            Num(n) => write!(out, "{n}").unwrap(),
            Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Object(id) => {
                ensure(!path.contains(id), "cycle")?;
                path.push(*id);
                match &self.heap[*id] {
                    Heap::Object { pairs, .. } => {
                        out.push('{');
                        let mut first = true;
                        for (k, v) in pairs {
                            if omit(v) {
                                continue;
                            }
                            if !first {
                                out.push(',')
                            }
                            first = false;
                            quote(out, k);
                            out.push(':');
                            self.encode(v, out, path)?;
                        }
                        out.push('}');
                    }
                    Heap::Array(items) => {
                        out.push('[');
                        for (i, value) in items.iter().enumerate() {
                            if i > 0 {
                                out.push(',')
                            }
                            self.encode(value, out, path)?;
                        }
                        out.push(']');
                    }
                    _ => out.push_str("{}"),
                }
                path.pop();
            }
            _ => out.push_str("null"),
        }
        Ok(())
    }
    pub(super) fn json(&mut self, key: &str, args: &[Val]) -> Run {
        match key {
            "stringify" => {
                exact(args, 1)?;
                if omit(&args[0]) {
                    return Ok(Undef);
                }
                let mut text = String::new();
                self.encode(&args[0], &mut text, &mut vec![])?;
                Ok(string(text))
            }
            "parse" => {
                exact(args, 1)?;
                let s = self.text(&args[0]);
                let mut input = Reader(&s);
                let value = input.value(self)?;
                input.space();
                ensure(input.0.is_empty(), "json")?;
                Ok(value)
            }
            _ => Err(Fault("type")),
        }
    }
}

struct Reader<'a>(&'a str);
impl Reader<'_> {
    fn space(&mut self) {
        self.0 = self.0.trim_start_matches([' ', '\n', '\r', '\t'])
    }
    fn eat(&mut self, start: &str) -> bool {
        if let Some(rest) = self.0.strip_prefix(start) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
    fn byte(&mut self) -> Run<u8> {
        let ch = *self.0.as_bytes().first().ok_or(Fault("json"))?;
        self.0 = &self.0[1..];
        Ok(ch)
    }
    fn quoted(&mut self) -> Run<S> {
        ensure(self.eat("\""), "json")?;
        let mut s = String::new();
        loop {
            match self.byte()? {
                b'"' => return Ok(s.into()),
                b'\\' => s.push(match self.byte()? {
                    c @ (b'"' | b'\\' | b'/') => c as char,
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'b' => '\x08',
                    b'f' => '\x0c',
                    b'u' => {
                        let code = self.0.get(..4).ok_or(Fault("json"))?;
                        ensure(code.bytes().all(|b| b.is_ascii_hexdigit()), "json")?;
                        let b = u8::from_str_radix(code, 16).map_err(|_| Fault("json"))?;
                        ensure(b <= 127, "json")?;
                        self.0 = &self.0[4..];
                        b as char
                    }
                    _ => return Err(Fault("json")),
                }),
                c if c >= 32 => s.push(c as char),
                _ => return Err(Fault("json")),
            }
        }
    }
    fn value(&mut self, vm: &mut Vm<'_>) -> Run {
        self.space();
        if self.eat("null") {
            return Ok(Null);
        }
        if self.eat("true") {
            return Ok(Bool(true));
        }
        if self.eat("false") {
            return Ok(Bool(false));
        }
        if self.0.starts_with('"') {
            return Ok(Str(self.quoted()?));
        }
        if self.eat("{") {
            self.space();
            let out = vm.object(None);
            if !self.eat("}") {
                loop {
                    self.space();
                    let k = self.quoted()?;
                    self.space();
                    ensure(self.eat(":"), "json")?;
                    let v = self.value(vm)?;
                    vm.put(&out, k, v)?;
                    self.space();
                    if self.eat("}") {
                        break;
                    }
                    ensure(self.eat(","), "json")?;
                }
            }
            return Ok(out);
        }
        if self.eat("[") {
            self.space();
            let mut a = Vec::new();
            if !self.eat("]") {
                loop {
                    a.push(self.value(vm)?);
                    self.space();
                    if self.eat("]") {
                        break;
                    }
                    ensure(self.eat(","), "json")?;
                }
            }
            return Ok(vm.array(a));
        }
        let start = self.0;
        self.eat("-");
        if !self.eat("0") {
            let n = self.0.bytes().take_while(u8::is_ascii_digit).count();
            ensure(n > 0, "json")?;
            self.0 = &self.0[n..];
        }
        let n = start[..start.len() - self.0.len()]
            .parse()
            .map_err(|_| Fault("json"))?;
        Ok(Num(n))
    }
}
