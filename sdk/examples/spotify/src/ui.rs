//! Spotify: now playing with the album art, a red progress ring on the rim, controls, and the crown for the
//! volume; Library (playlists → tracks), Search (QWERTY) and Devices (Spotify Connect) as lists. The phone does
//! every Web API call; the watch counts the progress itself, so nothing comes over the air while a song plays.

use cmf_wp2_ui::dictate::{Dictate, Out as DictOut};
use crate::model::{Change, Model, LIKED, MAX_ROWS, PREMIUM};
use crate::rle::{self, Decoder, HEADER};
use cmf_wp2_app::{Api, Event, BUTTON, CROWN, MESSAGE, MSG_MAX, PAUSE, RESUME, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP};
use cmf_wp2_ui::color::{rgb565, Rgb, BLACK};
use cmf_wp2_ui::dial::{Act, Dial, Key};
use cmf_wp2_ui::repeat::Repeat;
use cmf_wp2_ui::draw::{arc, disc, ring, rrect};
use cmf_wp2_ui::font::{self, centre, clip, fitted};
use cmf_wp2_ui::geom::chord;
use cmf_wp2_ui::haptic::{self, Motor};
use cmf_wp2_ui::motion::Fling;
use cmf_wp2_ui::{C, Surface};

cmf_wp2_app::entry!(main);
cmf_wp2_app::app_icon!();

static mut MODEL: Model = Model::new();

fn model() -> &'static mut Model {
    // one app thread
    unsafe { &mut *core::ptr::addr_of_mut!(MODEL) }
}

/// A finger moved this far (px) is a drag, not a tap.
const DRAG: i32 = 14;
const WHITE: Rgb = Rgb(0xFF, 0xFF, 0xFF);
/// Spotify's green, black on it, a dark green for rings and the track
const RED: Rgb = Rgb(0x1E, 0xD7, 0x60);
const INK: u16 = 0;
const TINT: Rgb = Rgb(0x0A, 0x47, 0x20);
/// the rows' covers: a colour each, from the title
const COVERS: [Rgb; 6] = [
    RED,
    Rgb(0x7C, 0x4D, 0xFF),
    Rgb(0xFF, 0x8A, 0x3D),
    Rgb(0x2E, 0xA8, 0xFF),
    Rgb(0xE9, 0x4C, 0xA0),
    Rgb(0xF5, 0xC5, 0x18),
];
const CARD: Rgb = Rgb(0x17, 0x17, 0x17);
const KEYC: Rgb = Rgb(0x26, 0x26, 0x26);
const TRACK: Rgb = Rgb(0x06, 0x2B, 0x13);
const W: u16 = 0xFFFF;
const SOFT: u16 = rgb565(0xC8, 0xC8, 0xC8);
const GREY: u16 = rgb565(0x80, 0x80, 0x80);
const DIM: u16 = rgb565(0x3A, 0x3A, 0x3A);

// --- now playing
const ART: i32 = 152;
const ART_X: i32 = C - ART / 2;
const ART_Y: i32 = 60;
const RING: (i32, i32) = (224, 229);
const CTRL_Y: i32 = 312;
const CTRL_X: [i32; 3] = [C - 96, C, C + 96];
const TOOL_Y: i32 = 392;
/// Taps this far from the centre (outside the tools) seek on the progress ring.
const SEEK_R: i32 = 196;
const TOOL_X: [i32; 4] = [C - 99, C - 33, C + 33, C + 99];
// --- lists
const LIST_TOP: i32 = 100;
const ROW_H: i32 = 70;
const PITCH: i32 = 78;
// --- keyboard
const KH: i32 = 58;
const ROW_Y: [i32; 4] = [184, 242, 300, 358];
const QUERY_MAX: usize = 60;
/// the voice typing button, right of the search words
const MIC_X: i32 = 400;
const MIC_Y: i32 = 116;

/// Album art: the last `I` header and its run tokens, drawn again on every full redraw.
const ART_CAP: usize = 24 * 1024;
struct Art {
    header: [u8; HEADER],
    data: [u8; ART_CAP],
    len: usize,
    ok: bool,
}
static mut ART_STORE: Art = Art { header: [0; HEADER], data: [0; ART_CAP], len: 0, ok: false };

fn art() -> &'static mut Art {
    unsafe { &mut *core::ptr::addr_of_mut!(ART_STORE) }
}

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Now,
    List,
    Search,
    /// search on the rotary keyboard (cmf_wp2_ui::dial)
    Dial,
    /// voice typing into the search (cmf_wp2_ui::dictate)
    Voice,
}

#[derive(Clone, Copy, PartialEq)]
enum K {
    Ch(u8),
    Del,
    Sym,
    Space,
    Go,
    /// to the rotary keyboard
    Dial,
}

struct Screen565(&'static Api);
impl rle::Surface for Screen565 {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let mut a = self.0;
        Surface::rect(&mut a, x, y, w, h, c);
    }
}

/// Body text in Inter.
#[derive(Clone, Copy)]
struct Ink(&'static Api);
impl Surface for Ink {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let mut a = self.0;
        Surface::rect(&mut a, x, y, w, h, c);
    }
    fn text(&mut self, x: i32, y: i32, s: &str, c: u16) {
        font::draw(self, x, y, s, c);
    }
}

struct Ui {
    api: &'static Api,
    s: Ink,
    screen: Screen,
    scroll: i32,
    /// the progress ring as last drawn, 0..=65536
    drawn: u32,
    /// local clock for the progress: when pos was last advanced
    tick_at: u32,
    /// a note or the volume over the device line until then
    toast_until: Option<u32>,
    dict: Dictate,
    query: [u8; QUERY_MAX],
    n_query: usize,
    sym: bool,
    pressed: Option<K>,
    down: Option<(i32, i32)>,
    /// the list dragged under the finger: its scroll when the drag began
    drag: Option<i32>,
    /// the lift's speed carried on (kinetic scrolling), and a touch that only caught a fling (no tap)
    fling: Fling,
    caught: bool,
    motor: Motor,
    dial: Dial,
    /// delete held on the keys: it repeats
    rep: Repeat,
}

impl Ui {
    fn send(&self, m: &[u8]) {
        let _ = self.api.send(m);
    }

    fn draw(&mut self) {
        // the status bar's clock sits on the rotary keyboard's top letter
        self.api.status_bar(self.screen != Screen::Dial);
        Surface::rect(&mut self.s, 0, 0, 466, 466, 0);
        match self.screen {
            Screen::Now => self.draw_now(),
            Screen::List => self.draw_list(),
            Screen::Search => self.draw_search(),
            Screen::Dial => self.draw_dial(),
            Screen::Voice => self.dict.draw(&mut self.s),
        }
        self.api.show();
    }

    // --- now playing

    fn draw_now(&mut self) {
        let m = model();
        let n = &m.now;
        self.draw_ring(true);
        self.draw_top();
        // art, or a dark square with a note while it comes
        let a = art();
        let mut drawn = false;
        if a.ok {
            let mut d = Decoder::new();
            if d.start(&a.header, ART_X, ART_Y, 1) {
                d.feed(&a.data[..a.len], &mut Screen565(self.api));
                drawn = true;
            }
        }
        if !drawn {
            rrect(&mut self.s, ART_X, ART_Y, ART, ART, 18, CARD, BLACK);
            Surface::rect(&mut self.s, C - 2, ART_Y + 52, 5, 44, DIM);
            disc(&mut self.s, C - 9, ART_Y + 98, 10, Rgb(0x3A, 0x3A, 0x3A), CARD);
        }
        let title = if n.flags & crate::model::IDLE != 0 { "Nothing playing" } else { n.title.as_str() };
        let (t, cut) = clip(title, 290);
        if cut {
            fitted(&mut self.s, C - 145, 222, title, 290, W);
        } else {
            centre(&mut self.s, C, 222, t, W);
        }
        let (ar, _) = clip(n.artist.as_str(), 260);
        centre(&mut self.s, C, 249, ar, GREY);
        self.draw_controls();
        self.draw_tools();
    }

    /// Device name (or the toast) at the top.
    fn draw_top(&mut self) {
        let m = model();
        // inside the ring: at y 30 the ring's inner edge is outside x 140..326
        Surface::rect(&mut self.s, 140, 28, 186, 28, 0);
        if self.toast_until.is_some() {
            let note = m.note.as_str();
            let w = font::width(note).min(150) + 28;
            rrect(&mut self.s, C - w / 2, 29, w, 26, 13, KEYC, BLACK);
            fitted(&mut self.s, C - w / 2 + 14, 31, note, 150, W);
            return;
        }
        let dev = m.now.device.as_str();
        if !dev.is_empty() {
            let (d, _) = clip(dev, 150);
            let w = font::width(d) + 16;
            disc(&mut self.s, C - w / 2 + 3, 42, 4, RED, BLACK);
            font::draw(&mut self.s, C - w / 2 + 14, 31, d, GREY);
        }
    }

    /// The progress ring; `full`: the track too, else only the part that moved since the last draw.
    fn draw_ring(&mut self, full: bool) {
        let n = &model().now;
        let want = if n.dur == 0 { 0 } else { (u32::from(n.pos.min(n.dur)) * 65536 / u32::from(n.dur)).min(65536) };
        let top = 49152u16;
        if full || want < self.drawn {
            arc(&mut self.s, C, C, RING.0, RING.1, top, 65536, TRACK, None, BLACK);
            self.drawn = 0;
        }
        if want > self.drawn {
            arc(&mut self.s, C, C, RING.0, RING.1, top.wrapping_add(self.drawn as u16), want - self.drawn, RED, None, BLACK);
            self.drawn = want;
        }
    }

    fn draw_controls(&mut self) {
        let s = &mut self.s;
        let playing = model().playing();
        // previous: bar + triangle pointing left; next: mirrored
        for (cx, dir) in [(CTRL_X[0], -1), (CTRL_X[2], 1)] {
            ring(s, cx, CTRL_Y, 27, 29, TINT, BLACK);
            triangle(s, cx - dir * 2, CTRL_Y, 11, dir, W);
            Surface::rect(s, cx + dir * 10 - 2, CTRL_Y - 11, 4, 22, W);
        }
        disc(s, C, CTRL_Y, 36, RED, BLACK);
        if playing {
            Surface::rect(s, C - 11, CTRL_Y - 13, 8, 26, INK);
            Surface::rect(s, C + 3, CTRL_Y - 13, 8, 26, INK);
        } else {
            triangle(s, C + 3, CTRL_Y, 14, 1, INK);
        }
    }

    fn draw_tools(&mut self) {
        let s = &mut self.s;
        let liked = model().now.flags & LIKED != 0;
        for (i, &x) in TOOL_X.iter().enumerate() {
            ring(s, x, TOOL_Y, 21, 23, TINT, BLACK);
            let y = TOOL_Y;
            match i {
                // like: a heart from two discs and a triangle
                0 => {
                    let c = if liked { RED } else { WHITE };
                    disc(s, x - 5, y - 3, 6, c, BLACK);
                    disc(s, x + 5, y - 3, 6, c, BLACK);
                    for k in 0..10 {
                        Surface::rect(s, x - 10 + k, y - 1 + k, 20 - 2 * k, 1, c.rgb565());
                    }
                }
                // library: three lines
                1 => {
                    for k in 0..3 {
                        Surface::rect(s, x - 9, y - 8 + k * 7, 18, 3, W);
                    }
                }
                // search: lens + handle
                2 => {
                    ring(s, x - 3, y - 3, 6, 9, WHITE, BLACK);
                    for k in 0..6 {
                        Surface::rect(s, x + 3 + k, y + 3 + k, 3, 3, W);
                    }
                }
                // devices: a speaker
                _ => {
                    rrect(s, x - 8, y - 11, 16, 22, 4, WHITE, BLACK);
                    disc(s, x, y + 3, 4, BLACK, WHITE);
                    disc(s, x, y - 6, 2, BLACK, WHITE);
                }
            }
        }
    }

    fn now_tap(&mut self, x: i32, y: i32) {
        let near = |cx: i32, cy: i32, r: i32| (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r;
        let premium = model().now.flags & PREMIUM != 0;
        if near(CTRL_X[1], CTRL_Y, 44) || near(CTRL_X[0], CTRL_Y, 38) || near(CTRL_X[2], CTRL_Y, 38) {
            self.motor.play(haptic::TICK);
            if !premium {
                return self.toast(b"Premium needed");
            }
            if near(CTRL_X[1], CTRL_Y, 44) {
                // at once on the watch; the phone confirms with N
                model().now.flags ^= crate::model::PLAYING;
                self.tick_at = self.api.now();
                self.send(b"kp");
                self.draw_controls();
                self.api.show();
            } else {
                self.send(if x < C { b"kb" } else { b"kn" });
            }
            return;
        }
        for (i, &tx) in TOOL_X.iter().enumerate() {
            if near(tx, TOOL_Y, 30) {
                self.motor.play(haptic::TICK);
                match i {
                    0 => {
                        model().now.flags ^= LIKED;
                        self.send(b"h");
                        self.draw_tools();
                        self.api.show();
                    }
                    1 => self.open_list(b'P'),
                    2 => {
                        self.screen = Screen::Search;
                        self.n_query = 0;
                        self.sym = false;
                        self.draw();
                    }
                    _ => self.open_list(b'D'),
                }
                return;
            }
        }
        // a tap on the art: add the song to a playlist
        if (ART_X..ART_X + ART).contains(&x) && (ART_Y..ART_Y + ART).contains(&y) {
            self.motor.play(haptic::TICK);
            self.open_list(b'A');
            return;
        }
        // a tap at the rim: seek to that point of the progress ring (clockwise from the top)
        let (dx, dy) = (x - C, y - C);
        if dx * dx + dy * dy >= SEEK_R * SEEK_R {
            self.seek(dx, dy);
        }
    }

    fn seek(&mut self, dx: i32, dy: i32) {
        let n = &mut model().now;
        if n.dur == 0 {
            return;
        }
        self.motor.play(haptic::TICK);
        if n.flags & PREMIUM == 0 {
            return self.toast(b"Premium needed");
        }
        let frac = u32::from(cmf_wp2_ui::motion::angle(dx, dy).wrapping_sub(49152));
        let pos = (frac * u32::from(n.dur) / 65536) as u16;
        n.pos = pos;
        self.tick_at = self.api.now();
        let p = pos.to_le_bytes();
        self.send(&[b'j', p[0], p[1]]);
        // the time where the device name is, for a moment
        let mut t = [0u8; 8];
        let mut k = 0;
        let (m, sec) = (pos / 60, pos % 60);
        if m >= 10 {
            t[k] = b'0' + (m / 10 % 10) as u8;
            k += 1;
        }
        t[k] = b'0' + (m % 10) as u8;
        t[k + 1] = b':';
        t[k + 2] = b'0' + (sec / 10) as u8;
        t[k + 3] = b'0' + (sec % 10) as u8;
        self.draw_ring(true);
        self.toast(&t[..k + 4]);
    }

    fn toast(&mut self, text: &[u8]) {
        model().note.set(text);
        self.toast_until = Some(self.api.now().wrapping_add(1800));
        if self.screen == Screen::Now {
            self.draw_top();
            self.api.show();
        }
    }

    /// The crown asks the phone for a volume step (`v percent`); the iOS app sets the phone's system volume.
    fn volume(&mut self, delta: i32) {
        let n = &mut model().now;
        n.vol = (i32::from(n.vol) + delta * 5).clamp(0, 100) as u8;
        self.send(&[b'v', n.vol]);
        let mut b = [0u8; 11];
        let v = cmf_wp2_ui::text::int(i32::from(n.vol), &mut b);
        let mut t = [0u8; 16];
        t[..7].copy_from_slice(b"Volume ");
        t[7..7 + v.len()].copy_from_slice(v.as_bytes());
        let len = 7 + v.len();
        let t: [u8; 16] = t;
        self.toast(&t[..len]);
    }

    // --- lists

    fn open_list(&mut self, kind: u8) {
        let l = &mut model().list;
        l.kind = kind;
        l.n = 0;
        l.want = 1;
        self.scroll = 0;
        self.screen = Screen::List;
        self.send(&[b'o', kind]);
        self.draw();
    }

    fn draw_list(&mut self) {
        let l = &model().list;
        for i in 0..l.n {
            let y = LIST_TOP + i as i32 * PITCH - self.scroll;
            if y + ROW_H < 92 || y > 466 {
                continue;
            }
            let (x0, x1) = chord(y.max(92), (y + ROW_H).min(466), 22);
            if x1 - x0 < 150 {
                continue;
            }
            let r = &l.rows[i];
            let card = if r.active { TRACK } else { CARD };
            rrect(&mut self.s, x0, y, x1 - x0, ROW_H, ROW_H / 2, card, BLACK);
            // a cover: the title's colour, its first letter
            let (cx, cy) = (x0 + 38, y + ROW_H / 2);
            let h = r.title.as_str().bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
            disc(&mut self.s, cx, cy, 23, COVERS[h as usize % COVERS.len()], card);
            let mut b = [0u8; 4];
            let ch = r.title.as_str().chars().next().unwrap_or('?').to_ascii_uppercase();
            centre(&mut self.s, cx, cy - 10, ch.encode_utf8(&mut b), W);
            let tx = x0 + 72;
            let right = x1 - if r.active { 54 } else { 30 };
            fitted(&mut self.s, tx, y + 12, r.title.as_str(), right - tx, if r.active { W } else { SOFT });
            fitted(&mut self.s, tx, y + 38, r.sub.as_str(), right - tx, GREY);
            if r.active {
                disc(&mut self.s, x1 - 34, y + ROW_H / 2, 6, RED, card);
            }
        }
        if l.n < l.want {
            centre(&mut self.s, C, if l.n == 0 { C - 8 } else { LIST_TOP + l.n as i32 * PITCH - self.scroll + 20 }, "Loading", GREY);
        } else if l.n == 0 {
            centre(&mut self.s, C, C - 8, "Nothing here", GREY);
        }
        Surface::rect(&mut self.s, 0, 0, 466, 92, 0);
        let title = match l.kind {
            b'P' => "Library",
            b'T' => "Tracks",
            b'S' => "Results",
            b'D' => "Devices",
            _ => "Add to",
        };
        cmf_wp2_ui::logo::title(&mut self.s, 34, title, RED);
    }

    fn list_max(&self) -> i32 {
        (model().list.n as i32 * PITCH - (466 - LIST_TOP - 60)).max(0)
    }

    fn list_tap(&mut self, x: i32, y: i32) {
        let _ = x;
        let l = &model().list;
        if y < 92 {
            return;
        }
        let i = (y + self.scroll - LIST_TOP).div_euclid(PITCH);
        if !(0..l.n as i32).contains(&i) || (y + self.scroll - LIST_TOP) % PITCH > ROW_H {
            return;
        }
        self.motor.play(haptic::TICK);
        let kind = l.kind;
        self.send(&[b'p', kind, i as u8]);
        if kind == b'P' {
            // the playlist's tracks come next, in this screen
            let l = &mut model().list;
            l.kind = b'T';
            l.n = 0;
            l.want = 1;
            self.scroll = 0;
        } else {
            self.screen = Screen::Now;
        }
        self.draw();
    }

    // --- search

    fn draw_search(&mut self) {
        font::draw(&mut self.s, C - font::width("Search") / 2, 32, "Search", GREY);
        self.draw_query();
        let mut x = 40;
        while x < 426 {
            Surface::rect(&mut self.s, x, 168, 2, 2, DIM);
            x += 8;
        }
        let sym = self.sym;
        each_key(sym, |k, _, _, _| self.draw_key(k, false));
        cmf_wp2_ui::dictate::mic_button(&mut self.s, MIC_X, MIC_Y);
    }

    /// What the dictation screen asks for: the words into the search. True: draw again.
    fn voice_out(&mut self, o: DictOut) -> bool {
        match o {
            DictOut::None => false,
            DictOut::Redraw => true,
            DictOut::Done | DictOut::Cancel => {
                if o == DictOut::Done {
                    let t = self.dict.text().trim().trim_end_matches('.');
                    if self.n_query > 0 && self.query[self.n_query - 1] != b' ' && self.n_query < QUERY_MAX && !t.is_empty() {
                        self.query[self.n_query] = b' ';
                        self.n_query += 1;
                    }
                    let mut k = t.len().min(QUERY_MAX - self.n_query);
                    while !t.is_char_boundary(k) {
                        k -= 1;
                    }
                    self.query[self.n_query..self.n_query + k].copy_from_slice(&t.as_bytes()[..k]);
                    self.n_query += k;
                }
                self.screen = Screen::Search;
                true
            }
        }
    }

    /// The button: voice typing stops, else back to now playing; false: close.
    fn button(&mut self) -> bool {
        if self.screen == Screen::Voice {
            let o = self.dict.cancel(self.api);
            self.voice_out(o);
            return true;
        }
        if self.screen == Screen::Now {
            return false;
        }
        self.screen = Screen::Now;
        true
    }

    fn draw_dial(&mut self) {
        self.draw_query();
        let mut x = 60;
        while x < 406 {
            Surface::rect(&mut self.s, x, 168, 2, 2, DIM);
            x += 8;
        }
        self.dial.draw(&mut self.s);
    }

    /// What the rotary keyboard said.
    fn dial_act(&mut self, a: Act) {
        match a {
            Act::None => {}
            Act::Show => {
                self.motor.play(haptic::TICK);
                self.api.show();
            }
            Act::Redraw => {
                self.motor.play(haptic::TICK);
                self.draw();
            }
            Act::Key(k) => {
                self.motor.play(haptic::TICK);
                self.type_key(match k {
                    Key::Ch(c) => K::Ch(c),
                    Key::Space => K::Space,
                    Key::Del => K::Del,
                    Key::Send => K::Go,
                });
                if self.screen == Screen::Dial {
                    self.draw_query();
                    self.dial.draw_centre(&mut self.s);
                    self.api.show();
                }
            }
        }
    }

    fn draw_query(&mut self) {
        // inside the dial's letters when it is up
        let (half, max) = if self.screen == Screen::Dial { (100, 180) } else { (140, 250) };
        Surface::rect(&mut self.s, C - half, 80, 2 * half, 80, 0);
        let q = core::str::from_utf8(&self.query[..self.n_query]).unwrap_or("");
        if q.is_empty() {
            centre(&mut self.s, C, 104, "Song, artist, album", DIM);
            return;
        }
        let w = font::width(q);
        // the end of a long query stays in view
        let mut start = 0;
        while font::width(&q[start..]) > max {
            start += 1;
        }
        let shown = &q[start..];
        let w2 = font::width(shown).min(w);
        font::draw(&mut self.s, C - w2 / 2, 104, shown, W);
        Surface::rect(&mut self.s, C + w2 / 2 + 2, 102, 3, 22, RED.rgb565());
    }

    fn draw_key(&mut self, key: K, pressed: bool) {
        let sym = self.sym;
        let s = &mut self.s;
        each_key(sym, |k, x, y, w| {
            if k != key {
                return;
            }
            let fill = match (pressed, k) {
                (true, _) => WHITE,
                (_, K::Go) => RED,
                (_, K::Ch(_)) => KEYC,
                _ => CARD,
            };
            Surface::rect(s, x, y, w, KH, 0);
            rrect(s, x + 3, y + 3, w - 6, KH - 6, 14, fill, BLACK);
            let mut b = [0u8; 4];
            let label: &str = match k {
                K::Ch(c) => (c as char).encode_utf8(&mut b),
                K::Del => "<",
                K::Sym if sym => "abc",
                K::Sym => "123",
                K::Space => "space",
                K::Go => "Go",
                K::Dial => "dial",
            };
            let ink = if pressed { 0 } else if k == K::Space { GREY } else if k == K::Go { INK } else { W };
            centre(s, x + w / 2, y + KH / 2 - 9, label, ink);
        });
    }

    fn key_at(&self, x: i32, y: i32) -> Option<K> {
        let mut hit = None;
        each_key(self.sym, |k, kx, ky, w| {
            if (kx..kx + w).contains(&x) && (ky..ky + KH).contains(&y) {
                hit = Some(k);
            }
        });
        hit
    }

    fn type_key(&mut self, k: K) {
        match k {
            K::Ch(c) => {
                if self.n_query < QUERY_MAX {
                    self.query[self.n_query] = c;
                    self.n_query += 1;
                }
            }
            K::Space => {
                if self.n_query > 0 && self.n_query < QUERY_MAX && self.query[self.n_query - 1] != b' ' {
                    self.query[self.n_query] = b' ';
                    self.n_query += 1;
                }
            }
            K::Del => self.n_query = self.n_query.saturating_sub(1),
            K::Dial => {
                self.screen = Screen::Dial;
                self.dial.shift = false;
                self.dial.cancel();
                return self.draw();
            }
            K::Sym => {
                self.sym = !self.sym;
                return self.draw();
            }
            K::Go => {
                if self.n_query == 0 {
                    return;
                }
                let mut m = [0u8; 1 + QUERY_MAX];
                m[0] = b's';
                m[1..1 + self.n_query].copy_from_slice(&self.query[..self.n_query]);
                self.send(&m[..1 + self.n_query]);
                let l = &mut model().list;
                l.kind = b'S';
                l.n = 0;
                l.want = 1;
                self.scroll = 0;
                self.screen = Screen::List;
                return self.draw();
            }
        }
        if self.screen == Screen::Dial {
            // the dial draws its own (dial_act)
            return;
        }
        self.draw_query();
        self.draw_key(k, false);
        self.api.show();
    }

    // --- events

    /// true: the whole screen needs drawing
    fn event(&mut self, e: Event) -> bool {
        match e.kind {
            CROWN => match self.screen {
                Screen::Now => {
                    self.volume(i32::from(e.delta));
                    false
                }
                Screen::List => {
                    let next = (self.scroll + i32::from(e.delta) * 40).clamp(0, self.list_max());
                    let moved = next != self.scroll;
                    self.scroll = next;
                    moved
                }
                Screen::Search | Screen::Voice => false,
                Screen::Dial => {
                    let a = self.dial.crown(&mut self.s, i32::from(e.delta), self.api.now());
                    self.dial_act(a);
                    false
                }
            },
            TOUCH_DOWN => {
                let (x, y) = (i32::from(e.x), i32::from(e.y));
                self.down = Some((x, y));
                self.drag = None;
                // a touch stops a fling where it is (and is no tap)
                self.caught = self.fling.active();
                self.fling.reset();
                self.fling.track(self.api.now(), y);
                if self.screen == Screen::Dial {
                    if (70..160).contains(&y) && (x - C).abs() < 150 {
                        // the typed text: back to the keys
                        self.dial.cancel();
                        self.screen = Screen::Search;
                        return true;
                    }
                    let a = self.dial.down(&mut self.s, x, y, self.api.now());
                    self.dial_act(a);
                    return false;
                }
                if self.screen == Screen::Voice {
                    let o = self.dict.tap(self.api, x, y);
                    return self.voice_out(o);
                }
                if self.screen == Screen::Search && cmf_wp2_ui::dictate::mic_hit(MIC_X, MIC_Y, x, y) {
                    self.motor.play(haptic::TICK);
                    self.pressed = None;
                    self.dict.start(self.api, false);
                    self.screen = Screen::Voice;
                    return true;
                }
                if self.screen == Screen::Search {
                    // typed at once (as WhatsApp's keyboard): the key flashes until the next touch
                    if let Some(old) = self.pressed.take() {
                        self.draw_key(old, false);
                    }
                    if let Some(k) = self.key_at(x, y) {
                        self.motor.play(haptic::TICK);
                        self.type_key(k);
                        if k == K::Del {
                            self.rep.start(self.api.now());
                        }
                        if self.screen == Screen::Search && k != K::Sym {
                            self.pressed = Some(k);
                            self.draw_key(k, true);
                            self.api.show();
                        }
                    }
                }
                false
            }
            TOUCH_UP if self.screen == Screen::Dial => {
                self.down = None;
                let a = self.dial.up(&mut self.s, i32::from(e.x), i32::from(e.y));
                self.dial_act(a);
                false
            }
            // the list goes with the finger (a frame per move: the loader keeps only the latest point)
            TOUCH_MOVE if self.screen == Screen::List => {
                let Some((_, y0)) = self.down else { return false };
                let dy = i32::from(e.y) - y0;
                self.fling.track(self.api.now(), i32::from(e.y));
                if self.drag.is_none() && dy.abs() <= DRAG {
                    return false;
                }
                let from = *self.drag.get_or_insert(self.scroll);
                let next = (from - dy).clamp(0, self.list_max());
                let moved = next != self.scroll;
                self.scroll = next;
                moved
            }
            TOUCH_UP => {
                self.rep.stop();
                let Some((x, y)) = self.down.take() else { return false };
                // a drag scrolls, it never plays what is under the finger
                if let Some(from) = self.drag.take() {
                    if (e.x, e.y) != (0, 0) && self.screen == Screen::List {
                        self.fling.track(self.api.now(), i32::from(e.y));
                        self.scroll = (from - (i32::from(e.y) - y)).clamp(0, self.list_max());
                    }
                    // the finger's speed goes on
                    if self.screen == Screen::List {
                        self.fling.release(self.api.now());
                    }
                    return true;
                }
                // the touch stopped a fling: no tap
                if core::mem::take(&mut self.caught) {
                    return false;
                }
                // a finger that moved (an older loader: no moves; a swipe anywhere) is no tap
                let (ux, uy) = (i32::from(e.x), i32::from(e.y));
                if (ux, uy) != (0, 0) && ((ux - x).abs() > DRAG || (uy - y).abs() > DRAG) {
                    if self.screen == Screen::List {
                        self.scroll = (self.scroll - (uy - y)).clamp(0, self.list_max());
                        return true;
                    }
                    return false;
                }
                match self.screen {
                    Screen::Now => self.now_tap(x, y),
                    Screen::List => self.list_tap(x, y),
                    Screen::Dial | Screen::Voice => {}
                    Screen::Search => {
                        if let Some(k) = self.pressed.take() {
                            self.draw_key(k, false);
                            self.api.show();
                        }
                    }
                }
                false
            }
            MESSAGE => self.messages(),
            _ => false,
        }
    }

    fn messages(&mut self) -> bool {
        let mut buf = [0u8; MSG_MAX];
        let mut dirty = false;
        while let Some(m) = self.api.recv(&mut buf) {
            if let Some(o) = self.dict.message(m) {
                dirty |= self.voice_out(o);
                continue;
            }
            let a = art();
            match m.first() {
                Some(b'I') if m.len() == HEADER => {
                    a.header.copy_from_slice(m);
                    a.len = 0;
                    a.ok = false;
                    continue;
                }
                Some(b'D') if m.len() >= 2 => {
                    let t = &m[2..];
                    if a.len + t.len() <= ART_CAP {
                        a.data[a.len..a.len + t.len()].copy_from_slice(t);
                        a.len += t.len();
                    }
                    continue;
                }
                Some(b'E') => {
                    a.ok = true;
                    dirty |= self.screen == Screen::Now;
                    continue;
                }
                Some(b'?') => {
                    self.send(b"R");
                    continue;
                }
                _ => {}
            }
            match model().message(m) {
                Change::Now => {
                    self.tick_at = self.api.now();
                    dirty |= self.screen == Screen::Now;
                }
                Change::List => dirty |= self.screen == Screen::List,
                Change::Note => {
                    let mut t = [0u8; 40];
                    let n = model().note.as_str().len();
                    t[..n].copy_from_slice(model().note.as_str().as_bytes());
                    self.toast(&t[..n]);
                }
                Change::None => {}
            }
        }
        dirty
    }

    /// Once a second while playing: the progress moves on the watch alone.
    fn tick(&mut self) {
        self.motor.update();
        let now = self.api.now();
        if self.screen == Screen::Dial {
            // held: a capital, or delete again
            let a = self.dial.tick(&mut self.s, now);
            self.dial_act(a);
        } else if self.rep.due(now) {
            if self.screen != Screen::Search || self.n_query == 0 {
                self.rep.stop();
            } else {
                self.motor.play(haptic::TICK);
                self.type_key(K::Del);
                self.api.show();
            }
        }
        if let Some(t) = self.toast_until {
            if now.wrapping_sub(t) < 1 << 31 {
                self.toast_until = None;
                if self.screen == Screen::Now {
                    self.draw_top();
                    self.api.show();
                }
            }
        }
        let m = model();
        if !m.playing() {
            self.tick_at = now;
            return;
        }
        let secs = now.wrapping_sub(self.tick_at) / 1000;
        if secs == 0 {
            return;
        }
        self.tick_at = self.tick_at.wrapping_add(secs * 1000);
        let n = &mut m.now;
        n.pos = (u32::from(n.pos) + secs).min(u32::from(n.dur)) as u16;
        if self.screen == Screen::Now {
            self.draw_ring(false);
            self.api.show();
        }
    }

    /// A fling's next frame: `true` when the list moved (draw it); it ends at an end or off the list.
    fn fling_step(&mut self) -> bool {
        if !self.fling.active() {
            return false;
        }
        let d = self.fling.step(self.api.now());
        if self.screen != Screen::List {
            self.fling.stop();
            return false;
        }
        let next = (self.scroll - d).clamp(0, self.list_max());
        if next == self.scroll {
            if d != 0 {
                self.fling.stop();
            }
            return false;
        }
        self.scroll = next;
        true
    }

    /// How long the next wait may be.
    fn wait(&self) -> u32 {
        let now = self.api.now();
        // the motor's next step (a tap's tick ends after 20 ms)
        let mut ms = self.motor.wait().unwrap_or(u32::MAX);
        if model().playing() {
            ms = 1000 - now.wrapping_sub(self.tick_at) % 1000;
        }
        if let Some(t) = self.toast_until {
            ms = ms.min(t.wrapping_sub(now).min(2000));
        }
        let hold = if self.screen == Screen::Dial { self.dial.hold_wait(now) } else { self.rep.wait(now) };
        if let Some(h) = hold {
            ms = ms.min(h);
        }
        // a fling's next frame
        ms.min(self.fling.wait().unwrap_or(u32::MAX))
    }
}

/// A filled triangle pointing left (`dir` -1) or right (1), its tip `r` px from `cx`.
fn triangle(s: &mut impl Surface, cx: i32, cy: i32, r: i32, dir: i32, c: u16) {
    for k in -r..=r {
        let len = r - k.abs();
        let len = len * 2 - len / 4;
        if dir > 0 {
            Surface::rect(s, cx - r + 2, cy + k, len, 1, c);
        } else {
            Surface::rect(s, cx + r - 2 - len, cy + k, len, 1, c);
        }
    }
}

/// One keyboard row: up to 10 keys `(key, width)`, centred.
fn row(r: usize, sym: bool) -> ([(K, i32); 10], usize) {
    let mut keys = [(K::Space, 0); 10];
    let chars = |s: &[u8], w: i32, keys: &mut [(K, i32); 10]| {
        for (i, &c) in s.iter().enumerate() {
            keys[i] = (K::Ch(c), w);
        }
        s.len()
    };
    let n = match (r, sym) {
        (0, false) => chars(b"qwertyuiop", 44, &mut keys),
        (1, false) => chars(b"asdfghjkl", 44, &mut keys),
        (0, true) => chars(b"1234567890", 44, &mut keys),
        (1, true) => chars(b"&-'.,!?()", 44, &mut keys),
        (2, _) => {
            let n = chars(if sym { b"#+/:\"@*" } else { b"zxcvbnm" }, 44, &mut keys);
            keys[n] = (K::Del, 58);
            n + 1
        }
        _ => {
            keys[0] = (K::Sym, 62);
            keys[1] = (K::Dial, 62);
            keys[2] = (K::Space, 108);
            keys[3] = (K::Go, 66);
            4
        }
    };
    (keys, n)
}

fn each_key(sym: bool, mut f: impl FnMut(K, i32, i32, i32)) {
    for (r, &y) in ROW_Y.iter().enumerate() {
        let (keys, n) = row(r, sym);
        let total: i32 = keys[..n].iter().map(|k| k.1).sum();
        let mut x = C - total / 2;
        for &(k, w) in &keys[..n] {
            f(k, x, y, w);
            x += w;
        }
    }
}

const _: () = assert!(MAX_ROWS <= 255);

fn main(api: &'static Api) -> i32 {
    api.own_back(true);
    // the lists scroll under the finger as it moves
    api.touch_moves(true);
    // whole frames to the panel: a list redrawn under the finger never shows half drawn
    let _ = api.whole_frames(true);
    cmf_wp2_ui::logo::load(app_icon_bytes());
    let mut ui = Ui {
        api,
        s: Ink(api),
        screen: Screen::Now,
        scroll: 0,
        drawn: 0,
        tick_at: api.now(),
        toast_until: None,
        query: [0; QUERY_MAX],
        n_query: 0,
        sym: false,
        pressed: None,
        down: None,
        drag: None,
        fling: Fling::new(),
        caught: false,
        motor: Motor::new(api),
        dial: Dial::new(),
            rep: Repeat::new(),
        dict: Dictate::new(),
    };
    ui.draw();
    ui.send(b"R");
    let mut ask = cmf_wp2_ui::ask::Ask::new(api.now(), 10);
    loop {
        // the right swipe is back on a keyboard (it closes it), else it is no back (only the crown press)
        api.swipe_back(matches!(ui.screen, Screen::Search | Screen::Dial | Screen::Voice));
        let e = api.event(ui.dict.wait_ms(ask.wait(api.now()).map_or(ui.wait(), |a| a.min(ui.wait()))));
        let mut dirty = ui.fling_step();
        if ui.dict.active() {
            let o = ui.dict.tick(api);
            dirty = ui.voice_out(o);
        }
        if ask.due(api.now()) {
            ui.send(b"R");
        }
        if e.as_ref().is_some_and(|e| e.kind == MESSAGE) {
            ask.answered();
        }
        if let Some(e) = e {
            match e.kind {
                BUTTON => {
                    if !ui.button() {
                        return 0;
                    }
                    dirty = true;
                }
                PAUSE => {
                    ui.motor.off();
                    if ui.dict.active() {
                        let o = ui.dict.cancel(api);
                        ui.voice_out(o);
                    }
                    loop {
                        match api.event(u32::MAX) {
                            Some(e) if e.kind == RESUME => break,
                            Some(e) if e.kind == BUTTON => return 0,
                            _ => {}
                        }
                    }
                    // the phone sends what changed meanwhile
                    ui.send(b"R");
                    dirty = true;
                }
                _ => dirty = ui.event(e),
            }
            while let Some(e) = api.event(0) {
                if e.kind == BUTTON {
                    if !ui.button() {
                        return 0;
                    }
                    dirty = true;
                    continue;
                }
                dirty |= ui.event(e);
            }
        }
        if dirty {
            ui.draw();
        }
        ui.tick();
    }
}
