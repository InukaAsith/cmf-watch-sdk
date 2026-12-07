//! MEM (docs/abi-1.4.md, "App memory"): one block of RES heap RAM an app may ask for, beyond its 128 KiB block
//! (Offline Maps keeps the map round you in it). Freed when the app ends.
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};
use wp2_core::heap::{self, RES};
use wp2_core::layout::E_NOMEM;
use wp2_core::lvcmd::mem_ok;

static BLOCK: AtomicPtr<u8> = AtomicPtr::new(null_mut());

/// App thread (lv_submit MEM): the old block back, then a new one of `size` (0: none) → its address or E_NOMEM.
pub fn request(size: u32) -> i32 {
    stop();
    if size == 0 {
        return 0;
    }
    if !mem_ok(size, heap::free_bytes()) {
        return E_NOMEM;
    }
    let b = heap::alloc(RES, size, 8);
    if b.is_null() {
        return E_NOMEM;
    }
    BLOCK.store(b, Ordering::Release);
    b as i32
}

/// The app ended (UI thread, its thread gone), or it asked again: the block back to the heap.
pub fn stop() {
    let b = BLOCK.swap(null_mut(), Ordering::AcqRel);
    if !b.is_null() {
        unsafe { heap::free(RES, b) };
    }
}
