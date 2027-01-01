use super::end_first;
use crate::mir::Instruction;

fn release(place: &str) -> Instruction {
    Instruction::Release {
        place: place.to_string(),
    }
}

fn end(place: &str, temp: &str) -> Instruction {
    Instruction::EndLend {
        place: place.to_string(),
        temp: temp.to_string(),
        mutable: true,
    }
}

#[test]
fn releases_wait_for_the_ends_of_lends_they_are_apart_from() {
    let mut steps = [
        release("key"),
        release("%t2"),
        end("self.storage", "%t5"),
        end("self.scope", "%t4"),
        release("after"),
    ];
    assert_eq!(end_first(&mut steps), 4);
    let expected = [
        end("self.storage", "%t5"),
        end("self.scope", "%t4"),
        release("key"),
        release("%t2"),
        release("after"),
    ];
    assert_eq!(format!("{steps:?}"), format!("{expected:?}"));
}

#[test]
fn a_release_of_what_is_lent_stays_where_it_is() {
    for place in ["holder", "%t5"] {
        let mut steps = [release(place), end("holder.items", "%t5")];
        let before = steps.clone();
        assert_eq!(end_first(&mut steps), 2);
        assert_eq!(format!("{steps:?}"), format!("{before:?}"));
    }
}
