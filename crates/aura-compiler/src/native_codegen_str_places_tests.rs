use crate::lower_source_to_mir;
use crate::mir::Instruction;

use super::{appending_read, place_append};

const SOURCE: &str = r#"
class Log:
    text: str
    name: str

    def add(mut self, piece: str):
        self.text += piece

    def add_name(mut self):
        self.text += self.name

    def add_number(mut self, number: int64):
        self.text += f"{number},"

    def replace(mut self, piece: str):
        self.text = self.name + piece

def make(number: int64) -> str:
    return f"<{number}>"

def element(logs: mut list[Log], piece: str):
    logs[0].text += piece

def element_call(logs: mut list[Log], number: int64):
    logs[0].text += make(number)

def view(names: mut list[str], number: int64):
    view mut name = names[0]
    name += "a"
    name += f"{number}{number}"

def doubled(names: mut list[str]):
    view mut name = names[0]
    name += f"{name}"

def local(piece: str) -> str:
    mut text = ""
    text += piece
    return text
"#;

/// The places that `function` appends to, and whether a read of each was
/// left out.
fn appends(function: &str) -> Vec<(String, bool)> {
    let program = lower_source_to_mir(SOURCE).expect("the program lowers");
    let function = program
        .functions
        .iter()
        .find(|candidate| candidate.name == function)
        .expect("the function is lowered");
    let mut found = Vec::new();
    for block in &function.blocks {
        let mut read: Option<(&str, &str)> = None;
        for start in 0..block.instructions.len() {
            let instructions: &[Instruction] = &block.instructions[start..];
            if let Some(skipped) = appending_read(instructions) {
                read = Some(skipped);
                continue;
            }
            let append = place_append(instructions, |left| {
                read.filter(|(target, _)| *target == left)
                    .map(|(_, loan)| loan)
            });
            if let Some(append) = append {
                let left_out = read.is_some_and(|(_, loan)| loan == append.place);
                found.push((append.place.to_string(), left_out));
            }
        }
    }
    found
}

#[test]
fn an_append_to_a_field_names_the_field() {
    for function in ["Log.add", "Log.add_name", "Log.add_number"] {
        assert_eq!(appends(function), [("self.text".to_string(), false)]);
    }
    assert!(appends("Log.replace").is_empty());
}

#[test]
fn an_append_to_an_element_leaves_out_the_read() {
    for function in ["element", "element_call"] {
        let found = appends(function);
        assert!(matches!(found.as_slice(), [(_, true)]), "{found:?}");
    }
    let found = appends("view");
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_text_added_to_itself_is_read_first() {
    let found = appends("doubled");
    assert!(found.iter().all(|(_, left_out)| !left_out), "{found:?}");
}
