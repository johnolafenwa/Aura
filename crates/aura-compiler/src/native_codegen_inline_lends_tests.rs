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
