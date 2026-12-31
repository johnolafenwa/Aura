use super::{dict_read, state_entry_reads, LOCAL_PREFIX};
use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction};
use crate::runtime_ops::DictOp;

const SOURCE: &str = r#"
class Shop:
    pairs: dict[int64, (int64, int64)]
    totals: dict[(int64, int64), int64]

    def second(self, code: int64) -> int64:
        match self.pairs.get(code):
            case Lookup.Found(pair):
                return pair[1]
            case Lookup.Missing:
                return 0

    def add(mut self, key: (int64, int64)):
        if key in self.totals:
            self.totals[key] += 1
        else:
            self.totals[key] = 1

def found(pairs: dict[int64, (int64, int64)], code: int64) -> int64:
    match pairs.get(code):
        case Lookup.Found(pair):
            return pair[0]
        case _:
            return -1

def kept(pairs: dict[int64, (int64, int64)], code: int64) -> int64:
    result = pairs.get(code)
    print(result)
    match result:
        case Lookup.Found(pair):
            return pair[0]
        case Lookup.Missing:
            return -1

def texts(names: dict[int64, (str, int64)], code: int64) -> int64:
    match names.get(code):
        case Lookup.Found(pair):
            return pair[1]
        case Lookup.Missing:
            return -1

def counted(cells: mut dict[(int64, int64), int64], cell: (int64, int64), by: int64):
    cells[cell] += by * 2

def step(cells: dict[(int64, int64), int64]) -> int64:
    return len(cells)

def called(cells: mut dict[(int64, int64), int64], cell: (int64, int64)):
    total = cells[cell]
    size = step(cells)
    cells[cell] = total + size

def moved(cells: mut dict[(int64, int64), int64], cell: (int64, int64), to: (int64, int64)):
    total = cells[cell]
    cells[to] = total + 1

def by_text(counts: mut dict[str, int64], word: str):
    counts[word.clone()] += 1

def main():
    pairs = {1: (1, 2)}
    print(found(pairs, 1) + kept(pairs, 1) + texts({1: ("a", 1)}, 1))
    mut cells = {(1, 2): 1, (3, 4): 2}
    counted(cells, (1, 2), 3)
    called(cells, (1, 2))
    moved(cells, (1, 2), (3, 4))
    mut counts = {"a": 1}
    by_text(counts, "a")
    mut shop = Shop(pairs=pairs, totals=cells)
    shop.add((1, 2))
    print(shop.second(1))
"#;

fn rewritten(name: &str) -> MirFunction {
    let mut module = lower_source_to_mir(SOURCE).expect("the source should lower");
    state_entry_reads(&mut module);
    module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

fn instructions(function: &MirFunction) -> impl Iterator<Item = &Instruction> {
    function.blocks.iter().flat_map(|block| &block.instructions)
}

fn ops(function: &MirFunction) -> Vec<DictOp> {
    instructions(function)
        .filter_map(|instruction| dict_read(instruction).map(|read| read.op))
        .collect()
}

/// The projections and mutability of the loans the pass made.
fn loans(function: &MirFunction) -> Vec<(String, bool)> {
    instructions(function)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan {
                loan,
                projection,
                mutable,
                ..
            } if loan.starts_with(LOCAL_PREFIX) => Some((projection.clone(), *mutable)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_get_of_numbers_that_is_only_matched_becomes_a_test_and_a_read() {
    for name in ["found", "Shop.second"] {
        let ops = ops(&rewritten(name));
        assert!(
            matches!(
                ops[..],
                [
                    DictOp::ContainsKey | DictOp::ContainsKeyInt64,
                    DictOp::Index
                ]
            ),
            "{name}: {ops:?}"
        );
    }
    for name in ["kept", "texts"] {
        let ops = ops(&rewritten(name));
        assert!(
            matches!(ops[..], [DictOp::Get | DictOp::GetInt64]),
            "{name}: {ops:?}"
        );
    }
}

#[test]
fn an_update_reads_and_writes_through_one_loan() {
    let function = rewritten("counted");
    assert_eq!(loans(&function), [(String::new(), true)]);
    assert!(ops(&function).is_empty());
    // The loan begins its block, where the test before it finds the entry.
    let function = rewritten("Shop.add");
    assert_eq!(loans(&function), [(String::new(), true)]);
    let begins = function.blocks.iter().any(|block| {
        let first = block
            .instructions
            .iter()
            .find(|instruction| !matches!(instruction, Instruction::SourceLocation { .. }));
        matches!(first, Some(Instruction::BeginElementLoan { .. }))
    });
    assert!(begins);
    for name in ["called", "moved", "by_text"] {
        assert!(loans(&rewritten(name)).is_empty(), "{name}");
    }
}
