use super::*;

/// How many loans of a dictionary's entries the loop of `function` begins.
fn loans_in_loop(source: &str, function: &str) -> usize {
    let module = crate::lower_source_to_mir(source).expect("the source lowers");
    module
        .functions
        .iter()
        .find(|candidate| candidate.name == function)
        .expect("the module has the function")
        .blocks
        .iter()
        .filter(|block| block.label.contains("_for_body_"))
        .flat_map(|block| &block.instructions)
        .filter(|instruction| matches!(instruction, Instruction::BeginElementLoan { .. }))
        .count()
}

fn program(body: &str) -> String {
    format!(
        "class Shelf:\n    table: dict[str, list[int64]]\n\n\
         def fill(table: mut dict[str, list[int64]], key: str, at: int64) -> int64:\n{body}    return 0\n\n\
         def put(shelf: mut Shelf, keys: own list[str]):\n    key = keys[0].clone()\n    \
         for value in mut shelf.table[key]:\n        value += key.len()\n\n\
         def main():\n    mut table = {{\"a\": [1, 2]}}\n    print(fill(table, \"a\", 0))\n    \
         mut shelf = Shelf(table)\n    put(shelf, [\"a\"])\n    print(shelf.table)\n"
    )
}

#[test]
fn a_loop_finds_the_entry_once() {
    for body in [
        "    for value in mut table[key]:\n        value += 1\n",
        "    for value in mut table[\"a\"]:\n        value += 1\n",
        // The key is only read, and every way out ends the loan.
        "    for value in mut table[key]:\n        if value > 9:\n            break\n        \
         if value == at:\n            return value\n        if value == 1:\n            continue\n        \
         value += key.len()\n",
    ] {
        assert_eq!(loans_in_loop(&program(body), "fill"), 0, "{body}");
    }
}

#[test]
fn a_loop_whose_key_is_a_text_of_its_own_looks_it_up_each_time() {
    let body = "    for value in mut table[key]:\n        value += 1\n";
    assert_eq!(loans_in_loop(&program(body), "put"), 1);
}

/// A function with one loop over a dictionary's list, before any pass.
fn plain_loop(body: &str) -> MirFunction {
    let source = format!(
        "def run(table: mut dict[int64, list[int64]], key: int64, stop: bool) -> int64:\n{body}    \
         return 0\n\ndef main():\n    mut table = {{1: [1, 2]}}\n    print(run(table, 1, false))\n"
    );
    let program = crate::check_source(&source).expect("the source checks");
    lower_implicit(&program)
        .functions
        .into_iter()
        .find(|function| function.name == "run")
        .expect("the module has the function")
}

/// The plan for the one loop of `function`, and the block the loan is in.
fn planned(function: &MirFunction) -> Option<Plan> {
    (0..function.blocks.len()).find_map(|block| plan(function, block, &BTreeMap::new()))
}

/// The function with one change made to it, by a closure that is given the
/// block of the loop's loan, where the loan is in it, and the plan.
fn changed(function: &MirFunction, change: impl FnOnce(&mut MirFunction, usize, &Plan)) -> bool {
    let known = planned(function).expect("the loop starts out as one the pass takes");
    let at = *known.begin.last().expect("the plan moves the loan");
    let mut function = function.clone();
    change(&mut function, at, &known);
    planned(&function).is_some()
}

const ADD: &str = "    for value in mut table[key]:\n        value += 1\n";

#[test]
fn a_key_written_as_a_number_finds_its_entry_once() {
    assert!(planned(&plain_loop(
        "    for value in mut table[1]:\n        value += 1\n"
    ))
    .is_some());
}

#[test]
fn only_the_entry_the_loop_has_read_is_lent_early() {
    let function = plain_loop(ADD);
    // The block puts the key in a temporary for the loan to select by.
    let select = |key: Operand| {
        move |function: &mut MirFunction, _: usize, known: &Plan| {
            let Instruction::Assign { value, .. } =
                &mut function.blocks[known.body].instructions[known.begin[0]]
            else {
                panic!("the plan names the key's temporary");
            };
            *value = Rvalue::Use(key);
        }
    };
    assert!(!changed(&function, select(Operand::Bool(true))));
    assert!(!changed(&function, select(Operand::Int(7))));
    // What comes between the key and the loan does not matter.
    assert!(changed(&function, |function, _, known| {
        let entry = &mut function.blocks[known.entry].instructions;
        let loan = entry
            .iter()
            .position(|instruction| matches!(instruction, Instruction::BeginElementLoan { .. }))
            .expect("the entry is read before the loop");
        entry.insert(loan, Instruction::Safepoint);
    }));
    // Something names the dictionary after its entry was read.
    assert!(!changed(&function, |function, _, known| {
        function.blocks[known.entry]
            .instructions
            .push(Instruction::Retain {
                place: "table".to_string(),
            });
    }));
}

#[test]
fn a_loop_with_another_way_in_keeps_its_loans() {
    let function = plain_loop(ADD);
    assert!(!changed(&function, |function, _, known| {
        let again = BasicBlock {
            label: "again".to_string(),
            instructions: Vec::new(),
            terminator: function.blocks[known.entry].terminator.clone(),
        };
        function.blocks.push(again);
    }));
    assert!(!changed(&function, |function, _, known| {
        let Terminator::Goto(header) = function.blocks[known.entry].terminator.clone() else {
            panic!("the loop is entered by a jump");
        };
        function.blocks.push(BasicBlock {
            label: "around".to_string(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Operand::Int(0)),
        });
        function.blocks[known.entry].terminator = Terminator::Branch {
            condition: Operand::Place("stop".to_string()),
            then_label: header,
            else_label: "around".to_string(),
        };
    }));
}

#[test]
fn a_loan_that_does_not_begin_and_end_once_for_each_element_stays() {
    let function = plain_loop(ADD);
    let end = |known: &Plan| Instruction::EndLoan {
        loan: known.loan.clone(),
    };
    assert!(!changed(&function, |function, _, known| {
        function.blocks[known.ends[0]].instructions.push(end(known));
    }));
    assert!(!changed(&function, |function, at, known| {
        let block = &mut function.blocks[known.body].instructions;
        block.insert(at + 1, block[at].clone());
    }));
    assert!(!changed(&function, |function, _, known| {
        for block in &known.ends {
            function.blocks[*block].instructions.retain(
                |instruction| !matches!(instruction, Instruction::EndLoan { loan } if *loan == known.loan),
            );
        }
    }));
    // One of two ways to the same block ends the loan.
    let function = plain_loop(
        "    for value in mut table[key]:\n        if stop:\n            value += 2\n        value += 1\n",
    );
    let known = planned(&function).expect("the loop is one the pass takes");
    for block in 0..function.blocks.len() {
        if function.blocks[block].label.contains("_if_") {
            assert!(!changed(&function, |function, _, _| {
                function.blocks[block].instructions.insert(0, end(&known));
            }));
        }
    }
}

#[test]
fn a_way_out_after_the_loan_has_ended_ends_the_earlier_loan() {
    let function = plain_loop(ADD);
    let leave = |by_match: bool| {
        move |function: &mut MirFunction, _: usize, known: &Plan| {
            let last = known.ends[0];
            let Terminator::Goto(header) = function.blocks[last].terminator.clone() else {
                panic!("the loop jumps back to its start");
            };
            function.blocks.push(BasicBlock {
                label: "outside".to_string(),
                instructions: Vec::new(),
                terminator: Terminator::Return(Operand::Int(0)),
            });
            let condition = Operand::Place("stop".to_string());
            function.blocks[last].terminator = if by_match {
                Terminator::ForRange {
                    binding: "other".to_string(),
                    iterable: condition,
                    body_label: header,
                    exit_label: "outside".to_string(),
                }
            } else {
                Terminator::Branch {
                    condition,
                    then_label: "outside".to_string(),
                    else_label: header,
                }
            };
        }
    };
    assert!(!changed(&function, leave(true)));

    let known = planned(&function).expect("the loop is one the pass takes");
    let mut function = function;
    leave(false)(&mut function, 0, &known);
    let known = planned(&function).expect("a branch out of the loop can end the loan");
    assert_eq!(known.left.len(), 2, "the loop's end and the new way out");
    let loan = known.loan.clone();
    apply(&mut function, known);
    for target in function
        .blocks
        .iter()
        .filter(|block| block.label.contains("_leaves_"))
    {
        assert!(
            matches!(&target.instructions[..], [Instruction::EndLoan { loan: ended }] if *ended == loan)
        );
    }
    assert!(planned(&function).is_none());
}

#[test]
fn a_branch_on_the_key_keeps_the_loans_in_the_loop() {
    let function = plain_loop(
        "    for value in mut table[key]:\n        if stop:\n            value += 2\n        value += 1\n",
    );
    assert!(!changed(&function, |function, _, known| {
        for block in &mut function.blocks[known.body..] {
            if let Terminator::Branch { condition, .. } = &mut block.terminator {
                *condition = Operand::Place("key".to_string());
            }
        }
    }));
}
