use super::*;
use syntax::Binding;

pub struct Signature {
    pub parameters: Vec<Type>,
    pub result: Type,
}
pub struct Program<'s> {
    pub functions: Vec<Function<'s>>,
    pub signatures: Vec<Signature>,
    pub names: HashMap<&'s str, usize>,
    analysis: Vec<Analysis>,
}
#[derive(Default)]
struct Analysis {
    edges: Vec<usize>,
    unused: usize,
    readonly: usize,
    shadow: usize,
    dead: usize,
    complexity: usize,
    output: bool,
    trap: bool,
    loops: bool,
}
struct Variable<'s> {
    binding: Binding<'s>,
    read: bool,
    written: bool,
}
struct Checker<'s, 'a> {
    names: &'a HashMap<&'s str, usize>,
    signatures: &'a [Signature],
    variables: Vec<Variable<'s>>,
    visible: Vec<usize>,
    expressions: &'a mut Tree<'s>,
    cursor: Id,
    result: Type,
    info: Analysis,
}

impl<'s> Checker<'s, '_> {
    fn lookup(&self, name: &str) -> Option<usize> {
        self.visible
            .iter()
            .rev()
            .copied()
            .find(|&v| self.variables[v].binding.name == name)
    }
    fn declare(&mut self, binding: &mut Binding<'s>, boundary: usize) -> Outcome<()> {
        if let Some(old) = self.lookup(binding.name) {
            if self.visible[boundary..].contains(&old) {
                return Err("duplicate");
            }
            self.info.shadow += 1;
        }
        binding.slot = self.variables.len();
        self.visible.push(binding.slot);
        self.variables.push(Variable {
            binding: *binding,
            read: false,
            written: false,
        });
        Ok(())
    }
    // Expressions are allocated in postorder. Each reference points to an
    // already typed operand in the same expression, even for dead branches.
    fn expression(&mut self, root: Id) -> Outcome<Type> {
        while self.cursor <= root {
            let (children, current) = self.expressions.split_at_mut(self.cursor);
            let expr = &mut current[0];
            self.cursor += 1;
            expr.ty = match &mut expr.node {
                Node::Literal(_) => expr.ty,
                Node::Variable(name, slot) => {
                    *slot = self
                        .visible
                        .iter()
                        .rev()
                        .copied()
                        .find(|&v| self.variables[v].binding.name == *name)
                        .ok_or("unknown")?;
                    self.variables[*slot].read = true;
                    self.variables[*slot].binding.ty
                }
                Node::Call(name, args, target) => {
                    *target = if let Some(b) = Builtin::lookup(name) {
                        self.info.trap |= b == Builtin::Pow;
                        Callable::Builtin(b)
                    } else {
                        let i = *self.names.get(name).ok_or("unknown")?;
                        if !self.info.edges.contains(&i) {
                            self.info.edges.push(i)
                        }
                        Callable::User(i)
                    };
                    let (expected, output) = target.signature(self.signatures);
                    if args.len() != expected.len() {
                        return Err("arity");
                    }
                    for (&arg, &ty) in args.iter().zip(expected) {
                        children[arg].ty.require(ty)?
                    }
                    output
                }
                Node::Prefix(op, n) => op.ty(children[*n].ty, children[*n].ty)?,
                Node::Binary(op, a, b) => {
                    if matches!(op, And | Or) {
                        self.info.complexity += 1
                    }
                    self.info.trap |= matches!(op, Div | Rem);
                    op.ty(children[*a].ty, children[*b].ty)?
                }
                Node::Choose(test, yes, no) => {
                    self.info.complexity += 1;
                    children[*test].ty.require(Bool)?;
                    children[*yes].ty.require(children[*no].ty)?;
                    children[*yes].ty
                }
            };
        }
        Ok(self.expressions[root].ty)
    }
    fn block(
        &mut self,
        body: &mut Block<'s>,
        in_loop: bool,
        dead: bool,
        boundary: usize,
    ) -> Outcome<bool> {
        let mut transfer = false;
        for statement in body {
            let unreachable = dead || transfer;
            if unreachable {
                self.info.dead += 1
            }
            let exits = match statement {
                Stmt::Declare(binding, expr) => {
                    self.expression(*expr)?.require(binding.ty)?;
                    self.declare(binding, boundary)?;
                    false
                }
                Stmt::Assign(name, slot, op, expr) => {
                    *slot = self.lookup(name).ok_or("unknown")?;
                    let var = &mut self.variables[*slot];
                    let ty = var.binding.ty;
                    if !var.binding.mutable {
                        return Err("immutable");
                    }
                    var.written = true;
                    if op.is_some() {
                        var.read = true;
                        ty.require(Int)?;
                        self.info.trap |= matches!(op, Some(Div | Rem));
                    }
                    self.expression(*expr)?.require(ty)?;
                    false
                }
                Stmt::Return(n) => {
                    self.expression(*n)?.require(self.result)?;
                    true
                }
                Stmt::Break | Stmt::Continue => {
                    if !in_loop {
                        return Err("loop");
                    }
                    true
                }
                Stmt::Print(n) => {
                    self.expression(*n)?;
                    self.info.output = true;
                    false
                }
                Stmt::Assert(n) => {
                    self.expression(*n)?.require(Bool)?;
                    self.info.trap = true;
                    false
                }
                Stmt::Block(inner) => {
                    self.block(inner, in_loop, unreachable, self.visible.len())?
                }
                Stmt::While(condition, inner) => {
                    self.info.complexity += 1;
                    self.info.loops = true;
                    self.expression(*condition)?.require(Bool)?;
                    self.block(inner, true, unreachable, self.visible.len())?;
                    false
                }
                Stmt::If(condition, yes, no) => {
                    self.info.complexity += 1;
                    self.expression(*condition)?.require(Bool)?;
                    let left = self.block(yes, in_loop, unreachable, self.visible.len())?;
                    let right = match no {
                        Some(inner) => {
                            self.block(inner, in_loop, unreachable, self.visible.len())?
                        }
                        None => false,
                    };
                    left && right
                }
            };
            transfer |= exits;
        }
        self.visible.truncate(boundary);
        Ok(transfer)
    }
}

pub fn check(source: &str) -> Outcome<Program<'_>> {
    let mut functions = syntax::parse(source)?;
    let mut signatures = Vec::with_capacity(functions.len());
    let mut names = HashMap::with_capacity(functions.len());
    let mut analysis = Vec::with_capacity(functions.len());
    for (index, f) in functions.iter().enumerate() {
        if Builtin::lookup(f.name).is_some() || names.insert(f.name, index).is_some() {
            return Err("duplicate");
        }
        signatures.push(Signature {
            parameters: f.params.iter().map(|p| p.ty).collect(),
            result: f.result,
        });
    }
    for f in &mut functions {
        let mut checker = Checker {
            names: &names,
            signatures: &signatures,
            variables: vec![],
            visible: vec![],
            expressions: &mut f.expressions,
            cursor: 0,
            result: f.result,
            info: Analysis {
                complexity: 1,
                ..Analysis::default()
            },
        };
        for p in &mut f.params {
            checker.declare(p, 0)?
        }
        if !checker.block(&mut f.body, false, false, 0)? {
            return Err("return");
        }
        for var in checker.variables {
            f.slots.push(var.binding.ty);
            checker.info.unused += (!var.read) as usize;
            checker.info.readonly += (var.binding.mutable && !var.written) as usize;
        }
        analysis.push(checker.info);
    }
    Ok(Program {
        functions,
        signatures,
        names,
        analysis,
    })
}

impl Program<'_> {
    pub fn counts(&self) -> String {
        let p: usize = self.functions.iter().map(|f| f.params.len()).sum();
        let l: usize = self
            .functions
            .iter()
            .map(|f| f.slots.len() - f.params.len())
            .sum();
        format!(
            "functions={} parameters={p} locals={l}",
            self.functions.len()
        )
    }

    pub fn report(&self, lint: bool) {
        // Three colors distinguish a back edge from a shared descendant.
        // A separate generation per root avoids clearing a graph-sized
        // array before every traversal.
        let mut state = vec![(usize::MAX, false); self.functions.len()];
        for (root, (f, a)) in self.functions.iter().zip(&self.analysis).enumerate() {
            let mut stack = vec![(root, 0)];
            state[root] = (root, true);
            let (mut output, mut trap, mut loops) = (a.output, a.trap, a.loops);
            let mut count = 0;
            let mut recursive = false;
            while let Some((node, edge)) = stack.last_mut() {
                let Some(&next) = self.analysis[*node].edges.get(*edge) else {
                    state[*node].1 = false;
                    stack.pop();
                    continue;
                };
                *edge += 1;
                recursive |= next == root;
                if state[next].0 == root {
                    loops |= state[next].1;
                    continue;
                }
                count += 1;
                state[next] = (root, true);
                let reached = &self.analysis[next];
                output |= reached.output;
                trap |= reached.trap;
                loops |= reached.loops;
                stack.push((next, 0));
            }
            if lint {
                println!("{} unused={} readonly={} shadow={} dead={} complexity={} output={output} trap={trap} loops={loops}",f.name,a.unused,a.readonly,a.shadow,a.dead,a.complexity);
            } else {
                println!(
                    "{} direct={} reachable={} recursive={recursive}",
                    f.name,
                    a.edges.len(),
                    count + recursive as usize
                )
            }
        }
    }
}

// Fold only side-effect free nodes. Keep failed operations for the VM so
// unreachable traps stay unreachable and earlier print statements survive.
pub fn fold(tree: &mut Tree) {
    for i in 0..tree.len() {
        let (nodes, rest) = tree.split_at_mut(i);
        let constant = |id: Id| {
            if let Node::Literal(n) = nodes[id].node {
                Some(n)
            } else {
                None
            }
        };
        let result = match &rest[0].node {
            Node::Prefix(op, id) => constant(*id).and_then(|n| op.eval(n, 0).ok()),
            Node::Binary(op, l, r) => match (op, constant(*l), constant(*r)) {
                (And, Some(0), _) => Some(0),
                (Or, Some(1), _) => Some(1),
                (_, Some(a), Some(b)) => op.eval(a, b).ok(),
                _ => None,
            },
            Node::Choose(c, y, n) => {
                constant(*c).and_then(|b| constant(if b == 1 { *y } else { *n }))
            }
            Node::Call(_, args, Callable::Builtin(b)) => {
                let mut inputs = [0; 3];
                if args.iter().enumerate().all(|(j, &id)| {
                    if let Some(n) = constant(id) {
                        inputs[j] = n;
                        true
                    } else {
                        false
                    }
                }) {
                    b.eval(&inputs).ok()
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(n) = result {
            rest[0].node = Node::Literal(n)
        }
    }
}
