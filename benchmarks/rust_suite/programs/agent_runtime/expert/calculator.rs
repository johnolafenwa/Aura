//! The `calc` tool: arithmetic in 64-bit floats, done as the text is read.

use crate::value::{number, Object, Value};

const DEEPEST: usize = 50;

/// The value of an expression, or the detail of the first fault.
pub fn calculate(text: &str, variables: &Object) -> Result<f64, String> {
    let mut calculator = Calculator {
        text,
        at: 0,
        depth: 0,
        variables,
    };
    let result = calculator.sum()?;
    if calculator.peek().is_some() {
        return calculator.syntax();
    }
    number(result).ok_or_else(|| "number".to_string())
}

struct Calculator<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
    variables: &'a Object,
}

/// The floor without a negative zero.
fn floor(x: f64) -> f64 {
    x.floor() + 0.0
}

impl<'a> Calculator<'a> {
    /// The byte where the next token starts.
    fn peek(&mut self) -> Option<u8> {
        let rest = &self.text.as_bytes()[self.at..];
        let blanks = rest.iter().take_while(|&&b| crate::text::is_space(b));
        self.at += blanks.count();
        self.text.as_bytes().get(self.at).copied()
    }

    fn take(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        self.at += usize::from(found);
        found
    }

    fn syntax<T>(&self) -> Result<T, String> {
        Err(format!("syntax at {}", self.at))
    }

    fn sum(&mut self) -> Result<f64, String> {
        let mut left = self.product()?;
        loop {
            if self.take(b'+') {
                left += self.product()?;
            } else if self.take(b'-') {
                left -= self.product()?;
            } else {
                return Ok(left);
            }
        }
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut left = self.factor()?;
        loop {
            if self.take(b'*') {
                left *= self.factor()?;
            } else if self.take(b'/') {
                left /= self.factor()?;
            } else if self.take(b'%') {
                let right = self.factor()?;
                left -= floor(left / right) * right;
            } else {
                return Ok(left);
            }
        }
    }

    /// Reads what stands inside a sign, a bracket or a power.
    fn deeper<T>(&mut self, read: fn(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.depth += 1;
        let result = read(self)?;
        self.depth -= 1;
        Ok(result)
    }

    fn factor(&mut self) -> Result<f64, String> {
        if self.depth >= DEEPEST {
            return Err("depth".to_string());
        }
        if self.take(b'-') {
            return Ok(-self.deeper(Self::factor)?);
        }
        let base = self.atom()?;
        if !self.take(b'^') {
            return Ok(base);
        }
        let exponent = self.deeper(Self::factor)?;
        if exponent.fract() != 0.0 || !(-64.0..=64.0).contains(&exponent) {
            return Err("exponent".to_string());
        }
        let mut power = 1.0;
        for _ in 0..exponent.abs() as u32 {
            power *= base;
        }
        Ok(if exponent < 0.0 { 1.0 / power } else { power })
    }

    fn skip_while(&mut self, wanted: fn(&u8) -> bool) -> &'a str {
        let start = self.at;
        let rest = &self.text.as_bytes()[start..];
        self.at += rest.iter().take_while(|byte| wanted(byte)).count();
        &self.text[start..self.at]
    }

    fn atom(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(b'0'..=b'9') => self.number(),
            Some(b'(') => {
                self.at += 1;
                let inner = self.deeper(Self::sum)?;
                if !self.take(b')') {
                    return self.syntax();
                }
                Ok(inner)
            }
            Some(b'a'..=b'z' | b'A'..=b'Z' | b'_') => {
                let name = self.skip_while(|b| b.is_ascii_alphanumeric() || *b == b'_');
                if self.take(b'(') {
                    return self.function(name);
                }
                match self.variables.get(name) {
                    Some(Value::Int(int)) => Ok(*int as f64),
                    Some(Value::Float(float)) => Ok(*float),
                    _ => Err(format!("unknown {name}")),
                }
            }
            _ => self.syntax(),
        }
    }

    fn number(&mut self) -> Result<f64, String> {
        let start = self.at;
        self.skip_while(u8::is_ascii_digit);
        if self.text.as_bytes().get(self.at) == Some(&b'.') {
            self.at += 1;
            if self.skip_while(u8::is_ascii_digit).is_empty() {
                return self.syntax();
            }
        }
        Ok(self.text[start..self.at]
            .parse()
            .expect("digits are a float"))
    }

    /// A call of a function, from after its `(`.
    fn function(&mut self, name: &str) -> Result<f64, String> {
        let is_many = matches!(name, "min" | "max");
        if !is_many && !matches!(name, "sqrt" | "abs" | "floor" | "ceil" | "round") {
            return Err(format!("unknown {name}"));
        }
        let mut args = vec![self.deeper(Self::sum)?];
        while self.take(b',') {
            args.push(self.deeper(Self::sum)?);
        }
        if !self.take(b')') {
            return self.syntax();
        }
        if !is_many && args.len() != 1 {
            return Err(format!("arguments of {name}"));
        }
        let x = args[0];
        let best = |better: fn(f64, f64) -> bool| {
            args.iter().fold(
                x,
                |best, &next| if better(next, best) { next } else { best },
            )
        };
        Ok(match name {
            "sqrt" => x.sqrt(),
            "abs" => x.abs(),
            "floor" => floor(x),
            "ceil" => 0.0 - floor(-x),
            "round" => floor(x + 0.5),
            "min" => best(|next, best| next < best),
            _ => best(|next, best| next > best),
        })
    }
}
