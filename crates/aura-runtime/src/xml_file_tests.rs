use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::runtime_value::FileValue;
use crate::xml_codec::Event;

use super::read_file;

#[test]
fn xml_file_adapter_streams_a_real_file() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("aura-xml-{}-{stamp}", std::process::id()));
    let text = "é".repeat(16_384);
    fs::write(&path, format!("<root>{text}</root>")).unwrap();
    let file = FileValue::open(path.to_str().unwrap()).unwrap();
    let mut reader = read_file(file);
    let start = reader.next_event();
    let contents = reader.next_event();
    let end = reader.next_event();
    drop(reader);
    fs::remove_file(&path).unwrap();
    assert!(matches!(start.unwrap(), Some(Event::Start(_))));
    assert_eq!(contents.unwrap(), Some(Event::Text(text)));
    assert!(matches!(end.unwrap(), Some(Event::End(_))));
}
