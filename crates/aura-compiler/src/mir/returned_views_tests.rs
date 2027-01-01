use super::*;

const SOURCE: &str = r#"
class Node:
    count: int64

class Graph:
    nodes: list[Node]
    names: dict[str, int64]
    width: int64
    reads: int64

    def node(mut self, at: int64) -> view mut Node from self:
        self.reads += 1
        return view mut self.nodes[at]

    def first(mut self) -> view mut int64 from self:
        return view mut self.names["a"]

    def either(mut self, wide: bool) -> view mut int64 from self:
        if wide:
            return view mut self.width
        return view mut self.width

def add(graph: mut Graph):
    view mut node = graph.node(1)
    node.count += 1

def main():
    mut graph = Graph([Node(1), Node(2)], {"a": 1}, 3, 0)
    add(graph)
    view mut first = graph.first()
    first += 1
    view mut width = graph.either(true)
    width += 1
    print(graph.nodes[1].count)
"#;

/// The module as [`expand`] is given it.
fn module() -> MirModule {
    let program = crate::check_source(SOURCE).expect("the source checks");
    let mut module = lower_unresolved(&program);
    resolve_runtime_ops_and_unions(&program, &mut module);
    checks::resolve_checks(&mut module);
    type_args::record_call_type_args(&mut module);
    methods::resolve_methods(&mut module);
    module
}

fn function<'m>(module: &'m MirModule, name: &str) -> &'m MirFunction {
    module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("the module has no `{name}`"))
}

/// The last block of `function` and what it returns.
fn end(function: &MirFunction) -> (BasicBlock, Operand) {
    function
        .blocks
        .iter()
        .find_map(|block| match &block.terminator {
            Terminator::Return(value) => Some((block.clone(), value.clone())),
            _ => None,
        })
        .expect("the function returns")
}

#[test]
fn a_function_is_split_when_all_its_returns_lend_one_place() {
    let module = module();
    assert!(split(function(&module, "Graph.node")).is_some());
    // The key of a dictionary has no position, and two blocks may do more
    // than name a field.
    assert!(split(function(&module, "Graph.first")).is_none());
    assert!(split(function(&module, "Graph.either")).is_none());
}

#[test]
fn a_returned_element_is_followed_back_to_its_read() {
    let module = module();
    let node = function(&module, "Graph.node");
    let (mut block, value) = end(node);
    // An instruction between the read and the loan that makes no local.
    let loan = block
        .instructions
        .iter()
        .position(|instruction| matches!(instruction, Instruction::BeginElementLoan { .. }))
        .expect("the function lends the element");
    block.instructions.insert(loan, Instruction::Safepoint);
    assert!(returned(node, &block, &value).is_some());
    assert!(returned(node, &block, &Operand::Int(1)).is_none());
    let mut by_text = block.clone();
    let Instruction::BeginElementLoan { selector, .. } = &mut by_text.instructions[loan + 1] else {
        panic!("the loan follows what was put before it");
    };
    *selector = Operand::String("a".to_string());
    assert!(returned(node, &by_text, &value).is_none());
    assert!(returned(node, &block, &Operand::Place("other".to_string())).is_none());
}

#[test]
fn a_write_of_the_origin_keeps_it_changeable() {
    let place = |name: &str| Operand::Place(name.to_string());
    let assign = |target: &str, value: Operand| Instruction::Assign {
        target: target.to_string(),
        value: Rvalue::Use(value),
    };
    assert!(!reads_only(&assign("self.reads", Operand::Int(1)), "self"));
    assert!(reads_only(&assign("%t0", Operand::Int(1)), "self"));
    assert!(reads_only(&Instruction::Safepoint, "self"));
    assert!(reads_only(&assign("%t0", place("self.reads")), "self"));
    assert!(!reads_only(
        &assign("%t0", Operand::MovePlace("self.nodes".to_string())),
        "self"
    ));
}

/// Whether the call in `caller` still becomes a loan of its own.
fn lends(caller: &MirFunction, called: &MirFunction) -> bool {
    let splits = BTreeMap::from([(called.name.clone(), split(called).expect("it splits"))]);
    let fields = module()
        .classes
        .into_iter()
        .map(|class| (class.name, class.fields))
        .collect();
    let mut used = BTreeSet::new();
    lend_in(&mut caller.clone(), &splits, &fields, &mut used);
    !used.is_empty()
}

#[test]
fn a_call_is_kept_when_its_copy_or_its_loan_has_another_use() {
    let module = module();
    let node = function(&module, "Graph.node");
    let add = function(&module, "add");
    assert!(lends(add, node));

    let (block, at) = add
        .blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| {
            let at = block.instructions.iter().position(|instruction| {
                matches!(instruction, Instruction::BeginReturnedLoan { .. })
            })?;
            Some((index, at))
        })
        .expect("the function takes the view");
    let Instruction::Assign { target: copied, .. } = add.blocks[block].instructions[at - 1].clone()
    else {
        panic!("the call comes before the loan");
    };

    let mut read = add.clone();
    read.blocks[block].instructions.insert(
        at + 1,
        Instruction::Eval {
            value: Operand::Place(copied.clone()),
        },
    );
    assert!(!lends(&read, node));

    let mut returned = add.clone();
    returned.blocks[block].terminator = Terminator::Return(Operand::Place(copied));
    assert!(!lends(&returned, node));

    // An argument may name its parameter, and has to name one there is.
    for (name, expected) in [("at", true), ("other", false)] {
        let mut named = add.clone();
        let Instruction::Assign {
            value: Rvalue::Call { args, .. },
            ..
        } = &mut named.blocks[block].instructions[at - 1]
        else {
            panic!("the call comes before the loan");
        };
        args[0].name = Some(name.to_string());
        assert_eq!(lends(&named, node), expected, "{name}");
    }
}
