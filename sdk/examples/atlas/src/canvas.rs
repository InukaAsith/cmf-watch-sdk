//! The map drawn once into a canvas bigger than the panel (the app's second memory block) and shown through the
//! loader's flipped frames (`Api::flip_frame`): a drag, or a move of the map by a few metres, only copies the panel's
//! window out of the canvas, rows of plain memory, instead of drawing the scene again through thousands of `rect`
//! calls. The canvas is drawn again when what it shows changes (zoom, heading, the scene, the route: the app's
//! [`Key`]) or when the window would leave it.
//!
//! Shared by Maps, Offline Maps and Navigation (`#[path]`); the drawing is render.rs's, into a [`Pane`].

use crate::render::{self, View};
use cmf_wp2_app::Api;
use cmf_wp2_ui::Surface;

const P: i32 = 466;
/// Canvas sides tried, biggest first: 724² × 2 B fits the loader's 1 MiB block.
const SIDES: [i32; 4] = [724, 680, 640, 600];

/// A `w` × `h` RGB565 buffer the renderer fills like the panel (clipped fills, no `text`: maps write with font.rs).
pub struct Pane<'a> {
    pub px: &'a mut [u16],
    pub w: i32,
    pub h: i32,
}

impl Surface for Pane<'_> {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(self.w), (y + h).min(self.h));
        if x0 >= x1 {
            return;
        }
        for row in y0..y1 {
            let at = (row * self.w) as usize;
            self.px[at + x0 as usize..at + x1 as usize].fill(c);
        }
    }

    fn text(&mut self, _: i32, _: i32, _: &str, _: u16) {}
}

/// What the canvas shows besides the place: drawn again when any of it changes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// px a metre × 256 (View::k)
    pub k: i32,
    pub heading: u16,
    /// the app's own: the scene (id, how much of it came), the route, the places shown …
    pub stamp: u32,
}

pub struct Canvas {
    px: &'static mut [u16],
    side: i32,
    /// what it holds and the view it was drawn with (its `screen` moved by the margin)
    drawn: Option<(Key, View)>,
    /// where the last window lay in it
    at: (i32, i32),
    /// the key asked last, and how many asks in a row brought a new one (turning, the crown spun)
    last: Option<Key>,
    changes: u8,
}

/// FNV-1a over a few numbers, for a [`Key::stamp`].
pub fn stamp(parts: &[u32]) -> u32 {
    parts.iter().fold(0x811C_9DC5u32, |h, &p| p.to_le_bytes().iter().fold(h, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193)))
}

impl Canvas {
    /// The biggest canvas the watch spares, if any (None: the app draws as before).
    pub fn new(api: &Api) -> Option<Canvas> {
        SIDES.iter().find_map(|&side| {
            let b = api.memory_in(1, (side * side * 2) as usize)?;
            let (_, px, _) = unsafe { b.align_to_mut::<u16>() };
            (px.len() >= (side * side) as usize).then(|| Canvas { px, side, drawn: None, at: (0, 0), last: None, changes: 0 })
        })
    }

    fn margin(&self) -> i32 {
        (self.side - P) / 2
    }

    /// Drawn again at the next [`show`](Canvas::show) (something on it changed that the key doesn't say).
    pub fn stale(&mut self) {
        self.drawn = None;
    }

    /// Where the panel's window lies in the canvas for `v`, if the canvas has it.
    fn window(&self, key: Key, v: &View) -> Option<(i32, i32)> {
        let (k, d) = self.drawn?;
        if k != key {
            return None;
        }
        // the view's middle, where the canvas has it, less where the panel has it
        let p = d.px(v.at);
        let (ox, oy) = (p.0 - v.screen.0, p.1 - v.screen.1);
        let room = self.side - P;
        ((0..=room).contains(&ox) && (0..=room).contains(&oy)).then_some((ox, oy))
    }

    /// The map for `v` into `frame` (a whole frame, `Api::flip_frame`): from the canvas, drawn again first with
    /// `draw` if it doesn't hold this view. `draw` gets the canvas as a [`Pane`] and the view to draw it with.
    pub fn show(&mut self, frame: &mut [u16], key: Key, v: &View, draw: impl FnOnce(&mut Pane, &View)) {
        self.changes = if self.last == Some(key) { 0 } else { self.changes.saturating_add(1) };
        self.last = Some(key);
        let (ox, oy) = match self.window(key, v) {
            Some(o) => o,
            // what it shows changes frame after frame (the heading while turning, the crown spun): the panel's part
            // only, the canvas once it holds still for a frame
            None if self.changes >= 2 => return self.direct(frame, v, draw),
            None => {
                let m = self.margin();
                let d = View { screen: (v.screen.0 + m, v.screen.1 + m), ..*v };
                render::set_area(self.side, self.side);
                let n = (self.side * self.side) as usize;
                draw(&mut Pane { px: &mut self.px[..n], w: self.side, h: self.side }, &d);
                render::set_area(P, P);
                self.drawn = Some((key, d));
                (m, m)
            }
        };
        render::set_origin(ox, oy);
        self.at = (ox, oy);
        self.blit(frame, ox, oy);
    }

    /// A drag ended: if the window lies off the canvas's middle, the next frame draws it again round the view,
    /// now while no finger is on the panel, so the next drag has room every way and never waits for a drawing.
    pub fn settle(&mut self) {
        let m = self.margin();
        // (the names were placed for the panel at the middle: a window moved off it shows fewer)
        if (self.at.0 - m).abs() > 24 || (self.at.1 - m).abs() > 24 {
            self.drawn = None;
        }
    }

    /// The map for `v` drawn straight into `frame`, panel-sized, not kept: while what it shows is still coming in (a
    /// scene's chunks, cells on their way), a canvas drawn for each piece would cost more than it saves.
    pub fn direct(&mut self, frame: &mut [u16], v: &View, draw: impl FnOnce(&mut Pane, &View)) {
        self.drawn = None;
        render::set_origin(0, 0);
        draw(&mut Pane { px: &mut frame[..(P * P) as usize], w: P, h: P }, v);
    }

    /// The map for `v` from what the canvas holds, whatever its key's stamp (an old scene while the next one comes
    /// in); false if it holds nothing at this zoom and heading round `v`.
    pub fn show_kept(&self, frame: &mut [u16], v: &View) -> bool {
        let Some((k, _)) = self.drawn else { return false };
        if k.k != v.k || k.heading != v.heading {
            return false;
        }
        let Some((ox, oy)) = self.window(k, v) else { return false };
        render::set_origin(ox, oy);
        self.blit(frame, ox, oy);
        true
    }

    /// The window at (ox, oy) to the panel, whole rows (the corners too: a frame is all new pixels).
    fn blit(&self, frame: &mut [u16], ox: i32, oy: i32) {
        for y in 0..P {
            let src = ((oy + y) * self.side + ox) as usize;
            let dst = (y * P) as usize;
            frame[dst..dst + P as usize].copy_from_slice(&self.px[src..src + P as usize]);
        }
    }
}
