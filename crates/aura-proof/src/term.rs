//! Terms: SMT-LIB expressions read into a shared, hash-consed arena, with
//! `let` and `define-fun` expanded and each term's sort worked out.

use std::collections::HashMap;

use crate::sexp::Sexp;

pub type TermId = u32;

/// The sorts the engine reasons about. Every other sort is kept by name,
/// so equal terms of it can still be merged.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sort {
    Int,
    Bool,
    Other(String),
}

impl Sort {
    fn of(sexp: &Sexp) -> Sort {
        match sexp.atom() {
            Some("Int") => Sort::Int,
            Some("Bool") => Sort::Bool,
            _ => Sort::Other(sexp.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    /// An integer numeral.
    Num(i128),
    True,
    False,
    /// A declared constant, or a literal of a sort the engine does not
    /// interpret (a string, a bit vector, a real), named by its text.
    Const(String),
    /// A function applied to terms: an operator of the logic or a
    /// declared function.
    App(String, Vec<TermId>),
    /// A term the engine does not look inside, such as a quantifier: each
    /// one is unique, so two of them are never taken to be equal.
    Opaque(u32),
}

#[derive(Default)]
pub struct Terms {
    nodes: Vec<Node>,
    sorts: Vec<Sort>,
    ids: HashMap<Node, TermId>,
    opaque: u32,
}

impl Terms {
    pub fn new() -> Terms {
        let mut terms = Terms::default();
        terms.intern(Node::True, Sort::Bool);
        terms.intern(Node::False, Sort::Bool);
        terms
    }

    pub const TRUE: TermId = 0;
    pub const FALSE: TermId = 1;

    pub fn intern(&mut self, node: Node, sort: Sort) -> TermId {
        if let Some(&id) = self.ids.get(&node) {
            return id;
        }
        let id = self.nodes.len() as TermId;
        self.nodes.push(node.clone());
        self.sorts.push(sort);
        self.ids.insert(node, id);
        id
    }

    pub fn num(&mut self, value: i128) -> TermId {
        self.intern(Node::Num(value), Sort::Int)
    }

    pub fn app(&mut self, name: &str, args: Vec<TermId>, sort: Sort) -> TermId {
        self.intern(Node::App(name.to_string(), args), sort)
    }

    pub fn opaque(&mut self, sort: Sort) -> TermId {
        self.opaque += 1;
        let node = Node::Opaque(self.opaque);
        self.intern(node, sort)
    }

    pub fn node(&self, id: TermId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn sort(&self, id: TermId) -> &Sort {
        &self.sorts[id as usize]
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// The arguments of an application, or none.
    pub fn args(&self, id: TermId) -> &[TermId] {
        match self.node(id) {
            Node::App(_, args) => args,
            _ => &[],
        }
    }
}

/// What the declarations so far say about names.
#[derive(Default)]
pub struct Scope {
    /// Declared functions and constants: argument sorts and result sort.
    funs: HashMap<String, (Vec<Sort>, Sort)>,
    /// `define-fun` macros: parameters and body.
    defs: HashMap<String, (Vec<String>, Sexp)>,
}

impl Scope {
    /// Reads one `declare-const`, `declare-fun` or `define-fun` command.
    /// Other commands are ignored. Returns whether the command was one of
    /// these.
    pub fn declare(&mut self, command: &Sexp) -> bool {
        let Some(items) = command.list() else {
            return false;
        };
        match command.head() {
            Some("declare-const") if items.len() == 3 => {
                if let Some(name) = items[1].atom() {
                    self.funs
                        .insert(name.to_string(), (Vec::new(), Sort::of(&items[2])));
                }
                true
            }
            Some("declare-fun") if items.len() == 4 => {
                if let (Some(name), Some(params)) = (items[1].atom(), items[2].list()) {
                    let params = params.iter().map(Sort::of).collect();
                    self.funs
                        .insert(name.to_string(), (params, Sort::of(&items[3])));
                }
                true
            }
            Some("define-fun") if items.len() == 5 => {
                if let (Some(name), Some(params)) = (items[1].atom(), items[2].list()) {
                    let names: Option<Vec<String>> = params
                        .iter()
                        .map(|param| param.list()?.first()?.atom().map(str::to_string))
                        .collect();
                    if let Some(names) = names {
                        self.defs
                            .insert(name.to_string(), (names, items[4].clone()));
                    }
                }
                true
            }
            _ => false,
        }
    }
}

/// How many `define-fun` expansions one term may go through, so a
/// recursive definition cannot loop.
const MAX_EXPANSIONS: usize = 10_000;

/// Reads SMT-LIB terms into `terms`.
pub struct Reader<'a> {
    pub terms: &'a mut Terms,
    pub scope: &'a Scope,
    /// `let` and macro parameter bindings, innermost last.
    bound: Vec<(String, TermId)>,
    expansions: usize,
    depth: usize,
}

/// How deeply reading may recurse, through nested terms and macro
/// bodies together.
const MAX_READ_DEPTH: usize = 400;

impl<'a> Reader<'a> {
    pub fn new(terms: &'a mut Terms, scope: &'a Scope) -> Reader<'a> {
        Reader {
            terms,
            scope,
            bound: Vec::new(),
            expansions: 0,
            depth: 0,
        }
    }

    /// The term `sexp` stands for. `None` for text the engine cannot read
    /// at all; the caller then leaves the fact out, which only weakens
    /// what it knows.
    pub fn read(&mut self, sexp: &Sexp) -> Option<TermId> {
        if self.depth >= MAX_READ_DEPTH {
            return None;
        }
        self.depth += 1;
        let result = self.read_inner(sexp);
        self.depth -= 1;
        result
    }

    fn read_inner(&mut self, sexp: &Sexp) -> Option<TermId> {
        match sexp {
            Sexp::Str(text) => Some(
                self.terms
                    .intern(Node::Const(text.clone()), Sort::Other("String".into())),
            ),
            Sexp::Atom(text) => self.atom(text),
            Sexp::List(items) => self.list(items),
        }
    }

    fn lookup(&self, name: &str) -> Option<TermId> {
        self.bound
            .iter()
            .rev()
            .find(|(bound, _)| bound == name)
            .map(|(_, id)| *id)
    }

    fn atom(&mut self, text: &str) -> Option<TermId> {
        if let Some(id) = self.lookup(text) {
            return Some(id);
        }
        match text {
            "true" => return Some(Terms::TRUE),
            "false" => return Some(Terms::FALSE),
            _ => {}
        }
        if text.bytes().all(|byte| byte.is_ascii_digit()) {
            return text.parse::<i128>().ok().map(|value| self.terms.num(value));
        }
        if let Some((params, _)) = self.scope.defs.get(text) {
            if params.is_empty() {
                return self.expand(text, &[]);
            }
        }
        let sort = match self.scope.funs.get(text) {
            Some((params, sort)) if params.is_empty() => sort.clone(),
            _ if text.starts_with("#b") || text.starts_with("#x") => Sort::Other("BitVec".into()),
            _ if text.contains('.') && text.bytes().next().is_some_and(|b| b.is_ascii_digit()) => {
                Sort::Other("Real".into())
            }
            _ => Sort::Other("?".into()),
        };
        Some(self.terms.intern(Node::Const(text.to_string()), sort))
    }

    fn expand(&mut self, name: &str, args: &[TermId]) -> Option<TermId> {
        self.expansions += 1;
        if self.expansions > MAX_EXPANSIONS {
            return None;
        }
        let (params, body) = self.scope.defs.get(name)?;
        if params.len() != args.len() {
            return None;
        }
        // A macro body sees only its own parameters, not the caller's
        // `let` names.
        let outer = std::mem::take(&mut self.bound);
        self.bound = params.iter().cloned().zip(args.iter().copied()).collect();
        let result = self.read(body);
        self.bound = outer;
        result
    }

    fn list(&mut self, items: &[Sexp]) -> Option<TermId> {
        let (head, rest) = items.split_first()?;
        let Some(name) = head.atom() else {
            // `((_ f i) x)` or `((as const S) v)`: an operator the engine
            // does not interpret, named by its text.
            let args = self.read_all(rest)?;
            let sort = match head.head() {
                Some("as") => head
                    .list()
                    .and_then(|parts| parts.last())
                    .map_or(Sort::Other("?".into()), Sort::of),
                _ => indexed_sort(head),
            };
            return Some(self.terms.app(&head.to_string(), args, sort));
        };
        match name {
            "let" => {
                let bindings = rest.first()?.list()?;
                let body = rest.get(1)?;
                // `let` binds in parallel: every value is read outside
                // the new names.
                let mut values = Vec::new();
                for binding in bindings {
                    let pair = binding.list()?;
                    let name = pair.first()?.atom()?.to_string();
                    let value = self.read(pair.get(1)?)?;
                    values.push((name, value));
                }
                let depth = self.bound.len();
                self.bound.extend(values);
                let result = self.read(body);
                self.bound.truncate(depth);
                result
            }
            "!" => self.read(rest.first()?),
            "forall" | "exists" => Some(self.terms.opaque(Sort::Bool)),
            "_" => Some(self.terms.intern(
                Node::Const(Sexp::List(items.to_vec()).to_string()),
                indexed_sort(&Sexp::List(items.to_vec())),
            )),
            "-" if rest.len() == 1 => {
                // A negative numeral is read as a number, not an operation.
                if let Some(text) = rest[0].atom() {
                    if text.bytes().all(|byte| byte.is_ascii_digit()) {
                        // Through u128, so that -2^127 can be read.
                        let magnitude: u128 = text.parse().ok()?;
                        let value = 0i128.checked_sub_unsigned(magnitude)?;
                        return Some(self.terms.num(value));
                    }
                }
                let arg = self.read(&rest[0])?;
                let sort = self.terms.sort(arg).clone();
                Some(self.terms.app("-", vec![arg], sort))
            }
            _ => {
                if self.scope.defs.contains_key(name) && self.lookup(name).is_none() {
                    let args = self.read_all(rest)?;
                    return self.expand(name, &args);
                }
                let args = self.read_all(rest)?;
                let sort = self.result_sort(name, &args);
                Some(self.terms.app(name, args, sort))
            }
        }
    }

    fn read_all(&mut self, items: &[Sexp]) -> Option<Vec<TermId>> {
        items.iter().map(|item| self.read(item)).collect()
    }

    fn result_sort(&self, name: &str, args: &[TermId]) -> Sort {
        if let Some((_, sort)) = self.scope.funs.get(name) {
            return sort.clone();
        }
        let all_int =
            !args.is_empty() && args.iter().all(|&arg| *self.terms.sort(arg) == Sort::Int);
        match name {
            "and" | "or" | "not" | "=>" | "xor" | "=" | "distinct" | "str.prefixof"
            | "str.suffixof" | "str.contains" | "str.in_re" | "str.<" | "str.<=" | "fp.leq"
            | "fp.lt" | "fp.geq" | "fp.gt" | "fp.eq" | "bvult" | "bvule" | "bvugt" | "bvuge"
            | "bvslt" | "bvsle" | "bvsgt" | "bvsge" | "is_int" | "str.is_digit" => Sort::Bool,
            "<" | "<=" | ">" | ">=" => Sort::Bool,
            "+" | "-" | "*" | "div" | "mod" | "abs" if all_int => Sort::Int,
            "str.len" | "str.indexof" | "str.to_int" | "str.to.int" | "str.to_code" | "seq.len"
            | "to_int" | "bv2nat" | "ubv_to_int" | "sbv_to_int" => Sort::Int,
            // A numeral reads as an integer, so `(ite c 1 r)` takes the
            // sort of its other branch: a real `r` makes it a real.
            "ite" => match (args.get(1), args.get(2)) {
                (Some(&then), Some(&otherwise)) => {
                    let (then, otherwise) = (self.terms.sort(then), self.terms.sort(otherwise));
                    if *then == Sort::Int {
                        otherwise.clone()
                    } else {
                        then.clone()
                    }
                }
                _ => Sort::Other("?".into()),
            },
            "store" => args
                .first()
                .map_or(Sort::Other("?".into()), |&arg| self.terms.sort(arg).clone()),
            "select" => args.first().map_or(Sort::Other("?".into()), |&arg| {
                array_range(self.terms.sort(arg))
            }),
            _ if name.starts_with("fp.is") => Sort::Bool,
            "+" | "-" | "*" | "/" | "to_real" => Sort::Other("Real".into()),
            _ => Sort::Other(format!("?{name}")),
        }
    }
}

/// The sort of an indexed operator's result where it is an integer.
fn indexed_sort(head: &Sexp) -> Sort {
    let parts = head.list().unwrap_or(&[]);
    match parts.get(1).and_then(Sexp::atom) {
        Some("bv2nat") | Some("int2bv") if parts.len() == 2 => Sort::Int,
        _ => Sort::Other(head.to_string()),
    }
}

/// The range of an array sort written `(Array K V)`.
fn array_range(sort: &Sort) -> Sort {
    let Sort::Other(text) = sort else {
        return Sort::Other("?".into());
    };
    let Some(parsed) = crate::sexp::parse_all(text) else {
        return Sort::Other("?".into());
    };
    match parsed.first().and_then(Sexp::list) {
        Some([head, _, range]) if head.atom() == Some("Array") => Sort::of(range),
        _ => Sort::Other(format!("?select {text}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexp::parse_all;

    fn read_with(decls: &str, text: &str) -> (Terms, TermId) {
        let mut scope = Scope::default();
        for command in parse_all(decls).unwrap() {
            scope.declare(&command);
        }
        let mut terms = Terms::new();
        let sexp = parse_all(text).unwrap().remove(0);
        let id = Reader::new(&mut terms, &scope).read(&sexp).unwrap();
        (terms, id)
    }

    #[test]
    fn sorts_follow_declarations_and_operators() {
        let decls = "(declare-const x Int) (declare-const a (Array Int Int)) \
                     (declare-fun f (Int) Bool) (declare-const s String)";
        let (terms, id) = read_with(decls, "(+ x (select a 3))");
        assert_eq!(*terms.sort(id), Sort::Int);
        let (terms, id) = read_with(decls, "(f x)");
        assert_eq!(*terms.sort(id), Sort::Bool);
        let (terms, id) = read_with(decls, "(str.len s)");
        assert_eq!(*terms.sort(id), Sort::Int);
        let (terms, id) = read_with(decls, "(store a 1 x)");
        assert_eq!(*terms.sort(id), Sort::Other("(Array Int Int)".into()));
    }

    #[test]
    fn let_and_macros_are_expanded() {
        let decls = "(declare-const x Int) (define-fun inc ((v Int)) Int (+ v 1))";
        let (terms, a) = read_with(decls, "(let ((y (inc x))) (+ y y))");
        let (terms2, b) = read_with(decls, "(+ (+ x 1) (+ x 1))");
        assert_eq!(
            format!("{:?}", terms.node(a)),
            format!("{:?}", terms2.node(b))
        );
    }

    #[test]
    fn let_binds_in_parallel_and_shadows() {
        let decls = "(declare-const x Int) (declare-const y Int)";
        let (terms, a) = read_with(decls, "(let ((x y) (y x)) (- x y))");
        let Node::App(_, args) = terms.node(a) else {
            panic!()
        };
        assert_eq!(terms.node(args[0]), &Node::Const("y".into()));
        assert_eq!(terms.node(args[1]), &Node::Const("x".into()));
    }

    #[test]
    fn negative_numerals_and_quantifiers() {
        let (terms, a) = read_with("", "(- 5)");
        assert_eq!(terms.node(a), &Node::Num(-5));
        let (terms, a) = read_with("", "(- 170141183460469231731687303715884105728)");
        assert_eq!(terms.node(a), &Node::Num(i128::MIN));
        let (mut terms, q) = read_with("", "(forall ((i Int)) (> i 0))");
        assert!(matches!(terms.node(q), Node::Opaque(_)));
        let other = terms.opaque(Sort::Bool);
        assert_ne!(q, other);
    }

    #[test]
    fn recursive_macros_give_up() {
        let mut scope = Scope::default();
        for command in parse_all("(define-fun f ((v Int)) Int (f v))").unwrap() {
            scope.declare(&command);
        }
        let mut terms = Terms::new();
        let sexp = parse_all("(f 1)").unwrap().remove(0);
        assert!(Reader::new(&mut terms, &scope).read(&sexp).is_none());
    }
}
