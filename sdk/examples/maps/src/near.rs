//! The map round you kept in RAM (`Api::memory`): the cells of every level within `reach` of a centre, read from
//! NAND once, nearest ring first and a few at a time between frames, so panning and zooming draw from RAM. A view
//! that needs a cell past them moves the centre there: cells still within reach stay, the rest go, and the map shows
//! "Loading map…" till the ones in view are in. Without the block (an older loader, no RAM to spare) the map reads
//! its cells as before.
//!
//! The block: `MAX` entries of 16 bytes, then the cells' bytes one after another in the entries' order.

use crate::pack::{cell_name, Pack};

const MAX: usize = 192;
const ENT: usize = 16;
const TABLE: usize = MAX * ENT;
/// The most a cell takes (CMFX VectorPack.cellMax, under the scene buffer).
const CELL_MAX: usize = crate::SCENE_CAP;
/// Metres kept round the centre at least, every level.
const REACH: i32 = 5000;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Ent {
    li: u8,
    col: i16,
    row: i16,
    off: u32,
    /// 0: no file (nothing there)
    len: u32,
}
const _: () = assert!(core::mem::size_of::<Ent>() == ENT);

pub struct Near {
    mem: &'static mut [u8],
    n: usize,
    used: usize,
    /// per level: the centre cell and the rings kept round it
    at: [(i32, i32); crate::pack::MAX_LEVELS],
    rings: [i32; crate::pack::MAX_LEVELS],
    /// loading: the ring, the place on it, the level (index into `order`); None: all in (or full)
    next: Option<(i32, i32, usize)>,
    order: [usize; crate::pack::MAX_LEVELS],
    pub full: bool,
}

/// The ring's `i`-th cell round (0, 0): ring 0 is the centre, ring r its 8r cells.
fn ring_cell(r: i32, i: i32) -> (i32, i32) {
    if r == 0 {
        return (0, 0);
    }
    let s = 2 * r;
    match i / s {
        0 => (-r + i, -r),
        1 => (r, -r + i % s),
        2 => (r - i % s, r),
        _ => (-r, r - i % s),
    }
}

impl Near {
    pub fn new(mem: &'static mut [u8]) -> Option<Near> {
        (mem.len() > TABLE + CELL_MAX).then_some(Near {
            mem,
            n: 0,
            used: TABLE,
            at: [(i32::MIN, 0); crate::pack::MAX_LEVELS],
            rings: [0; crate::pack::MAX_LEVELS],
            next: None,
            order: [0, 1, 2, 3],
            full: false,
        })
    }

    fn ent(&self, i: usize) -> Ent {
        unsafe { core::ptr::read_unaligned(self.mem[i * ENT..].as_ptr() as *const Ent) }
    }

    fn put(&mut self, i: usize, e: Ent) {
        unsafe { core::ptr::write_unaligned(self.mem[i * ENT..(i + 1) * ENT].as_mut_ptr() as *mut Ent, e) }
    }

    fn find(&self, li: usize, col: i32, row: i32) -> Option<Ent> {
        (0..self.n).map(|i| self.ent(i)).find(|e| usize::from(e.li) == li && i32::from(e.col) == col && i32::from(e.row) == row)
    }

    /// Cell (li, col, row): Some(its bytes, empty when nothing is there) when kept; None when not (yet).
    pub fn cell(&self, li: usize, col: i32, row: i32) -> Option<&[u8]> {
        let e = self.find(li, col, row)?;
        Some(&self.mem[e.off as usize..(e.off + e.len) as usize])
    }

    /// Whether the cell is within what is kept or loading round the centre (else the centre must move).
    fn planned(&self, li: usize, col: i32, row: i32) -> bool {
        let (c, r) = self.at[li];
        c != i32::MIN && (col - c).abs().max((row - r).abs()) <= self.rings[li]
    }

    /// The view needs (li, col, row) and it isn't kept: true when it is coming (loading), after moving the centre to
    /// `p` (frame metres) if it lies past what is kept; false: read it from NAND (the block is full). `k` is the zoom
    /// (px a metre × 256).
    pub fn want(&mut self, pk: &Pack, li: usize, col: i32, row: i32, p: (i32, i32), k: i32, zooms: &[i32]) -> bool {
        if !self.planned(li, col, row) {
            self.recentre(pk, p, pk.level_for(k), zooms);
        }
        self.next.is_some()
    }

    /// A new centre: what is still within reach stays (moved down, in order), the rest goes; loading starts round it.
    pub fn recentre(&mut self, pk: &Pack, p: (i32, i32), cur: usize, zooms: &[i32]) {
        for li in 0..pk.n {
            let l = pk.levels[li];
            let side = l.side.max(1);
            self.at[li] = ((p.0 - l.x0).div_euclid(side), (p.1 - l.y0).div_euclid(side));
            // the farthest the level is seen (its widest zoom, navigating's reach), half again: kept at least
            let widest = zooms.iter().copied().filter(|&z| pk.level_for(z) == li).min().unwrap_or(l.min_k.max(1));
            let seen = 330 * 256 / widest.max(1) + 40;
            self.rings[li] = (REACH.max(seen * 3 / 2) + side - 1) / side;
        }
        let (mut n, mut used) = (0, TABLE);
        for i in 0..self.n {
            let e = self.ent(i);
            if self.planned(usize::from(e.li), e.col.into(), e.row.into()) {
                let len = e.len as usize;
                self.mem.copy_within(e.off as usize..e.off as usize + len, used);
                self.put(n, Ent { off: used as u32, ..e });
                (n, used) = (n + 1, used + len);
            }
        }
        (self.n, self.used, self.full) = (n, used, false);
        // the level in view first, then the nearer levels
        let mut order = [0usize; crate::pack::MAX_LEVELS];
        let mut m = 0;
        for d in 0..pk.n as i32 {
            for li in [cur as i32 - d, cur as i32 + d] {
                if (0..pk.n as i32).contains(&li) && !order[..m].contains(&(li as usize)) {
                    order[m] = li as usize;
                    m += 1;
                }
            }
        }
        self.order = order;
        self.next = Some((0, 0, 0));
    }

    /// Loads cells for about `ms`: true when one came (the view may need drawing again).
    pub fn step(&mut self, api: &cmf_wp2_app::Api, pk: &Pack, ms: u32) -> bool {
        let t0 = api.now();
        let mut got = false;
        while let Some((ring, i, oi)) = self.next {
            if api.now().wrapping_sub(t0) >= ms {
                break;
            }
            // the next place: along the ring, then the next level on it, then the next ring
            let maxr = (0..pk.n).map(|li| self.rings[li]).max().unwrap_or(0);
            self.next = if i + 1 < (8 * ring).max(1) {
                Some((ring, i + 1, oi))
            } else if oi + 1 < pk.n {
                Some((ring, 0, oi + 1))
            } else if ring < maxr {
                Some((ring + 1, 0, 0))
            } else {
                None
            };
            let li = self.order[oi];
            let l = pk.levels[li];
            if ring > self.rings[li] {
                continue;
            }
            let d = ring_cell(ring, i);
            let (col, row) = (self.at[li].0 + d.0, self.at[li].1 + d.1);
            if col < 0 || row < 0 || col >= i32::from(l.cols) || row >= i32::from(l.rows) || self.find(li, col, row).is_some() {
                continue;
            }
            if self.n == MAX || self.mem.len() - self.used < CELL_MAX {
                // full: what is in stays; a view past it moves the centre
                (self.full, self.next) = (true, None);
                break;
            }
            let mut name = [0u8; 20];
            let k = cell_name(li, col, row, &mut name);
            let name = core::str::from_utf8(&name[..k]).unwrap_or("");
            let at = self.used;
            let len = api.file_read(name, 0, &mut self.mem[at..at + CELL_MAX]).max(0) as usize;
            self.put(self.n, Ent { li: li as u8, col: col as i16, row: row as i16, off: at as u32, len: len as u32 });
            self.n += 1;
            self.used += len;
            got = true;
        }
        got
    }

    pub fn loading(&self) -> bool {
        self.next.is_some()
    }

    /// The map changed (saved, deleted): nothing kept.
    pub fn clear(&mut self) {
        (self.n, self.used, self.next, self.full) = (0, TABLE, None, false);
        self.at = [(i32::MIN, 0); crate::pack::MAX_LEVELS];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rings_go_round() {
        extern crate std;
        let mut seen = std::collections::BTreeSet::new();
        for r in 0..4 {
            for i in 0..(8 * r).max(1) {
                let (x, y) = ring_cell(r, i);
                assert_eq!(x.abs().max(y.abs()), r);
                assert!(seen.insert((x, y)), "({x}, {y}) twice");
            }
        }
        assert_eq!(seen.len(), 49);
    }
}
