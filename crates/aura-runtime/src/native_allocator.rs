//! The heap allocator of every program, and of the tools that link the
//! runtime.
//!
//! A program makes and frees small blocks all the time: list and string
//! buffers, dictionary tables, boxes. The system allocator searches its
//! bins for most of them, which costs a program that builds and drops many
//! small values far more than its own work. This allocator keeps each
//! thread's freed blocks of each size up to `MAX_SIZE` bytes on a list of
//! its own, and makes new ones by cutting them from a chunk the thread
//! holds, so a small block costs a few instructions either way.
//!
//! Small blocks never go back to the system allocator. A thread whose list
//! of a size is full hands half of it to a shared list for that size, which
//! a thread with an empty list takes from before it cuts a new block, and a
//! thread that ends hands over all its lists and the rest of its chunk. So
//! the small blocks a program holds never grow past the most it had in use
//! at once, whichever threads make and free them. Larger blocks, and blocks
//! aligned beyond `STEP`, go to the system allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// The size step of the lists: every small block is rounded up to it.
const STEP: usize = 16;
/// The largest block the lists keep.
const MAX_SIZE: usize = 1024;
const CLASSES: usize = MAX_SIZE / STEP;
/// The most blocks one thread keeps of each size.
const CAPACITY: u32 = 1024;
/// The size of the chunks threads cut new small blocks from.
const CHUNK: usize = 64 * 1024;

/// The byte a runtime built with debug assertions fills every freed block
/// with. A program that reads a value after its box was freed then reads
/// this pattern each time, whatever reused the block, so the compiled
/// fixtures fail on such a read instead of passing by luck. A release
/// runtime writes nothing.
#[cfg(debug_assertions)]
const FREED: u8 = 0xd5;

/// Fills the freed `block` of `size` bytes with [`FREED`].
///
/// # Safety
///
/// The caller frees `block`, which is `size` bytes, and nothing reads it
/// again.
#[cfg(debug_assertions)]
unsafe fn scrub(block: *mut u8, size: usize) {
    // SAFETY: the caller's contract.
    unsafe { ptr::write_bytes(block, FREED, size) };
}

/// The allocator `aura build` executables and the Aura tools run on.
pub struct AuraAllocator;

/// A free block, linked through its first word. The first block of a batch
/// on a shared list also links the next batch through its second word, and
/// the second block of a batch holds the batch's length there, so a thread
/// that takes the batch need not walk its cold blocks to count them.
struct FreeBlock {
    next: *mut FreeBlock,
    next_batch: *mut FreeBlock,
}

struct BlockList {
    head: Cell<*mut FreeBlock>,
    len: Cell<u32>,
    /// While the list holds more than `CAPACITY / 2` blocks, the block
    /// that pushed it past half, so a full list hands the newer half over
    /// without walking it. Null otherwise.
    mark: Cell<*mut FreeBlock>,
}

struct ThreadBlocks {
    lists: [BlockList; CLASSES],
    /// The uncut part of the thread's chunk, from `cut` to `end`.
    cut: Cell<*mut u8>,
    end: Cell<*mut u8>,
}

/// The batches of free blocks of one size that no thread holds, behind a
/// spin lock: a lock that could allocate cannot guard the allocator.
struct SharedList {
    locked: AtomicBool,
    /// Changed only under the lock, and read without it only to see that
    /// the list is empty.
    head: AtomicPtr<FreeBlock>,
}

static SHARED: [SharedList; CLASSES] = [const {
    SharedList {
        locked: AtomicBool::new(false),
        head: AtomicPtr::new(ptr::null_mut()),
    }
}; CLASSES];

impl SharedList {
    fn with<T>(&self, work: impl FnOnce(&AtomicPtr<FreeBlock>) -> T) -> T {
        let mut spins = 0u32;
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            spins += 1;
            if spins < 64 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
        let result = work(&self.head);
        self.locked.store(false, Ordering::Release);
        result
    }
}

/// The list for blocks of `layout`, by index, when the lists keep them.
#[inline]
fn class_of(layout: Layout) -> Option<usize> {
    // `size.max(1).div_ceil(STEP) - 1`, in two instructions: a size of 0
    // goes with the sizes up to `STEP`.
    (layout.size() <= MAX_SIZE && layout.align() <= STEP)
        .then(|| layout.size().saturating_sub(1) / STEP)
}

#[inline]
fn class_size(class: usize) -> usize {
    (class + 1) * STEP
}

/// The last block of the batch that starts at `head`.
///
/// # Safety
///
/// `head` starts a batch of linked free blocks that ends with a null link.
unsafe fn batch_tail(head: *mut FreeBlock) -> *mut FreeBlock {
    let mut tail = head;
    // SAFETY: the caller's contract.
    unsafe {
        while !(*tail).next.is_null() {
            tail = (*tail).next;
        }
    }
    tail
}

/// The length of the batch that starts at `head`.
///
/// # Safety
///
/// `head` starts a batch that `share_batch` put on a shared list.
unsafe fn batch_len(head: *mut FreeBlock) -> u32 {
    // SAFETY: the caller's contract; a batch of two or more blocks keeps
    // its length in the second word of its second block.
    unsafe {
        let second = (*head).next;
        if second.is_null() {
            1
        } else {
            (*second).next_batch as usize as u32
        }
    }
}

/// Puts the batch `head`..`tail` of `len` blocks on the shared list of
/// `class`.
///
/// # Safety
///
/// The blocks of the batch are `len` free blocks of the class that no one
/// else holds, linked from `head` to `tail`.
unsafe fn share_batch(class: usize, head: *mut FreeBlock, tail: *mut FreeBlock, len: u32) {
    SHARED[class].with(|shared| {
        // SAFETY: the caller hands the batch over.
        unsafe {
            (*tail).next = ptr::null_mut();
            if len > 1 {
                (*(*head).next).next_batch = len as usize as *mut FreeBlock;
            }
            (*head).next_batch = shared.load(Ordering::Relaxed);
        }
        shared.store(head, Ordering::Relaxed);
    });
}

/// The first batch of the shared list of `class`, or null.
fn take_shared_batch(class: usize) -> *mut FreeBlock {
    let list = &SHARED[class];
    if list.head.load(Ordering::Relaxed).is_null() {
        return ptr::null_mut();
    }
    list.with(|shared| {
        let head = shared.load(Ordering::Relaxed);
        if !head.is_null() {
            // SAFETY: the batch is on the list, so no one else holds it.
            shared.store(unsafe { (*head).next_batch }, Ordering::Relaxed);
        }
        head
    })
}

impl ThreadBlocks {
    #[inline]
    fn pop(&self, class: usize) -> *mut u8 {
        let list = &self.lists[class];
        let head = list.head.get();
        if head.is_null() {
            return self.cut_or_refill(class);
        }
        // SAFETY: a free block on the list is ours until it leaves it.
        list.head.set(unsafe { (*head).next });
        let len = list.len.get() - 1;
        list.len.set(len);
        if len == CAPACITY / 2 {
            list.mark.set(ptr::null_mut());
        }
        head.cast()
    }

    /// [`Self::refill`], with its commonest case taken first: while no
    /// shared batch of `class` waits and the chunk has room, as for a
    /// program that builds values and frees none yet, the block is cut
    /// here, as `refill` would cut it, without `refill`'s saved registers.
    /// It stays a call of its own, so that `pop`, which is inlined into
    /// every allocation, does not grow; a larger `alloc` changed which
    /// callers of `Vec::with_capacity` the compiler inlined.
    #[inline(never)]
    fn cut_or_refill(&self, class: usize) -> *mut u8 {
        if SHARED[class].head.load(Ordering::Relaxed).is_null() {
            let size = class_size(class);
            let cut = self.cut.get();
            if (self.end.get() as usize) - (cut as usize) >= size {
                // SAFETY: at least `size` bytes remain before the end of
                // the chunk.
                self.cut.set(unsafe { cut.add(size) });
                return cut;
            }
        }
        self.refill(class)
    }

    /// A block of `class` for a thread whose list of it is empty: the first
    /// of a shared batch, whose rest becomes the list, or one cut from the
    /// thread's chunk.
    #[cold]
    #[inline(never)]
    fn refill(&self, class: usize) -> *mut u8 {
        let batch = take_shared_batch(class);
        if !batch.is_null() {
            // SAFETY: the batch is ours now, and ends with a null link.
            let (rest, len) = unsafe { ((*batch).next, batch_len(batch)) };
            let list = &self.lists[class];
            list.head.set(rest);
            list.len.set(len - 1);
            if len - 1 > CAPACITY / 2 {
                // Only a thread that ended shares a batch this long, so
                // the walk to the mark is rare.
                let mut mark = rest;
                for _ in 0..len - 1 - (CAPACITY / 2 + 1) {
                    // SAFETY: the list holds `len - 1` linked blocks.
                    mark = unsafe { (*mark).next };
                }
                list.mark.set(mark);
            }
            return batch.cast();
        }
        let size = class_size(class);
        let mut cut = self.cut.get();
        if (self.end.get() as usize) - (cut as usize) < size {
            self.share_rest_of_chunk();
            // SAFETY: the chunk layout has a nonzero size.
            cut = unsafe { System.alloc(Layout::from_size_align_unchecked(CHUNK, STEP)) };
            if cut.is_null() {
                return refused();
            }
            // SAFETY: the end is one past the new chunk.
            self.end.set(unsafe { cut.add(CHUNK) });
        }
        // SAFETY: at least `size` bytes remain before the end of the chunk.
        self.cut.set(unsafe { cut.add(size) });
        cut
    }

    /// Grows `block`, a block of class `old` in use, to class `new` where
    /// it lies, when it is the block last cut from the thread's chunk and
    /// the chunk has room and neither pool has a spare of the new size.
    /// The shared head is only a hint. A racing allocation may take it
    /// before this thread allocates its replacement.
    #[inline]
    fn extend(&self, block: *mut u8, old: usize, new: usize, shared: &SharedList) -> bool {
        let more = class_size(new) - class_size(old);
        let cut = self.cut.get();
        // Repeatedly making a small buffer, growing it and freeing it
        // must not strand a larger block on every iteration. Moving into
        // an available block also puts the smaller size back in circulation.
        if block.wrapping_add(class_size(old)) != cut
            || !self.lists[new].head.get().is_null()
            || !shared.head.load(Ordering::Relaxed).is_null()
            || (self.end.get() as usize) - (cut as usize) < more
        {
            return false;
        }
        // SAFETY: at least `more` bytes remain before the end of the chunk.
        self.cut.set(unsafe { cut.add(more) });
        true
    }

    #[inline]
    fn push(&self, class: usize, block: *mut u8) {
        self.push_inline(class, block);
    }

    /// [`Self::push`], inlined into its caller whatever the caller's size
    /// (see [`AuraAllocator::dealloc_inline`]).
    #[inline(always)]
    fn push_inline(&self, class: usize, block: *mut u8) {
        let list = &self.lists[class];
        if list.len.get() == CAPACITY {
            // Out of line, so the push itself saves no registers for the
            // call.
            return self.push_on_full(class, block);
        }
        let free = block.cast::<FreeBlock>();
        // SAFETY: the caller hands over a block it no longer uses, at least
        // `STEP` bytes long and aligned to it.
        unsafe { (*free).next = list.head.get() };
        list.head.set(free);
        let len = list.len.get() + 1;
        list.len.set(len);
        if len == CAPACITY / 2 + 1 {
            list.mark.set(free);
        }
    }

    /// [`Self::push`] onto the full list of `class`: the newer half goes
    /// to the shared list first.
    #[cold]
    #[inline(never)]
    fn push_on_full(&self, class: usize, block: *mut u8) {
        self.share_half(class);
        self.push_inline(class, block);
    }

    /// Hands the newer half of the full list of `class` to its shared
    /// list: the blocks from the head down to the mark.
    #[cold]
    fn share_half(&self, class: usize) {
        let list = &self.lists[class];
        let head = list.head.get();
        let tail = list.mark.replace(ptr::null_mut());
        debug_assert!(!tail.is_null());
        // SAFETY: a full list has its mark, the oldest of its newer half,
        // so the mark has a successor.
        list.head.set(unsafe { (*tail).next });
        list.len.set(CAPACITY / 2);
        // SAFETY: the batch left the thread's list.
        unsafe { share_batch(class, head, tail, CAPACITY / 2) };
    }

    /// Cuts the uncut part of the thread's chunk into blocks of the largest
    /// sizes that fit, and hands them to the shared lists.
    fn share_rest_of_chunk(&self) {
        let mut cut = self.cut.get();
        let end = self.end.get();
        while (end as usize) - (cut as usize) >= STEP {
            let class = (((end as usize) - (cut as usize)) / STEP).min(CLASSES) - 1;
            let block = cut.cast::<FreeBlock>();
            // SAFETY: the block lies in the uncut part, which no one holds.
            unsafe {
                share_batch(class, block, block, 1);
                cut = cut.add(class_size(class));
            }
        }
        self.cut.set(end);
    }
}

impl Drop for ThreadBlocks {
    fn drop(&mut self) {
        // The lists are going, so `dealloc_inline` must look for them
        // again, and will find none.
        let _ = LIVE_BLOCKS.try_with(|live| live.set(ptr::null()));
        for (class, list) in self.lists.iter().enumerate() {
            let head = list.head.replace(ptr::null_mut());
            let len = list.len.replace(0);
            list.mark.set(ptr::null_mut());
            if !head.is_null() {
                // SAFETY: the `len` blocks left the thread's list, which ends
                // with a null link.
                unsafe { share_batch(class, head, batch_tail(head), len) };
            }
        }
        self.share_rest_of_chunk();
    }
}

thread_local! {
    static THREAD_BLOCKS: ThreadBlocks = const {
        ThreadBlocks {
            lists: [const {
                BlockList {
                    head: Cell::new(ptr::null_mut()),
                    len: Cell::new(0),
                    mark: Cell::new(ptr::null_mut()),
                }
            }; CLASSES],
            cut: Cell::new(ptr::null_mut()),
            end: Cell::new(ptr::null_mut()),
        }
    };
}

thread_local! {
    /// The thread's lists once [`AuraAllocator::dealloc_inline`] has found
    /// them alive, and null again from the moment they are dropped. The
    /// cell itself has nothing to drop, so reading it is one load with no
    /// state to test, which is what lets a free inline.
    static LIVE_BLOCKS: Cell<*const ThreadBlocks> = const { Cell::new(ptr::null()) };
}

/// The thread's lists for [`AuraAllocator::dealloc_inline`] when
/// [`LIVE_BLOCKS`] does not name them: found and remembered while they
/// are alive, or null once they are gone.
#[cold]
#[inline(never)]
fn find_live_blocks() -> *const ThreadBlocks {
    THREAD_BLOCKS
        .try_with(|blocks| {
            let blocks = ptr::from_ref(blocks);
            let _ = LIVE_BLOCKS.try_with(|live| live.set(blocks));
            blocks
        })
        .unwrap_or(ptr::null())
}

/// The thread's lists, when [`LIVE_BLOCKS`] names them: one load, with no
/// state to test. Null until a slow way finds them, and once they are gone.
#[inline(always)]
fn live_blocks() -> *const ThreadBlocks {
    LIVE_BLOCKS.try_with(Cell::get).unwrap_or(ptr::null())
}

/// A block of `class`: the thread's, or once the thread's lists are gone, a
/// shared one or a new system block.
#[inline(always)]
fn small_block(class: usize) -> *mut u8 {
    // SAFETY: as in `AuraAllocator::dealloc_inline`, a pointer
    // `LIVE_BLOCKS` holds names the thread's lists while they are alive.
    match unsafe { live_blocks().as_ref() } {
        Some(blocks) => blocks.pop(class),
        None => small_block_unnamed(class),
    }
}

/// [`small_block`] while [`LIVE_BLOCKS`] names no lists: the lists are
/// found, and named, the first time the thread asks for a block.
#[cold]
#[inline(never)]
fn small_block_unnamed(class: usize) -> *mut u8 {
    // SAFETY: a pointer just found names the thread's lists, alive.
    match unsafe { find_live_blocks().as_ref() } {
        Some(blocks) => blocks.pop(class),
        None => unlisted_block(class),
    }
}

/// [`AuraAllocator::dealloc_inline`] while [`LIVE_BLOCKS`] names no lists.
///
/// # Safety
///
/// `block` is a block of `class` the caller no longer uses.
#[cold]
#[inline(never)]
unsafe fn free_small_block_unnamed(class: usize, block: *mut u8) {
    // SAFETY: a pointer just found names the thread's lists, alive.
    match unsafe { find_live_blocks().as_ref() } {
        Some(blocks) => blocks.push(class, block),
        None => {
            // A thread whose lists are gone shares the block.
            let free = block.cast::<FreeBlock>();
            // SAFETY: the caller hands the block over.
            unsafe { share_batch(class, free, free, 1) };
        }
    }
}

/// The system allocator's block for a layout the lists do not keep, out of
/// line so the small blocks' ways save no registers for its call.
#[inline(never)]
unsafe fn system_alloc(layout: Layout, zeroed: bool) -> *mut u8 {
    // SAFETY: the caller's contract.
    let block = unsafe {
        if zeroed {
            System.alloc_zeroed(layout)
        } else {
            System.alloc(layout)
        }
    };
    if block.is_null() {
        return refused();
    }
    block
}

/// The system allocator's larger or smaller block, out of line as it is.
#[inline(never)]
unsafe fn system_realloc(block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
    // SAFETY: the caller's contract.
    let moved = unsafe { System.realloc(block, layout, new_size) };
    if moved.is_null() {
        return refused();
    }
    moved
}

/// What an allocation the system refused returns. In a sandboxed process
/// under a memory limit it ends the process instead, which tells the caller
/// why the call failed.
#[cold]
#[inline(never)]
fn refused() -> *mut u8 {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    crate::sandbox::child::memory_refused();
    ptr::null_mut()
}

/// Frees a block of [`system_alloc`], out of line as it is.
#[inline(never)]
unsafe fn system_dealloc(block: *mut u8, layout: Layout) {
    // SAFETY: the caller's contract.
    unsafe { System.dealloc(block, layout) }
}

#[cold]
fn unlisted_block(class: usize) -> *mut u8 {
    let batch = take_shared_batch(class);
    if batch.is_null() {
        // SAFETY: a class layout has a nonzero size.
        return unsafe {
            system_alloc(
                Layout::from_size_align_unchecked(class_size(class), STEP),
                false,
            )
        };
    }
    // SAFETY: the batch is ours now; the rest of it goes back.
    unsafe {
        let rest = (*batch).next;
        if !rest.is_null() {
            share_batch(class, rest, batch_tail(rest), batch_len(batch) - 1);
        }
    }
    batch.cast()
}

// SAFETY: every block handed out is at least as large and as aligned as its
// layout asks, and each small block is either in use or on exactly one
// list.
impl AuraAllocator {
    /// [`GlobalAlloc::dealloc`], inlined into its caller whatever the
    /// caller's size, for the few places that free one small block of a
    /// size they know on a path a program takes for every value it drops:
    /// with the size known, a block the lists keep is freed in a few
    /// instructions and no call.
    ///
    /// # Safety
    ///
    /// As for [`GlobalAlloc::dealloc`].
    #[inline(always)]
    pub(crate) unsafe fn dealloc_inline(&self, block: *mut u8, layout: Layout) {
        #[cfg(debug_assertions)]
        // SAFETY: the caller's contract.
        unsafe {
            scrub(block, layout.size())
        };
        let Some(class) = class_of(layout) else {
            // SAFETY: the caller's contract.
            return unsafe { system_dealloc(block, layout) };
        };
        // SAFETY: a pointer `LIVE_BLOCKS` holds names the thread's lists
        // while they are alive: their drop clears the cell before it
        // touches them, and nothing between the read and the push ends the
        // thread.
        match unsafe { live_blocks().as_ref() } {
            Some(blocks) => blocks.push_inline(class, block),
            // SAFETY: the caller's contract.
            None => unsafe { free_small_block_unnamed(class, block) },
        }
    }
}

unsafe impl GlobalAlloc for AuraAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match class_of(layout) {
            Some(class) => small_block(class),
            // SAFETY: the caller's contract.
            None => unsafe { system_alloc(layout, false) },
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let Some(class) = class_of(layout) else {
            // SAFETY: the caller's contract.
            return unsafe { system_alloc(layout, true) };
        };
        let block = small_block(class);
        if !block.is_null() {
            // A block of the first few sizes, the payloads of most variants
            // and the fields of most instances, is zeroed whole in a few
            // stores, with no call. Every block of a class has the class's
            // size and is aligned to `STEP`.
            // SAFETY: the block is at least `layout.size()` bytes, and
            // `class_size(class)` bytes aligned to `STEP`.
            unsafe {
                match class {
                    0 => block.cast::<[u64; 2]>().write([0; 2]),
                    1 => block.cast::<[u64; 4]>().write([0; 4]),
                    2 => block.cast::<[u64; 6]>().write([0; 6]),
                    3 => block.cast::<[u64; 8]>().write([0; 8]),
                    _ => ptr::write_bytes(block, 0, layout.size()),
                }
            }
        }
        block
    }

    #[inline]
    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract.
        unsafe { self.dealloc_inline(block, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller's contract makes `new_size` a valid size for
        // the alignment.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        match (class_of(layout), class_of(new_layout)) {
            // SAFETY: the caller's contract.
            (None, None) => unsafe { system_realloc(block, layout, new_size) },
            (Some(old), Some(new)) if old == new => block,
            (Some(old), Some(new))
                if old < new
                    && THREAD_BLOCKS
                        .try_with(|blocks| blocks.extend(block, old, new, &SHARED[new]))
                        .unwrap_or(false) =>
            {
                block
            }
            _ => {
                // SAFETY: the caller's contract, for a new block and the old.
                unsafe {
                    let moved = self.alloc(new_layout);
                    if !moved.is_null() {
                        ptr::copy_nonoverlapping(block, moved, layout.size().min(new_size));
                        self.dealloc(block, layout);
                    }
                    moved
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "native_allocator_tests.rs"]
mod tests;
