use super::super::nested_reads::tests::{emitted, lends};
use super::*;

const CLASSES: &str = "\
class Label:
    text: str
    uses: int64

    def rename(mut self, text: str):
        self.text = text.clone()
        self.uses += 1

    def renew(mut self):
        self = Label(text=\"new\", uses=0)

    def size(self) -> int64:
        return len(self.text) + self.uses

class Vec:
    x: float64
    y: float64

    def add(mut self, by: float64):
        self.x += by

    def norm(self) -> float64:
        return self.x * self.x + self.y

class Item:
    label: Label
    other: Label
    pos: Vec
    vel: Vec

class Shelf:
    items: list[Item]

def retitle(label: mut Label):
    label.uses += 1

def swap_uses(a: mut Label, b: mut Label):
    a.uses += b.uses

def longest(a: Label, b: Label) -> int64:
    return max(a.size(), b.size())

def push(v: mut Vec):
    v.x += 1.0

";

fn program(body: &str) -> String {
    format!("{CLASSES}{body}\n\ndef main():\n    print(1)\n")
}

/// Whether `instructions` read or write a whole object at a place inside an
/// element, as words.
fn words_moved(instructions: &[Instruction]) -> (usize, usize) {
    let mut moved = (0, 0);
    for instruction in instructions {
        match instruction {
            Instruction::ReadLoan { .. } => moved.0 += 1,
            Instruction::Assign {
                value: Rvalue::Use(Operand::Place(place)),
                ..
            } if place.ends_with(".pos") => moved.0 += 1,
            Instruction::WriteLoan {
                value: Rvalue::Use(Operand::Place(_)),
                ..
            } => moved.1 += 1,
            _ => {}
        }
    }
    moved
}

#[test]
fn an_object_an_element_holds_is_lent_to_a_call() {
    for (body, count, mutable) in [
        ("def go(items: mut list[Item], i: int64):\n    items[i].label.rename(\"a\")", 1, true),
        ("def go(items: mut list[Item], i: int64):\n    retitle(items[i].label)", 1, true),
        ("def go(items: mut list[Item]):\n    for item in mut items:\n        item.label.rename(\"a\")", 1, true),
        ("def go(items: mut list[Item]):\n    for item in mut items:\n        retitle(item.label)", 1, true),
        ("def go(items: mut list[Item]):\n    for item in mut items:\n        swap_uses(item.label, item.other)", 2, true),
        ("def go(items: mut list[Item]):\n    swap_uses(items[0].label, items[0].other)", 2, true),
        ("def go(shelf: mut Shelf, i: int64):\n    shelf.items[i].label.rename(\"a\")", 1, true),
    ] {
        let source = program(body);
        let lent = lends(&source, "go");
        assert_eq!(lent.len(), count, "{body}: {lent:?}");
        for place in lent {
            assert_eq!(place.starts_with("mut "), mutable, "{body}: {place}");
            assert!(place.ends_with(".label") || place.ends_with(".other"), "{body}: {place}");
        }
        assert!(
            emitted(&source, "go").iter().all(|instruction| !matches!(
                instruction,
                Instruction::BeginElementLoan { projection, .. } if !projection.is_empty()
            )),
            "{body}"
        );
    }
}

#[test]
fn an_object_kept_as_words_is_copied_in_and_out_of_its_element() {
    for (body, moved) in [
        (
            "def go(items: mut list[Item], i: int64):\n    items[i].pos.add(1.0)",
            (1, 1),
        ),
        (
            "def go(items: mut list[Item], i: int64):\n    push(items[i].pos)",
            (1, 1),
        ),
        (
            "def go(items: mut list[Item]):\n    for item in mut items:\n        item.pos.add(1.0)",
            (1, 1),
        ),
        (
            "def go(items: mut list[Item]):\n    for item in mut items:\n        push(item.pos)",
            (1, 1),
        ),
    ] {
        let source = program(body);
        assert_eq!(lends(&source, "go"), Vec::<String>::new(), "{body}");
        assert_eq!(words_moved(&emitted(&source, "go")), moved, "{body}");
    }
}

/// A lend of an object kept as words would take it out of its holder
/// through the runtime and put it back.
#[test]
fn an_object_kept_as_words_in_a_field_is_not_taken_out_for_a_call() {
    for body in [
        "def go(item: mut Item):\n    item.pos.add(1.0)",
        "def go(by: float64) -> float64:\n    mut item = Item(label=Label(text=\"a\", uses=0), other=Label(text=\"b\", uses=0), pos=Vec(x=0.0, y=0.0), vel=Vec(x=0.0, y=0.0))\n    item.vel.add(by)\n    return item.vel.norm()",
    ] {
        let lent = lends(&program(body), "go");
        assert_eq!(lent, Vec::<String>::new(), "{body}");
    }
}

#[test]
fn a_loan_with_other_uses_keeps_its_own_place() {
    for body in [
        "def go(items: mut list[Item], i: int64) -> int64:\n    view mut label = items[i].label\n    label.rename(\"a\")\n    label.uses += 1\n    return label.uses",
        "def go(items: mut list[Item], i: int64, twice: bool):\n    view mut label = items[i].label\n    if twice:\n        label.rename(\"a\")\n    label.rename(\"b\")",
    ] {
        let source = program(body);
        assert!(
            emitted(&source, "go").iter().any(|instruction| matches!(
                instruction,
                Instruction::BeginElementLoan { projection, .. } if projection == "label"
            )),
            "{body}"
        );
    }
}

#[test]
fn a_generic_object_is_lent_when_its_type_arguments_are_known() {
    const GENERIC: &str = "\
class Line[T]:
    items: list[T]
    head: int64

    def put(mut self, value: own T):
        self.items.append(value)
        self.head += 1

class Owner[T]:
    queue: Line[T]

    def put(mut self, value: own T):
        self.queue.put(value)

class Room:
    numbers: Line[int64]
    owner: Owner[str]

";
    let lent = |body: &str| {
        lends(
            &format!("{GENERIC}{body}\n\ndef main():\n    print(1)\n"),
            "go",
        )
    };
    for body in [
        "def go(room: mut Room):\n    room.numbers.put(1)",
        "def go(room: mut Room):\n    room.owner.queue.put(\"a\")",
        "def go(owner: mut Owner[str]):\n    owner.queue.put(\"a\")",
        "def go(rooms: mut list[Room], i: int64):\n    rooms[i].numbers.put(1)",
    ] {
        let lent = lent(body);
        assert_eq!(lent.len(), 1, "{body}: {lent:?}");
    }
    // `T` stands for no one type here, so the object has no known layout.
    let body = "def go[T](owner: mut Owner[T], value: own T):\n    owner.queue.put(value)";
    assert!(lent(body).is_empty(), "{:?}", lent(body));
}

const RULES: &str = "\
trait Rule:
    def step(mut self, x: int64) -> int64
    def seen(self) -> int64

class Add:
    amount: int64

class Tag:
    name: str
    calls: int64

impl Rule for Add:
    def step(mut self, x: int64) -> int64:
        self.amount += x
        return self.amount
    def seen(self) -> int64:
        return self.amount

impl Rule for Tag:
    def step(mut self, x: int64) -> int64:
        self.calls += x
        return self.calls
    def seen(self) -> int64:
        return self.calls

class Machine:
    title: str
    rule: dyn Rule

class Numbers:
    title: str
    add: Add

class Texts:
    title: str
    tag: Tag

impl Rule for Numbers by add

impl Rule for Texts by tag

";

#[test]
fn a_trait_object_in_a_field_is_lent_to_a_method_that_changes_it() {
    let source = |body: &str| format!("{RULES}{body}\n\ndef main():\n    print(1)\n");
    let changed = source("def go(m: mut Machine) -> int64:\n    return m.rule.step(1)");
    assert_eq!(lends(&changed, "go"), ["mut m.rule"]);
    // A method that only reads it needs no lend: the call reads the box in
    // the field.
    let read = source("def go(m: Machine) -> int64:\n    return m.rule.seen()");
    assert!(lends(&read, "go").is_empty());
}

#[test]
fn a_delegated_method_is_lent_the_object_that_implements_it() {
    let source = format!("{RULES}def main():\n    print(1)\n");
    assert_eq!(lends(&source, "Rule for Texts.step"), ["mut self.tag"]);
    assert_eq!(lends(&source, "Rule for Texts.seen"), ["self.tag"]);
    // An object of numbers is passed as its words.
    assert!(lends(&source, "Rule for Numbers.step").is_empty());
}

const OPTIONALS: &str = "\
class Graph:
    layers: list[int64]

    def add(mut self, slot: int64):
        self.layers.append(slot)

    def size(self) -> int64:
        return len(self.layers)

class Holder:
    graph: Graph | None
    other: Graph | None
    count: int64

def fill(graph: mut Graph, slot: int64):
    graph.layers.append(slot)

def measure(graph: mut Graph, holder: Holder):
    graph.layers.append(holder.count)

";

/// A call or an operation that changes the object in an optional gets the
/// object itself, so its list keeps one holder and does not copy.
#[test]
fn an_object_in_an_optional_is_lent_to_what_changes_it() {
    let test = "    if holder.graph is not None:\n        ";
    for (parameter, body, count) in [
        ("holder: mut Holder", format!("{test}holder.graph.add(1)"), 1),
        ("holder: mut Holder", format!("{test}holder.graph.add(holder.count)"), 1),
        ("holder: mut Holder", format!("{test}fill(holder.graph, 1)"), 1),
        ("holder: mut Holder", format!("{test}holder.graph.layers.append(1)"), 2),
        ("holder: mut Holder", format!("{test}holder.graph.layers[0] = 1"), 2),
        (
            "holder: mut Holder",
            "    match mut holder.graph:\n        case Graph as graph:\n            graph.add(1)\n        case None:\n            pass".to_string(),
            1,
        ),
        (
            "holders: mut list[Holder]",
            "    for holder in mut holders:\n        if holder.graph is not None:\n            holder.graph.add(1)".to_string(),
            1,
        ),
    ] {
        let source = format!("{OPTIONALS}def go({parameter}):\n{body}\n\ndef main():\n    print(1)\n");
        let lent = lends(&source, "go");
        assert_eq!(lent.len(), count, "{body}: {lent:?}");
        assert!(lent.iter().all(|place| place.starts_with("mut ")), "{body}: {lent:?}");
    }
}

/// A call that changes objects in fields of `self` gets them where they lie,
/// also when another argument's release follows it.
#[test]
fn objects_in_fields_are_lent_to_a_function_that_changes_them() {
    let source = "\
class Env:
    values: list[int64]
    count: int64

class Machine:
    env: Env
    store: Env

    def step(mut self, turn: int64):
        write(self.env, self.store, f\"n{turn}\")

def write(env: mut Env, store: mut Env, text: str):
    env.count += text.len()
    store.values.append(env.count)

def main():
    print(1)
";
    let places = emitted(source, "Machine.step")
        .iter()
        .filter_map(|instruction| match instruction {
            Instruction::Lend { place, temp, .. } => {
                Some((place.clone(), temp.starts_with("%inline")))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    for field in ["self.env", "self.store"] {
        assert!(
            places.contains(&(field.to_string(), true)),
            "{field}: {places:?}"
        );
    }
}
