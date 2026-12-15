//! Draws a scene (scene.rs): water and parks, the roads from paths up to motorways (wider and lighter as they
//! matter more), the route, street names along their streets, places and red pins. North up or heading up, any
//! zoom: nothing comes from the phone for a move.

use crate::scene::{self, Rec, Scene};
use cmf_wp2_ui::Surface;
use cmf_wp2_ui::color::{Rgb, rgb565};
use cmf_wp2_ui::draw::{arc, disc, line};
use cmf_wp2_ui::font;
use cmf_wp2_ui::motion::{angle, cos, isqrt, sin};

// a night map's colours: blue-grey land, teal parks, deep blue water, grey streets, amber main roads
pub const BG: Rgb = Rgb(0x1E, 0x26, 0x33);
const WATER: Rgb = Rgb(0x10, 0x23, 0x3F);
const PARK: Rgb = Rgb(0x1F, 0x3D, 0x34);
const RED: Rgb = Rgb(0xEA, 0x43, 0x35);
pub const ROUTE: Rgb = Rgb(0x42, 0x85, 0xF4);
const ROUTE_CASE: Rgb = Rgb(0x1A, 0x4A, 0xA8);
const STREET_TEXT: u16 = rgb565(0x9C, 0xA5, 0xB3);
const PLACE_TEXT: u16 = rgb565(0xD5, 0x95, 0x63);
const WATER_TEXT: u16 = rgb565(0x51, 0x7A, 0xB8);

/// Pin colours by kind of place (scene.rs POI kinds): other, food, shop, green, transit, health, learning and
/// worship, stay, culture, money, car; a searched place (red).
pub const KINDS: [Rgb; 12] = [
    Rgb(0x8A, 0x96, 0xA8),
    Rgb(0xF2, 0x9E, 0x3D),
    Rgb(0x4B, 0x8B, 0xF5),
    Rgb(0x34, 0xA8, 0x53),
    Rgb(0x3E, 0xA0, 0xE0),
    Rgb(0xEA, 0x43, 0x35),
    Rgb(0xA8, 0x8C, 0x7A),
    Rgb(0xE0, 0x6A, 0xB4),
    Rgb(0x13, 0xB5, 0xC7),
    Rgb(0x8E, 0x8C, 0xD8),
    Rgb(0x7E, 0x9C, 0xC8),
    RED,
];

/// (colour, width at 1 px a metre) per line class (scene.rs).
const LINES: [(Rgb, i32); 8] = [
    (Rgb(0x8A, 0x76, 0x58), 12), // motorway
    (Rgb(0x74, 0x68, 0x55), 11), // primary
    (Rgb(0x5E, 0x5A, 0x52), 10), // secondary
    (Rgb(0x4A, 0x52, 0x5E), 9),  // tertiary
    (Rgb(0x3A, 0x43, 0x50), 7),  // minor
    (Rgb(0x32, 0x3A, 0x46), 2),  // path
    (Rgb(0x48, 0x4E, 0x5A), 2),  // railway
    (Rgb(0x17, 0x34, 0x5E), 4),  // waterway
];
/// Drawn under to over.
const ORDER: [u8; 8] = [
    scene::WATERWAY,
    scene::RAIL,
    scene::PATH,
    scene::MINOR,
    scene::TERTIARY,
    scene::SECONDARY,
    scene::PRIMARY,
    scene::MOTORWAY,
];

/// Where the map is: `at` (metres in the frame) drawn at panel point `screen`, `k` px a metre × 256, `heading` up
/// (degrees, 0 north).
#[derive(Clone, Copy)]
pub struct View {
    pub at: (i32, i32),
    pub screen: (i32, i32),
    pub k: i32,
    pub heading: u16,
}

impl View {
    /// A frame point on the panel (as nav state.rs `project`, so the route lies on the streets).
    pub fn px(&self, p: (i32, i32)) -> (i32, i32) {
        let (dx, dy) = (p.0 - self.at.0, p.1 - self.at.1);
        let a = (u32::from(self.heading) * 65536 / 360) as u16;
        let (c, s) = (cos(a), sin(a));
        let xr = i64::from(dx) * i64::from(c) - i64::from(dy) * i64::from(s);
        let yr = i64::from(dx) * i64::from(s) + i64::from(dy) * i64::from(c);
        let k = |v: i64| ((v * i64::from(self.k)) >> 22).clamp(-30000, 30000) as i32;
        (self.screen.0 + k(xr), self.screen.1 - k(yr))
    }

    /// Metres a panel pixel.
    pub fn metres(&self, px: i32) -> i32 {
        px * 256 / self.k.max(1)
    }
}

/// What the drawing fills: the panel (466 × 466, round), or a canvas bigger than it (canvas.rs) while one is drawn.
static mut AREA: (i32, i32) = (466, 466);

/// The size drawn into now: (466, 466), or a canvas's while one is drawn.
pub fn area() -> (i32, i32) {
    unsafe { AREA }
}

/// Draws into a `w` × `h` canvas from here, (466, 466) back to the panel. Names go all over it (placed as the map
/// is, so the same names in the same places as on the panel itself); the screen's buttons lie where the panel lies
/// in it at the view's own place (centred).
pub fn set_area(w: i32, h: i32) {
    unsafe {
        AREA = (w, h);
        LABELS = ((w - 466) / 2, (h - 466) / 2);
    }
}

/// Where the panel lies in the area for the buttons' boxes (its top left).
static mut LABELS: (i32, i32) = (0, 0);

pub fn origin() -> (i32, i32) {
    unsafe { ORIGIN }
}

/// Where the panel's window lies in the canvas the pins were drawn in (canvas.rs), for a tap on one.
static mut ORIGIN: (i32, i32) = (0, 0);

pub fn set_origin(x: i32, y: i32) {
    unsafe { ORIGIN = (x, y) }
}

/// The part of a→b inside the area grown by `m` (Liang–Barsky); None if it misses. Keeps lines short enough
/// for draw::line (its length² × 256 is an i32).
fn clip(a: (i32, i32), b: (i32, i32), m: i32) -> Option<((i32, i32), (i32, i32))> {
    let (aw, ah) = area();
    clip_at(a, b, -m, aw.max(ah) + m)
}

fn clip_at(a: (i32, i32), b: (i32, i32), lo: i32, hi: i32) -> Option<((i32, i32), (i32, i32))> {
    let (lo, hi) = (i64::from(lo), i64::from(hi));
    let (x0, y0) = (i64::from(a.0), i64::from(a.1));
    let (dx, dy) = (i64::from(b.0) - x0, i64::from(b.1) - y0);
    // t in 1/65536
    let (mut t0, mut t1) = (0i64, 65536i64);
    for (p, q) in [(-dx, x0 - lo), (dx, hi - x0), (-dy, y0 - lo), (dy, hi - y0)] {
        if p == 0 {
            if q < 0 {
                return None;
            }
        } else {
            let t = ratio(q, p);
            if p < 0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    if t0 > t1 {
        return None;
    }
    let at = |t: i64| ((x0 + dx * t / 65536) as i32, (y0 + dy * t / 65536) as i32);
    Some((at(t0), at(t1)))
}

/// q / p in 1/65536 where it decides the clip: exact for 0 <= q/p <= 1, else
/// any value on the same side (-1 below, 65537 above). No 64-bit division: its runtime is a kilobyte of the app.
fn ratio(q: i64, p: i64) -> i64 {
    if q != 0 && (q < 0) != (p < 0) {
        return -1;
    }
    let (aq, ap) = (q.abs(), p.abs());
    if aq >= ap {
        return if aq == ap { 65536 } else { 65537 };
    }
    // 16 bits of aq / ap by long division (aq < ap): exactly q * 65536 / p
    let (mut r, mut t) = (aq, 0);
    for _ in 0..16 {
        r <<= 1;
        t <<= 1;
        if r >= ap {
            r -= ap;
            t |= 1;
        }
    }
    t
}

fn on_panel(p: (i32, i32), m: i32) -> bool {
    let (w, h) = area();
    (-m..w + m).contains(&p.0) && (-m..h + m).contains(&p.1)
}

// --- areas: one scanline fill per ring

/// Points an area may have (the phone simplifies them to fit).
pub const MAX_RING: usize = 512;

/// An area's points while it is filled: the first part of the labels' boxes (`fill` runs before any label is placed,
/// and never while one is).
fn ring() -> &'static mut [(i16, i16); MAX_RING] {
    const _: () = assert!(MAX_RING * 4 <= MAX_BOXES * 8);
    unsafe { &mut *(crate::ram::ram().draw.boxes.as_mut_ptr() as *mut [(i16, i16); MAX_RING]) }
}

fn fill(s: &mut Dyn, pts: &[(i16, i16)], c: u16) {
    let (aw, ah) = area();
    let (mut y0, mut y1) = (i32::MAX, i32::MIN);
    for p in pts {
        y0 = y0.min(i32::from(p.1));
        y1 = y1.max(i32::from(p.1));
    }
    let mut xs = [0i32; 48];
    for y in y0.max(0)..=y1.min(ah - 1) {
        let mut n = 0;
        let mut j = pts.len() - 1;
        for i in 0..pts.len() {
            let (a, b) = (pts[j], pts[i]);
            let (ay, by) = (i32::from(a.1), i32::from(b.1));
            if (ay <= y) != (by <= y) && n < xs.len() {
                let (ax, bx) = (i32::from(a.0), i32::from(b.0));
                xs[n] = ax + (bx - ax) * (y - ay) / (by - ay);
                n += 1;
            }
            j = i;
        }
        // insertion sort: a few crossings a row (core's sort costs 2 KB of image)
        for i in 1..n {
            let mut j = i;
            while j > 0 && xs[j - 1] > xs[j] {
                xs.swap(j - 1, j);
                j -= 1;
            }
        }
        for pair in xs[..n].chunks_exact(2) {
            let (x0, x1) = (pair[0].max(0), pair[1].min(aw));
            if x1 > x0 {
                Surface::rect(s, x0, y, x1 - x0, 1, c);
            }
        }
    }
}

// --- text along a street: the label in a 1-bit buffer, read back turned

const TW: usize = 384;
const TH: usize = 24;

fn bits() -> &'static mut [u8; TW / 8 * TH] {
    &mut crate::ram::ram().draw.bits
}

struct Bits;
impl Surface for Bits {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, _c: u16) {
        let b = bits();
        for yy in y.max(0)..(y + h).min(TH as i32) {
            for xx in x.max(0)..(x + w).min(TW as i32) {
                b[yy as usize * TW / 8 + xx as usize / 8] |= 0x80 >> (xx % 8);
            }
        }
    }
    fn text(&mut self, _: i32, _: i32, _: &str, _: u16) {}
}

fn bit(u: i32, v: i32) -> bool {
    (0..TW as i32).contains(&u)
        && (0..TH as i32).contains(&v)
        && bits()[v as usize * TW / 8 + u as usize / 8] & (0x80 >> (u % 8)) != 0
}

/// Street names are drawn at 2/3 of the font's size (a map's small type): each panel pixel reads 1.5 font pixels.
const SHRINK: (i32, i32) = (3, 2);

/// A street name's width on the panel.
fn small_width(t: &str) -> i32 {
    font::width(t).min(TW as i32) * SHRINK.1 / SHRINK.0
}

/// `t` small, centred on (cx, cy), its baseline along `a` (turns, y down), never upside down.
fn text_along(s: &mut Dyn, cx: i32, cy: i32, t: &str, a: u16, c: u16) {
    let (aw, ah) = area();
    let a = if (16384..49152).contains(&a) {
        a.wrapping_add(32768)
    } else {
        a
    };
    *bits() = [0; TW / 8 * TH];
    let w = font::draw(&mut Bits, 0, 2, t, 0).min(TW as i32);
    let (co, si) = (cos(a), sin(a));
    // half sizes on the panel
    let (hw, hh) = (
        w * SHRINK.1 / SHRINK.0 / 2,
        TH as i32 * SHRINK.1 / SHRINK.0 / 2,
    );
    let ex = (hw * co.abs() + hh * si.abs()) >> 14;
    let ey = (hw * si.abs() + hh * co.abs()) >> 14;
    for y in (cy - ey - 1).max(0)..=(cy + ey + 1).min(ah - 1) {
        let mut run: Option<i32> = None;
        for x in (cx - ex - 1).max(0)..=(cx + ex + 2).min(aw) {
            let (dx, dy) = (x - cx, y - cy);
            // panel → font pixels: turned back, then grown 1.5×; a pixel is ink if any font pixel under it is
            let u = (((dx * co + dy * si) >> 14) + hw) * SHRINK.0 / SHRINK.1;
            let v = (((-dx * si + dy * co) >> 14) + hh) * SHRINK.0 / SHRINK.1;
            let ink = bit(u, v) || bit(u + 1, v) || bit(u, v + 1) || bit(u + 1, v + 1);
            match (ink && x <= cx + ex + 1, run) {
                (true, None) => run = Some(x),
                (false, Some(x0)) => {
                    Surface::rect(s, x0, y, x - x0, 1, c);
                    run = None;
                }
                _ => {}
            }
        }
        if let Some(x0) = run {
            Surface::rect(s, x0, y, (cx + ex + 2).min(aw) - x0, 1, c);
        }
    }
}

// --- the area we are in, along the rim right of the watch's clock (Home): a bus ride's "where am I"

/// The area's name round `at` (frame metres): the nearest suburb, neighbourhood, village or town of the scene, within
/// 4 km.
pub fn area_name(sc: &Scene, at: (i32, i32)) -> Option<&str> {
    let mut best: Option<(i64, &str)> = None;
    for r in sc.recs() {
        if let Rec::Label {
            class: scene::PLACE,
            x,
            y,
            text,
            ..
        } = r
        {
            let (dx, dy) = (i64::from(x - at.0), i64::from(y - at.1));
            let d = dx * dx + dy * dy;
            if d < 4000 * 4000 && !text.is_empty() && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, text));
            }
        }
    }
    best.map(|(_, t)| t)
}

/// The panel's centre and the radius of the rim text's middle.
const RIM: (i32, i32, i32) = (233, 233, 215);
/// Where the rim text starts, turns (y down, 0 at 3 o'clock): ~12° past 12 o'clock, clear of the clock.
const RIM_FROM: u16 = 49152 + 2200;
/// The rim text's longest run, px (~45°).
const RIM_W: i32 = 168;

/// `t` small along the rim from RIM_FROM clockwise, each letter turned to the edge; cut with … past RIM_W.
pub fn rim_text(s: &mut impl Surface, t: &str, c: u16) {
    let mut d: &mut dyn Surface = s;
    let ell = "\u{2026}";
    let mut end = t.len();
    if small_width(t) > RIM_W {
        end = t
            .char_indices()
            .map(|(i, _)| i)
            .take_while(|&i| small_width(&t[..i]) + small_width(ell) <= RIM_W)
            .last()
            .unwrap_or(0);
    }
    let (cx, cy, r) = RIM;
    // a dark band under it, as the buttons have: readable over any street or name, ends rounded
    let total = small_width(&t[..end]) + if end < t.len() { small_width(ell) } else { 0 };
    let turns = |px: i32| (px * 65536 / (628 * r / 100)) as u32;
    let band = Rgb(0x10, 0x10, 0x10);
    let from = RIM_FROM.wrapping_sub(turns(6) as u16);
    arc(&mut d, cx, cy, r - 13, r + 13, from, turns(total + 12), band, None, BG);
    for e in [from, from.wrapping_add(turns(total + 12) as u16)] {
        disc(&mut d, cx + ((r * cos(e)) >> 14), cy + ((r * sin(e)) >> 14), 13, band, BG);
    }
    let mut at = 0;
    for part in [&t[..end], if end < t.len() { ell } else { "" }] {
        for (i, ch) in part.char_indices() {
            let g = &part[i..i + ch.len_utf8()];
            let w = small_width(g);
            // the letter's middle on the rim, its baseline along the tangent
            let a = RIM_FROM.wrapping_add(((at + w / 2) * 65536 / (628 * r / 100)) as u16);
            let (x, y) = (cx + (r * cos(a) >> 14), cy + (r * sin(a) >> 14));
            let tan = a.wrapping_add(16384);
            text_along(&mut d, x, y, g, tan, c);
            at += w;
        }
    }
}

// --- labels placed as the map is, not as the panel is: each where its place on the map puts it, the same frame
// after frame. Every label of a square of the map fixed to the map (GRID cells of CELL px round ANCHOR, which moves
// only in steps of SNAP px) is placed, on or off the panel, in the same order: wherever a drag leaves the view, the
// same labels win the same spots, nothing pops in or out. One under a button keeps its spot unseen.

/// Label boxes a frame holds (in the memory the area fill's points use between labels: 4.5 KB in all).
const MAX_BOXES: usize = 576;
/// The square's half side round its middle (px): every label in it is placed, on the panel or not (the canvas
/// reaches ~362 px from the view's middle, the middle is at most SNAP / √2 from the square's).
const HALF: i32 = 768;
/// The square's middle moves in steps this big (px): within one step the labels are placed the same.
const SNAP: i32 = 256;
/// Streets named this frame: a name again only this far (panel px, across) from where it already is, and along a
/// street about every REPEAT.
const MAX_PLACED: usize = 64;
const APART: i32 = 150;
const REPEAT: i32 = 200;

type Box4 = (i32, i32, i32, i32);

/// The drawing's buffers, kept in the icon's memory (ram.rs).
#[repr(C)]
pub struct Buffers {
    bits: [u8; TW / 8 * TH],
    /// the labels' boxes this frame, as drawn less the square's middle (and an area's points while it fills)
    boxes: [(i16, i16, i16, i16); MAX_BOXES],
    placed: [(u16, i16, i16); MAX_PLACED],
    pins: [((i16, i16), (i32, i32)); MAX_PINS],
}

/// Boxes taken and streets named this frame.
static mut N_BOXES: usize = 0;
static mut N_PLACED: usize = 0;
/// This frame's square: its view (a frame point → px from the square's middle) and where that middle is drawn.
static mut SQUARE: Option<(View, (i32, i32))> = None;

fn hit(a: Box4, b: Box4) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

/// The square for view `v` (once a frame): its middle a frame point on a SNAP grid of the map.
#[inline(never)]
fn square(v: &View) -> (View, (i32, i32)) {
    unsafe {
        if let Some(q) = SQUARE {
            return q;
        }
        let step = (SNAP * 256 / v.k.max(1)).max(1);
        let snap = |a: i32| a.div_euclid(step) * step + step / 2;
        let mid = (snap(v.at.0), snap(v.at.1));
        let q = (View { at: mid, screen: (0, 0), ..*v }, v.px(mid));
        SQUARE = Some(q);
        q
    }
}

/// Where a label's point is drawn: from the square's view, so its spot (and its cells) are the same whatever the
/// panel's view is.
#[inline(never)]
fn lpx(v: &View, p: (i32, i32)) -> (i32, i32) {
    let (sq, d) = square(v);
    let a = sq.px(p);
    (a.0 + d.0, a.1 + d.1)
}

/// In the square (a point drawn at `p`): placed, on the panel or not.
#[inline(never)]
fn near_panel(p: (i32, i32)) -> bool {
    let d = unsafe { SQUARE.map_or((0, 0), |q| q.1) };
    (p.0 - d.0).abs() < HALF && (p.1 - d.1).abs() < HALF
}

/// Takes all of `bs` (as drawn) if none overlaps a box taken before (they may overlap each other). Kept less the
/// square's middle: the same numbers whatever the view.
fn take(bs: &[Box4]) -> bool {
    let d = unsafe { SQUARE.map_or((0, 0), |q| q.1) };
    let (b, n) = unsafe { (&mut crate::ram::ram().draw.boxes, &mut *core::ptr::addr_of_mut!(N_BOXES)) };
    let rel = |x: Box4| (x.0 - d.0, x.1 - d.1, x.2 - d.0, x.3 - d.1);
    let wide = |y: (i16, i16, i16, i16)| (i32::from(y.0), i32::from(y.1), i32::from(y.2), i32::from(y.3));
    // all of them in one box first: most taken boxes are nowhere near (a street name is up to 16 boxes)
    let all = bs.iter().fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |a, &x| (a.0.min(x.0), a.1.min(x.1), a.2.max(x.2), a.3.max(x.3)));
    if *n + bs.len() > MAX_BOXES
        || b[..*n].iter().any(|&y| hit(rel(all), wide(y)) && bs.iter().any(|&x| hit(rel(x), wide(y))))
    {
        return false;
    }
    for &x in bs {
        let r = rel(x);
        b[*n] = (r.0 as i16, r.1 as i16, r.2 as i16, r.3 as i16);
        *n += 1;
    }
    true
}

/// Seen: in what is drawn into and clear of the screen's buttons (on a canvas: where the panel lies in it).
fn seen(keep: &[Box4], bs: &[Box4]) -> bool {
    let ((aw, ah), (lx, ly)) = (area(), unsafe { LABELS });
    bs.iter().any(|&b| hit(b, (0, 0, aw, ah)))
        && !bs.iter().any(|&b| keep.iter().any(|&k| hit(b, (k.0 + lx, k.1 + ly, k.2 + lx, k.3 + ly))))
}

/// A new frame's labels: nothing placed yet (Offline Maps places its cells' labels together, `labels` each).
pub fn begin() {
    unsafe {
        N_BOXES = 0;
        N_PLACED = 0;
        SQUARE = None;
    }
}

fn hash(t: &str) -> u16 {
    t.bytes().fold(5381u16, |h, b| h.wrapping_mul(33) ^ u16::from(b))
}

/// What a zoom shows: the farther out, the fewer roads (all of a town's side streets at 5 m a pixel are a mesh
/// and more drawing than a frame has time for).
fn shows_line(class: u8, k: i32) -> bool {
    match class {
        scene::PATH | scene::RAIL => k >= 200,
        scene::MINOR => k >= 80,
        _ => true,
    }
}

/// The map's own places (cafés, shops …) shown: not while a search's pins are up, as Google Maps.
static mut POIS: bool = true;

pub fn show_places(on: bool) {
    unsafe { POIS = on }
}

pub fn places_shown() -> bool {
    unsafe { POIS }
}

/// Street names from this zoom in; main roads' (tertiary and up) at every zoom, so far out still says where.
const NAMES_K: i32 = 80;

fn shows_name(class: u8, k: i32) -> bool {
    class <= scene::TERTIARY || k >= NAMES_K
}

/// The pins drawn last: (panel point, frame point), for a tap on one.
const MAX_PINS: usize = 32;
static mut N_PINS: usize = 0;

fn pins() -> (&'static mut [((i16, i16), (i32, i32)); MAX_PINS], &'static mut usize) {
    unsafe {
        (
            &mut crate::ram::ram().draw.pins,
            &mut *core::ptr::addr_of_mut!(N_PINS),
        )
    }
}

/// The pins the last draw put up: (point where drawn: panel, or canvas less [`set_origin`]'s, frame point).
pub fn drawn_pins() -> &'static [((i16, i16), (i32, i32))] {
    let (p, n) = pins();
    &p[..*n]
}

/// The pin drawn nearest a tap at (x, y), if one is near: its frame point and name.
pub fn pin_at(sc: &'static Scene, x: i32, y: i32) -> Option<((i32, i32), &'static str)> {
    let (ps, n) = pins();
    // a canvas's pins: the tap where it lies in the canvas
    let (x, y) = unsafe { (x + ORIGIN.0, y + ORIGIN.1) };
    let mut near: Option<(i32, (i32, i32))> = None;
    for &((px, py), at) in &ps[..*n] {
        // the head is 13 px over the point
        let d = (x - i32::from(px)).pow(2) + (y - i32::from(py) + 13).pow(2);
        if d < 34 * 34 && near.is_none_or(|(b, _)| d < b) {
            near = Some((d, at));
        }
    }
    let (_, at) = near?;
    for r in sc.recs() {
        if let Rec::Label { x, y, text, .. } = r {
            if (x, y) == at {
                return Some((at, text));
            }
        }
    }
    Some((at, ""))
}

/// A small red pin, its point at (x, y).
pub fn pin(s: &mut impl Surface, x: i32, y: i32) {
    pin_in(s, x, y, RED);
}

/// A pin in `c`, its point at (x, y).
pub fn pin_in(s: &mut impl Surface, x: i32, y: i32, c: Rgb) {
    let mut d: &mut dyn Surface = s;
    pin_dyn(&mut d, x, y, c)
}

fn pin_dyn(s: &mut Dyn, x: i32, y: i32, c: Rgb) {
    disc(s, x, y - 13, 8, c, BG);
    for k in 0..8 {
        Surface::rect(
            s,
            x - 5 + k * 5 / 8,
            y - 8 + k,
            10 - k * 10 / 8,
            1,
            c.rgb565(),
        );
    }
    disc(s, x, y - 13, 3, Rgb(0xFF, 0xFF, 0xFF), c);
}

/// Draws over what is there instead of filling the panel first (Offline Maps draws a few cells into one picture).
static mut OVER: bool = false;

#[allow(dead_code)]
pub fn draw_over(on: bool) {
    unsafe { OVER = on };
}

/// The map: fills the panel with it. `route`: frame points drawn on top of the streets.
/// `keep`: panel boxes the screen's buttons take (no names under them).
pub fn draw(
    s: &mut impl Surface,
    sc: &Scene,
    v: &View,
    route: &[(i16, i16)],
    keep: &[(i32, i32, i32, i32)],
) {
    let mut d: &mut dyn Surface = s;
    draw_dyn(&mut d, sc, v, route, keep)
}

/// One copy of the drawing whatever it draws into (the panel through the loader, a canvas).
type Dyn<'a> = &'a mut dyn Surface;

fn draw_dyn(s: &mut Dyn, sc: &Scene, v: &View, route: &[(i16, i16)], keep: &[(i32, i32, i32, i32)]) {
    let (aw, ah) = area();
    if !unsafe { OVER } {
        Surface::rect(s, 0, 0, aw, ah, BG.rgb565());
    }
    // areas
    for r in sc.recs() {
        if let Rec::Area { class, pts } = r {
            let ring = ring();
            let mut n = 0;
            let (mut lo, mut hi) = ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN));
            for p in pts {
                if n < MAX_RING {
                    let q = v.px(p);
                    lo = (lo.0.min(q.0), lo.1.min(q.1));
                    hi = (hi.0.max(q.0), hi.1.max(q.1));
                    ring[n] = (q.0.clamp(-2000, 2000) as i16, q.1.clamp(-2000, 2000) as i16);
                    n += 1;
                }
            }
            if n >= 3 && hi.0 >= 0 && lo.0 < aw && hi.1 >= 0 && lo.1 < ah {
                fill(
                    s,
                    &ring[..n],
                    if class == scene::WATER { WATER } else { PARK }.rgb565(),
                );
            }
        }
    }
    // roads, minor first
    for class in ORDER {
        if !shows_line(class, v.k) {
            continue;
        }
        let (c, w1) = LINES[usize::from(class)];
        let w = (w1 * v.k / 256).clamp(if class <= scene::MINOR { 2 } else { 1 }, w1 + 2);
        for r in sc.recs() {
            let Rec::Line {
                class: lc,
                name,
                pts,
            } = r
            else {
                continue;
            };
            if lc != class {
                continue;
            }
            let mut prev: Option<(i32, i32)> = None;
            for p in pts {
                let q = v.px(p);
                if let Some(o) = prev {
                    if let Some((a, b)) = clip(o, q, w + 2) {
                        line(s, a.0, a.1, b.0, b.1, w, c, BG);
                        if w >= 7 && on_panel(q, 0) {
                            disc(s, q.0, q.1, w / 2 - 1, c, c);
                        }
                    }
                }
                prev = Some(q);
            }
            let _ = name;
        }
    }
    // the route over the streets
    if route.len() >= 2 {
        let w = (14 * v.k / 256).clamp(5, 12);
        for pass in 0..2 {
            let (c, ww) = if pass == 0 {
                (ROUTE_CASE, w + 3)
            } else {
                (ROUTE, w)
            };
            let mut prev: Option<(i32, i32)> = None;
            for &p in route {
                let q = v.px((i32::from(p.0), i32::from(p.1)));
                if let Some(o) = prev {
                    if let Some((a, b)) = clip(o, q, ww + 2) {
                        line(s, a.0, a.1, b.0, b.1, ww, c, BG);
                        if on_panel(q, 0) {
                            disc(s, q.0, q.1, ww / 2 - 1, c, c);
                        }
                    }
                }
                prev = Some(q);
            }
        }
    }
    if !unsafe { OVER } {
        begin();
        labels_dyn(s, sc, v, keep, PLACES | STREETS);
    }
}

/// A street's name along the straight run s0 → e (frame metres): about every REPEAT along it, each in the middle of
/// its share (or slid along it to a clear spot), all fixed on the map.
fn street_name(s: &mut Dyn, v: &View, keep: &[Box4], t: &str, s0: (i32, i32), e: (i32, i32)) {
    let (dx, dy) = (e.0 - s0.0, e.1 - s0.1);
    let (ax, ay) = (dx.abs(), dy.abs());
    // metres (within 7%), then panel px
    let m = (ax.max(ay) + ax.min(ay) * 3 / 8).max(1);
    let len = m * v.k / 256;
    let w = small_width(t);
    if len < w + 12 {
        return;
    }
    let n = ((len - w) / REPEAT + 1).min(len / (w + 12));
    let h = hash(t);
    for i in 0..n {
        let c = (s0.0 + dx * (2 * i + 1) / (2 * n), s0.1 + dy * (2 * i + 1) / (2 * n));
        let p = lpx(v, c);
        let (placed, np) = unsafe { (&mut crate::ram::ram().draw.placed, &mut *core::ptr::addr_of_mut!(N_PLACED)) };
        if !near_panel(p)
            || placed[..*np]
                .iter()
                .any(|&(ph, x, y)| ph == h && (i32::from(x) - p.0).abs() + (i32::from(y) - p.1).abs() < APART)
        {
            continue;
        }
        // the run's way on the panel
        let q = lpx(v, (c.0 + dx * 1024 / m, c.1 + dy * 1024 / m));
        let ang = angle(q.0 - p.0, q.1 - p.1);
        let (co, si) = (cos(ang), sin(ang));
        let slack = (len / n - w) / 2 - 4;
        for off in [0, slack / 2, -slack / 2, slack, -slack] {
            let mx = p.0 + (off * co >> 14);
            let my = p.1 + (off * si >> 14);
            // the text as a row of small squares along its line
            let k = (w / 16 + 1).min(16) as usize;
            let mut bs = [(0, 0, 0, 0); 16];
            for (j, bx) in bs[..k].iter_mut().enumerate() {
                let d = -w / 2 + (j as i32 * w) / (k as i32 - 1).max(1);
                let (x, y) = (mx + (d * co >> 14), my + (d * si >> 14));
                *bx = (x - 9, y - 9, x + 9, y + 9);
            }
            if take(&bs[..k]) {
                if seen(keep, &bs[..k]) {
                    text_along(s, mx, my, t, ang, STREET_TEXT);
                }
                if *np < MAX_PLACED {
                    placed[*np] = (h, p.0 as i16, p.1 as i16);
                    *np += 1;
                }
                break;
            }
        }
    }
}

/// The labels' phases: area and water names and places of interest, then street names. Offline Maps places the
/// first of every cell before the second of any (`labels` per cell and phase), so a street name of one cell never
/// takes the spot of a place in the next: which cells come first changes as the map moves, the places must not.
pub const PLACES: u8 = 1;
pub const STREETS: u8 = 2;

/// The map's labels over what `draw` drew, the `phases` asked: area and water names, places of interest, street
/// names along their streets. Offline Maps calls it for each cell after all are drawn (`begin` first); `draw` does for
/// the others, both phases at once.
#[allow(dead_code)]
pub fn labels(s: &mut impl Surface, sc: &Scene, v: &View, keep: &[Box4], phases: u8) {
    let mut d: &mut dyn Surface = s;
    labels_dyn(&mut d, sc, v, keep, phases)
}

fn labels_dyn(s: &mut Dyn, sc: &Scene, v: &View, keep: &[Box4], phases: u8) {
    if phases & PLACES != 0 {
        *pins().1 = 0;
        place_labels(s, sc, v, keep);
    }
    if phases & STREETS != 0 {
        street_labels(s, sc, v, keep);
    }
}

fn place_labels(s: &mut Dyn, sc: &Scene, v: &View, keep: &[Box4]) {
    // places (suburbs) when zoomed out, water names
    for r in sc.recs() {
        if let Rec::Label {
            class, x, y, text, ..
        } = r
        {
            if scene::poi_kind(class).is_some() || (class == scene::PLACE && v.k > 128) {
                continue;
            }
            let p = lpx(v, (x, y));
            let w = font::width(text);
            let b = [(p.0 - w / 2 - 4, p.1 - 4, p.0 + w / 2 + 4, p.1 + 26)];
            if near_panel(p) && take(&b) && seen(keep, &b) {
                let c = if class == scene::WATER_NAME {
                    WATER_TEXT
                } else {
                    PLACE_TEXT
                };
                font::draw(s, p.0 - w / 2, p.1, text, c);
            }
        }
    }
    // places of interest: a pin coloured by kind, the name to its right in that colour; the searched places first
    // and at any zoom, the others from close enough; before the street names (a name slides along its street to
    // clear a pin, a pin can't move)
    // Zoomed out, a place whose pin and name don't fit among the others keeps a dot in its colour (a second pass,
    // after every name that fits): zooming never takes a place off the map, only its name.
    let mut shown = 0;
    let mut named = [0u64; MAX_POIS / 64];
    for searched in [true, false] {
        if !searched && (v.k < 80 || !unsafe { POIS }) {
            break;
        }
        for dots in [false, true] {
            let mut i = 0;
            for r in sc.recs() {
                let Rec::Label {
                    class, x, y, text, ..
                } = r
                else {
                    continue;
                };
                let Some(kind) = scene::poi_kind(class) else {
                    continue;
                };
                if (usize::from(kind) == KINDS.len() - 1) != searched {
                    continue;
                }
                let (k, bit) = (i / 64 % named.len(), 1u64 << (i % 64));
                i += 1;
                let p = lpx(v, (x, y));
                if !near_panel(p) {
                    continue;
                }
                let c = KINDS[usize::from(kind).min(KINDS.len() - 1)];
                if !dots {
                    let w = font::width(text).min(150);
                    let b = [(p.0 - 12, p.1 - 27, p.0 + 15 + w, p.1 + 5)];
                    if !take(&b) {
                        continue;
                    }
                    named[k] |= bit;
                    if !seen(keep, &b) {
                        continue;
                    }
                    pin_dyn(s, p.0, p.1, c);
                    font::fitted(s, p.0 + 12, p.1 - 20, text, 150, c.rgb565());
                } else {
                    if named[k] & bit != 0 {
                        continue;
                    }
                    let b = [(p.0 - 7, p.1 - 7, p.0 + 7, p.1 + 7)];
                    if !take(&b) || !seen(keep, &b) {
                        continue;
                    }
                    dot_dyn(s, p.0, p.1, c);
                }
                if shown < MAX_PINS {
                    // a dot's tap finds it as a pin's (13 px under the head)
                    let py = if dots { p.1 + 13 } else { p.1 };
                    pins().0[shown] = ((p.0 as i16, py as i16), (x, y));
                    shown += 1;
                    *pins().1 = shown;
                }
            }
        }
        named = [0; MAX_POIS / 64];
    }
}

/// Places of interest a frame tells apart (named or a dot); past it the count wraps (a dot may be left out).
const MAX_POIS: usize = 512;

/// A place whose name didn't fit: a dot in its colour, white in the middle.
fn dot_dyn(s: &mut Dyn, x: i32, y: i32, c: Rgb) {
    disc(s, x, y, 6, c, BG);
    disc(s, x, y, 2, Rgb(0xFF, 0xFF, 0xFF), c);
}

fn street_labels(s: &mut Dyn, sc: &Scene, v: &View, keep: &[Box4]) {
    // street names along their streets (the name lines, as the zoom shows their street), main roads' first: each
    // straight run of a street (within ~16° of its first piece) carries its name
    for class in scene::MOTORWAY..=scene::PATH {
        if !shows_line(class, v.k) || !shows_name(class, v.k) {
            continue;
        }
        for r in sc.recs() {
            let Rec::Line { class: lc, name, pts } = r else {
                continue;
            };
            let Some(t) = sc.name(name).filter(|_| lc == class + scene::CARRIER) else {
                continue;
            };
            let mut prev: Option<(i32, i32)> = None;
            let mut run: Option<((i32, i32), (i32, i32), u16)> = None;
            for p in pts {
                if let Some(o) = prev.filter(|&o| o != p) {
                    let ang = angle(p.0 - o.0, p.1 - o.1);
                    run = match run {
                        Some((s0, _, a0)) if (ang.wrapping_sub(a0) as i16).unsigned_abs() < 3000 => {
                            Some((s0, p, a0))
                        }
                        _ => {
                            if let Some((s0, e, _)) = run {
                                street_name(s, v, keep, t, s0, e);
                            }
                            Some((o, p, ang))
                        }
                    };
                }
                prev = Some(p);
            }
            if let Some((s0, e, _)) = run {
                street_name(s, v, keep, t, s0, e);
            }
        }
    }
}

/// A point `d` metres along `pts` (frame metres), for a step of the route.
pub fn along(pts: &[(i16, i16)], d: i32) -> Option<(i32, i32)> {
    let mut left = d;
    for w in pts.windows(2) {
        let (a, b) = (
            (i32::from(w[0].0), i32::from(w[0].1)),
            (i32::from(w[1].0), i32::from(w[1].1)),
        );
        let len = isqrt((b.0 - a.0).pow(2) + (b.1 - a.1).pow(2));
        if left <= len && len > 0 {
            return Some((
                a.0 + (b.0 - a.0) * left / len,
                a.1 + (b.1 - a.1) * left / len,
            ));
        }
        left -= len;
    }
    pts.last().map(|p| (i32::from(p.0), i32::from(p.1)))
}

