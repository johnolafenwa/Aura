use super::{cut_appends, CutAppend};
use crate::lower_source_to_mir;

const SOURCE: &str = r#"
def cut(data: list[uint8], fields: mut list[str]) -> bool:
    match own str.from_bytes(data[0:2]):
        case Result.Ok(value):
            fields.append(value)
            fields.append("end")
        case Result.Err(_):
            return false
    return true

def measured(data: list[uint8], fields: mut list[str]) -> int64:
    mut total = 0
    match own str.from_bytes(data[0:2]):
        case Result.Ok(value):
            total += value.byte_len()
            fields.append(value)
        case Result.Err(_):
            return -1
    return total

def doubled(data: list[uint8], fields: mut list[str]):
    match own str.from_bytes(data[0:2]):
        case Result.Ok(value):
            fields.append(value + value)
        case Result.Err(_):
            pass

def main():
    mut fields = list[str]()
    data = "ab".to_bytes()
    print(cut(data, fields))
    print(measured(data, fields))
    doubled(data, fields)
    print(f"{fields}")
"#;

fn appends(name: &str) -> Vec<CutAppend> {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .expect("the function should exist");
    cut_appends(function).into_values().collect()
}

#[test]
fn a_text_that_is_only_appended_joins_its_list_where_it_is_checked() {
    let [append] = &appends("cut")[..] else {
        panic!("one append should be found");
    };
    assert_eq!(append.list, "fields");
}

#[test]
fn a_text_the_arm_reads_first_or_changes_is_made_as_before() {
    assert_eq!(appends("measured"), Vec::new());
    assert_eq!(appends("doubled"), Vec::new());
}
