//! Runs a small program of enum instructions on a stack.
enum Op {
    Push(i64),
    Load(usize),
    Store(usize),
    Add,
    Less,
    JumpIfFalse(usize),
    Jump(usize),
    Halt,
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let code = vec![
        Op::Load(0),
        Op::Push(n),
        Op::Less,
        Op::JumpIfFalse(13),
        Op::Load(1),
        Op::Load(0),
        Op::Add,
        Op::Store(1),
        Op::Load(0),
        Op::Push(1),
        Op::Add,
        Op::Store(0),
        Op::Jump(0),
        Op::Halt,
    ];
    let mut stack: Vec<i64> = Vec::new();
    let mut slots = vec![0, 0];
    let mut at = 0;
    let mut steps = 0;
    loop {
        steps += 1;
        let mut next = at + 1;
        match &code[at] {
            Op::Push(value) => stack.push(*value),
            Op::Load(slot) => stack.push(slots[*slot]),
            Op::Store(slot) => slots[*slot] = stack.pop().unwrap(),
            Op::Add => {
                let right = stack.pop().unwrap();
                let left = stack.pop().unwrap();
                stack.push(left + right);
            }
            Op::Less => {
                let right = stack.pop().unwrap();
                let left = stack.pop().unwrap();
                stack.push((left < right) as i64);
            }
            Op::JumpIfFalse(target) => {
                if stack.pop().unwrap() == 0 {
                    next = *target;
                }
            }
            Op::Jump(target) => next = *target,
            Op::Halt => break,
        }
        at = next;
    }
    println!("enum_bytecode_loop n={n} total={} steps={steps}", slots[1]);
}
