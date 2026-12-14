//! MEM (docs/abi-1.4.md, "App memory"): blocks of RES heap RAM an app may ask for, beyond its 128 KiB block, one a
//! slot (Offline Maps keeps the map round you in slot 0, the map apps their drawn canvas in slot 1). Freed when the
//! app ends.
use core::ptr::null_mut;
use core::sync::atomic::{AtomicPtr, Ordering};
use wp2_core::heap::{self, RES};
use wp2_core::layout::E_NOMEM;
use wp2_core::lvcmd::{MEM_SLOTS, mem_ok};

static BLOCKS: [AtomicPtr<u8>; MEM_SLOTS] = [const { AtomicPtr::new(null_mut()) }; MEM_SLOTS];

/// App thread (lv_submit MEM): the slot's old block back, then a new one of `size` (0: none) → its address or
/// E_NOMEM.
pub fn request(slot: u8, size: u32) -> i32 {
    let Some(b) = BLOCKS.get(usize::from(slot)) else { return E_NOMEM };
    free(b);
    if size == 0 {
        return 0;
    }
    if !mem_ok(size, heap::free_bytes()) {
        return E_NOMEM;
    }
    let p = heap::alloc(RES, size, 8);
    if p.is_null() {
        return E_NOMEM;
    }
    b.store(p, Ordering::Release);
    p as i32
}

fn free(b: &AtomicPtr<u8>) {
    let p = b.swap(null_mut(), Ordering::AcqRel);
    if !p.is_null() {
        unsafe { heap::free(RES, p) };
    }
}

/// The app ended (UI thread, its thread gone): every block back to the heap.
pub fn stop() {
    BLOCKS.iter().for_each(free);
}
