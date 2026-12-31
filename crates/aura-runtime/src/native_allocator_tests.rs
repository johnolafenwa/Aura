use super::*;

#[test]
fn a_freed_small_block_is_reused_for_the_same_size_class() {
    let allocator = AuraAllocator;
    let layout = Layout::from_size_align(24, 8).unwrap();
    let wider = Layout::from_size_align(32, 16).unwrap();
    // SAFETY: the test owns every block it makes and frees each once.
    unsafe {
        let first = allocator.alloc(layout);
        assert!(!first.is_null());
        first.write_bytes(0xa5, layout.size());
        allocator.dealloc(first, layout);
        let second = allocator.alloc_zeroed(wider);
        assert_eq!(first, second, "a block of the same size class is reused");
        assert!(std::slice::from_raw_parts(second, wider.size())
            .iter()
            .all(|byte| *byte == 0));
        allocator.dealloc(second, wider);
    }
}

#[test]
fn every_small_size_rounds_up_to_its_class() {
    for size in 0..=MAX_SIZE {
        let layout = Layout::from_size_align(size, 8).unwrap();
        let class = class_of(layout).unwrap();
        assert_eq!(class, size.max(1).div_ceil(STEP) - 1, "size {size}");
        assert!(class < CLASSES && class_size(class) >= size, "size {size}");
    }
    let larger = Layout::from_size_align(MAX_SIZE + 1, 8).unwrap();
    assert_eq!(class_of(larger), None);
    let aligned = Layout::from_size_align(16, 2 * STEP).unwrap();
    assert_eq!(class_of(aligned), None);
}

#[test]
fn a_zeroed_small_block_is_zero_whatever_it_held() {
    let allocator = AuraAllocator;
    // Sizes in each of the classes zeroed by stores, and past them.
    for size in [1, 8, 16, 17, 31, 32, 40, 48, 49, 64, 65, 100] {
        let layout = Layout::from_size_align(size, 8).unwrap();
        let class = class_of(layout).unwrap();
        // SAFETY: the test owns every block it makes and frees each once.
        unsafe {
            let dirty = allocator.alloc(layout);
            dirty.write_bytes(0xa5, class_size(class));
            allocator.dealloc(dirty, layout);
            let block = allocator.alloc_zeroed(layout);
            assert_eq!(block, dirty, "the block of the class is reused");
            assert!(
                std::slice::from_raw_parts(block, size)
                    .iter()
                    .all(|byte| *byte == 0),
                "size {size}"
            );
            allocator.dealloc(block, layout);
        }
    }
}

#[test]
fn a_full_list_hands_half_its_blocks_to_the_shared_list() {
    let allocator = AuraAllocator;
    // A size no other test uses, made on a thread of its own.
    let layout = Layout::from_size_align(232, 8).unwrap();
    let class = class_of(layout).unwrap();
    std::thread::spawn(move || {
        // SAFETY: the thread owns every block it makes and frees each once.
        let blocks = (0..CAPACITY + 1)
            .map(|_| unsafe { allocator.alloc(layout) })
            .collect::<Vec<_>>();
        for block in &blocks {
            unsafe { allocator.dealloc(*block, layout) };
        }
        THREAD_BLOCKS
            .with(|lists| assert_eq!(lists.lists[class].len.get(), CAPACITY - CAPACITY / 2 + 1));
        // The shared half comes back once the thread's list runs dry, with
        // its length known without a walk.
        let mut again = (0..CAPACITY - CAPACITY / 2 + 2)
            .map(|_| unsafe { allocator.alloc(layout) })
            .collect::<Vec<_>>();
        // Other threads that end may share odd blocks of the class too, so
        // check the count against the list, whichever batch came.
        THREAD_BLOCKS.with(|lists| {
            let list = &lists.lists[class];
            let (mut walked, mut block) = (0, list.head.get());
            while !block.is_null() {
                walked += 1;
                // SAFETY: the blocks on the thread's list are its own.
                block = unsafe { (*block).next };
            }
            assert_eq!(list.len.get(), walked);
        });
        again.extend((0..CAPACITY / 2 - 1).map(|_| unsafe { allocator.alloc(layout) }));
        let mut sorted = again.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), again.len(), "no block is handed out twice");
        for block in again {
            unsafe { allocator.dealloc(block, layout) };
        }
    })
    .join()
    .unwrap();
}

#[test]
fn large_or_strictly_aligned_blocks_go_to_the_system_allocator() {
    let allocator = AuraAllocator;
    for layout in [
        Layout::from_size_align(MAX_SIZE + 1, 8).unwrap(),
        Layout::from_size_align(16, 32).unwrap(),
    ] {
        assert_eq!(class_of(layout), None);
        // SAFETY: the test owns the block.
        unsafe {
            let block = allocator.alloc_zeroed(layout);
            assert!(!block.is_null());
            assert_eq!(block as usize % layout.align(), 0);
            assert_eq!(*block, 0);
            allocator.dealloc(block, layout);
        }
    }
}

#[test]
fn realloc_keeps_the_contents_across_size_classes_and_the_system_allocator() {
    let allocator = AuraAllocator;
    let small = Layout::from_size_align(20, 4).unwrap();
    // SAFETY: the test owns the block through every move.
    unsafe {
        let block = allocator.alloc(small);
        for index in 0..20 {
            block.add(index).write(index as u8);
        }
        let same = allocator.realloc(block, small, 30);
        assert_eq!(same, block, "a block that stays in its class stays put");
        let grown = allocator.realloc(same, Layout::from_size_align(30, 4).unwrap(), 100);
        let large = allocator.realloc(grown, Layout::from_size_align(100, 4).unwrap(), 4000);
        let larger = allocator.realloc(large, Layout::from_size_align(4000, 4).unwrap(), 9000);
        let shrunk = allocator.realloc(larger, Layout::from_size_align(9000, 4).unwrap(), 10);
        assert_eq!(
            std::slice::from_raw_parts(shrunk, 10),
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
        );
        allocator.dealloc(shrunk, Layout::from_size_align(10, 4).unwrap());
    }
}

fn empty_shared_list() -> SharedList {
    SharedList {
        locked: AtomicBool::new(false),
        head: AtomicPtr::new(ptr::null_mut()),
    }
}

#[test]
fn the_block_last_cut_from_the_chunk_grows_where_it_lies() {
    let allocator = AuraAllocator;
    std::thread::spawn(move || {
        let cut = || THREAD_BLOCKS.with(|blocks| blocks.cut.get());
        let left = || THREAD_BLOCKS.with(|blocks| blocks.end.get() as usize - cut() as usize);
        let layout = |size: usize| Layout::from_size_align(size, 8).unwrap();
        // A block the thread cuts from its chunk, not one another thread
        // shared, ends at the cut.
        let last_cut = |size: usize| loop {
            // SAFETY: the thread owns the block, and leaves the ones it
            // does not use to the lists when it ends.
            let block = unsafe { allocator.alloc(layout(size)) };
            if block.wrapping_add(size) == cut() {
                break block;
            }
        };
        // Thread startup may have left spare blocks. Exercise in-place
        // growth when neither destination class has a spare, independently
        // of whether this test uses the Aura allocator globally.
        let mut spares = Vec::with_capacity(2 * CAPACITY as usize);
        THREAD_BLOCKS.with(|blocks| {
            for size in [64, 200] {
                let class = class_of(layout(size)).unwrap();
                while !blocks.lists[class].head.get().is_null() {
                    spares.push((size, blocks.pop(class)));
                }
            }
        });
        // SAFETY: the thread owns every block through every move.
        unsafe {
            let block = last_cut(32);
            for index in 0..32 {
                block.add(index).write(index as u8);
            }
            // Other tests can return shared batches at any moment.
            // Isolate the empty-pool case, exercising the same extension
            // and cut as realloc. The moves below use the global pools.
            let grow = |old, new| {
                let class = |size| class_of(layout(size)).unwrap();
                THREAD_BLOCKS.with(|blocks| {
                    blocks.extend(block, class(old), class(new), &empty_shared_list())
                })
            };
            assert!(grow(32, 64), "the last block cut grows in place");
            assert_eq!(cut(), block.add(64));
            assert!(grow(64, 200));
            assert_eq!(cut(), block.add(208));
            // A block cut after it ends its growth in place.
            let next = last_cut(32);
            assert!(next as usize >= block as usize + 208);
            let moved = allocator.realloc(block, layout(200), 400);
            assert_ne!(moved, block);
            assert_eq!(
                std::slice::from_raw_parts(moved, 32),
                (0..32).collect::<Vec<u8>>()
            );
            // So does a chunk with too few bytes left.
            while left() >= 1024 {
                last_cut(960);
            }
            let tail = last_cut(16);
            let room = left();
            assert!(room < 1008);
            let moved_tail = allocator.realloc(tail, layout(16), 1024);
            assert_ne!(moved_tail, tail);
            // A block that shrinks is never extended.
            let small = allocator.realloc(moved_tail, layout(1024), 16);
            allocator.dealloc(small, layout(16));
            allocator.dealloc(moved, layout(400));
            allocator.dealloc(next, layout(32));
            for (size, spare) in spares {
                allocator.dealloc(spare, layout(size));
            }
        }
    })
    .join()
    .unwrap();
}

#[test]
fn a_thread_that_ends_hands_its_blocks_and_chunk_to_the_shared_lists() {
    let allocator = AuraAllocator;
    let layout = Layout::from_size_align(1000, 8).unwrap();
    let class = class_of(layout).unwrap();
    let freed = std::thread::spawn(move || {
        // SAFETY: the thread makes and frees the block once.
        unsafe {
            let block = allocator.alloc(layout);
            allocator.dealloc(block, layout);
            block as usize
        }
    })
    .join()
    .unwrap();
    let mut shared = Vec::new();
    let mut batch = take_shared_batch(class);
    // Each batch is taken off the list before its blocks are walked. A
    // batch that is only reached through the link of the one before it is
    // still on the list, and sharing its blocks again would list them
    // twice.
    while !batch.is_null() {
        let mut block = batch;
        // SAFETY: the batches taken off the list are the test's now.
        unsafe {
            while !block.is_null() {
                shared.push(block as usize);
                block = (*block).next;
            }
        }
        batch = take_shared_batch(class);
    }
    assert!(
        shared.contains(&freed),
        "the ended thread's block is shared"
    );
    for block in shared {
        // SAFETY: each block was free on the shared list.
        unsafe { share_batch(class, block as *mut FreeBlock, block as *mut FreeBlock, 1) };
    }
}

#[test]
fn blocks_cut_from_chunks_do_not_overlap() {
    let allocator = AuraAllocator;
    std::thread::spawn(move || {
        let mut blocks = Vec::new();
        // Sizes above 960 B are left to the tests of the shared lists.
        for size in (1..=MAX_SIZE - 64)
            .step_by(7)
            .cycle()
            .take(4 * CHUNK / STEP)
        {
            let layout = Layout::from_size_align(size, 8).unwrap();
            // SAFETY: the thread owns the block.
            let block = unsafe { allocator.alloc(layout) };
            assert_eq!(block as usize % STEP, 0);
            blocks.push((
                block as usize,
                class_size(class_of(layout).unwrap()),
                layout,
            ));
        }
        let mut spans = blocks
            .iter()
            .map(|(at, len, _)| (*at, *len))
            .collect::<Vec<_>>();
        spans.sort();
        assert!(spans
            .windows(2)
            .all(|pair| pair[0].0 + pair[0].1 <= pair[1].0));
        for (block, _, layout) in blocks {
            // SAFETY: as above.
            unsafe { allocator.dealloc(block as *mut u8, layout) };
        }
    })
    .join()
    .unwrap();
}

#[test]
fn a_block_made_without_thread_lists_comes_from_the_shared_list_or_the_system() {
    let class = class_of(Layout::from_size_align(980, 8).unwrap()).unwrap();
    let first = unlisted_block(class);
    let second = unlisted_block(class);
    assert!(!first.is_null() && !second.is_null() && first != second);
    // SAFETY: the test owns both blocks and hands them over as one batch.
    unsafe {
        let (first, second) = (first.cast::<FreeBlock>(), second.cast::<FreeBlock>());
        (*first).next = second;
        share_batch(class, first, second, 2);
    }
    // Other tests' threads may share blocks of the class meanwhile, so
    // take blocks until both come back.
    let mut taken = Vec::new();
    while !(taken.contains(&first) && taken.contains(&second)) && taken.len() < 64 {
        taken.push(unlisted_block(class));
    }
    assert!(taken.contains(&first) && taken.contains(&second));
    for block in taken {
        // SAFETY: each taken block is the test's.
        unsafe { share_batch(class, block.cast(), block.cast(), 1) };
    }
}

#[test]
fn a_list_refilled_from_a_long_batch_still_shares_its_newer_half() {
    // A size no other test uses.
    let layout = Layout::from_size_align(712, 8).unwrap();
    let class = class_of(layout).unwrap();
    // A thread that ends with a full list shares all of it as one batch.
    std::thread::spawn(move || {
        let allocator = AuraAllocator;
        // SAFETY: the thread owns every block it makes and frees each once.
        let blocks = (0..CAPACITY)
            .map(|_| unsafe { allocator.alloc(layout) })
            .collect::<Vec<_>>();
        for block in blocks {
            unsafe { allocator.dealloc(block, layout) };
        }
    })
    .join()
    .unwrap();
    std::thread::spawn(move || {
        let allocator = AuraAllocator;
        // SAFETY: as above.
        let first = unsafe { allocator.alloc(layout) };
        let more = (0..4)
            .map(|_| unsafe { allocator.alloc(layout) })
            .collect::<Vec<_>>();
        unsafe { allocator.dealloc(first, layout) };
        for block in more {
            unsafe { allocator.dealloc(block, layout) };
        }
        // Freeing past a full list shared half of it through the mark.
        let extra = (0..CAPACITY)
            .map(|_| unsafe { allocator.alloc(layout) })
            .collect::<Vec<_>>();
        for block in &extra {
            unsafe { allocator.dealloc(*block, layout) };
        }
        THREAD_BLOCKS.with(|lists| {
            let list = &lists.lists[class];
            let (mut walked, mut block) = (0, list.head.get());
            while !block.is_null() {
                walked += 1;
                // SAFETY: the blocks on the thread's list are its own.
                block = unsafe { (*block).next };
            }
            assert_eq!(list.len.get(), walked);
            assert_eq!(list.mark.get().is_null(), walked <= CAPACITY / 2);
        });
    })
    .join()
    .unwrap();
}

#[test]
fn a_block_freed_inline_goes_where_dealloc_puts_it() {
    let allocator = AuraAllocator;
    // A size no other test uses, so the thread's list holds this block
    // alone.
    let layout = Layout::from_size_align(248, 8).unwrap();
    let large = Layout::from_size_align(MAX_SIZE + 1, 8).unwrap();
    // SAFETY: the test owns every block it makes and frees each once.
    unsafe {
        let first = allocator.alloc(layout);
        assert!(!first.is_null());
        allocator.dealloc_inline(first, layout);
        let second = allocator.alloc(layout);
        assert_eq!(first, second, "the block is on the thread's list");
        allocator.dealloc(second, layout);
        // A block the lists do not keep goes back to the system.
        let big = allocator.alloc(large);
        assert!(!big.is_null());
        allocator.dealloc_inline(big, large);
    }
    // A thread finds its lists on its first block and reads them from
    // then on, and lists that are dropped are forgotten at once, so a
    // block freed after them is shared, not pushed onto them.
    let class = class_of(layout).unwrap();
    let other_lists = || ThreadBlocks {
        lists: [const {
            BlockList {
                head: Cell::new(ptr::null_mut()),
                len: Cell::new(0),
                mark: Cell::new(ptr::null_mut()),
            }
        }; CLASSES],
        cut: Cell::new(ptr::null_mut()),
        end: Cell::new(ptr::null_mut()),
    };
    std::thread::spawn(move || {
        // SAFETY: the thread owns the blocks and frees each once.
        unsafe {
            let one = AuraAllocator.alloc(layout);
            let live = LIVE_BLOCKS.with(Cell::get);
            assert_eq!(live, THREAD_BLOCKS.with(ptr::from_ref));
            let two = AuraAllocator.alloc(layout);
            AuraAllocator.dealloc_inline(one, layout);
            AuraAllocator.dealloc_inline(two, layout);
            assert_eq!(LIVE_BLOCKS.with(Cell::get), live);
            THREAD_BLOCKS.with(|lists| assert_eq!(lists.lists[class].head.get(), two.cast()));
            // Lists of the test's own, dropped while the cell names lists:
            // the drop of any lists clears it, and the next block finds
            // the thread's lists again, as does the next free.
            drop(other_lists());
            assert!(LIVE_BLOCKS.with(Cell::get).is_null());
            let three = AuraAllocator.alloc(layout);
            assert_eq!(three, two, "the block comes from the thread's list");
            assert_eq!(LIVE_BLOCKS.with(Cell::get), live);
            drop(other_lists());
            AuraAllocator.dealloc(three, layout);
            assert_eq!(LIVE_BLOCKS.with(Cell::get), live);
            THREAD_BLOCKS.with(|lists| assert_eq!(lists.lists[class].head.get(), three.cast()));
        }
        drop(other_lists());
        assert!(LIVE_BLOCKS.with(Cell::get).is_null());
        assert_eq!(find_live_blocks(), THREAD_BLOCKS.with(ptr::from_ref));
    })
    .join()
    .unwrap();
}

#[test]
fn an_empty_list_cuts_its_block_from_the_chunk_unless_a_shared_batch_waits() {
    const ROOM: usize = 8 * 48;
    // Leaked, so a block of it that reaches a shared list stays valid.
    let chunk: &'static mut [u8] = Box::leak(vec![0u8; ROOM + STEP].into_boxed_slice());
    let start = chunk
        .as_mut_ptr()
        .wrapping_add(chunk.as_ptr().align_offset(STEP));
    let blocks = std::mem::ManuallyDrop::new(ThreadBlocks {
        lists: [const {
            BlockList {
                head: Cell::new(ptr::null_mut()),
                len: Cell::new(0),
                mark: Cell::new(ptr::null_mut()),
            }
        }; CLASSES],
        cut: Cell::new(start),
        end: Cell::new(start.wrapping_add(ROOM)),
    });
    let class = class_of(Layout::from_size_align(48, 8).unwrap()).unwrap();
    let mut cut = 0;
    let mut taken = Vec::new();
    while cut < ROOM {
        let block = blocks.pop(class);
        if block == start.wrapping_add(cut) {
            cut += class_size(class);
            assert_eq!(blocks.cut.get(), start.wrapping_add(cut));
        } else {
            // A batch another test's thread shared first: taken before
            // anything is cut, as `refill` takes it.
            assert_eq!(blocks.cut.get(), start.wrapping_add(cut));
            taken.push(block as usize);
            // The batch's rest is on the test's list now.
            while !blocks.lists[class].head.get().is_null() {
                taken.push(blocks.pop(class) as usize);
            }
        }
    }
    assert_eq!(blocks.cut.get(), blocks.end.get());
    for block in taken {
        // SAFETY: each block came off a shared list and is free.
        unsafe { share_batch(class, block as *mut FreeBlock, block as *mut FreeBlock, 1) };
    }
}

#[test]
fn repeated_buffer_growth_reuses_free_large_blocks_before_cutting_more() {
    // Model a 64-byte string growing to 128 bytes on each iteration.
    // A fresh cut followed by an in-place extension would strand a
    // 128-byte block on every iteration.
    #[repr(align(16))]
    struct Chunk([u8; 512]);
    let mut chunk = Chunk([0; 512]);
    let start = chunk.0.as_mut_ptr();
    let last = start.wrapping_add(128);
    let blocks = std::mem::ManuallyDrop::new(ThreadBlocks {
        lists: [const {
            BlockList {
                head: Cell::new(ptr::null_mut()),
                len: Cell::new(0),
                mark: Cell::new(ptr::null_mut()),
            }
        }; CLASSES],
        cut: Cell::new(last.wrapping_add(64)),
        end: Cell::new(start.wrapping_add(512)),
    });
    let class = |size| class_of(Layout::from_size_align(size, 8).unwrap()).unwrap();
    let shared = empty_shared_list();
    let grow = || blocks.extend(last, class(64), class(128), &shared);
    blocks.push(class(128), start);
    assert!(!grow());
    assert_eq!(blocks.cut.get(), last.wrapping_add(64));
    assert_eq!(blocks.pop(class(128)), start);
    // A consumer on another thread may have returned the larger block.
    shared.head.store(start.cast(), Ordering::Release);
    assert!(!grow());
    assert_eq!(blocks.cut.get(), last.wrapping_add(64));
    shared.head.store(ptr::null_mut(), Ordering::Release);
    assert!(grow());
    assert_eq!(blocks.cut.get(), last.wrapping_add(128));
}
