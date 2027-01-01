use crate::mir::{Instruction, Operand, Rvalue};

/// The instructions of `name` in `source`, as the emitter gets them.
pub(in super::super) fn emitted(source: &str, name: &str) -> Vec<Instruction> {
    let module = crate::mir::lower_source_keeping_calls(source).expect("the program should lower");
    let module = super::super::validated_for_emission(&module).expect("the module should validate");
    module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should be there")
        .blocks
        .iter()
        .flat_map(|block| block.instructions.clone())
        .collect()
}

/// The places `name` lends, a `mut` one marked.
pub(in super::super) fn lends(source: &str, name: &str) -> Vec<String> {
    emitted(source, name)
        .into_iter()
        .filter_map(|instruction| match instruction {
            Instruction::Lend { place, mutable, .. } => {
                Some(format!("{}{place}", if mutable { "mut " } else { "" }))
            }
            _ => None,
        })
        .collect()
}

fn copies(source: &str, name: &str) -> usize {
    emitted(source, name)
        .iter()
        .filter(|instruction| matches!(instruction, Instruction::Release { .. }))
        .count()
}

const CLASSES: &str = "\
copy class Point:
    x: int64

class Inner:
    marks: list[int64]

class Contact:
    points: list[Point]
    inner: Inner
    rows: list[Inner]
    seen: dict[str, int64]

class World:
    contacts: list[Contact]
    order: list[int64]
    data: Array[float64]

def next(items: mut list[int64]) -> int64:
    items.append(1)
    return 0

def bump(contact: mut Contact):
    contact.points[0].x += 1

def renew(contact: mut Contact):
    contact = Contact(points=[], inner=Inner(marks=[]), rows=[], seen={})

";

fn world(body: &str) -> String {
    format!("{CLASSES}{body}\n\ndef main():\n    print(1)\n")
}

#[test]
fn a_read_through_an_element_lends_the_field() {
    for body in [
        "def read(cs: list[Contact], i: int64) -> int64:\n    return cs[i].points[i].x",
        "def read(cs: list[Contact], i: int64) -> int64:\n    return len(cs[i].points)",
        "def read(cs: list[Contact], i: int64) -> int64:\n    return cs[i].inner.marks[i]",
        "def read(cs: list[Contact], i: int64) -> bool:\n    return \"a\" in cs[i].seen",
        "def read(cs: list[Contact], i: int64) -> int64:\n    view row = cs[i].points\n    return row[i].x",
        "def read(cs: list[Contact], i: int64) -> int64:\n    view row = cs[i].points\n    return row.len()",
    ] {
        let source = world(body);
        assert_eq!(lends(&source, "read").len(), 1, "{body}");
        assert_eq!(copies(&source, "read"), 0, "{body}");
    }
}

#[test]
fn a_read_through_a_field_of_self_borrows_the_list_there() {
    let source = world(
        "class Holder:\n    world: list[Contact]\n    order: list[int64]\n\n    def read(self, i: int64) -> int64:\n        return self.world[i].points[self.order[i]].x",
    );
    let begun = emitted(&source, "Holder.read")
        .into_iter()
        .filter_map(|instruction| match instruction {
            Instruction::BeginElementLoan {
                source, mutable, ..
            } => Some((source, mutable)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(begun, [("self.world".to_string(), false)]);
    assert_eq!(copies(&source, "Holder.read"), 0);
}

#[test]
fn a_deeper_read_nests_its_loans() {
    let source =
        world("def read(cs: list[Contact], i: int64) -> int64:\n    return cs[i].rows[i].marks[i]");
    let nested = emitted(&source, "read")
        .iter()
        .filter(|instruction| {
            matches!(
                instruction,
                Instruction::Reborrow { .. } | Instruction::ReborrowElement { .. }
            )
        })
        .count();
    assert_eq!(nested, 2);
    assert_eq!(lends(&source, "read").len(), 1);
    assert_eq!(copies(&source, "read"), 0);
}

#[test]
fn a_selector_that_may_change_the_list_keeps_the_copy() {
    for body in [
        // A call could reach the list.
        "def read(cs: mut list[Contact], order: mut list[int64], i: int64) -> int64:\n    return cs[i].points[next(order)].x",
        // The list is named again while its element would be borrowed.
        "def read(cs: list[Contact], i: int64) -> int64:\n    return cs[i].points[cs[0].inner.marks[0]].x",
    ] {
        let source = world(body);
        assert!(copies(&source, "read") > 0, "{body}");
    }
}

#[test]
fn a_call_that_keeps_an_element_takes_it_where_it_lies() {
    let kept = world("def run(cs: mut list[Contact], i: int64):\n    bump(cs[i])");
    assert_eq!(lends(&kept, "run").len(), 1);
    // `renew` releases the box it was given.
    let replaced = world("def run(cs: mut list[Contact], i: int64):\n    renew(cs[i])");
    assert_eq!(lends(&replaced, "run").len(), 0);
}

#[test]
fn an_array_in_a_field_is_lent_to_each_access() {
    let source = world(
        "def run(world: mut World, i: int64) -> float64:\n    world.data[i] = 1.0\n    return world.data[i]",
    );
    assert_eq!(lends(&source, "run"), ["mut world.data", "world.data"]);
}

#[test]
fn a_row_of_a_list_of_lists_is_left_alone() {
    let source = world(
        "def run(rows: list[list[int64]], i: int64) -> int64:\n    view row = rows[i]\n    return row.len()",
    );
    assert_eq!(lends(&source, "run").len(), 0);
}

#[test]
fn a_row_a_loop_changes_is_lent_to_the_read_of_its_length() {
    let run = |body: &str| lends(&world(body), "run").len();
    assert_eq!(
        run("def run(rows: mut list[list[int64]]):\n    for row in mut rows:\n        for value in mut row:\n            value += 1"),
        1
    );
    // Each list on the way to the innermost one is lent once.
    assert_eq!(
        run("def run(cubes: mut list[list[list[int64]]]):\n    for plane in mut cubes:\n        for row in mut plane:\n            for value in mut row:\n                value += 1"),
        2
    );
}

#[test]
fn a_call_that_keeps_a_row_takes_it_where_it_lies() {
    let run = |callee: &str, call: &str| {
        let source = world(&format!(
            "{callee}\n\ndef run(a: mut list[list[float64]], b: list[list[float64]], i: int64):\n    {call}"
        ));
        lends(&source, "run").len()
    };
    let axpy = "def axpy(row: mut list[float64], other: list[float64], m: float64):\n    for j in range(row.len()):\n        row[j] += m * other[j]";
    // The row that is only read is reached through a loan of its own.
    assert!(run(axpy, "axpy(a[i], b[i], 2.0)") > 0);
    assert!(run(
        "def fill(row: mut list[float64], n: int64):\n    for j in range(n):\n        row.append(0.0)\n        row[j] = 1.0",
        "fill(a[i], 3)"
    ) > 0);
    // Each of these may hand back another box than it was given.
    for callee in [
        "def fill(row: mut list[float64], n: int64):\n    row = [0.0] * n",
        "def other(row: mut list[float64]):\n    row = [0.0]\n\ndef fill(row: mut list[float64], n: int64):\n    other(row)",
    ] {
        assert_eq!(run(callee, "fill(a[i], 3)"), 0, "{callee}");
    }
}

#[test]
fn a_row_of_an_array_is_written_where_the_array_lies() {
    // A second holder of the Array would make the write copy all of it.
    let run = |parameters: &str, body: &str| {
        let source = format!(
            "class Net:\n    table: Array[float64]\n    step: Array[float64]\n\nclass Nets:\n    first: Net\n    layers: list[Net]\n    named: dict[str, Array[float64]]\n\ndef run({parameters}, row: Array[float64]):\n    {body}\n\ndef main():\n    print(1)\n"
        );
        lends(&source, "run")
    };
    let net = "net: mut Net";
    assert_eq!(run(net, "net.table[7, :] += row"), ["mut net.table"]);
    assert_eq!(run(net, "net.table[7, :] = row.clone()"), ["mut net.table"]);
    assert_eq!(run(net, "net.table.fill(0.5)"), ["mut net.table"]);
    assert_eq!(run(net, "net.table[:, 1:3, 0] = 0.5"), ["mut net.table"]);
    // Another field of the object is a slot of its own.
    assert_eq!(run(net, "net.table[7, :] += net.step"), ["mut net.table"]);
    assert_eq!(
        run(net, "view mut table = net.table\n    table[7, :] += row"),
        ["mut net.table"]
    );
    // The operand is the Array itself, so the call needs both.
    assert!(run(net, "net.step += net.step").is_empty());
    let nets = "nets: mut Nets";
    for body in [
        "nets.first.table[7, :] += row",
        "nets.layers[0].table[7, :] += row",
        "for net in mut nets.layers:\n        net.table[7, :] += row",
        "nets.named[\"w\"][7, :] += row",
        "view mut first = nets.first\n    first.table[7, :] += first.step",
    ] {
        let lent = run(nets, body);
        assert_eq!(
            lent.iter().filter(|lend| lend.starts_with("mut ")).count(),
            1,
            "{body}: {lent:?}"
        );
    }
    assert_eq!(
        run("all: mut list[Array[float64]]", "all[1][7, :] += row").len(),
        1
    );
}

#[test]
fn a_view_of_a_field_that_may_change_it_reads_it_where_it_lies() {
    let source = format!(
        "{CLASSES}
def total(contact: mut Contact) -> int64:
    view mut rows = contact.rows
    mut total = 0
    for i in range(len(rows)):
        total += len(rows[i].marks)
    rows.pop()
    return total

def main():
    pass
"
    );
    let lends = lends(&source, "total");
    assert_eq!(copies(&source, "total"), 0, "{lends:?}");
    assert!(lends.contains(&"contact.rows".to_string()), "{lends:?}");
}

#[test]
fn a_changed_record_is_kept_as_words_beside_any_field_of_a_view() {
    const SOURCE: &str = "\
copy class Tile:
    dirt: int64

class Plan:
    name: str
    waste: int64
    tags: list[int64]

def wear(tile: mut Tile, waste: int64):
    tile.dirt += waste

def name(tile: mut Tile, name: str):
    tile.dirt += name.len()

def tag(tile: mut Tile, tags: list[int64]):
    tile.dirt += tags.len()

def operate(tiles: mut list[Tile], plans: list[Plan], i: int64):
    view plan = plans[i]
    CALL

def main():
    print(1)
";
    for call in [
        "wear(tiles[i], plan.waste)",
        "name(tiles[i], plan.name)",
        "tag(tiles[i], plan.tags)",
    ] {
        let instructions = emitted(&SOURCE.replace("CALL", call), "operate");
        // The record's words are stored where the element lies after the call.
        assert!(
            instructions
                .iter()
                .any(|instruction| matches!(instruction, Instruction::WriteLoan { .. })),
            "{call}: {instructions:#?}"
        );
    }
}

/// A flag read at the end of a path through lists of objects is read there,
/// and no object on the way is copied.
#[test]
fn a_field_of_an_element_deep_in_lists_is_read_where_it_lies() {
    let source = "\
class Binding:
    name: str
    constant: bool

class Frame:
    bindings: list[Binding]

class Scope:
    frames: list[Frame]

    def fixed(self, frame: int64, slot: int64) -> bool:
        return self.frames[frame].bindings[slot].constant

def main():
    print(1)
";
    assert_eq!(copies(source, "Scope.fixed"), 0);
    assert!(emitted(source, "Scope.fixed")
        .iter()
        .any(|instruction| matches!(
            instruction,
            Instruction::Assign { value: Rvalue::Use(Operand::Place(place)), .. }
                if place.ends_with(".constant")
        )));
}
