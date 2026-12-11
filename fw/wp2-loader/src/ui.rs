use core::ffi::c_void;
use core::ptr::{addr_of_mut, null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use wp2_core::gfx::{self, Canvas, H, W};
use crate::plat::heap::{self, FB};
use wp2_core::layout::E_NOMEM;
use crate::plat::stock::*;

// LV_COLOR_DEPTH 16, LV_COLOR_16_SWAP 0 (docs/recon.md)
pub const FB_BYTES: u32 = (W * H * 2) as u32;
const CF_TRUE_COLOR: u32 = 4;
const FLAG_HIDDEN: u32 = 1;
const FLAG_CLICKABLE: u32 = 2;
pub const PRESSED: u32 = 1;
pub const PRESSING: u32 = 2;
pub const RELEASED: u32 = 8;
// vendor event: param points to the i32 crown step
pub const KNOB: u32 = 0x2D;

pub type Cb = extern "C" fn(*mut c_void);
type Obj = *mut c_void;

// gfx dirty box of the app's draw calls since its last present(); app thread only
pub static PENDING: AtomicU32 = AtomicU32::new(gfx::EMPTY);
// boxes present() (or launch: FULL) published since the tick took the last one
pub static PUBLISHED: AtomicU32 = AtomicU32::new(gfx::EMPTY);

// FRAMES (docs/abi-1.4.md, "Whole frames"): the app's back buffer (null: it draws into the panel's), and the box
// its last present() asked the UI thread to copy from it (EMPTY: copied). The app thread sets COPY and waits; the UI
// thread copies before LVGL draws, so LVGL never reads a frame half drawn (a map cleared and drawn again flickered).
static BACK: AtomicPtr<u8> = AtomicPtr::new(null_mut());
static COPY: AtomicU32 = AtomicU32::new(gfx::EMPTY);
// the UI thread is reading BACK (copy_back): frames(false) frees it only after
static COPYING: AtomicBool = AtomicBool::new(false);
/// how long present() waits for the copy (the UI thread may be held up: screen off)
const COPY_WAIT_MS: u32 = 60;

// e2e counters (tests/test_demo_e2e.py): presents, flushes, flushed bytes, invalidated pixels
#[repr(C)]
pub struct FlushStats([AtomicU32; 4]);
pub static FLUSH_STATS: FlushStats = FlushStats([const { AtomicU32::new(0) }; 4]);

fn count(i: usize, n: u32) {
    FLUSH_STATS.0[i].fetch_add(n, Ordering::Relaxed);
}

pub fn count_present() {
    count(0, 1);
}

#[repr(C)]
struct ImgDsc {
    header: u32,
    data_size: u32,
    data: *const u8,
}

struct Ui {
    fb: *mut u8,
    scr: Obj,
    input: Option<Cb>,
    img: Obj,
    timer: *mut c_void,
    dsc: ImgDsc,
}

static mut UI: Ui = Ui { fb: null_mut(), scr: null_mut(), input: None, img: null_mut(), timer: null_mut(), dsc: ImgDsc { header: 0, data_size: 0, data: null() } };

fn ui() -> &'static mut Ui {
    unsafe { &mut *addr_of_mut!(UI) }
}

pub fn preload(view_id: u32) -> i32 {
    let fb = heap::alloc(FB, FB_BYTES, 0x40);
    if fb.is_null() {
        return E_NOMEM;
    }
    let rc = stock!(VIEW_LAYOUT, fn(u32) -> i32)(view_id);
    if rc < 0 {
        unsafe { heap::free(FB, fb) };
        return rc;
    }
    ui().fb = fb;
    rc
}

// returns the screen; the image starts hidden under the menu
pub fn layout(data: *mut c_void, input: Cb, tick: Cb) -> Obj {
    let u = ui();
    let scr = stock!(LV_DISP_GET_SCR_ACT, fn(*mut c_void) -> Obj)(unsafe { *(data as *const *mut c_void) });
    u.dsc = ImgDsc { header: CF_TRUE_COLOR | (W as u32) << 10 | (H as u32) << 21, data_size: FB_BYTES, data: u.fb };
    u.img = stock!(LV_IMG_CREATE, fn(Obj) -> Obj)(scr);
    stock!(LV_IMG_SET_SRC, fn(Obj, *const ImgDsc))(u.img, &u.dsc);
    stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(u.img, FLAG_CLICKABLE | FLAG_HIDDEN);
    // a KNOB filter also registers the image as the display's knob object (crown events), docs/recon.md
    for filter in [PRESSED, PRESSING, RELEASED, KNOB] {
        stock!(LV_OBJ_ADD_EVENT_CB, fn(Obj, Cb, u32, *mut c_void) -> *mut c_void)(u.img, input, filter, null_mut());
    }
    // 10 ms: at 20 ms, 4-10 % of agent-glow's presents (33 ms frames) were merged into the next flush
    u.timer = stock!(LV_TIMER_CREATE, fn(Cb, u32, *mut c_void) -> *mut c_void)(tick, 10, null_mut());
    (u.scr, u.input) = (scr, Some(input));
    crate::status::attach(u.img);
    scr
}

pub fn image() -> Obj {
    ui().img
}

pub fn screen() -> Obj {
    ui().scr
}

// touch and crown of the image, also on the LVGL root; set by layout() before any app runs
pub fn input() -> Cb {
    ui().input.unwrap()
}

// shown: touch and crown go to the image (the app), or to the LVGL root once the app made one (the image stays hidden)
pub fn show(on: bool) {
    let (img, root) = (ui().img, crate::lv::root());
    if img.is_null() {
        return;
    }
    let obj = if root.is_null() {
        img
    } else {
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(img, FLAG_HIDDEN);
        root
    };
    if on {
        stock!(LV_OBJ_CLEAR_FLAG, fn(Obj, u32))(obj, FLAG_HIDDEN);
        stock!(LV_DISP_ADD_KNOB_OBJ, fn(Obj))(obj);
    } else {
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(obj, FLAG_HIDDEN);
    }
}

// The loader block is freed right after this returns: LVGL must keep no pointer into it.
pub fn delete() {
    let u = ui();
    if !u.timer.is_null() {
        stock!(LV_TIMER_DEL, fn(*mut c_void))(u.timer);
    }
    if !u.img.is_null() {
        stock!(LV_OBJ_DEL, fn(Obj))(u.img);
    }
    crate::status::detach();
    unsafe { heap::free(FB, u.fb) };
    u.fb = null_mut();
    u.scr = null_mut();
    u.input = None;
    u.img = null_mut();
    u.timer = null_mut();
}

pub fn invalidate() {
    // UI thread: the app's latest frame first
    copy_back(gfx::FULL);
    flush(gfx::FULL);
}

/// App thread (FRAMES record): a back buffer on (`-12`: no memory for it, the app goes on drawing into the panel's)
/// or off.
pub fn frames(on: bool) -> i32 {
    let fb = ui().fb;
    if fb.is_null() {
        return E_NOMEM;
    }
    if on {
        if BACK.load(Ordering::Acquire).is_null() {
            // the stock reboots when its own allocation does not fit: the same spare as MEM (lvcmd::MEM_SPARE)
            if heap::free_bytes().checked_sub(FB_BYTES).is_none_or(|left| left < wp2_core::lvcmd::MEM_SPARE) {
                return E_NOMEM;
            }
            let b = heap::alloc(FB, FB_BYTES, 0x40);
            if b.is_null() {
                return E_NOMEM;
            }
            // what the panel shows, drawn on from here
            unsafe { core::ptr::copy_nonoverlapping(fb, b, FB_BYTES as usize) };
            BACK.store(b, Ordering::Release);
        }
    } else {
        wait_copied();
        let b = BACK.load(Ordering::SeqCst);
        if !b.is_null() {
            // the panel's buffer gets the last frame, while BACK still names it (a stop now frees it: frames_stop)
            unsafe { core::ptr::copy_nonoverlapping(b, fb, FB_BYTES as usize) };
            BACK.store(null_mut(), Ordering::SeqCst);
            // the UI thread may still be copying from it (a resume's whole copy, a copy past COPY_WAIT_MS)
            while COPYING.load(Ordering::SeqCst) {
                stock!(OS_SLEEP, fn(u32))(1);
            }
            // ponytail: a stop between the store above and this free leaks the 434 KB (a few ms window); an
            // owner the UI thread frees from would close it if it ever shows up
            unsafe { heap::free(FB, b) };
            mark(gfx::FULL);
        }
    }
    0
}

/// The app stopped (UI thread, its thread gone): the back buffer freed.
pub fn frames_stop() {
    COPY.store(gfx::EMPTY, Ordering::Release);
    let b = BACK.swap(null_mut(), Ordering::AcqRel);
    if !b.is_null() {
        unsafe { heap::free(FB, b) };
    }
}

/// App thread, present(): with a back buffer, `b` copied to the panel's by the UI thread before this returns
/// (false: no back buffer, the caller publishes `b` itself).
pub fn present_back(b: u32) -> bool {
    if BACK.load(Ordering::Acquire).is_null() {
        return false;
    }
    if b != gfx::EMPTY {
        let _ = COPY.fetch_update(Ordering::AcqRel, Ordering::Acquire, |c| Some(gfx::merge(c, b)));
        wait_copied();
    }
    true
}

fn wait_copied() {
    let t = crate::app::millis();
    while COPY.load(Ordering::Acquire) != gfx::EMPTY && crate::app::millis().wrapping_sub(t) < COPY_WAIT_MS {
        stock!(OS_SLEEP, fn(u32))(1);
    }
}

/// UI thread, each tick: the box present() asked for, from the back buffer to the panel's; returns it to flush.
pub fn take_copy() -> u32 {
    let c = COPY.load(Ordering::Acquire);
    if c == gfx::EMPTY {
        return c;
    }
    copy_back(c);
    COPY.store(gfx::EMPTY, Ordering::Release);
    c
}

// UI thread. COPYING is set before BACK is read (SeqCst both sides): frames(false) on the app thread takes BACK,
// then waits for COPYING to clear before it frees the buffer.
fn copy_back(b: u32) {
    COPYING.store(true, Ordering::SeqCst);
    let back = BACK.load(Ordering::SeqCst);
    let fb = ui().fb;
    if let (Some([x0, y0, x1, y1]), false, false) = (gfx::area(b), back.is_null(), fb.is_null()) {
        let n = (x1 + 1 - x0) * 2;
        for y in y0..=y1 {
            let at = (y * W + x0) * 2;
            unsafe { core::ptr::copy_nonoverlapping(back.add(at), fb.add(at), n) };
        }
    }
    COPYING.store(false, Ordering::SeqCst);
}

// Writes rows y0..=y1 of the box back from the PSRAM cache, then invalidates the box (the image is at 0, 0).
pub fn flush(b: u32) {
    let u = ui();
    let Some([x0, y0, x1, y1]) = gfx::area(b) else { return };
    if u.img.is_null() {
        return;
    }
    let len = ((y1 + 1 - y0) * W * 2) as u32;
    crate::plat::load::sync_psram(unsafe { u.fb.add(y0 * W * 2) }, len);
    let a = [x0, y0, x1, y1].map(|v| v as i32);
    stock!(LV_OBJ_INVALIDATE_AREA, fn(Obj, *const i32))(u.img, a.as_ptr());
    count(1, 1);
    count(2, len);
    count(3, ((x1 + 1 - x0) * (y1 + 1 - y0)) as u32);
}

// app thread: the part of the screen a draw call touched
pub fn mark(b: u32) {
    PENDING.store(gfx::merge(PENDING.load(Ordering::Relaxed), b), Ordering::Relaxed);
}

/// What the app draws into: its back buffer (FRAMES), else the panel's.
pub fn canvas() -> Canvas<'static> {
    let back = BACK.load(Ordering::Acquire);
    let px = if back.is_null() { ui().fb } else { back };
    Canvas { px: unsafe { core::slice::from_raw_parts_mut(px as *mut u16, W * H) } }
}

pub fn event_code(e: *mut c_void) -> u32 {
    stock!(LV_EVENT_GET_CODE, fn(*mut c_void) -> u32)(e)
}

pub fn knob_step(e: *mut c_void) -> i32 {
    let p = stock!(LV_EVENT_GET_PARAM, fn(*mut c_void) -> *const i32)(e);
    if p.is_null() { 0 } else { unsafe { *p } }
}

// For PRESSED/RELEASED the event parameter is the active indev.
pub fn touch_point(e: *mut c_void) -> (i32, i32) {
    let indev = stock!(LV_EVENT_GET_PARAM, fn(*mut c_void) -> *mut c_void)(e);
    let mut p = [-1i32; 2];
    stock!(LV_INDEV_GET_POINT, fn(*mut c_void, *mut i32))(indev, p.as_mut_ptr());
    (p[0], p[1])
}
