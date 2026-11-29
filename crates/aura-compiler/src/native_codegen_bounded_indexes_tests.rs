use crate::lower_source_to_mir;
use crate::mir::MirFunction;
use crate::sema::Type;

use super::super::list_snapshots::list_snapshot_regions;
use super::super::range_loops::{RangeBound, RangeGuard};
use super::{bounded_proof, BoundedProof};

const SOURCE: &str = r#"
copy class Entry:
    dist: int64
    node: int64

def sift_down(heap: mut list[int64]):
    size = heap.len()
    mut i = 0
    while true:
        left = 2 * i + 1
        right = left + 1
        mut smallest = i
        if left < size and heap[left] < heap[smallest]:
            smallest = left
        if right < size and heap[right] < heap[smallest]:
            smallest = right
        if smallest == i:
            break
        heap.swap(smallest, i)
        i = smallest

def sift_entries(heap: mut list[Entry]):
    size = heap.len()
    mut i = 0
    while true:
        left = 2 * i + 1
        mut smallest = i
        if left < size and heap[left].dist < heap[smallest].dist:
            smallest = left
        if smallest == i:
            break
        heap.swap(smallest, i)
        i = smallest

def any_bound(xs: list[int64], limit: int64) -> int64:
    mut total = 0
    mut i = 0
    while true:
        if i < limit:
            total += xs[i]
        else:
            break
        i = 2 * i + 1
    return total

def doubled(xs: mut list[int64]) -> int64:
    size = xs.len()
    mut total = 0
    mut i = 1
    while true:
        if i < size:
            xs[i] = total
            total += xs[i]
        else:
            break
        i = i * 2
    return total

def moved_after_test(xs: list[int64]) -> int64:
    size = xs.len()
    mut total = 0
    mut i = 0
    while true:
        if i < size:
            i = i - 1
            total += xs[i]
        else:
            break
        i = 2 * i + 3
    return total

def difference(xs: list[int64]) -> int64:
    size = xs.len()
    mut total = 0
    mut i = 0
    while true:
        if i < size:
            total += xs[i]
        else:
            break
        i = 3 * i - 1
    return total

def measured_twice(xs: list[int64], ys: list[int64]) -> int64:
    mut size = xs.len()
    if size > 4:
        size = ys.len()
    mut total = 0
    mut i = 0
    while true:
        if i < size:
            total += xs[i]
        else:
            break
        i = 2 * i + 1
    return total

def growing(xs: list[int64]) -> int64:
    size = xs.len()
    mut total = 0
    mut i = 0
    mut wide = 1
    while true:
        if i < size:
            total += xs[i]
        else:
            break
        wide = wide * 1024
        i = 2 * i + 1
    return total + wide

def no_test(xs: list[int64]) -> int64:
    mut total = 0
    mut i = 0
    while i != 4:
        total += xs[i]
        i += 1
    return total

def main():
    mut heap: list[int64] = [9, 4, 7, 1, 8, 2, 6]
    sift_down(heap)
    print(heap)
    mut entries: list[Entry] = [Entry(dist=3, node=0), Entry(dist=1, node=1)]
    sift_entries(entries)
    print(entries[0].node)
    print(any_bound(heap, 3))
    print(doubled(heap))
    print(moved_after_test(heap))
    print(difference(heap))
    print(measured_twice(heap, heap))
    print(growing([1]))
    print(no_test(heap))
"#;

fn function(name: &str) -> MirFunction {
    lower_source_to_mir(SOURCE)
        .expect("the source should lower")
        .functions
        .into_iter()
        .find(|function| function.name == name)
        .expect("the function should exist")
}

/// The proof of the one loop of `name` on `list`.
fn proof(name: &str, list: &str) -> Option<BoundedProof> {
    let function = function(name);
    let is_index = |place: &str| {
        let int64 = Type::named("int64");
        function
            .local_types
            .iter()
            .any(|local| local.name == place && local.ty == int64)
    };
    let region = list_snapshot_regions(&function, |_| true, |_| false)
        .into_iter()
        .find(|region| region.list == list)
        .unwrap_or_else(|| panic!("`{list}` in `{name}` should have a loop"));
    bounded_proof(&function, &region, is_index)
}

fn within(place: &str) -> RangeGuard {
    RangeGuard::Within {
        bound: RangeBound::Place(place.to_string()),
        distance: 0,
    }
}

fn short(place: &str) -> RangeGuard {
    RangeGuard::Below {
        place: place.to_string(),
        bound: RangeBound::Int((1 << 40) + 1),
    }
}

/// The locals the guards hold at least zero, and those they hold below
/// the local `bound`.
fn entry_guards(proof: &BoundedProof, bound: &str) -> (Vec<String>, Vec<String>) {
    let mut least = Vec::new();
    let mut below = Vec::new();
    for guard in &proof.guards {
        match guard {
            RangeGuard::AtLeast { place, least: 0 } => least.push(place.clone()),
            RangeGuard::Below {
                place,
                bound: RangeBound::Place(found),
            } if found == bound => below.push(place.clone()),
            _ => {}
        }
    }
    (least, below)
}

#[test]
fn a_sift_loop_covers_each_access_it_tests_against_the_length() {
    let heap = proof("sift_down", "heap").expect("the sift loop should have a proof");
    // `heap[left]`, `heap[smallest]` twice, `heap[right]`, and the swap.
    assert_eq!(heap.covered.len(), 5, "{heap:?}");
    // `2 * i`, `+ 1`, and `left + 1`.
    assert_eq!(heap.exact.len(), 3, "{heap:?}");
    // Only the index the loop carries round is read before it is set, and
    // the entry holds it inside the bound, the bound inside the list, and
    // the bound short enough for the sums.
    let (least, below) = entry_guards(&heap, "size");
    assert_eq!(least.len(), 1, "{heap:?}");
    assert_eq!(least, below, "{heap:?}");
    assert!(heap.guards.contains(&within("size")), "{heap:?}");
    assert!(heap.guards.contains(&short("size")), "{heap:?}");
    assert_eq!(heap.guards.len(), 4, "{heap:?}");
}

#[test]
fn a_sift_loop_over_plain_records_covers_its_reads_and_its_swap() {
    let heap = proof("sift_entries", "heap").expect("the sift loop should have a proof");
    assert!(heap.covered.len() >= 3, "{heap:?}");
    assert!(heap.guards.contains(&within("size")), "{heap:?}");
}

#[test]
fn a_store_and_a_read_after_one_test_are_both_covered() {
    let xs = proof("doubled", "xs").expect("the loop should have a proof");
    assert_eq!(xs.covered.len(), 2, "{xs:?}");
    // `i * 2` is a product of a short index and a constant.
    assert_eq!(xs.exact.len(), 1, "{xs:?}");
}

#[test]
fn a_bound_that_is_no_length_of_the_list_proves_nothing() {
    // A parameter may hold anything.
    assert_eq!(proof("any_bound", "xs"), None);
    // The bound is a length of another list on one path.
    assert_eq!(proof("measured_twice", "xs"), None);
    // The loop compares the index with nothing.
    assert_eq!(proof("no_test", "xs"), None);
}

#[test]
fn an_index_the_loop_moves_after_its_test_keeps_its_check() {
    assert_eq!(proof("moved_after_test", "xs"), None);
}

#[test]
fn a_difference_is_not_known_to_be_at_least_zero() {
    // `3 * i - 1` may be negative, so the next round's `xs[i]` is covered
    // only by what the entry holds of `i`, which the loop then loses.
    assert_eq!(proof("difference", "xs"), None);
}

#[test]
fn a_product_that_outgrows_its_bits_keeps_its_overflow_check() {
    let xs = proof("growing", "xs").expect("the loop should have a proof");
    assert_eq!(xs.covered.len(), 1, "{xs:?}");
    // `2 * i` and `+ 1`, but not `wide * 1024`.
    assert_eq!(xs.exact.len(), 2, "{xs:?}");
}

#[test]
fn loops_with_bounded_indexes_compile_with_and_without_optimization() {
    let module = lower_source_to_mir(SOURCE).expect("the source should lower");
    crate::native_backend::without_optimization(|| super::super::emit_host_object(&module))
        .expect("the loops should compile unoptimized");
    super::super::emit_host_object(&module).expect("the loops should compile");
}
