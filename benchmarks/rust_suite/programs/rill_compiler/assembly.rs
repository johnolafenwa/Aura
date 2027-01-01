// Encode byte offsets, relocate forward references, then independently
// decode instruction boundaries before resolving the jump destinations.
use super::*;

const OPERATORS: &[Operator] = &[
    Add, Sub, Mul, Div, Rem, Eq, Ne, Lt, Le, Gt, Ge, And, Or, Not, Neg, Pos,
];
const BUILTINS: &[Builtin] = &[
    Builtin::Abs,
    Builtin::Min,
    Builtin::Max,
    Builtin::Clamp,
    Builtin::Sign,
    Builtin::Gcd,
    Builtin::Pow,
    Builtin::Even,
    Builtin::Number,
];

fn encode(listing: &[Op]) -> (Vec<u8>, Vec<usize>) {
    let mut bytes = Vec::new();
    let mut offsets = Vec::with_capacity(listing.len());
    let mut relocations = Vec::new();
    for &op in listing {
        offsets.push(bytes.len());
        match op {
            Op::Push(Bool, b) => bytes.push(b as u8),
            Op::Push(Int, n) => {
                if let Ok(short) = i8::try_from(n) {
                    bytes.extend([2, short as u8]);
                } else {
                    bytes.push(3);
                    bytes.extend(n.to_le_bytes());
                }
            }
            Op::Load(slot) | Op::Store(slot) => {
                let base = if matches!(op, Op::Load(_)) { 4 } else { 6 };
                if let Ok(index) = u8::try_from(slot) {
                    bytes.extend([base, index])
                } else {
                    bytes.push(base + 1);
                    bytes.extend(u32::try_from(slot).unwrap().to_le_bytes());
                }
            }
            Op::Unary(op) => bytes.extend([8, op as u8]),
            Op::Binary(op) => bytes.extend([9, op as u8]),
            Op::Call(Callable::Builtin(op)) => bytes.extend([10, op as u8]),
            Op::Call(Callable::User(index)) => {
                bytes.push(11);
                bytes.extend(u32::try_from(index).unwrap().to_le_bytes());
            }
            Op::Print(Int) => bytes.push(12),
            Op::Print(Bool) => bytes.push(13),
            Op::Assert => bytes.push(14),
            Op::Return => bytes.push(15),
            Op::Jump(to) | Op::False(to) => {
                bytes.push(if matches!(op, Op::Jump(_)) { 16 } else { 17 });
                relocations.push((bytes.len(), to));
                bytes.extend([0; 4]);
            }
        }
    }
    for (slot, target) in relocations {
        let address = u32::try_from(offsets[target]).unwrap();
        bytes[slot..slot + 4].copy_from_slice(&address.to_le_bytes());
    }
    (bytes, offsets)
}

struct Reader<'a> {
    bytes: &'a [u8],
    cursor: usize,
}
impl Reader<'_> {
    fn read<const N: usize>(&mut self) -> [u8; N] {
        let start = self.cursor;
        self.cursor += N;
        self.bytes[start..self.cursor].try_into().unwrap()
    }
    fn byte(&mut self) -> u8 {
        self.read::<1>()[0]
    }
    fn index(&mut self) -> usize {
        u32::from_le_bytes(self.read()) as usize
    }
    fn instruction(&mut self) -> Op {
        match self.byte() {
            tag @ (0 | 1) => Op::Push(Bool, tag as i64),
            2 => Op::Push(Int, self.byte() as i8 as i64),
            3 => Op::Push(Int, i64::from_le_bytes(self.read())),
            4 => Op::Load(self.byte() as usize),
            5 => Op::Load(self.index()),
            6 => Op::Store(self.byte() as usize),
            7 => Op::Store(self.index()),
            8 => Op::Unary(OPERATORS[self.byte() as usize]),
            9 => Op::Binary(OPERATORS[self.byte() as usize]),
            10 => Op::Call(Callable::Builtin(BUILTINS[self.byte() as usize])),
            11 => Op::Call(Callable::User(self.index())),
            12 => Op::Print(Int),
            13 => Op::Print(Bool),
            14 => Op::Assert,
            15 => Op::Return,
            16 => Op::Jump(self.index()),
            17 => Op::False(self.index()),
            _ => panic!("unknown Rill opcode"),
        }
    }
}

fn validate(code: &[Op], signatures: &[Signature]) {
    let mut heights = vec![None; code.len()];
    let mut work = vec![(0, 0usize)];
    while let Some((pc, height)) = work.pop() {
        if let Some(known) = heights[pc] {
            assert_eq!(known, height, "inconsistent stack height at join");
            continue;
        }
        heights[pc] = Some(height);
        let (pop, push) = match code[pc] {
            Op::Push(..) | Op::Load(_) => (0, 1),
            Op::Store(_) | Op::Print(_) | Op::Assert | Op::False(_) => (1, 0),
            Op::Unary(_) => (1, 1),
            Op::Binary(_) => (2, 1),
            Op::Jump(_) => (0, 0),
            Op::Return => {
                assert_eq!(height, 1);
                (1, 0)
            }
            Op::Call(c) => (c.signature(signatures).0.len(), 1),
        };
        let after = height.checked_sub(pop).expect("stack underflow") + push;
        for target in code[pc].targets(pc) {
            work.push((target, after))
        }
    }
    assert!(heights.iter().all(Option::is_some));
}

pub(super) fn assemble(listing: &[Op], signatures: &[Signature]) -> Vec<Op> {
    let (bytes, offsets) = encode(listing);
    let mut reader = Reader {
        bytes: &bytes,
        cursor: 0,
    };
    let mut decoded = Vec::with_capacity(listing.len());
    while reader.cursor < bytes.len() {
        assert_eq!(offsets[decoded.len()], reader.cursor);
        let mut op = reader.instruction();
        if let Op::Jump(address) | Op::False(address) = &mut op {
            *address = offsets.binary_search(address).expect("jump into operand");
        }
        decoded.push(op);
    }
    assert_eq!(decoded, listing);
    validate(&decoded, signatures);
    decoded
}
