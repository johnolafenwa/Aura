//! The operations on each element.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unary {
    Neg,
    Exp,
    Log,
    Sqrt,
    Tanh,
    Relu,
    Abs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Max,
    Min,
    Greater,
    Equal,
}

/// Calls `$body` with `$f` bound to the function of the operation, so that
/// each operation gets its own loop.
macro_rules! with_unary {
    ($operation:expr, $f:ident => $body:expr) => {
        match $operation {
            Unary::Neg => {
                let $f = |x: f32| -x;
                $body
            }
            Unary::Exp => {
                let $f = |x: f32| f64::from(x).exp() as f32;
                $body
            }
            Unary::Log => {
                let $f = |x: f32| f64::from(x).ln() as f32;
                $body
            }
            Unary::Sqrt => {
                let $f = |x: f32| f64::from(x).sqrt() as f32;
                $body
            }
            Unary::Tanh => {
                let $f = |x: f32| f64::from(x).tanh() as f32;
                $body
            }
            Unary::Relu => {
                let $f = |x: f32| if x > 0.0 { x } else { 0.0 };
                $body
            }
            Unary::Abs => {
                let $f = |x: f32| x.abs();
                $body
            }
        }
    };
}

/// The same for operations with two inputs.
macro_rules! with_binary {
    ($operation:expr, $f:ident => $body:expr) => {
        match $operation {
            Binary::Add => {
                let $f = |a: f32, b: f32| a + b;
                $body
            }
            Binary::Sub => {
                let $f = |a: f32, b: f32| a - b;
                $body
            }
            Binary::Mul => {
                let $f = |a: f32, b: f32| a * b;
                $body
            }
            Binary::Div => {
                let $f = |a: f32, b: f32| a / b;
                $body
            }
            Binary::Max => {
                let $f = |a: f32, b: f32| if a > b { a } else { b };
                $body
            }
            Binary::Min => {
                let $f = |a: f32, b: f32| if a < b { a } else { b };
                $body
            }
            Binary::Greater => {
                let $f = |a: f32, b: f32| f32::from(u8::from(a > b));
                $body
            }
            Binary::Equal => {
                let $f = |a: f32, b: f32| f32::from(u8::from(a == b));
                $body
            }
        }
    };
}

impl Unary {
    pub fn name(self) -> &'static str {
        match self {
            Unary::Neg => "neg",
            Unary::Exp => "exp",
            Unary::Log => "log",
            Unary::Sqrt => "sqrt",
            Unary::Tanh => "tanh",
            Unary::Relu => "relu",
            Unary::Abs => "abs",
        }
    }

    pub fn apply(self, x: f32) -> f32 {
        with_unary!(self, f => f(x))
    }
}

impl Binary {
    pub fn name(self) -> &'static str {
        match self {
            Binary::Add => "add",
            Binary::Sub => "sub",
            Binary::Mul => "mul",
            Binary::Div => "div",
            Binary::Max => "max",
            Binary::Min => "min",
            Binary::Greater => "greater",
            Binary::Equal => "equal",
        }
    }

    /// Whether the order of the inputs does not matter.
    pub fn commutes(self) -> bool {
        matches!(
            self,
            Binary::Add | Binary::Mul | Binary::Max | Binary::Min | Binary::Equal
        )
    }

    pub fn apply(self, a: f32, b: f32) -> f32 {
        with_binary!(self, f => f(a, b))
    }
}
