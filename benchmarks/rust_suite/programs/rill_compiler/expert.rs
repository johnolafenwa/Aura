// Same grammar and source tools, with a register backend. Compare-and-
// branch instructions consume source operands directly. A call lays out
// its arguments in the first registers of the callee's frame.
include!("driver.rs");

type Reg = u32;
#[derive(Clone, Copy)]
enum Instruction {
    Constant(Reg, i64),
    Copy(Reg, Reg),
    Unary(Operator, Reg, Reg),
    Binary(Operator, Reg, Reg, Reg),
    Branch(Operator, Reg, Reg, bool, u32),
    Test(Reg, bool, u32),
    Jump(u32),
    Builtin(Builtin, Reg, [Reg; 3]),
    Call(Reg, u32, Reg),
    Print(Reg, Type),
    Assert(Reg),
    Return(Reg),
}

struct Cycle {
    start: u32,
    breaks: Vec<usize>,
}

struct Emitter<'a, 's> {
    tree: &'a Tree<'s>,
    code: Vec<Instruction>,
    loops: Vec<Cycle>,
    next: Reg,
    size: Reg,
}

impl Emitter<'_, '_> {
    fn reserve(&mut self, count: Reg) -> Reg {
        let first = self.next;
        self.next += count;
        self.size = self.size.max(self.next);
        first
    }
    fn emit(&mut self, op: Instruction) {
        self.code.push(op)
    }
    fn here(&self) -> u32 {
        self.code.len() as u32
    }
    fn patch(&mut self, positions: &[usize]) {
        let end = self.here();
        for &at in positions {
            match &mut self.code[at] {
                Instruction::Branch(_, _, _, _, address)
                | Instruction::Test(_, _, address)
                | Instruction::Jump(address) => *address = end,
                _ => unreachable!(),
            }
        }
    }
    fn operand(&mut self, id: Id) -> Reg {
        if let Node::Variable(_, slot) = self.tree[id].node {
            return slot as Reg;
        }
        let reg = self.reserve(1);
        self.assign(id, reg);
        reg
    }
    fn condition(&mut self, id: Id, truth: bool, branches: &mut Vec<usize>) {
        let mark = self.next;
        match self.tree[id].node {
            Node::Prefix(Not, arg) => self.condition(arg, !truth, branches),
            Node::Binary(op @ (And | Or), left, right) => {
                if (op == Or) == truth {
                    self.condition(left, truth, branches);
                    self.condition(right, truth, branches);
                } else {
                    let mut fall_through = Vec::new();
                    self.condition(left, !truth, &mut fall_through);
                    self.condition(right, truth, branches);
                    self.patch(&fall_through);
                }
            }
            Node::Binary(op @ (Eq | Ne | Lt | Le | Gt | Ge), left, right) => {
                let a = self.operand(left);
                let b = self.operand(right);
                branches.push(self.code.len());
                self.emit(Instruction::Branch(op, a, b, truth, 0));
            }
            Node::Literal(n) => {
                if (n != 0) == truth {
                    branches.push(self.code.len());
                    self.emit(Instruction::Jump(0));
                }
            }
            _ => {
                let reg = self.operand(id);
                branches.push(self.code.len());
                self.emit(Instruction::Test(reg, truth, 0));
            }
        }
        self.next = mark;
    }
    fn assign(&mut self, id: Id, dst: Reg) {
        let mark = self.next;
        let tree = self.tree;
        match &tree[id].node {
            Node::Literal(n) => self.emit(Instruction::Constant(dst, *n)),
            Node::Variable(_, slot) => {
                if dst != *slot as Reg {
                    self.emit(Instruction::Copy(dst, *slot as Reg))
                }
            }
            Node::Prefix(op, arg) => {
                let src = self.operand(*arg);
                self.emit(Instruction::Unary(*op, dst, src));
            }
            Node::Binary(op @ (And | Or), left, right) => {
                let mut skip = Vec::new();
                let short = *op == Or;
                self.condition(*left, short, &mut skip);
                self.assign(*right, dst);
                let end = self.code.len();
                self.emit(Instruction::Jump(0));
                self.patch(&skip);
                self.emit(Instruction::Constant(dst, short as i64));
                self.patch(&[end]);
            }
            Node::Binary(op, left, right) => {
                let a = self.operand(*left);
                let b = self.operand(*right);
                self.emit(Instruction::Binary(*op, dst, a, b));
            }
            Node::Choose(test, yes, no) => {
                let mut skip = Vec::new();
                self.condition(*test, false, &mut skip);
                self.assign(*yes, dst);
                let end = self.code.len();
                self.emit(Instruction::Jump(0));
                self.patch(&skip);
                self.assign(*no, dst);
                self.patch(&[end]);
            }
            Node::Call(_, args, Callable::Builtin(op)) => {
                let mut registers = [0; 3];
                for (i, &arg) in args.iter().enumerate() {
                    registers[i] = self.operand(arg)
                }
                self.emit(Instruction::Builtin(*op, dst, registers))
            }
            Node::Call(_, args, Callable::User(index)) => {
                let base = self.reserve(args.len() as Reg);
                for (i, &arg) in args.iter().enumerate() {
                    self.assign(arg, base + i as Reg)
                }
                self.emit(Instruction::Call(dst, *index as u32, base));
            }
        }
        self.next = mark;
    }
    fn block(&mut self, body: &Block) {
        let mark = self.next;
        for statement in body {
            match statement {
                Stmt::Declare(binding, value) => self.assign(*value, binding.slot as Reg),
                Stmt::Assign(_, slot, None, value) => self.assign(*value, *slot as Reg),
                Stmt::Assign(_, slot, Some(op), value) => {
                    let rhs = self.operand(*value);
                    let lhs = *slot as Reg;
                    self.emit(Instruction::Binary(*op, lhs, lhs, rhs));
                }
                Stmt::Print(value) => {
                    let src = self.operand(*value);
                    self.emit(Instruction::Print(src, self.tree[*value].ty));
                }
                Stmt::Assert(value) => {
                    let src = self.operand(*value);
                    self.emit(Instruction::Assert(src))
                }
                Stmt::Return(value) => {
                    let src = self.operand(*value);
                    self.emit(Instruction::Return(src));
                    self.next = mark;
                    break;
                }
                Stmt::Block(body) => self.block(body),
                Stmt::If(test, yes, no) => {
                    let mut skip = Vec::new();
                    self.condition(*test, false, &mut skip);
                    self.block(yes);
                    if let Some(no) = no {
                        let end = self.code.len();
                        self.emit(Instruction::Jump(0));
                        self.patch(&skip);
                        self.block(no);
                        self.patch(&[end]);
                    } else {
                        self.patch(&skip)
                    }
                }
                Stmt::While(test, body) => {
                    let start = self.here();
                    let mut breaks = Vec::new();
                    self.condition(*test, false, &mut breaks);
                    self.loops.push(Cycle { start, breaks });
                    self.block(body);
                    self.emit(Instruction::Jump(start));
                    let labels = self.loops.pop().unwrap();
                    self.patch(&labels.breaks);
                }
                Stmt::Break => {
                    self.loops.last_mut().unwrap().breaks.push(self.code.len());
                    self.emit(Instruction::Jump(0));
                    break;
                }
                Stmt::Continue => {
                    self.emit(Instruction::Jump(self.loops.last().unwrap().start));
                    break;
                }
            }
            self.next = mark;
        }
    }
}

struct Code {
    instructions: Vec<Instruction>,
    size: usize,
}

fn compile(program: Program) -> Outcome<Machine> {
    let mut functions = Vec::with_capacity(program.functions.len());
    let mut largest = 0;
    for mut f in program.functions {
        semantics::fold(&mut f.expressions);
        let first = f.slots.len() as Reg;
        let mut emitter = Emitter {
            tree: &f.expressions,
            code: Vec::with_capacity(f.expressions.len()),
            loops: vec![],
            next: first,
            size: first,
        };
        emitter.block(&f.body);
        largest = largest.max(emitter.size);
        functions.push(Code {
            instructions: emitter.code,
            size: emitter.size as usize,
        });
    }
    Ok(Machine {
        functions,
        registers: vec![0; largest as usize],
    })
}

struct Machine {
    functions: Vec<Code>,
    registers: Vec<i64>,
}

impl Machine {
    fn call(&mut self, function: usize, arguments: &[i64]) -> Outcome<i64> {
        self.registers[..arguments.len()].copy_from_slice(arguments);
        execute(&self.functions, &mut self.registers, function, 0, 1)
    }
}

fn execute(
    functions: &[Code],
    memory: &mut Vec<i64>,
    index: usize,
    base: usize,
    depth: usize,
) -> Outcome<i64> {
    if depth > 128 {
        return Err("depth");
    }
    let function = &functions[index];
    let limit = base + function.size;
    if memory.len() < limit {
        memory.resize(limit, 0)
    }
    let mut pc = 0;
    loop {
        let op = function.instructions[pc];
        pc += 1;
        let registers = &mut memory[base..limit];
        match op {
            Instruction::Constant(dst, value) => registers[dst as usize] = value,
            Instruction::Copy(dst, src) => registers[dst as usize] = registers[src as usize],
            Instruction::Unary(op, dst, src) => {
                registers[dst as usize] = op.eval(registers[src as usize], 0)?
            }
            Instruction::Binary(op, dst, a, b) => {
                registers[dst as usize] = op.eval(registers[a as usize], registers[b as usize])?
            }
            Instruction::Branch(op, a, b, truth, next) => {
                let test = op.eval(registers[a as usize], registers[b as usize])?;
                if (test != 0) == truth {
                    pc = next as usize
                }
            }
            Instruction::Test(reg, truth, next) => {
                if (registers[reg as usize] != 0) == truth {
                    pc = next as usize
                }
            }
            Instruction::Jump(next) => pc = next as usize,
            Instruction::Print(src, ty) => println!("{}", ty.show(registers[src as usize])),
            Instruction::Assert(src) => {
                if registers[src as usize] == 0 {
                    return Err("assertion");
                }
            }
            Instruction::Builtin(op, dst, args) => {
                let [a, b, c] = args;
                registers[dst as usize] = op.eval(&[
                    registers[a as usize],
                    registers[b as usize],
                    registers[c as usize],
                ])?;
            }
            Instruction::Call(dst, index, first) => {
                // The arguments occupy the current frame's last live
                // temporaries. The whole suffix is free to use for locals.
                let result = execute(
                    functions,
                    memory,
                    index as usize,
                    base + first as usize,
                    depth + 1,
                )?;
                memory[base + dst as usize] = result;
            }
            Instruction::Return(reg) => return Ok(registers[reg as usize]),
        }
    }
}
