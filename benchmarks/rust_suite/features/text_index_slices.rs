//! Reads a text by position and cuts words out with slices.
pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let text = "one three seven eleven thirteen ".repeat(n as usize / 32 + 1);
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut at = 0;
    let mut words = 0;
    let mut long = 0;
    let mut check = 0;
    while at < text.len() {
        if bytes[at] == b' ' {
            let word = text[start..at].to_string();
            words += 1;
            if word.len() > 5 {
                long += 1;
            }
            check = (check * 31 + word.as_bytes()[0] as i64) % 1000003;
            start = at + 1;
        }
        at += 1;
    }
    println!("text_index_slices n={n} words={words} long={long} check={check}");
}
