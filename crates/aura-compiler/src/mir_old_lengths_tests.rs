/// The checked code of function `name`, as text.
fn code(source: &str, name: &str) -> String {
    let module = crate::lower_source_to_mir(source).expect("lowers");
    let function = module
        .functions
        .iter()
        .find(|function| function.name.ends_with(name))
        .expect("the function");
    format!("{:?}", function.blocks)
}

fn copies(code: &str) -> bool {
    code.contains("Copy") || code.contains("Clone") || code.contains("\"copy\"")
}

#[test]
fn an_old_value_read_for_its_length_keeps_only_the_length() {
    let source = r#"
class Bag:
    items: list[int64]

    public def add(mut self, x: int64):
        ensures len(self.items) == len(old(self.items)) + 1
        self.items.append(x)

def push(xs: mut list[int64], x: int64):
    ensures len(xs) == len(old(xs)) + 1
    ensures xs.len() > old(xs).len()
    xs.append(x)

def put(counts: mut dict[int64, int64], key: int64):
    ensures len(counts) <= len((old(counts))) + 1
    counts[key] = 1

def grow(numbers: mut set[int64], text: str):
    ensures len(numbers) >= len(old(numbers)) and len(text) == len(old(text))
    numbers.add(1)
"#;
    for name in ["add", "push", "put", "grow"] {
        let code = code(source, name);
        assert!(!copies(&code), "{name}: {code}");
    }
}

#[test]
fn an_old_value_read_for_more_than_its_length_is_copied() {
    let push = |clause: &str| {
        code(
            &format!(
                "def push(xs: mut list[int64], x: int64):\n    ensures {clause}\n    xs.append(x)\n"
            ),
            "push",
        )
    };
    for clause in [
        "len(xs) == len(old(xs)) + 1 and xs != old(xs)",
        "old(xs) != xs",
        "len(old(xs)) == 0 or xs[0] == old(xs)[0]",
        "forall(i in range(len(old(xs))), xs[i] == old(xs)[i])",
    ] {
        // Each `old` is a value of its own, so only the first loses its copy.
        let code = push(clause);
        assert!(copies(&code), "{clause}: {code}");
    }
}
