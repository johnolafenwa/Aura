//! The types of tensors and their shapes.

/// How many numbers a block of a block type holds.
pub const BLOCK: usize = 32;

/// The largest size, and the most numbers in a tensor.
pub const MOST_NUMBERS: u64 = 1_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    F32,
    F16,
    BF16,
    I8,
    Q8_0,
    Q4_0,
}

impl Kind {
    /// All types in the order of the table in the specification.
    pub const ALL: [Kind; 6] = [
        Kind::F32,
        Kind::F16,
        Kind::BF16,
        Kind::I8,
        Kind::Q8_0,
        Kind::Q4_0,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::F32 => "f32",
            Kind::F16 => "f16",
            Kind::BF16 => "bf16",
            Kind::I8 => "i8",
            Kind::Q8_0 => "q8_0",
            Kind::Q4_0 => "q4_0",
        }
    }

    pub fn from_name(name: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn dtype(self) -> Option<&'static str> {
        match self {
            Kind::F32 => Some("F32"),
            Kind::F16 => Some("F16"),
            Kind::BF16 => Some("BF16"),
            Kind::I8 => Some("I8"),
            Kind::Q8_0 | Kind::Q4_0 => None,
        }
    }

    pub fn from_dtype(dtype: &str) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|kind| kind.dtype() == Some(dtype))
    }

    pub fn gguf_number(self) -> u32 {
        match self {
            Kind::F32 => 0,
            Kind::F16 => 1,
            Kind::BF16 => 30,
            Kind::I8 => 24,
            Kind::Q8_0 => 8,
            Kind::Q4_0 => 2,
        }
    }

    pub fn from_gguf_number(number: u32) -> Option<Kind> {
        Kind::ALL
            .into_iter()
            .find(|kind| kind.gguf_number() == number)
    }

    /// The value of `general.file_type`.
    pub fn file_type(self) -> Option<u32> {
        match self {
            Kind::F32 => Some(0),
            Kind::F16 => Some(1),
            Kind::BF16 => Some(32),
            Kind::I8 => None,
            Kind::Q8_0 => Some(7),
            Kind::Q4_0 => Some(2),
        }
    }

    pub fn is_block(self) -> bool {
        matches!(self, Kind::Q8_0 | Kind::Q4_0)
    }

    /// The numbers and the bytes of the smallest part that stands alone.
    pub fn unit(self) -> (usize, usize) {
        match self {
            Kind::F32 => (1, 4),
            Kind::F16 | Kind::BF16 => (1, 2),
            Kind::I8 => (1, 1),
            Kind::Q8_0 => (BLOCK, 34),
            Kind::Q4_0 => (BLOCK, 18),
        }
    }

    /// The bytes of `count` numbers, which are whole blocks.
    pub fn bytes(self, count: u64) -> u64 {
        let (numbers, bytes) = self.unit();
        count / numbers as u64 * bytes as u64
    }

    /// Whether a tensor of this shape can have this type.
    pub fn fits(self, shape: &[u64]) -> bool {
        !self.is_block()
            || shape
                .last()
                .is_some_and(|size| size.is_multiple_of(BLOCK as u64))
    }
}

/// How many numbers a shape holds, or none if there are too many. Sizes of 0 don't
/// make room for larger ones.
pub fn count_numbers(shape: &[u64]) -> Option<u64> {
    let mut product: u64 = 1;
    for &size in shape.iter().filter(|&&size| size != 0) {
        product = product
            .checked_mul(size)
            .filter(|&product| product <= MOST_NUMBERS)?;
    }
    Some(if shape.contains(&0) { 0 } else { product })
}

pub fn shape_text(shape: &[u64]) -> String {
    if shape.is_empty() {
        return "scalar".to_owned();
    }
    let sizes: Vec<String> = shape.iter().map(u64::to_string).collect();
    sizes.join("x")
}
