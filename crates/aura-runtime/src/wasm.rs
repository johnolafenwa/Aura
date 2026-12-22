//! Heap and string ABI for the two WebAssembly profiles. Aura uses 64-bit
//! words internally. Only the embedding host passes 32-bit pointers.

use std::alloc::{self, Layout};

#[cfg(target_os = "wasi")]
mod wasi;

fn layout(size: u64, align: u64) -> Option<Layout> {
    if size == 0 {
        return None;
    }
    Layout::from_size_align(size.try_into().ok()?, align.try_into().ok()?).ok()
}

#[unsafe(no_mangle)]
extern "C" fn aura_alloc(size: u64, align: u64) -> u64 {
    layout(size, align).map_or(0, |layout| {
        // SAFETY: layout excludes zero-sized requests.
        unsafe { alloc::alloc(layout) as u64 }
    })
}

// SAFETY: the caller supplies a live allocation with its original layout,
// or a null pointer. These are the freestanding heap hooks.
#[unsafe(no_mangle)]
unsafe extern "C" fn aura_free(ptr: u64, size: u64, align: u64) {
    if ptr != 0 {
        unsafe { alloc::dealloc(ptr as *mut u8, layout(size, align).unwrap()) }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_realloc(ptr: u64, old: u64, align: u64, new: u64) -> u64 {
    if ptr == 0 {
        return aura_alloc(new, align);
    }
    let Some(next) = layout(new, align) else {
        return 0;
    };
    let original = layout(old, align).unwrap();
    // SAFETY: same requirements as aura_free. The new layout fits isize.
    unsafe { alloc::realloc(ptr as *mut u8, original, next.size()) as u64 }
}

#[unsafe(no_mangle)]
extern "C" fn aura_trap(_code: u64, _file: u64, _len: u64, _line: u64, _column: u64) -> ! {
    std::arch::wasm32::unreachable()
}

// See freestanding_text.au. The host owns one reference. The size includes
// the trailing NUL. Zeroing the payload makes even a partial host write valid.
const HEADER: u32 = 16;

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_alloc(size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let Some(layout) = layout(u64::from(size) + u64::from(HEADER), 8) else {
        return 0;
    };
    // SAFETY: the layout holds two aligned words and the requested bytes.
    unsafe {
        let block = alloc::alloc_zeroed(layout).cast::<u64>();
        if block.is_null() {
            return 0;
        }
        block.write(1);
        block.add(1).write(u64::from(size - 1));
        block.add(2) as u32
    }
}

// SAFETY: host pointers must designate live strings from aura_wasm_alloc
// or an exported Aura function. The host may write only the payload.
unsafe fn header(ptr: u32) -> *mut u64 {
    assert!(ptr > HEADER && ptr.is_multiple_of(8));
    (ptr - HEADER) as *mut u64
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_free(ptr: u32) {
    if ptr == 0 {
        return;
    }
    unsafe {
        let block = header(ptr);
        let count = block.read();
        if count == 1 {
            aura_free(block as u64, 17 + block.add(1).read(), 8);
        } else {
            block.write(count.checked_sub(1).unwrap());
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_input(ptr: u32) -> u64 {
    unsafe {
        let block = header(ptr);
        let len = block.add(1).read() as usize;
        let bytes = std::slice::from_raw_parts(ptr as *const u8, len + 1);
        if bytes[len] != 0 || std::str::from_utf8(&bytes[..len]).is_err() {
            std::arch::wasm32::unreachable();
        }
        block.write(block.read().checked_add(1).unwrap());
        block as u64
    }
}

#[unsafe(no_mangle)]
extern "C" fn aura_wasm_output(block: u64) -> u32 {
    block as u32 + HEADER
}

#[unsafe(no_mangle)]
unsafe extern "C" fn aura_wasm_len(ptr: u32) -> u32 {
    // SAFETY: the host lends a live string under the same contract as input.
    unsafe { header(ptr).add(1).read() as u32 }
}
