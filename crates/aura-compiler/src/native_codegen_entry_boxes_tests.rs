use super::{held_entry_loans, hold_entries, is_entry_local};
use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction};

const SOURCE: &str = r#"
import control

class Point:
    x: int64
    tags: list[str]

class Store:
    points: dict[int64, Point]

    def tag(mut self, id: int64, tag: str):
        self.points[id].tags.append(tag.clone())

def edited(table: mut dict[int64, list[str]], key: int64):
    view mut row = table[key]
    row.append("a")
    row[0] = "b"

def nested(table: mut dict[int64, dict[int64, list[str]]], key: int64):
    view mut inner = table[key]
    view mut row = inner[key]
    row.append("a")
    row[0] = "b"

def pushed(table: mut dict[int64, list[int64]], key: int64):
    table[key].append(1)

def numbers(points: mut dict[int64, Point], key: int64):
    view mut point = points[key]
    point.x += 1

def shared(table: dict[int64, list[str]], key: int64) -> int64:
    view row = table[key]
    return len(row)

def named(points: mut dict[int64, Point], key: int64) -> view mut str from points:
    return view mut points[key].tags[0]

def element(rows: mut list[list[str]], at: int64):
    view mut row = rows[at]
    row.append("a")

def parsed(text: str) -> Result[int64, str]:
    if text == "":
        return Result.Err("empty")
    return Result.Ok(len(text))

def tried(table: mut dict[int64, list[int64]], key: int64, text: str) -> Result[int64, str]:
    view mut row = table[key]
    row.append(1)
    row[0] = 2
    row.append(try parsed(text))
    return Result.Ok(len(row))

def main():
    mut table = {1: ["x"]}
    edited(table, 1)
    print(shared(table, 1))
    mut inner = {1: {1: ["x"]}}
    nested(inner, 1)
    mut lists = {1: [1]}
    pushed(lists, 1)
    print(tried(lists, 1, "a"))
    mut points = {1: Point(x=1, tags=[])}
    numbers(points, 1)
    mut store = Store(points=points)
    store.tag(1, "t")
    mut more = {1: Point(x=1, tags=["t"])}
    view mut first = named(more, 1)
    first = "u"
    mut rows = [["a"]]
    element(rows, 0)
"#;

fn rewritten(name: &str) -> MirFunction {
    let mut module = lower_source_to_mir(SOURCE).expect("the source should lower");
    hold_entries(&mut module);
    module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("no function `{name}`"))
}

fn instructions(function: &MirFunction) -> impl Iterator<Item = &Instruction> {
    function.blocks.iter().flat_map(|block| &block.instructions)
}

#[test]
fn an_entry_that_is_edited_is_held_until_its_loan_ends() {
    for (name, held) in [("edited", 1), ("nested", 2), ("Store.tag", 1)] {
        let function = rewritten(name);
        assert_eq!(held_entry_loans(&function).len(), held, "{name}");
        let opened = instructions(&function)
            .filter(|instruction| {
                matches!(instruction, Instruction::Lend { temp, .. } if is_entry_local(temp))
            })
            .count();
        assert_eq!(opened, held, "{name}");
        // Each value goes back right before its loan ends.
        for block in &function.blocks {
            for (index, instruction) in block.instructions.iter().enumerate() {
                let Instruction::EndLend { place, temp, .. } = instruction else {
                    continue;
                };
                if is_entry_local(temp) {
                    let next = &block.instructions[index + 1];
                    assert!(
                        matches!(next, Instruction::EndLoan { loan } if loan == place),
                        "{name}"
                    );
                }
            }
        }
        for local in &function.local_types {
            if is_entry_local(&local.name) {
                assert!(matches!(
                    local.ty.to_string().split('[').next(),
                    Some("list" | "dict" | "Point")
                ));
            }
        }
    }
}

#[test]
fn an_entry_inside_a_held_one_is_an_entry_of_its_local() {
    let function = rewritten("nested");
    let sources = instructions(&function)
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan { source, .. } => Some(source.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    // The last is `row[0]`, an element of the inner entry's list.
    assert_eq!(sources, ["table", "%entry0", "%entry1"]);
}

#[test]
fn a_loan_with_a_cheaper_form_or_an_early_way_out_stays() {
    for name in ["pushed", "numbers", "shared", "named", "element", "tried"] {
        assert!(held_entry_loans(&rewritten(name)).is_empty(), "{name}");
    }
}

const SCANS: &str = "\
class Entry:
    name: str
    expires: int64

class Store:
    entries: dict[str, list[Entry]]
    limit: int64

    def scan(self, key: str) -> int64:
        mut total = 0
        match self.entries.lookup(key):
            case Lookup.Found(found):
                for i in range(len(found)):
                    if found[i].expires < self.limit:
                        total += found[i].expires
            case Lookup.Missing:
                pass
        return total

    def weight(self, entry: Entry) -> int64:
        return entry.expires + len(self.entries)

    def weights(self, key: str) -> int64:
        view found = self.entries[key]
        return self.weight(found[0])

    def grown(mut self, key: str) -> int64:
        view mut found = self.entries[key]
        found.append(Entry(name=\"n\", expires=1))
        return found[0].expires

def twice(left: dict[str, list[Entry]], right: dict[str, list[Entry]]) -> int64:
    view found = left[\"a\"]
    return found[0].expires + len(right)

def after(left: dict[str, list[Entry]], right: dict[str, list[Entry]]) -> int64:
    view found = left[\"a\"]
    first = found[0].expires
    return first + len(right)

def names(table: dict[str, list[str]]) -> str:
    view found = table[\"a\"]
    return found[0] + found[1]

def called(table: dict[str, list[Entry]], act: def() -> int64) -> int64:
    view found = table[\"a\"]
    return found[0].expires + act()

def main():
    store = Store(entries={}, limit=1)
    print(store.scan(\"a\") + store.weights(\"a\"))
    mut grown = Store(entries={}, limit=1)
    print(grown.grown(\"a\"))
    print(twice({}, {}) + after({}, {}) + called({}, lambda: 1))
    print(names({}))
";

/// Whether `name` holds an entry, and how many copies of it `name` takes.
fn held_and_copied(name: &str) -> (bool, usize) {
    let instructions = super::super::nested_reads::tests::emitted(SCANS, name);
    let held = instructions.iter().any(
        |instruction| matches!(instruction, Instruction::Lend { temp, .. } if is_entry_local(temp)),
    );
    let copied = instructions
        .iter()
        .filter(
            |instruction| matches!(instruction, Instruction::Retain { place } if is_entry_local(place)),
        )
        .count();
    (held, copied)
}

#[test]
fn a_read_of_a_held_list_names_it() {
    assert_eq!(held_and_copied("Store.grown"), (true, 0));
    assert_eq!(held_and_copied("Store.scan"), (true, 0));
}

#[test]
fn a_shared_loan_is_held_only_where_nothing_else_may_reach_its_dict() {
    // The call may read the dict through `self`, `right` may be the same
    // dict as `left`, and a callable may lead anywhere.
    for name in ["Store.weights", "twice", "called"] {
        assert_eq!(held_and_copied(name), (false, 0), "{name}");
    }
    // A list of texts is read as fast from a copy.
    assert_eq!(held_and_copied("names"), (false, 0));
}
