//! Maps' scenes kept in RAM (the loader's MEM block, after the scene's own buffer): every scene that came in this
//! frame of the phone's, and the ones round it fetched ahead while the map is still, so the map within about 5 km
//! comes back at once; only a move past them asks the phone again. Scenes are in the phone's frame: a new frame
//! (round us again, a search's area, a route) clears them all. Nothing outlives the app.
//!
//! Fetching ahead: `H id 0 x:i16 y:i16 0 1` (9 bytes), a close scene round (x, y) the phone builds and sends on its
//! own without moving its search focus, and drops when the watch asks for anything else. An older phone ignores the
//! 9 bytes: after `FETCH_MS` with nothing the watch stops asking ahead for this frame.

use crate::scene::{Scene, CAP, CHUNK};

const MAX: usize = 40;
const SEQS: usize = CAP.div_ceil(CHUNK);
/// Close scenes this far from the one in view (centre to centre, m) go first when room is needed, and are fetched
/// ahead up to it.
pub const REACH: i32 = 5000;
/// A fetch that has not come by then is dropped.
const FETCH_MS: u32 = 12_000;

#[derive(Clone, Copy, Default)]
struct Kept {
    c: (i32, i32),
    r: i32,
    off: usize,
    len: usize,
}

/// A scene coming for the keep (not the one in view).
struct Fetch {
    id: u8,
    asked: u32,
    total: usize,
    c: (i32, i32),
    r: i32,
    got: [u8; SEQS.div_ceil(8)],
    n_got: usize,
    begun: bool,
}

pub struct Keep {
    mem: &'static mut [u8],
    ents: [Kept; MAX],
    n: usize,
    used: usize,
    fetch: Option<Fetch>,
    /// fetches that came to nothing in this frame (an older phone, no map there): none after 2
    failed: u8,
}

/// How near a view's centre must be to a kept scene's to show it: 2/3 of its half side (fetched ahead at twice that
/// apart, so every point near the one in view is that near one of them).
fn accept(r: i32) -> i32 {
    r * 2 / 3
}

fn i16_at(m: &[u8], i: usize) -> i32 {
    i32::from(i16::from_le_bytes([m[i], m[i + 1]]))
}

impl Keep {
    pub fn new(mem: &'static mut [u8]) -> Option<Keep> {
        (mem.len() >= 2 * CAP).then(|| Keep { mem, ents: [Kept::default(); MAX], n: 0, used: 0, fetch: None, failed: 0 })
    }

    /// A new frame: nothing kept is in it.
    pub fn clear(&mut self) {
        (self.n, self.used, self.fetch, self.failed) = (0, 0, None, 0);
    }

    /// The kept scene of `kind` (0 close, 1 wide, 2 far: `kind_of` its half side) for a view round `p` of half side
    /// `half`: `p` within `ACCEPT` of its centre, or the whole view in it; the nearest centre first. (Zoomed far out
    /// a close scene's edge may show, as with one asked for there: kept ones are fetched `step` apart.)
    pub fn find(&self, p: (i32, i32), half: i32, kind: u8, kind_of: impl Fn(i32) -> u8) -> Option<usize> {
        (0..self.n)
            .filter(|&i| kind_of(self.ents[i].r) == kind)
            .map(|i| (i, self.ents[i], (p.0 - self.ents[i].c.0).abs().max((p.1 - self.ents[i].c.1).abs())))
            .filter(|&(_, e, d)| d <= (e.r - half).max(accept(e.r)))
            .min_by_key(|&(_, _, d)| d)
            .map(|(i, _, _)| i)
    }

    /// Kept scene `i` into the one in view (where we are stays as it was).
    pub fn show(&self, i: usize, sc: &mut Scene) {
        let e = self.ents[i];
        let b = &self.mem[e.off..e.off + e.len];
        sc.load(|buf| {
            buf[..b.len()].copy_from_slice(b);
            b.len()
        });
        (sc.centre, sc.r) = (e.c, e.r);
    }

    /// Room for `len` more bytes (and an entry): first the close scenes past REACH of `c`, then (`evict`) the
    /// farthest.
    fn room(&mut self, c: (i32, i32), len: usize, evict: bool, kind_of: &impl Fn(i32) -> u8) {
        let far = |e: &Kept| kind_of(e.r) == 0 && (e.c.0 - c.0).abs().max((e.c.1 - c.1).abs()) > REACH + e.r;
        let mut keep = [true; MAX];
        for i in 0..self.n {
            keep[i] = !far(&self.ents[i]);
        }
        while evict {
            let left: usize = (0..self.n).filter(|&i| keep[i]).map(|i| self.ents[i].len).sum();
            let n = (0..self.n).filter(|&i| keep[i]).count();
            // (the fetch's bytes come in after the kept ones: CAP spare at the end)
            if left + len + CAP <= self.mem.len() && n < MAX {
                break;
            }
            let Some(worst) = (0..self.n).filter(|&i| keep[i]).max_by_key(|&i| {
                let e = self.ents[i];
                (e.c.0 - c.0).abs().max((e.c.1 - c.1).abs())
            }) else {
                break;
            };
            keep[worst] = false;
        }
        // compact, in order (each moves down or stays)
        let (mut n, mut used) = (0, 0);
        for i in 0..self.n {
            if keep[i] {
                let e = self.ents[i];
                self.mem.copy_within(e.off..e.off + e.len, used);
                self.ents[n] = Kept { off: used, ..e };
                (n, used) = (n + 1, used + e.len);
            }
        }
        (self.n, self.used) = (n, used);
        // a fetch under way lost its place: it starts again
        self.fetch = None;
    }

    /// The scene in view came whole: kept (once).
    pub fn store(&mut self, sc: &Scene, kind_of: impl Fn(i32) -> u8) {
        let b = sc.bytes();
        if b.is_empty() || b.len() != sc.total || self.ents[..self.n].iter().any(|e| e.c == sc.centre && e.r == sc.r) {
            return;
        }
        self.room(sc.centre, b.len(), true, &kind_of);
        if self.n == MAX || self.used + b.len() > self.mem.len() {
            return;
        }
        self.mem[self.used..self.used + b.len()].copy_from_slice(b);
        self.ents[self.n] = Kept { c: sc.centre, r: sc.r, off: self.used, len: b.len() };
        self.n += 1;
        self.used += b.len();
    }

    /// While the map is still: the nearest point within REACH of the close scene in view that no kept close scene
    /// covers → (id, the 9-byte ask) to send, the fetch noted. None: all near is kept, a fetch is under way, or the
    /// phone doesn't fetch ahead.
    pub fn next_fetch(&mut self, view: &Scene, id: u8, now: u32, kind_of: impl Fn(i32) -> u8) -> Option<[u8; 9]> {
        if let Some(f) = &self.fetch {
            if now.wrapping_sub(f.asked) < FETCH_MS {
                return None;
            }
            self.fetch = None;
            self.failed += 1;
        }
        if self.failed >= 2 || !view.done || kind_of(view.r) != 0 || view.r <= 0 {
            return None;
        }
        // the ones past REACH go; full (no room for one more without dropping a near one): no more fetching
        self.room(view.centre, 0, false, &kind_of);
        if self.n == MAX || self.used + CAP > self.mem.len() {
            return None;
        }
        // points twice `accept` apart, ring by ring round the one in view
        let step = 2 * accept(view.r);
        let rings = REACH / step.max(1);
        let covered = |p: (i32, i32)| {
            self.ents[..self.n].iter().any(|e| kind_of(e.r) == 0 && (p.0 - e.c.0).abs().max((p.1 - e.c.1).abs()) <= accept(e.r) / 2)
                || (p.0 - view.centre.0).abs().max((p.1 - view.centre.1).abs()) <= accept(view.r) / 2
        };
        for ring in 1..=rings {
            for i in 0..8 * ring {
                let s = 2 * ring;
                let (dx, dy) = match i / s {
                    0 => (-ring + i, -ring),
                    1 => (ring, -ring + i % s),
                    2 => (ring - i % s, ring),
                    _ => (-ring, ring - i % s),
                };
                let p = (view.centre.0 + dx * step, view.centre.1 + dy * step);
                if p.0.abs() > 32000 || p.1.abs() > 32000 || covered(p) {
                    continue;
                }
                self.fetch = Some(Fetch { id, asked: now, total: 0, c: p, r: 0, got: [0; SEQS.div_ceil(8)], n_got: 0, begun: false });
                let (x, y) = ((p.0 as i16).to_le_bytes(), (p.1 as i16).to_le_bytes());
                return Some([b'H', id, 0, x[0], x[1], y[0], y[1], 0, 1]);
            }
        }
        None
    }

    /// A fetch's `S`/`d` (true: it was one): its bytes go after the kept ones; whole, it is kept.
    pub fn message(&mut self, m: &[u8]) -> bool {
        let Some(f) = self.fetch.as_mut() else { return false };
        if m.len() < 4 || m[1] != f.id {
            return false;
        }
        match m[0] {
            b'S' if m.len() == 14 => {
                f.total = usize::from(u16::from_le_bytes([m[2], m[3]])).min(CAP);
                (f.c, f.r) = ((i16_at(m, 8), i16_at(m, 10)), i32::from(u16::from_le_bytes([m[12], m[13]])));
                (f.got, f.n_got, f.begun) = ([0; SEQS.div_ceil(8)], 0, true);
            }
            b'd' if f.begun => {
                let seq = usize::from(u16::from_le_bytes([m[2], m[3]]));
                let at = seq * CHUNK;
                if seq >= SEQS || at >= f.total || f.got[seq / 8] & (1 << (seq % 8)) != 0 {
                    return true;
                }
                let n = (m.len() - 4).min(f.total - at);
                let base = self.used;
                if base + f.total > self.mem.len() {
                    return true;
                }
                self.mem[base + at..base + at + n].copy_from_slice(&m[4..4 + n]);
                f.got[seq / 8] |= 1 << (seq % 8);
                f.n_got += n;
            }
            _ => return false,
        }
        let f = self.fetch.as_ref().unwrap();
        if f.begun && f.n_got >= f.total {
            let (c, r, len) = (f.c, f.r, f.total);
            self.fetch = None;
            if len == 0 {
                return true;
            }
            // whole: kept where it came, if there is room for it as an entry (else it goes)
            if self.n < MAX && !self.ents[..self.n].iter().any(|e| e.c == c && e.r == r) {
                self.ents[self.n] = Kept { c, r, off: self.used, len };
                self.n += 1;
                self.used += len;
            }
        }
        true
    }

    /// The fetch's id, if one is coming (the view's own asks use other ids).
    pub fn fetching(&self) -> Option<u8> {
        self.fetch.as_ref().map(|f| f.id)
    }

    /// The watch asked the phone for something of its own: the phone drops the fetch.
    pub fn drop_fetch(&mut self) {
        self.fetch = None;
    }
}
