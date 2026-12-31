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
