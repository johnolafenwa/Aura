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
