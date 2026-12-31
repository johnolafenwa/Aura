use std::ptr::NonNull;

use super::{
    direct_frame_stack_layout, DirectFrameStack, DirectFrameStackLayout,
    DIRECT_CALL_SAFEPOINT_INTERVAL, DIRECT_FRAME_FLAG_PENDING_SINKS,
    DIRECT_FRAME_FLAG_RETURNED_VIEWS, DIRECT_FRAME_STACK_INLINE_ENTRIES,
    DIRECT_TRACE_FRAMES_PER_END,
};

/// A depth that takes several doublings of the entry block to reach.
const DEEP_CALLS: usize = 256;
use crate::native_runtime::{
    DirectFrameDescriptor, DirectFrameText, DirectRuntimeCallFrame, DirectRuntimeSourceSpan,
};
use aura_core::diag::Span;

/// A stack the test owns, freed when it drops.
struct OwnedStack(NonNull<DirectFrameStack>);

impl OwnedStack {
    fn new() -> Self {
        Self(DirectFrameStack::allocate())
    }

    fn raw(&self) -> *mut DirectFrameStack {
        self.0.as_ptr()
    }

    fn get(&mut self) -> &mut DirectFrameStack {
        // SAFETY: the test owns the stack and holds no other borrow.
        unsafe { &mut *self.0.as_ptr() }
    }

    fn generated_push(&self, descriptor: *const DirectFrameDescriptor) -> bool {
        // SAFETY: the stack and descriptor are live.
        unsafe { DirectFrameStack::generated_push(self.raw(), descriptor) }
    }

    fn generated_pop(&self) -> bool {
        // SAFETY: the stack is live.
        unsafe { DirectFrameStack::generated_pop(self.raw()) }
    }
}

impl Drop for OwnedStack {
    fn drop(&mut self) {
        // SAFETY: nothing uses the stack after the test drops it.
        unsafe { DirectFrameStack::free(self.0) };
    }
}

/// A validated descriptor, as the main wrapper leaves every one.
fn descriptor(function: &'static [u8]) -> *const DirectFrameDescriptor {
    let descriptor = Box::leak(Box::new(DirectFrameDescriptor::new(
        3,
        1,
        b"/workspace/main.au".as_ptr(),
        b"/workspace/main.au".len(),
        function.as_ptr(),
        function.len(),
    )));
    descriptor.ensure_validated();
    descriptor
}

fn owned_frame(name: &str) -> Box<DirectRuntimeCallFrame> {
    Box::new(DirectRuntimeCallFrame {
        function: DirectFrameText::shared(name.to_string()),
        span: DirectRuntimeSourceSpan::point(None, Span::new(1, 1)),
    })
}

fn innermost_names(stack: &mut OwnedStack) -> Vec<String> {
    stack
        .get()
        .materialize_innermost_first()
        .0
        .into_iter()
        .map(|frame| frame.function)
        .collect()
}

#[test]
fn the_layout_names_the_header_fields_generated_code_reads() {
    let layout = direct_frame_stack_layout();
    assert_eq!(
        [
            layout.len_offset,
            layout.limit_offset,
            layout.floor_offset,
            layout.entries_offset,
            layout.call_fuel_offset,
            layout.stack_limit_offset,
        ],
        [0, 8, 16, 32, 40, 48],
        "generated code relies on the header coming first"
    );
    assert_eq!(DirectFrameStackLayout::ENTRY_BYTES, 8);
    let mut stack = OwnedStack::new();
    assert_eq!(
        stack.get().call_fuel,
        DIRECT_CALL_SAFEPOINT_INTERVAL,
        "a task starts with a whole call-safepoint interval"
    );

    let fingerprint = layout.fingerprint();
    assert_eq!(fingerprint, direct_frame_stack_layout().fingerprint());
    let changed = [
        DirectFrameStackLayout {
            len_offset: 1,
            ..layout
        },
        DirectFrameStackLayout {
            limit_offset: 1,
            ..layout
        },
        DirectFrameStackLayout {
            floor_offset: 1,
            ..layout
        },
        DirectFrameStackLayout {
            entries_offset: 1,
            ..layout
        },
        DirectFrameStackLayout {
            call_fuel_offset: 1,
            ..layout
        },
    ];
    for other in changed {
        assert_ne!(other.fingerprint(), fingerprint, "{other:?}");
    }
}

#[test]
fn generated_pushes_fill_the_inline_entries_then_the_runtime_grows_the_stack() {
    let mut stack = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    assert_eq!(stack.get().limit(), DIRECT_FRAME_STACK_INLINE_ENTRIES);
    for _ in 0..DIRECT_FRAME_STACK_INLINE_ENTRIES {
        assert!(stack.generated_push(leaf));
    }
    assert!(
        !stack.generated_push(leaf),
        "a full block sends the push to the runtime"
    );
    assert!(!stack.get().is_spilled());

    stack
        .get()
        .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
    assert!(stack.get().is_spilled());
    assert_eq!(
        stack.get().capacity(),
        2 * DIRECT_FRAME_STACK_INLINE_ENTRIES
    );
    assert_eq!(stack.get().len(), DIRECT_FRAME_STACK_INLINE_ENTRIES + 1);
    while stack.generated_push(leaf) {}
    assert_eq!(stack.get().len(), 2 * DIRECT_FRAME_STACK_INLINE_ENTRIES);
    // Each full block sends one push to the runtime, which doubles it.
    while stack.get().len() < DEEP_CALLS {
        stack
            .get()
            .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
        while stack.generated_push(leaf) {}
    }
    assert_eq!(
        stack.get().len(),
        DEEP_CALLS,
        "a full block stops generated pushes"
    );
    assert_eq!(stack.get().limit(), DEEP_CALLS);
    assert_eq!(stack.get().depth(), DEEP_CALLS);
    assert!(innermost_names(&mut stack)
        .iter()
        .all(|name| name == "leaf"));

    while stack.generated_pop() {}
    assert_eq!(stack.get().len(), 0);
    assert!(
        stack.get().is_spilled(),
        "a grown stack keeps its block, so later recursion does not allocate"
    );
    assert!(!stack.get().pop_call());
}

#[test]
fn runtime_flags_send_pushes_and_pops_to_the_runtime() {
    let mut stack = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    assert!(stack.generated_push(leaf));
    stack
        .get()
        .set_runtime_flags(DIRECT_FRAME_FLAG_PENDING_SINKS, 0);
    assert_eq!(stack.get().flags(), DIRECT_FRAME_FLAG_PENDING_SINKS);
    assert!(!stack.generated_push(leaf));
    assert!(!stack.generated_pop());
    stack.get().set_runtime_flags(0, 0);
    assert_eq!(stack.get().flags(), 0);
    assert!(stack.generated_pop());
}

#[test]
fn a_returned_view_record_keeps_only_the_pops_at_or_below_its_guard_in_the_runtime() {
    let mut stack = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    assert!(stack.generated_push(leaf));
    // The call at depth 1 holds a record: calls below it push and pop in
    // generated code, and only its own pop goes to the runtime.
    stack
        .get()
        .set_runtime_flags(DIRECT_FRAME_FLAG_RETURNED_VIEWS, 1);
    assert_eq!(stack.get().flags(), DIRECT_FRAME_FLAG_RETURNED_VIEWS);
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_pop());
    assert!(stack.generated_pop());
    assert!(
        !stack.generated_pop(),
        "the record's own pop needs the runtime"
    );
    // A guard one deeper also keeps the pop of the call above the record.
    stack
        .get()
        .set_runtime_flags(DIRECT_FRAME_FLAG_RETURNED_VIEWS, 2);
    assert!(stack.generated_push(leaf));
    assert!(!stack.generated_pop());
    assert!(stack.get().pop_call());
    // The guard counts from the floor.
    stack.get().set_depth(0);
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_pop());
    assert!(!stack.generated_pop());
    // Any other flag still sends both to the runtime.
    stack.get().set_runtime_flags(
        DIRECT_FRAME_FLAG_RETURNED_VIEWS | DIRECT_FRAME_FLAG_PENDING_SINKS,
        1,
    );
    assert!(!stack.generated_push(leaf));
    assert!(!stack.generated_pop());
    stack.get().set_runtime_flags(0, 0);
    assert!(stack.generated_pop());
}

#[test]
fn owned_frames_keep_pops_in_the_runtime_until_they_leave() {
    let mut stack = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    stack.get().push_owned(owned_frame("built"));
    assert_ne!(stack.get().flags(), 0);
    assert!(
        !stack.generated_push(leaf),
        "flags send every push to the runtime while a record is owned"
    );
    stack
        .get()
        .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
    assert_eq!(innermost_names(&mut stack), ["leaf", "built"]);
    assert!(!stack.generated_pop());
    assert!(stack.get().pop_call());
    assert!(stack.get().pop_call());
    assert_eq!(stack.get().flags(), 0);
    assert!(stack.generated_push(leaf));
    assert!(stack.generated_pop());

    // A stack freed with records still on it releases them.
    let mut abandoned = OwnedStack::new();
    abandoned.get().push_owned(owned_frame("left behind"));
    abandoned.get().push_owned(owned_frame("also left"));
}

#[test]
fn the_floor_restarts_the_depth_without_dropping_entries() {
    let mut stack = OwnedStack::new();
    let outer = descriptor(b"outer");
    let cleanup = descriptor(b"cleanup");
    assert!(stack.generated_push(outer));
    assert!(stack.generated_push(outer));
    stack.get().set_depth(0);
    assert_eq!(stack.get().depth(), 0);
    assert!(!stack.generated_pop(), "a pop never goes below the floor");
    assert!(!stack.get().pop_call());
    assert_eq!(stack.get().limit(), DIRECT_FRAME_STACK_INLINE_ENTRIES);
    assert!(stack.generated_push(cleanup));
    assert_eq!(stack.get().depth(), 1);
    assert_eq!(innermost_names(&mut stack), ["cleanup", "outer", "outer"]);
    assert!(stack.generated_pop());
    stack.get().set_depth(2);
    assert_eq!(stack.get().depth(), 2);
    assert!(stack.generated_pop());
    assert!(stack.generated_pop());
    assert!(!stack.generated_pop());

    // Deep cleanup counts its own depth: the limit sits above the floor.
    let mut deep = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    for _ in 0..DEEP_CALLS {
        if !deep.generated_push(leaf) {
            deep.get()
                .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
        }
    }
    assert_eq!(deep.get().depth(), DEEP_CALLS);
    deep.get().set_depth(0);
    assert_eq!(deep.get().limit(), deep.get().capacity());
    deep.get()
        .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
    assert!(deep.get().capacity() > DEEP_CALLS);
    assert_eq!(deep.get().limit(), deep.get().capacity());
    while deep.generated_push(leaf) {}
    assert_eq!(deep.get().depth(), DEEP_CALLS);
    assert_eq!(deep.get().len(), 2 * DEEP_CALLS);
}

#[test]
fn a_suspended_generator_takes_its_entries_out_and_puts_them_back() {
    let mut stack = OwnedStack::new();
    let caller = descriptor(b"caller");
    let body = descriptor(b"body");
    stack
        .get()
        .push_descriptor(NonNull::new(caller.cast_mut()).unwrap());
    let base = stack.get().entry_count();
    let mut saved = Vec::new();
    stack.get().take_entries_from(base, &mut saved);
    assert!(saved.is_empty());

    stack
        .get()
        .push_descriptor(NonNull::new(body.cast_mut()).unwrap());
    stack.get().push_owned(owned_frame("helper"));
    stack.get().take_entries_from(base, &mut saved);
    assert_eq!(saved.len(), 2);
    assert_eq!(innermost_names(&mut stack), ["caller"]);
    assert_eq!(
        stack.get().flags(),
        0,
        "the owned record left with the body"
    );

    stack.get().restore_entries(&mut saved);
    assert!(saved.is_empty());
    assert_eq!(innermost_names(&mut stack), ["helper", "body", "caller"]);
    assert_ne!(stack.get().flags(), 0, "the owned record came back");
    assert!(stack.get().pop_call());
    assert!(stack.get().pop_call());
    assert_eq!(stack.get().flags(), 0);
    stack.get().restore_entries(&mut saved);
    assert_eq!(innermost_names(&mut stack), ["caller"]);
}

#[test]
fn nothing_but_the_block_size_limits_generated_pushes() {
    let mut stack = OwnedStack::new();
    let leaf = descriptor(b"leaf");
    for _ in 0..10_000 {
        if !stack.generated_push(leaf) {
            stack
                .get()
                .push_descriptor(NonNull::new(leaf.cast_mut()).unwrap());
        }
    }
    assert_eq!(stack.get().depth(), 10_000);
    assert_eq!(stack.get().limit(), stack.get().capacity());
    assert!(stack.get().capacity() >= 10_000);
}

#[test]
fn a_deep_chain_materializes_both_ends_and_counts_the_middle() {
    let mut stack = OwnedStack::new();
    let outer = descriptor(b"outer");
    let middle = descriptor(b"middle");
    let inner = descriptor(b"inner");
    let per_end = DIRECT_TRACE_FRAMES_PER_END;
    let push = |stack: &mut OwnedStack, descriptor: *const DirectFrameDescriptor| {
        stack
            .get()
            .push_descriptor(NonNull::new(descriptor.cast_mut()).unwrap());
    };
    for _ in 0..per_end {
        push(&mut stack, outer);
    }
    for _ in 0..per_end {
        push(&mut stack, inner);
    }
    // Exactly twice the kept count is still a whole chain.
    let (frames, omitted) = stack.get().materialize_innermost_first();
    assert_eq!(omitted, 0);
    assert_eq!(frames.len(), 2 * per_end);

    let mut stack = OwnedStack::new();
    for _ in 0..per_end {
        push(&mut stack, outer);
    }
    for _ in 0..1_000 {
        push(&mut stack, middle);
    }
    for _ in 0..per_end {
        push(&mut stack, inner);
    }
    let (frames, omitted) = stack.get().materialize_innermost_first();
    assert_eq!(omitted, 1_000);
    assert_eq!(frames.len(), 2 * per_end);
    assert!(frames[..per_end]
        .iter()
        .all(|frame| frame.function == "inner"));
    assert!(frames[per_end..]
        .iter()
        .all(|frame| frame.function == "outer"));
    assert_eq!(
        stack.get().innermost().map(|frame| frame.function),
        Some("inner".to_string())
    );
    assert_eq!(OwnedStack::new().get().innermost(), None);
}

#[test]
fn the_stack_limit_starts_unknown_and_holds_what_the_runtime_sets() {
    let mut stack = OwnedStack::new();
    assert_eq!(stack.get().stack_limit(), 0);
    stack.get().set_stack_limit(0x7000_0000);
    assert_eq!(stack.get().stack_limit(), 0x7000_0000);
    let layout = direct_frame_stack_layout();
    // SAFETY: the offset names the field generated code reads.
    let read = unsafe {
        stack
            .raw()
            .cast::<u8>()
            .offset(layout.stack_limit_offset as isize)
            .cast::<usize>()
            .read()
    };
    assert_eq!(read, 0x7000_0000);
}
