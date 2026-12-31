//! Copies between the program and the CUDA device that the program does
//! not wait for.
//!
//! A plain copy call waits for the kernels launched so far. A server that
//! prepares a step while the device runs the one before must not, so its
//! inputs go through a block of host memory the device can read, and its
//! results come back through one, each with an event that says when the
//! device is done with it.

use super::{check, started, Buffer, Runtime, Status};
use crate::diag::Result;
use std::ffi::{c_uint, c_void};
use std::sync::Mutex;

/// The most bytes one such copy takes. A larger one is rare, and waits.
pub(super) const MOST_BYTES: usize = 4 << 20;

/// The least bytes of a block, so that small copies of any size share
/// blocks.
const LEAST_BYTES: usize = 4096;

/// `CU_STREAM` of every launch and copy here: the context's own.
const STREAM: *mut c_void = std::ptr::null_mut();

/// Host memory the device reads and writes itself.
struct Block {
    memory: *mut c_void,
    bytes: usize,
    /// Recorded after the last copy that uses the block.
    event: *mut c_void,
}

// SAFETY: the memory and the event belong to the block's one holder.
unsafe impl Send for Block {}

/// The bytes of the block for a copy of `bytes` bytes.
fn block_bytes(bytes: usize) -> usize {
    bytes.max(LEAST_BYTES).next_power_of_two()
}

/// The blocks no copy holds. The device may still be reading some.
#[derive(Default)]
pub(super) struct Blocks(Mutex<Vec<Block>>);

impl Blocks {
    fn list(&self) -> std::sync::MutexGuard<'_, Vec<Block>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A block for `bytes` bytes that the device is done with.
    fn take(&self, runtime: &Runtime, bytes: usize) -> Result<Block> {
        let bytes = block_bytes(bytes);
        let free = {
            let mut blocks = self.list();
            // SAFETY: each block holds a live event.
            let place = blocks.iter().position(|block| {
                block.bytes == bytes && unsafe { (runtime.api.cuEventQuery)(block.event) } == 0
            });
            place.map(|place| blocks.swap_remove(place))
        };
        if let Some(block) = free {
            return Ok(block);
        }
        let (mut memory, mut event) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: both pointers receive what the calls make.
        let status = unsafe { (runtime.api.cuMemHostAlloc)(&mut memory, bytes, 0) };
        check(status, "allocate host memory for a copy")?;
        // SAFETY: as above.
        let status: Status = unsafe { (runtime.api.cuEventCreate)(&mut event, 0 as c_uint) };
        check(status, "make an event")?;
        Ok(Block {
            memory,
            bytes,
            event,
        })
    }

    fn give_back(&self, block: Block) {
        self.list().push(block);
    }
}

/// A copy of a buffer that is on its way to host memory.
pub(super) struct Leaving(Block);

/// Copies `bytes` into `buffer`, which is as long, without waiting.
pub(super) fn send(runtime: &Runtime, buffer: &Buffer, bytes: &[u8]) -> Result<()> {
    let block = runtime.blocks.take(runtime, bytes.len())?;
    // SAFETY: the block holds at least `bytes.len()` bytes, the device is
    // done with it, and nobody else has it.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), block.memory.cast(), bytes.len());
    }
    // SAFETY: the buffer holds `bytes.len()` bytes, and the block is not
    // written again until its event says the copy is done.
    let status = unsafe {
        (runtime.api.cuMemcpyHtoDAsync_v2)(buffer.pointer, block.memory, bytes.len(), STREAM)
    };
    // SAFETY: the event is live.
    let recorded = unsafe { (runtime.api.cuEventRecord)(block.event, STREAM) };
    runtime.blocks.give_back(block);
    check(status, "copy elements to the device")?;
    check(recorded, "record an event")
}

/// Starts copying `buffer` to host memory, after the work launched so
/// far. A later read of the buffer waits for this copy and for nothing
/// launched after it.
pub(crate) fn start_reading(buffer: &Buffer) -> Result<()> {
    let runtime = started()?;
    if buffer.bytes > MOST_BYTES {
        return Ok(());
    }
    let mut leaving = buffer.leaving();
    if leaving.is_some() {
        return Ok(());
    }
    runtime.enter()?;
    let block = runtime.blocks.take(runtime, buffer.bytes)?;
    // SAFETY: the block holds the buffer's bytes, and is read only after
    // its event.
    let status = unsafe {
        (runtime.api.cuMemcpyDtoHAsync_v2)(block.memory, buffer.pointer, buffer.bytes, STREAM)
    };
    // SAFETY: the event is live.
    let recorded = unsafe { (runtime.api.cuEventRecord)(block.event, STREAM) };
    if status != 0 || recorded != 0 {
        runtime.blocks.give_back(block);
        check(status, "copy elements from the device")?;
        return check(recorded, "record an event");
    }
    *leaving = Some(Leaving(block));
    Ok(())
}

/// Copies the elements of `buffer` to `to`, which has room for them.
///
/// # Safety
///
/// `to` must be valid for `buffer.bytes` bytes of writes.
pub(super) unsafe fn receive(runtime: &Runtime, buffer: &Buffer, to: *mut c_void) -> Result<()> {
    if let Some(Leaving(block)) = &*buffer.leaving() {
        // SAFETY: the event is live and was recorded after the copy.
        let status = unsafe { (runtime.api.cuEventSynchronize)(block.event) };
        check(status, "wait for a copy")?;
        // SAFETY: the copy is done, and both sides hold these bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(block.memory.cast::<u8>(), to.cast(), buffer.bytes)
        };
        return Ok(());
    }
    // SAFETY: the caller gives room for the buffer's bytes.
    let status = unsafe { (runtime.api.cuMemcpyDtoH_v2)(to, buffer.pointer, buffer.bytes) };
    check(status, "copy elements from the device")
}

/// Gives back the block of a copy nobody will read.
pub(super) fn forget(runtime: &Runtime, leaving: Leaving) {
    runtime.blocks.give_back(leaving.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_of_close_sizes_share_a_block() {
        assert_eq!(block_bytes(1), 4096);
        assert_eq!(block_bytes(4096), 4096);
        assert_eq!(block_bytes(4097), 8192);
        assert_eq!(block_bytes(MOST_BYTES), MOST_BYTES);
    }
}
