//! Uses one generic stack class for numbers and for texts.
struct Stack<T> {
    items: Vec<T>,
}

impl<T> Stack<T> {
    fn push(&mut self, item: T) {
        self.items.push(item);
    }

    fn pop(&mut self) -> Option<T> {
        self.items.pop()
    }
}

pub fn run(args: &[String]) {
    let n: i64 = args[0].parse().unwrap();
    let mut numbers = Stack { items: Vec::new() };
    let mut texts = Stack { items: Vec::new() };
    let mut total = 0;
    let mut letters = 0;
    for i in 0..n {
        numbers.push(i);
        if i % 3 == 0 {
            if let Some(value) = numbers.pop() {
                total += value;
            }
        }
        if i % 8 == 0 {
            texts.push(format!("t{i}"));
        }
        if i % 16 == 0 {
            if let Some(text) = texts.pop() {
                letters += text.len();
            }
        }
    }
    println!(
        "generic_stack_mixed n={n} total={total} letters={letters} left={},{}",
        numbers.items.len(),
        texts.items.len()
    );
}
