use crate::lower_source_to_mir;
use crate::mir::{Instruction, MirFunction, Terminator};

use super::peel_function;

const SOURCE: &str = r#"
def push(values: mut list[int64], value: int64):
    values.append(value)

def steps(node: int64, n: int64, values: mut list[int64]) -> int64:
    mut total = 0
    for step in range(4):
        mut next = 0
        if step == 0:
            if node + 1 >= n:
                continue
            next = node + 1
        elif step == 1:
            if node == 0:
                continue
            next = node - 1
        else:
            next = node + step * n
        if next > 100:
            break
        total += abs(next - node) * 3 % 7
        push(values, next)
    return total

def by_parameter(value: int64, n: int64) -> int64:
    mut x = value
    for _ in range(n):
        x += 1
    return x

def nested(value: int64) -> int64:
    mut x = value
    for i in range(4):
        for j in range(4):
            x += i * j
    return x

def long(value: int64) -> int64:
    mut x = value
    for i in range(16):
        x += i
    return x

def appends(values: mut list[int64]) -> int64:
    for i in range(3):
        values.append(i)
    return values.len()

def inside(value: int64, n: int64) -> int64:
    mut x = value
    for i in range(n):
        for d in range(-1, 2):
            x += bump(i * d)
    return x

def empty(value: int64) -> int64:
    mut x = value
    for i in range(10, 3):
        x += i
    return x

def formats(value: int64) -> str:
    mut text = ""
    for i in range(3):
        text = f"{text}{i + value}"
    return text

def at_counter(xs: list[int64]) -> int64:
    mut total = 0
    for i in range(3):
        total += xs[i + 1] * 2
    return total

def at_other(xs: list[int64], start: int64) -> int64:
    mut total = 0
    mut k = start
    for step in range(3):
        if step == 1:
            k = (k * 7) % 5
        total += xs[k] + bump(step)
    return total

def bump(value: int64) -> int64:
    return value + 1

def no_call(at: int64) -> int64:
    mut total = 0
    for d in range(-1, 2):
        total = total * 3 + at * d
    return total

def main():
    mut values: list[int64] = []
    print(no_call(2))
    print(at_counter([1, 2, 3, 4]))
    print(at_other([1, 2, 3, 4, 5], 2))
    print(empty(1))
    print(formats(1))
    print(steps(3, 10, values))
    print(by_parameter(1, 5))
    print(nested(1))
    print(long(1))
    print(appends(values))
    print(inside(1, 3))
"#;

fn function(name: &str) -> MirFunction {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    module
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

fn peeled(name: &str) -> (MirFunction, MirFunction) {
    let before = function(name);
    let mut after = before.clone();
    peel_function(&mut after);
    (before, after)
}

fn targets(terminator: &Terminator) -> Vec<String> {
    super::super::direct_terminator_successors(terminator)
        .into_iter()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_short_counted_loop_runs_each_pass_in_a_copy_of_its_own() {
    let (before, after) = peeled("steps");
    let header = "steps_for_iter_0";
    let loop_blocks = before.blocks.len();
    let copies = after
        .blocks
        .iter()
        .filter(|block| block.label.contains("#peel"))
        .collect::<Vec<_>>();
    // Four copies of the loop's blocks, and the loop itself.
    assert!(!copies.is_empty());
    assert_eq!(copies.len() % 4, 0);
    assert_eq!(after.blocks.len(), loop_blocks + copies.len());
    for pass in 0..4 {
        assert!(after
            .blocks
            .iter()
            .any(|block| block.label == format!("{header}#peel{pass}")));
    }
    assert!(after.blocks.iter().any(|block| block.label == header));
    // The way in reaches the first copy, and no block outside the loop
    // jumps to the loop any more.
    let jumps_to = |label: &str| {
        after
            .blocks
            .iter()
            .filter(|block| targets(&block.terminator).iter().any(|next| next == label))
            .map(|block| block.label.clone())
            .collect::<Vec<_>>()
    };
    assert!(jumps_to(&format!("{header}#peel0"))
        .iter()
        .all(|label| !label.contains("#peel")));
    for pass in 1..4 {
        assert!(jumps_to(&format!("{header}#peel{pass}"))
            .iter()
            .all(|label| label.ends_with(&format!("#peel{}", pass - 1))));
    }
    // The last copy goes on to the loop, whose header the loop's own
    // blocks reach too.
    let into_loop = jumps_to(header);
    assert!(into_loop.iter().any(|label| label.ends_with("#peel3")));
    assert!(into_loop.iter().all(|label| !label.ends_with("#peel0")));
    // The copies keep no safepoint, and name temporaries of their own.
    for copy in &copies {
        assert!(!copy
            .instructions
            .iter()
            .any(|instruction| matches!(instruction, Instruction::Safepoint)));
    }
    let assigned = |label_part: &str| {
        after
            .blocks
            .iter()
            .filter(|block| block.label.ends_with(label_part))
            .flat_map(|block| &block.instructions)
            .filter_map(|instruction| match instruction {
                Instruction::Assign { target, .. } if target.starts_with("%t") => {
                    Some(target.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // The counter, which the block before the loop sets, keeps its name.
    for target in before
        .blocks
        .iter()
        .filter(|block| block.label == before.entry)
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match instruction {
            Instruction::Assign { target, .. } => Some(target),
            _ => None,
        })
    {
        assert!(!after
            .local_types
            .iter()
            .any(|local| local.name.starts_with(&format!("{target}#"))));
    }
    let first = assigned("#peel0");
    assert!(!first.is_empty());
    assert!(first.iter().any(|target| target.ends_with("#peel0")));
    for target in &first {
        let original = target.trim_end_matches("#peel0");
        if before
            .local_types
            .iter()
            .any(|local| local.name == original)
        {
            assert!(after.local_types.iter().any(|local| local.name == *target));
        }
    }
}

#[test]
fn loops_that_do_not_qualify_keep_their_blocks() {
    for name in [
        "by_parameter",
        "nested",
        "long",
        "appends",
        "empty",
        "formats",
        "at_counter",
        "no_call",
    ] {
        let (before, after) = peeled(name);
        assert_eq!(
            after
                .blocks
                .iter()
                .map(|block| block.label.clone())
                .collect::<Vec<_>>(),
            before
                .blocks
                .iter()
                .map(|block| block.label.clone())
                .collect::<Vec<_>>(),
            "{name}"
        );
    }
}

#[test]
fn a_short_loop_inside_a_long_one_is_peeled() {
    let (before, after) = peeled("inside");
    let copies = after
        .blocks
        .iter()
        .filter(|block| block.label.contains("#peel"))
        .count();
    assert!(copies > 0);
    assert_eq!(after.blocks.len(), before.blocks.len() + copies);
    assert!(after
        .blocks
        .iter()
        .any(|block| block.label.ends_with("#peel2")));
    assert!(!after
        .blocks
        .iter()
        .any(|block| block.label.ends_with("#peel3")));
}

#[test]
fn a_loop_that_reads_elements_away_from_its_counter_is_peeled() {
    let (before, after) = peeled("at_other");
    assert!(after.blocks.len() > before.blocks.len());
    assert!(after
        .blocks
        .iter()
        .any(|block| block.label.ends_with("#peel2")));
}
