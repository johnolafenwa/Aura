use super::*;

fn lowered(source: &str) -> MirModule {
    crate::lower_source_to_mir(source).expect("the source lowers")
}

/// Every call `function` makes, as text: a name, or the local it calls.
fn callees(module: &MirModule, function: &str) -> Vec<String> {
    module
        .functions
        .iter()
        .find(|candidate| candidate.name == function)
        .unwrap_or_else(|| panic!("the module has no `{function}`"))
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign {
                value: Rvalue::Call { callee, .. },
                ..
            } => Some(format!("{callee:?}")),
            _ => None,
        })
        .collect()
}

fn calls_a_copy(module: &MirModule, function: &str, copied: &str) -> bool {
    callees(module, function)
        .iter()
        .any(|callee| callee.contains(copied) && callee.contains("[with "))
}

const RULES: &str = r#"
type Rule = Callable[def(value: int64) -> int64]

def shifted(f: own Rule) -> Rule:
    return Rule(lambda [own f] value: f(value) + 1)

def labelled(f: own Rule) -> Rule:
    label = "abc"
    return Rule(lambda [own label, own f] value: f(value) + label.len())

def chosen(f: own Rule) -> Rule:
    if f(1) > 0:
        return Rule(lambda value: value)
    return f

@shifted
@shifted
def twice_shifted(value: int64) -> int64:
    return value * 2

@labelled
def with_text(value: int64) -> int64:
    return value * 2

@chosen
def picked(value: int64) -> int64:
    return value * 2

def main():
    print(twice_shifted(3))
    print(with_text(3))
    print(picked(3))
"#;

#[test]
fn a_decorated_function_calls_copies_by_name() {
    let module = lowered(RULES);
    assert!(calls_a_copy(&module, "twice_shifted", "shifted::"));
    assert!(calls_a_copy(&module, "with_text", "labelled::"));
    // The text a decorator keeps is a module constant of its own.
    assert!(module
        .functions
        .iter()
        .any(|function| format!("{:?}", function.blocks).contains("CapturedValue")));
}

#[test]
fn a_decorator_that_chooses_what_it_returns_keeps_the_call_of_the_value() {
    let module = lowered(RULES);
    assert!(!callees(&module, "picked")
        .iter()
        .any(|callee| callee.contains("[with ")));
}

#[test]
fn a_view_of_an_element_a_method_returns_starts_on_the_list_itself() {
    let module = lowered(
        r#"
class Node:
    count: int64

class Graph:
    nodes: list[Node]
    names: dict[str, int64]

    def node(mut self, at: int64) -> view mut Node from self:
        return view mut self.nodes[at]

    def name(mut self, key: str) -> view mut int64 from self:
        return view mut self.names[key]

def add(graph: mut Graph):
    view mut node = graph.node(1)
    node.count += 1

def rename(graph: mut Graph):
    view mut name = graph.name("a")
    name += 1

def main():
    mut graph = Graph([Node(1), Node(2)], {"a": 1})
    add(graph)
    rename(graph)
    print(graph.nodes[1].count)
"#,
    );
    let add = callees(&module, "add");
    assert!(
        add.iter().any(|callee| callee.contains("Graph.node[at]")),
        "add calls {add:?}"
    );
    // A view of a dict entry comes from the call, as before.
    let rename = callees(&module, "rename");
    assert!(!rename.iter().any(|callee| callee.contains("[at]")));
}

#[test]
fn an_array_map_runs_its_function_in_a_loop() {
    let source = |element: &str, value: &str| {
        format!(
            "def rule(value: int64) -> {element}:\n    return {value}\n\n\
             def run(grid: Array[int64]) -> Array[{element}]:\n    return grid.map(rule)\n\n\
             def main():\n    print(run(Array[int64].zeros([2])))\n"
        )
    };
    let numbers = callees(&lowered(&source("int64", "value + 1")), "run");
    assert!(
        numbers.iter().any(|callee| callee.contains("\"rule\"")),
        "run calls {numbers:?}"
    );
    // The runtime still makes a mask.
    let mask = callees(&lowered(&source("bool", "value > 0")), "run");
    assert!(!mask.iter().any(|callee| callee.contains("\"rule\"")));
}

const PARTS: &str = r#"
type Rule = Callable[def(value: int64) -> int64]
type Maker = Callable[def() -> Rule]

class Meter:
    total: int64

    def plus(self, value: int64) -> int64:
        return self.total + value

def plain(value: int64) -> int64:
    return value

def made() -> Rule:
    return plain

def through(f: Rule, value: int64) -> int64:
    return f(value) + 1

def onward(f: Rule, value: int64) -> int64:
    return through(f, value)

def from_maker(maker: Maker) -> Rule:
    return maker()

def kept(f: own Rule) -> Rule:
    return f

def named(f: own Rule) -> Rule:
    return kept(f=f)

def main():
    print(onward(plain, 1))
    print(from_maker(made)(1))
    print(named(plain)(1))
    print(Meter(1).plus(1))
"#;

fn parts() -> MirModule {
    let program = crate::check_source(PARTS).expect("the source checks");
    lower_implicit(&program)
}

fn copies(module: &MirModule) -> Copies<'_> {
    Copies {
        indexes: module
            .functions
            .iter()
            .enumerate()
            .map(|(index, function)| (function.name.clone(), index))
            .collect(),
        functions: &module.functions,
        made: Vec::new(),
        constants: Vec::new(),
    }
}

fn plain() -> Known {
    Known::Function("plain".to_string())
}

#[test]
fn what_a_call_returns_is_known_only_when_its_callee_is() {
    let module = parts();
    let copies = copies(&module);
    let result = |name: &str, arg: Option<Known>| {
        let mut effects = false;
        let value = copies.result(name, vec![arg], 0, &mut effects);
        (value.map(|value| value.key()), effects)
    };
    let made = Known::Function("made".to_string());
    assert_eq!(result("from_maker", Some(made)).0.as_deref(), Some("plain"));
    assert_eq!(result("from_maker", None).0, None);
    assert_eq!(result("no_such_function", None), (None, true));
    assert_eq!(result("kept", Some(plain())).0.as_deref(), Some("plain"));
    // A call that names its arguments is left as it is.
    let mut by_name = module.clone();
    for instruction in by_name
        .functions
        .iter_mut()
        .filter(|function| function.name == "named")
        .flat_map(|function| &mut function.blocks)
        .flat_map(|block| &mut block.instructions)
    {
        if let Instruction::Assign {
            value: Rvalue::Call { args, .. },
            ..
        } = instruction
        {
            args[0].name = Some("f".to_string());
        }
    }
    let copies = self::copies(&by_name);
    let value = copies.result("named", vec![Some(plain())], 0, &mut false);
    assert!(value.is_none());
}

#[test]
fn only_a_callable_is_kept_called_and_copied() {
    let module = parts();
    let mut copies = copies(&module);
    let number = Known::Constant(Operand::Int(1));
    assert!(copies.kept(number.clone(), "slot", "made").is_none());
    assert!(copies.kept(plain(), "slot", "made").is_some());

    let rule = module
        .functions
        .iter()
        .find(|function| function.name == "made")
        .expect("the module has the function")
        .return_type
        .clone();
    assert_eq!(copies.callee(&plain(), &rule).as_deref(), Some("plain"));
    let Type::Callable(stated) = &rule else {
        panic!("a rule is a callable");
    };
    let function = Type::Function {
        params: stated.params.clone(),
        return_type: Box::new(stated.return_type.clone()),
    };
    assert_eq!(copies.callee(&plain(), &function).as_deref(), Some("plain"));
    assert!(copies.callee(&number, &rule).is_none());
    assert!(copies.callee(&plain(), &Type::named("int64")).is_none());
    let crowded = Known::Closure {
        function: "plain".to_string(),
        captures: vec![number.clone(), number.clone()],
    };
    assert!(copies.callee(&crowded, &rule).is_none());

    assert_eq!(copies.copy("plain", Vec::new()).as_deref(), Some("plain"));
    assert!(copies.copy("Meter.plus", vec![(1, number)]).is_none());
}

#[test]
fn a_callable_is_written_in_only_where_every_use_is_a_call() {
    let module = parts();
    let mut copies = copies(&module);
    let mut written = |name: &str, local: &str, value: Known, change: &dyn Fn(&mut BasicBlock)| {
        let mut function = module
            .functions
            .iter()
            .find(|function| function.name == name)
            .expect("the module has the function")
            .clone();
        change(&mut function.blocks[0]);
        copies
            .write_in(&mut function, &[(local.to_string(), value)])
            .is_some()
    };
    let place = |name: &str| Operand::Place(name.to_string());
    let number = || Known::Constant(Operand::Int(1));

    assert!(written("through", "f", plain(), &|_| {}));
    assert!(written("onward", "f", plain(), &|_| {}));
    // A call that is given a number as well.
    assert!(written("onward", "f", plain(), &|block| {
        for instruction in &mut block.instructions {
            if let Instruction::Assign {
                value: Rvalue::Call { args, .. },
                ..
            } = instruction
            {
                args[1].value = Operand::Int(1);
            }
        }
    }));
    assert!(written("through", "f", plain(), &|block| {
        block.instructions.push(Instruction::EndOwner {
            place: "f".to_string(),
        });
    }));
    assert!(!written("through", "f", Known::Unknown, &|_| {}));
    assert!(!written("through", "f", plain(), &|block| {
        block
            .instructions
            .push(Instruction::Eval { value: place("f") });
    }));
    assert!(!written("through", "f", plain(), &|block| {
        block.terminator = Terminator::Return(place("f"));
    }));

    assert!(written("through", "value", number(), &|_| {}));
    assert!(!written("through", "value", number(), &|block| {
        block.terminator = Terminator::Return(Operand::MovePlace("value".to_string()));
    }));
    assert!(!written("through", "value", number(), &|block| {
        block.instructions.push(Instruction::Assign {
            target: "value".to_string(),
            value: Rvalue::Use(Operand::Int(2)),
        });
    }));
}

#[test]
fn a_statement_outside_every_function_calls_by_name_too() {
    let module = lowered(
        r#"
type Rule = Callable[def(value: int64) -> int64]

def shifted(f: own Rule) -> Rule:
    return Rule(lambda [own f] value: f(value) + 1)

@shifted
def twice(value: int64) -> int64:
    return value * 2

RULE: Rule = shifted(twice)

print(RULE(3))
"#,
    );
    let top = module
        .top_level
        .as_ref()
        .expect("the program has statements");
    assert!(format!("{:?}", top.blocks).contains("[with "));
}
