//! An abrupt completion travels through the same path as a runtime
//! exception. Loops, function calls and finally blocks consume only their
//! own signals. Assignment captures the target before evaluating the RHS.
use super::*;

enum Reference {
    Variable(Slot),
    Property(Val, S),
}
impl Reference {
    fn read(&self, vm: &Vm) -> Run {
        match self {
            Self::Variable(slot) => Ok(vm.scopes.get(slot).value.clone()),
            Self::Property(base, key) => vm.property(base, key),
        }
    }
    fn write(self, vm: &mut Vm, value: Val) -> Run {
        match self {
            Self::Variable(slot) => {
                let binding = vm.scopes.get_mut(slot);
                ensure(!binding.constant, "constant")?;
                binding.value = value.clone();
            }
            Self::Property(base, key) => vm.put(&base, key, value.clone())?,
        }
        Ok(value)
    }
}
impl Vm<'_> {
    fn reference(&mut self, expr: &Expr, env: usize) -> Run<Reference> {
        match expr {
            Expr::Name(key) => Ok(Reference::Variable(self.resolve(env, key)?)),
            Expr::Prop(base, key, false) => {
                let receiver = self.eval(base, env)?;
                let key = self.eval(key, env)?;
                Ok(Reference::Property(receiver, self.key(key)))
            }
            _ => Err(Fault("type")),
        }
    }
    fn binary(&self, op: &str, a: Val, b: Val) -> Run {
        Ok(match op {
            "===" => Bool(a == b),
            "!==" => Bool(a != b),
            "==" => Bool(a.loose(&b)?),
            "!=" => Bool(!a.loose(&b)?),
            "in" => Bool(self.lookup(&b, &self.text(&a), false)?.is_some()),
            ">" | "<" | ">=" | "<=" => {
                let cmp = match (&a, &b) {
                    (Str(a), Str(b)) => a.cmp(b),
                    _ => a.num()?.cmp(&b.num()?),
                };
                Bool(match op {
                    "<" => cmp.is_lt(),
                    ">" => cmp.is_gt(),
                    "<=" => cmp.is_le(),
                    _ => cmp.is_ge(),
                })
            }
            "+" if matches!(a, Str(_)) || matches!(b, Str(_)) => {
                string(self.text(&a) + &self.text(&b))
            }
            _ => {
                let x = a.num()?;
                let y = b.num()?;
                Num(match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" => {
                        ensure(y != 0, "zero")?;
                        x / y
                    }
                    "%" => {
                        ensure(y != 0, "zero")?;
                        x % y
                    }
                    "&" => x & y,
                    "|" => x | y,
                    "^" => x ^ y,
                    "<<" => x << bounded(y, 0, 62)?,
                    ">>" => x >> bounded(y, 0, 62)?,
                    "**" => x.pow(bounded(y, 0, 31)? as u32),
                    _ => return Err(Fault("type")),
                })
            }
        })
    }
    fn arguments(&mut self, args: &[Expr], env: usize) -> Run<Vec<Val>> {
        let mut values = Vec::with_capacity(args.len());
        for expr in args {
            if let Expr::Spread(e) = expr {
                let v = self.eval(e, env)?;
                values.extend(self.iterable(&v)?);
            } else {
                values.push(self.eval(expr, env)?)
            }
        }
        Ok(values)
    }
    fn invoke(&mut self, base: &Expr, arguments: &[Expr], env: usize) -> Run {
        let mut receiver = Undef;
        let callee = if let Expr::Prop(obj, field, optional) = base {
            receiver = self.eval(obj, env)?;
            if *optional && receiver.nullish() {
                return Err(Fault("type"));
            }
            let value = self.eval(field, env)?;
            let key = self.key(value);
            let existing = match receiver {
                Num(_) | Builtin(_) => None,
                _ => self.lookup(&receiver, &key, false)?,
            };
            if let Some(callee) = existing {
                callee
            } else {
                let args = self.arguments(arguments, env)?;
                return self.method(receiver, &key, &args);
            }
        } else {
            self.eval(base, env)?
        };
        if EXPERT {
            // Fixed short calls do not need an argument vector.
            if let Val::Function(id) = callee {
                match arguments {
                    [] => return self.call(id, receiver, &[]),
                    [first] if !matches!(first, Expr::Spread(_)) => {
                        let x = self.eval(first, env)?;
                        return self.call(id, receiver, &[x]);
                    }
                    [first, second]
                        if !matches!(first, Expr::Spread(_))
                            && !matches!(second, Expr::Spread(_)) =>
                    {
                        let x = self.eval(first, env)?;
                        let y = self.eval(second, env)?;
                        return self.call(id, receiver, &[x, y]);
                    }
                    _ => {}
                }
            }
        }
        let args = self.arguments(arguments, env)?;
        match callee {
            Val::Function(id) => self.call(id, receiver, &args),
            Builtin(name) => self.global(name, &args),
            _ => Err(Fault("type")),
        }
    }
    fn eval(&mut self, expr: &Expr, env: usize) -> Run {
        match expr {
            Expr::Literal(v) => Ok(v.clone()),
            Expr::Name(name) => self.read(env, name),
            Expr::This => self.read(env, "this"),
            Expr::Function(code) => {
                let id = self.functions.len();
                self.functions.push((*code, env));
                Ok(Val::Function(id))
            }
            Expr::Array(items) => {
                let values = self.arguments(items, env)?;
                Ok(self.array(values))
            }
            Expr::Spread(_) => Err(Fault("type")),
            Expr::Object(properties) => {
                let object = self.object(None);
                for (key, expr) in properties {
                    if let Some(key) = key {
                        let k = self.eval(key, env)?;
                        let k = self.key(k);
                        let value = self.eval(expr, env)?;
                        self.put(&object, k, value)?;
                    } else {
                        let source = self.eval(expr, env)?;
                        for (k, v) in self.enumerable(&source)? {
                            self.put(&object, k, v)?;
                        }
                    }
                }
                Ok(object)
            }
            Expr::Prop(base, key, optional) => {
                let receiver = self.eval(base, env)?;
                if *optional && receiver.nullish() {
                    return Ok(Undef);
                }
                if EXPERT {
                    if let Expr::Literal(Str(name)) = key.as_ref() {
                        return self.property(&receiver, name);
                    }
                    if let Object(id) = receiver {
                        if matches!(self.heap[id], Heap::Array(_)) {
                            let evaluated = self.eval(key, env)?;
                            if let Num(i) = evaluated {
                                return Ok(self
                                    .array_ref(id)?
                                    .get(i as usize)
                                    .cloned()
                                    .unwrap_or(Undef));
                            }
                            return self.property(&receiver, &self.key(evaluated));
                        }
                    }
                }
                let key = self.eval(key, env)?;
                self.property(&receiver, &self.key(key))
            }
            Expr::Call(base, args) => self.invoke(base, args, env),
            Expr::Unary(op, x) => {
                if &**op == "typeof" {
                    if let Expr::Name(name) = &**x {
                        if self.resolve(env, name).is_err() {
                            return Ok(string("undefined"));
                        }
                    }
                }
                if &**op == "delete" {
                    let Reference::Property(receiver, key) = self.reference(x, env)? else {
                        return Err(Fault("type"));
                    };
                    return self.delete(&receiver, &key);
                }
                let value = self.eval(x, env)?;
                Ok(match &**op {
                    "void" => Undef,
                    "typeof" => string(value.kind()),
                    "!" => Bool(!value.truth()),
                    "~" => Num(!value.num()?),
                    "+" => Num(value.num()?),
                    "-" => Num(-value.num()?),
                    _ => unreachable!(),
                })
            }
            Expr::Binary(op, left, right) => {
                let a = self.eval(left, env)?;
                match &**op {
                    "&&" => {
                        if a.truth() {
                            self.eval(right, env)
                        } else {
                            Ok(a)
                        }
                    }
                    "||" => {
                        if a.truth() {
                            Ok(a)
                        } else {
                            self.eval(right, env)
                        }
                    }
                    "??" => {
                        if a.nullish() {
                            self.eval(right, env)
                        } else {
                            Ok(a)
                        }
                    }
                    _ => {
                        let b = self.eval(right, env)?;
                        self.binary(op, a, b)
                    }
                }
            }
            Expr::Ternary(cond, yes, no) => {
                if self.eval(cond, env)?.truth() {
                    self.eval(yes, env)
                } else {
                    self.eval(no, env)
                }
            }
            Expr::Assign(op, ref_expr, rhs) => {
                let target = self.reference(ref_expr, env)?;
                let value = if &**op == "=" {
                    self.eval(rhs, env)?
                } else {
                    let old = target.read(self)?;
                    let new = self.eval(rhs, env)?;
                    self.binary(&op[..op.len() - 1], old, new)?
                };
                target.write(self, value)
            }
            Expr::Update(expr, delta, prefix) => {
                let target = self.reference(expr, env)?;
                let old = target.read(self)?.num()?;
                let next = target.write(self, Num(old + delta))?;
                if *prefix {
                    Ok(next)
                } else {
                    Ok(Num(old))
                }
            }
        }
    }
    pub(super) fn call(&mut self, index: usize, receiver: Val, args: &[Val]) -> Run {
        ensure(self.depth < 48, "depth")?;
        let (code, outer) = self.functions[index];
        let function = &self.code[code];
        let scope = self.child(outer);
        let closures = self.functions.len();
        self.define(scope, self.this_name.clone(), receiver, true)?;
        for (i, key) in function.args.iter().enumerate() {
            self.define(
                scope,
                key.clone(),
                args.get(i).cloned().unwrap_or(Undef),
                false,
            )?;
        }
        self.depth += 1;
        let result = self.block(&function.body, scope);
        self.depth -= 1;
        if EXPERT && closures == self.functions.len() {
            self.scopes.release(scope)
        }
        match result {
            Ok(()) => Ok(Undef),
            Err(Signal::Return(v)) => Ok(v),
            Err(Signal::Break | Signal::Continue) => Err(Fault("control")),
            Err(other) => Err(other),
        }
    }
    pub(super) fn block(&mut self, block: &Block, env: usize) -> Run<()> {
        for stmt in block {
            self.statement(stmt, env)?;
        }
        Ok(())
    }
    fn group(&mut self, block: &Block, env: usize) -> Run<()> {
        let scope = self.child(env);
        self.block(block, scope)
    }
    fn iteration(&mut self, body: &Stmt, scope: usize) -> Run<bool> {
        match self.statement(body, scope) {
            Ok(()) | Err(Signal::Continue) => Ok(true),
            Err(Signal::Break) => Ok(false),
            Err(sig) => Err(sig),
        }
    }
    fn statement(&mut self, stmt: &Stmt, env: usize) -> Run<()> {
        match stmt {
            Stmt::Empty => {}
            Stmt::Group(body) => self.group(body, env)?,
            Stmt::Expr(e) => {
                self.eval(e, env)?;
            }
            Stmt::Bind(id, constant, init) => {
                let value = if let Some(x) = init {
                    self.eval(x, env)?
                } else {
                    Undef
                };
                self.define(env, id.clone(), value, *constant)?;
            }
            Stmt::If(test, yes, no) => {
                if self.eval(test, env)?.truth() {
                    self.statement(yes, env)?
                } else if let Some(no) = no {
                    self.statement(no, env)?
                }
            }
            Stmt::While(test, body, post) => {
                let mut first = *post;
                while first || self.eval(test, env)?.truth() {
                    first = false;
                    if !self.iteration(body, env)? {
                        break;
                    }
                }
            }
            Stmt::For(init, test, step, body) => {
                let scope = self.child(env);
                self.statement(init, scope)?;
                loop {
                    if let Some(test) = test {
                        if !self.eval(test, scope)?.truth() {
                            break;
                        }
                    }
                    if !self.iteration(body, scope)? {
                        break;
                    }
                    if let Some(step) = step {
                        self.eval(step, scope)?;
                    }
                }
            }
            Stmt::Each(name, constant, keys, source, body) => {
                let iterable = self.eval(source, env)?;
                let snapshot = if *keys {
                    self.enumerable(&iterable)?
                        .into_iter()
                        .map(|(k, _)| Str(k))
                        .collect()
                } else {
                    self.iterable(&iterable)?
                };
                for value in snapshot {
                    let scope = self.child(env);
                    self.define(scope, name.clone(), value, *constant)?;
                    if !self.iteration(body, scope)? {
                        break;
                    }
                }
            }
            Stmt::Switch(test, cases) => {
                let selector = self.eval(test, env)?;
                let scope = self.child(env);
                let mut start = cases.len();
                for (i, (expr, _)) in cases.iter().enumerate() {
                    if let Some(e) = expr {
                        if self.eval(e, scope)? == selector {
                            start = i;
                            break;
                        }
                    } else {
                        start = i
                    }
                }
                for (_, body) in &cases[start..] {
                    match self.block(body, scope) {
                        Err(Signal::Break) => break,
                        outcome => outcome?,
                    }
                }
            }
            Stmt::Try(body, catch, finally) => {
                let mut result = self.group(body, env);
                if let Some((key, handler)) = catch {
                    let issue = match &result {
                        Err(Fault(name)) => Some(string(*name)),
                        Err(Signal::Throw(v)) => Some(v.clone()),
                        _ => None,
                    };
                    if let Some(v) = issue {
                        let scope = self.child(env);
                        self.define(scope, key.clone(), v, false)?;
                        result = self.block(handler, scope);
                    }
                }
                if let Some(finally) = finally {
                    self.group(finally, env)?;
                }
                result?;
            }
            Stmt::Break => return Err(Signal::Break),
            Stmt::Continue => return Err(Signal::Continue),
            Stmt::Return(expr) => {
                return Err(Signal::Return(if let Some(expr) = expr {
                    self.eval(expr, env)?
                } else {
                    Undef
                }))
            }
            Stmt::Throw(expr) => return Err(Signal::Throw(self.eval(expr, env)?)),
        }
        Ok(())
    }
}
