// The ordinary compiler lowers a bound tree to typed stack instructions.
// Optimizations and dataflow checks operate on symbolic instruction indices.
include!("driver.rs");
mod assembly;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Push(Type, i64),
    Load(usize),
    Store(usize),
    Unary(Operator),
    Binary(Operator),
    Call(Callable),
    Print(Type),
    Assert,
    Jump(usize),
    False(usize),
    Return,
}
impl Op {
    fn targets(self, pc: usize) -> impl Iterator<Item = usize> {
        let pair = match self {
            Self::Jump(to) => [Some(to), None],
            Self::False(to) => [Some(to), Some(pc + 1)],
            Self::Return => [None, None],
            _ => [Some(pc + 1), None],
        };
        pair.into_iter().flatten()
    }
    fn remap(&mut self, offsets: &[usize]) {
        if let Self::Jump(to) | Self::False(to) = self {
            *to = offsets[*to]
        }
    }
}

struct Loop {
    start: usize,
    exits: Vec<usize>,
}
#[derive(Default)]
struct Builder {
    code: Vec<Op>,
    loops: Vec<Loop>,
}
impl Builder {
    fn emit(&mut self, op: Op) {
        self.code.push(op)
    }
    fn branch(&mut self, op: Op) -> usize {
        let here = self.code.len();
        self.emit(op);
        here
    }
    fn patch(&mut self, here: usize) {
        let end = self.code.len();
        match &mut self.code[here] {
            Op::Jump(target) | Op::False(target) => *target = end,
            _ => unreachable!(),
        }
    }
    fn expression(&mut self, tree: &Tree, id: Id) {
        match &tree[id].node {
            Node::Literal(n) => self.emit(Op::Push(tree[id].ty, *n)),
            Node::Variable(_, slot) => self.emit(Op::Load(*slot)),
            Node::Prefix(op, arg) => {
                self.expression(tree, *arg);
                self.emit(Op::Unary(*op));
            }
            Node::Binary(operator @ (And | Or), left, right) => {
                self.expression(tree, *left);
                let otherwise = self.branch(Op::False(0));
                if *operator == And {
                    self.expression(tree, *right)
                } else {
                    self.emit(Op::Push(Bool, 1))
                }
                let done = self.branch(Op::Jump(0));
                self.patch(otherwise);
                if *operator == Or {
                    self.expression(tree, *right)
                } else {
                    self.emit(Op::Push(Bool, 0))
                }
                self.patch(done);
            }
            Node::Binary(op, a, b) => {
                self.expression(tree, *a);
                self.expression(tree, *b);
                self.emit(Op::Binary(*op));
            }
            Node::Choose(condition, yes, no) => {
                self.expression(tree, *condition);
                let otherwise = self.branch(Op::False(0));
                self.expression(tree, *yes);
                let end = self.branch(Op::Jump(0));
                self.patch(otherwise);
                self.expression(tree, *no);
                self.patch(end);
            }
            Node::Call(_, args, target) => {
                for &arg in args {
                    self.expression(tree, arg)
                }
                self.emit(Op::Call(*target));
            }
        }
    }
    fn block(&mut self, tree: &Tree, body: &Block) {
        for stmt in body {
            match stmt {
                Stmt::Declare(binding, value) => {
                    self.expression(tree, *value);
                    self.emit(Op::Store(binding.slot));
                }
                Stmt::Assign(_, slot, op, value) => {
                    if op.is_some() {
                        self.emit(Op::Load(*slot))
                    }
                    self.expression(tree, *value);
                    if let Some(binary) = op {
                        self.emit(Op::Binary(*binary))
                    }
                    self.emit(Op::Store(*slot));
                }
                Stmt::Print(expr) => {
                    self.expression(tree, *expr);
                    self.emit(Op::Print(tree[*expr].ty))
                }
                Stmt::Assert(expr) => {
                    self.expression(tree, *expr);
                    self.emit(Op::Assert)
                }
                Stmt::Return(expr) => {
                    self.expression(tree, *expr);
                    self.emit(Op::Return)
                }
                Stmt::Block(inner) => self.block(tree, inner),
                Stmt::If(test, yes, no) => {
                    self.expression(tree, *test);
                    let skip = self.branch(Op::False(0));
                    self.block(tree, yes);
                    if let Some(no) = no {
                        let end = self.branch(Op::Jump(0));
                        self.patch(skip);
                        self.block(tree, no);
                        self.patch(end);
                    } else {
                        self.patch(skip)
                    }
                }
                Stmt::While(test, body) => {
                    let start = self.code.len();
                    self.expression(tree, *test);
                    let exit = self.branch(Op::False(0));
                    self.loops.push(Loop {
                        start,
                        exits: vec![exit],
                    });
                    self.block(tree, body);
                    self.emit(Op::Jump(start));
                    for jump in self.loops.pop().unwrap().exits {
                        self.patch(jump)
                    }
                }
                Stmt::Break => {
                    let here = self.branch(Op::Jump(0));
                    self.loops.last_mut().unwrap().exits.push(here);
                }
                Stmt::Continue => self.emit(Op::Jump(self.loops.last().unwrap().start)),
            }
        }
    }
    fn reachable(self) -> Vec<Op> {
        let mut seen = vec![false; self.code.len()];
        let mut pending = vec![0];
        while let Some(pc) = pending.pop() {
            if seen[pc] {
                continue;
            }
            seen[pc] = true;
            pending.extend(self.code[pc].targets(pc));
        }
        let mut output = Vec::new();
        let mut positions = vec![0; self.code.len()];
        for (pc, op) in self.code.into_iter().enumerate() {
            if seen[pc] {
                positions[pc] = output.len();
                output.push(op);
            }
        }
        for op in &mut output {
            op.remap(&positions)
        }
        output
    }
}

#[derive(Clone)]
struct State {
    stack: Vec<Type>,
    defined: Vec<bool>,
}
impl State {
    fn pop(&mut self) -> Type {
        self.stack.pop().expect("invalid stack instruction")
    }
    fn merge(&mut self, incoming: &State) -> bool {
        assert_eq!(self.stack, incoming.stack);
        let mut changed = false;
        for (before, &after) in self.defined.iter_mut().zip(&incoming.defined) {
            if *before && !after {
                *before = false;
                changed = true
            }
        }
        changed
    }
    fn step(&mut self, op: Op, function: &Function, signatures: &[Signature]) {
        match op {
            Op::Push(ty, _) => self.stack.push(ty),
            Op::Load(slot) => {
                assert!(self.defined[slot], "read before initialization");
                self.stack.push(function.slots[slot]);
            }
            Op::Store(slot) => {
                assert_eq!(self.pop(), function.slots[slot]);
                self.defined[slot] = true;
            }
            Op::Unary(op) => {
                let value = self.pop();
                self.stack.push(op.ty(value, value).unwrap());
            }
            Op::Binary(op) => {
                let b = self.pop();
                let a = self.pop();
                self.stack.push(op.ty(a, b).unwrap());
            }
            Op::Call(target) => {
                let (types, result) = target.signature(signatures);
                for &ty in types.iter().rev() {
                    assert_eq!(self.pop(), ty)
                }
                self.stack.push(result);
            }
            Op::False(_) | Op::Assert => assert_eq!(self.pop(), Bool),
            Op::Print(ty) => assert_eq!(self.pop(), ty),
            Op::Return => {
                assert_eq!(self.pop(), function.result);
                assert!(self.stack.is_empty());
            }
            Op::Jump(_) => {}
        }
    }
}

fn verify(code: &[Op], function: &Function, signatures: &[Signature]) {
    let mut defined = vec![false; function.slots.len()];
    defined[..function.params.len()].fill(true);
    let mut states = vec![None; code.len()];
    states[0] = Some(State {
        stack: vec![],
        defined,
    });
    let mut pending = vec![0];
    while let Some(pc) = pending.pop() {
        let mut state = states[pc].as_ref().unwrap().clone();
        state.step(code[pc], function, signatures);
        for next in code[pc].targets(pc) {
            if let Some(old) = &mut states[next] {
                if old.merge(&state) {
                    pending.push(next)
                }
            } else {
                states[next] = Some(state.clone());
                pending.push(next)
            }
        }
    }
}

fn allocate(code: &mut [Op], function: &Function) -> usize {
    // Solve live-in sets backward, then connect a definition to each
    // different value still needed after that store.
    let n = function.slots.len();
    let mut live = vec![vec![false; n]; code.len()];
    loop {
        let mut changed = false;
        for pc in (0..code.len()).rev() {
            for next in code[pc].targets(pc) {
                for slot in 0..n {
                    if code[pc] == Op::Store(slot) {
                        continue;
                    }
                    if live[next][slot] && !live[pc][slot] {
                        live[pc][slot] = true;
                        changed = true;
                    }
                }
            }
            if let Op::Load(slot) = code[pc] {
                if !live[pc][slot] {
                    live[pc][slot] = true;
                    changed = true
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut graph = vec![vec![false; n]; n];
    for (pc, &op) in code.iter().enumerate() {
        if let Op::Store(slot) = op {
            for (other, &used) in live[pc + 1].iter().enumerate() {
                if used && slot != other {
                    graph[slot][other] = true;
                    graph[other][slot] = true;
                }
            }
        }
    }
    // Incoming arguments occupy a fixed leading range. Reuse these
    // slots after their last read just like other locals.
    let mut bindings: Vec<usize> = (0..function.params.len()).collect();
    let mut slots = bindings.len();
    for id in bindings.len()..n {
        let chosen = (0..slots)
            .find(|s| {
                !bindings
                    .iter()
                    .enumerate()
                    .any(|(other, t)| t == s && graph[id][other])
            })
            .unwrap_or(slots);
        slots = slots.max(chosen + 1);
        bindings.push(chosen);
    }
    for op in code {
        if let Op::Store(slot) | Op::Load(slot) = op {
            *slot = bindings[*slot]
        }
    }
    slots
}

struct Compiled {
    code: Vec<Op>,
    parameters: usize,
    slots: usize,
}
fn compile(program: Program) -> Outcome<Machine> {
    let mut functions = Vec::with_capacity(program.functions.len());
    for mut f in program.functions {
        semantics::fold(&mut f.expressions);
        let mut builder = Builder::default();
        builder.block(&f.expressions, &f.body);
        let mut code = builder.reachable();
        verify(&code, &f, &program.signatures);
        let slots = allocate(&mut code, &f);
        let code = assembly::assemble(&code, &program.signatures);
        functions.push(Compiled {
            code,
            slots,
            parameters: f.params.len(),
        });
    }
    Ok(Machine {
        functions,
        locals: vec![],
        stack: vec![],
        calls: vec![],
    })
}

struct Frame {
    function: usize,
    base: usize,
    pc: usize,
}
struct Machine {
    functions: Vec<Compiled>,
    locals: Vec<i64>,
    stack: Vec<i64>,
    calls: Vec<Frame>,
}
impl Machine {
    fn call(&mut self, index: usize, arguments: &[i64]) -> Outcome<i64> {
        let mut current = Frame {
            function: index,
            base: 0,
            pc: 0,
        };
        self.locals.clear();
        self.locals.extend_from_slice(arguments);
        self.locals.resize(self.functions[index].slots, 0);
        loop {
            let op = self.functions[current.function].code[current.pc];
            current.pc += 1;
            match op {
                Op::Push(_, n) => self.stack.push(n),
                Op::Load(slot) => self.stack.push(self.locals[current.base + slot]),
                Op::Store(slot) => self.locals[current.base + slot] = self.stack.pop().unwrap(),
                Op::Unary(op) => {
                    let x = self.stack.pop().unwrap();
                    self.stack.push(op.eval(x, 0)?);
                }
                Op::Binary(op) => {
                    let b = self.stack.pop().unwrap();
                    let a = self.stack.pop().unwrap();
                    self.stack.push(op.eval(a, b)?);
                }
                Op::Print(ty) => println!("{}", ty.show(self.stack.pop().unwrap())),
                Op::Assert => {
                    if self.stack.pop() == Some(0) {
                        return Err("assertion");
                    }
                }
                Op::Jump(next) => current.pc = next,
                Op::False(next) => {
                    if self.stack.pop() == Some(0) {
                        current.pc = next
                    }
                }
                Op::Call(Callable::Builtin(op)) => {
                    let start = self.stack.len() - op.input().len();
                    let result = op.eval(&self.stack[start..])?;
                    self.stack.truncate(start);
                    self.stack.push(result);
                }
                Op::Call(Callable::User(function)) => {
                    if self.calls.len() >= 127 {
                        return Err("depth");
                    }
                    let target = &self.functions[function];
                    let base = self.locals.len();
                    let start = self.stack.len() - target.parameters;
                    self.locals.extend_from_slice(&self.stack[start..]);
                    self.stack.truncate(start);
                    self.locals.resize(base + target.slots, 0);
                    self.calls.push(current);
                    current = Frame {
                        function,
                        base,
                        pc: 0,
                    };
                }
                Op::Return => {
                    if let Some(parent) = self.calls.pop() {
                        self.locals.truncate(current.base);
                        current = parent;
                    } else {
                        return Ok(self.stack.pop().unwrap());
                    }
                }
            }
        }
    }
}
