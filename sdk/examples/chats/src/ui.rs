//! Chats in the Nothing look: black, white, one red accent, dot-matrix headings.
//!
//! Screens: list (cards) → chat (bubbles, stickers, photos; bottom: keyboard · quick replies · dial) → quick replies,
//! QWERTY keyboard (Wear OS style, laid out for the round panel) or the rotary dial (letters round the rim: the crown
//! turns the selection, a tap on the middle types it, a tap on the rim types that letter). Taps are TOUCH_DOWN (its
//! position is the reliable one). The button goes back (own_back), and leaves the app from the list.

use crate::model::{Chat, Effect, Model, Msg, MAX_CHATS, MAX_MSGS, NEW_ROW, ROWS, STATUS_ROW};
use crate::rle::{self, Decoder};
use cmf_wp2_ui::dictate::{Dictate, Out as DictOut};
use cmf_wp2_app::{Api, BUTTON, CROWN, MESSAGE, MSG_MAX, PAUSE, RESUME, TOUCH_DOWN, TOUCH_MOVE, TOUCH_UP};
use cmf_wp2_ui::color::{rgb565, BLACK, Rgb};
use cmf_wp2_ui::dial::{self, Act, Dial, Key};
use cmf_wp2_ui::repeat::Repeat;
use cmf_wp2_ui::draw::{arc, disc, ring, rrect};
use cmf_wp2_ui::geom::chord;
use cmf_wp2_ui::haptic::{self, Motor};
use cmf_wp2_ui::awake::Awake;
use cmf_wp2_ui::motion::{isqrt, Fling};
use cmf_wp2_ui::font::{self, centre, clip, fitted, wrap};
use cmf_wp2_ui::text::{dots_centre, fit};
use cmf_wp2_ui::{logo, C, Surface};

cmf_wp2_app::entry!(main);

#[path = "emoji.rs"]
mod emoji;
#[path = "voice.rs"]
mod voice;
cmf_wp2_app::app_icon!();

static mut MODEL: Model = Model::new();

// Notes: the notes made on the watch (own.rs), kept in one storage blob and worked on with no phone; the phone's
// rows as it sent them, which the list shows round them (Ui::merge).
#[path = "own.rs"]
#[allow(dead_code)]
mod own;
static mut OWN: own::Own = own::Own::new();
static mut STORE: [u8; cmf_wp2_app::STORE_MAX] = [0; cmf_wp2_app::STORE_MAX];
const NO_CHAT: Chat = Chat { id: 0, unread: 0, name: crate::model::Str::EMPTY, preview: crate::model::Str::EMPTY };
static mut PHONE: ([Chat; MAX_CHATS], usize) = ([NO_CHAT; MAX_CHATS], 0);
/// The list's ids of the watch's notes: OWN_ID + their place, newest first (the phone's ids stay under CLEAN_ID).
const OWN_ID: u8 = 0xC0;
/// The list's "Watch storage" row: clean it up.
const CLEAN_ID: u8 = 0xBF;
/// Notes' + New note, the phone's id for it too.
const NEW_NOTE: u8 = 1;
/// Notes, the watch's rows: its templates (TPL_ID + their place), + New list, Templates, the filter row, the
/// Settings tab's rows (SET_ID + k).
const TPL_ID: u8 = 0xD0;
const NEW_LIST: u8 = 0xE0;
const TEMPLATES: u8 = 0xE1;
const FILTER_ROW: u8 = 0xE2;
const SET_ID: u8 = 0xE8;
/// Notes' Settings tab (after Notes, To-do, Reminders; the watch's, not the phone's).
const SETTINGS_TAB: u8 = 3;
/// A note's actions sheet: its first row's top, a row's pitch.
const ACT_Y: i32 = 104;
const ACT_PITCH: i32 = 62;
/// Notes' settings (own.rs `prefs`): the sort (0 newest, 1 oldest, 2 A to Z), previews off, no confirm before a
/// delete, no haptics, the templates made.
const PREF_SORT: u8 = 3;
const PREF_NO_PREVIEW: u8 = 4;
const PREF_NO_CONFIRM: u8 = 8;
const PREF_QUIET: u8 = 16;
const PREF_SEEDED: u8 = 32;
/// A note's colours (own.rs: bits 3–5 of its flags): Amber, Coral, Mint, Sky, Lavender, Slate.
const COLOURS: [Rgb; 6] = [
    Rgb(0xF5, 0xC5, 0x18),
    Rgb(0xFF, 0x7F, 0x6E),
    Rgb(0x5F, 0xD3, 0xA6),
    Rgb(0x5A, 0xB4, 0xFF),
    Rgb(0xB3, 0x9D, 0xFF),
    Rgb(0x8A, 0x9B, 0xA8),
];
const COLOUR_NAMES: [&str; 6] = ["Amber", "Coral", "Mint", "Sky", "Lavender", "Slate"];
/// The Templates button's first ones (Settings: Reset puts them back): title, flags, lines.
const DEFAULT_TEMPLATES: [(&str, u8, &[&str]); 3] = [
    ("Shopping", own::LIST, &["[ ] Milk", "[ ] Bread", "[ ] Eggs"]),
    ("To-do", own::LIST, &["[ ] ", "[ ] "]),
    ("Remember", 0, &["Don't forget:"]),
];

/// The parts one after another in `out`: their length (what doesn't fit is left out).
fn join(out: &mut [u8], parts: &[&[u8]]) -> usize {
    let mut k = 0;
    for p in parts {
        let n = p.len().min(out.len() - k);
        out[k..k + n].copy_from_slice(&p[..n]);
        k += n;
    }
    k
}

fn colour_of(flags: u8) -> usize {
    usize::from(flags >> own::COLOUR_SHIFT) % COLOURS.len()
}

fn own() -> &'static mut own::Own {
    // SAFETY: one app thread
    unsafe { &mut *core::ptr::addr_of_mut!(OWN) }
}

fn phone() -> &'static mut ([Chat; MAX_CHATS], usize) {
    // SAFETY: one app thread
    unsafe { &mut *core::ptr::addr_of_mut!(PHONE) }
}

/// The watch's notes, saved when changed.
fn save_own(api: &Api) {
    if !own().dirty {
        return;
    }
    // SAFETY: one app thread
    let out = unsafe { &mut *core::ptr::addr_of_mut!(STORE) };
    // (none left: the blob goes)
    let n = if own().empty() { 0 } else { own().save(out) };
    own().dirty = false;
    let _ = api.save(&out[..n]);
}

/// A row of the phone's (`L`, `C`) onto its rows as it sent them.
fn phone_row(m: &[u8]) -> Effect {
    let (md, p) = (model(), phone());
    md.chats[..p.1].copy_from_slice(&p.0[..p.1]);
    md.n_chats = p.1;
    let e = md.apply(m);
    p.1 = md.n_chats.min(MAX_CHATS);
    p.0[..p.1].copy_from_slice(&md.chats[..p.1]);
    e
}

/// Draws through the Api; body text in Inter (cmf_wp2_ui::font), not the 8×8 font.
#[derive(Clone, Copy)]
struct Dot(&'static Api);

impl Surface for Dot {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let mut a = self.0;
        Surface::rect(&mut a, x, y, w, h, c);
    }

    fn text(&mut self, x: i32, y: i32, s: &str, c: u16) {
        font::draw(self, x, y, s, c);
    }
}

/// The panel between rows `.1` and `.2`: a scroll redraws the feed or list without touching the heading or buttons.
struct Band(&'static Api, i32, i32);

impl Surface for Band {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        let (y0, y1) = (y.max(self.1), (y + h).min(self.2));
        if y1 > y0 && w > 0 {
            let mut a = self.0;
            Surface::rect(&mut a, x, y0, w, y1 - y0, c);
        }
    }

    fn text(&mut self, x: i32, y: i32, s: &str, c: u16) {
        font::draw(self, x, y, s, c);
    }
}

/// Black around a box drawn over the last frame: its rows left and right of it, and outside its rounded corners
/// (rrect leaves those untouched).
/// The sync line ("Syncing..."): drawn as the bar, not a card.
fn is_sync(c: &Chat) -> bool {
    c.unread == STATUS_ROW && c.name.as_str().starts_with("Syncing")
}

fn surround(s: &mut impl Surface, x: i32, y: i32, w: i32, h: i32, r: i32) {
    Surface::rect(s, 0, y, x, h, 0);
    Surface::rect(s, x + w, y, 466 - x - w, h, 0);
    let r = r.min(h / 2).min(w / 2);
    for dy in 0..r {
        let d = r - dy;
        let off = r - isqrt(r * r - d * d);
        if off > 0 {
            for yy in [y + dy, y + h - 1 - dy] {
                Surface::rect(s, x, yy, off, 1, 0);
                Surface::rect(s, x + w - off, yy, off, 1, 0);
            }
        }
    }
}

fn model() -> &'static mut Model {
    // one app thread
    unsafe { &mut *core::ptr::addr_of_mut!(MODEL) }
}

// --- the Nothing palette
const WHITE: Rgb = Rgb(0xFF, 0xFF, 0xFF);
const RED: Rgb = Rgb(0xD7, 0x19, 0x21);
const CARD: Rgb = Rgb(0x17, 0x17, 0x17);
const KEYC: Rgb = Rgb(0x26, 0x26, 0x26);
const W: u16 = 0xFFFF;
const SOFT: u16 = rgb565(0xC8, 0xC8, 0xC8);
const GREY: u16 = rgb565(0x80, 0x80, 0x80);
const DIM: u16 = rgb565(0x3A, 0x3A, 0x3A);
const GREEN: Rgb = Rgb(0x25, 0xD3, 0x66);
const fn hex(c: u32) -> Rgb {
    Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
/// the app's own colours (main.rs): WhatsApp green, Gemini blue, Notes yellow
const ACCENT: Rgb = hex(crate::ACCENT);
const MINE: Rgb = hex(crate::MINE);
const THEIRS: Rgb = hex(crate::THEIRS);
/// read: the blue ticks
const READ: Rgb = Rgb(0x53, 0xBD, 0xEB);
/// A colour of each contact's own (by name), as phones give them.
const AVATARS: [Rgb; 8] = [
    Rgb(0xE5, 0x48, 0x4D),
    Rgb(0xF7, 0x6B, 0x15),
    Rgb(0xE2, 0xA3, 0x36),
    Rgb(0x30, 0xA4, 0x6C),
    Rgb(0x12, 0xA5, 0x94),
    Rgb(0x00, 0x90, 0xFF),
    Rgb(0x8E, 0x4E, 0xC6),
    Rgb(0xD6, 0x40, 0x9F),
];

fn avatar(name: &str) -> Rgb {
    let h = name.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    AVATARS[(h % 8) as usize]
}

/// The open chat's picture as a disc of radius 24 at (cx, cy): the phone's 12 × 12, 4 px a pixel; until it
/// comes, the contact's colour with its initial.
fn dp(s: &mut impl Surface, m: &Model, name: &str, cx: i32, cy: i32) {
    if m.dp_parts == 7 {
        for (i, &c) in m.dp.iter().enumerate() {
            let (x, y) = ((i % crate::model::DP) as i32, (i / crate::model::DP) as i32);
            Surface::rect(s, cx - 24 + x * 4, cy - 24 + y * 4, 4, 4, c);
        }
        // the square's corners: black, the edge smooth
        ring(s, cx, cy, 24, 35, BLACK, BLACK);
        return;
    }
    disc(s, cx, cy, 24, avatar(name), BLACK);
    let mut b = [0u8; 4];
    let ch = name.chars().next().unwrap_or('?').to_ascii_uppercase();
    dots_centre(s, cx, cy - 10, ch.encode_utf8(&mut b), 3, 2, W);
}

/// A microphone, `c` on `bg`, about 24 px tall.
fn mic_glyph(s: &mut impl Surface, cx: i32, cy: i32, c: Rgb, bg: Rgb) {
    rrect(s, cx - 6, cy - 14, 12, 19, 6, c, bg);
    arc(s, cx, cy - 4, 9, 12, 0, 32768, c, None, bg);
    Surface::rect(s, cx - 1, cy + 8, 3, 6, c.rgb565());
    Surface::rect(s, cx - 6, cy + 13, 13, 3, c.rgb565());
}

// --- list
/// (Notes: taller, the tabs under the title)
const HEAD_H: i32 = if crate::TABS.is_empty() { 96 } else { 110 };
const LIST_TOP: i32 = HEAD_H + 8;
/// Notes' tabs: one bar of segments, the chosen one in the accent
const TAB_Y: i32 = 72;
const TAB_W: i32 = if crate::TABS.len() > 3 { 76 } else { 84 };
const TAB_X: i32 = C - TAB_W * crate::TABS.len() as i32 / 2;
const CARD_H: i32 = 84;
const PITCH: i32 = 94;
// --- chat
const FEED_TOP: i32 = 80;
const FEED_END: i32 = 384;
const BUBBLE_X0: i32 = 76;
const BUBBLE_X1: i32 = 390;
const LINE: i32 = 25;
/// A loading picture's bubble width, and the spinner's frame time.
const SPIN_W: i32 = 64;
const SPIN_MS: u32 = 70;
/// Widest text line in a bubble, px.
const TEXT_W: i32 = 262;
const GAP: i32 = 10;
const BTN_Y: i32 = if crate::VOICE { 416 } else { 424 };
/// the list's + button (a new chat, note, mail)
const NEW_Y: i32 = 414;
/// The filter pill's width (WhatsApp: All / Chats / Groups).
const FILTER_W: i32 = 104;
/// the sync bar: light green, a step every SYNC_MS
const SYNC: Rgb = Rgb(0x8E, 0xE6, 0xA8);
const SYNC_MS: u32 = 60;
/// The typing bubble (three dots, as WhatsApp's): its height, width.
const TYPING_H: i32 = 44;
const TYPING_W: i32 = 84;
/// Dial letters per crown detent, in 1/100s: a slow turn, a fast spin (ui.crown).
/// Moved more than this between down and up: a drag, not a tap.
const DRAG: i32 = 14;
/// The space bar under the dial's centre letter: top and height.
/// keyboard, quick replies, voice typing; WhatsApp: and a voice note
const BTN_X: [i32; 4] = if crate::VOICE { [C - 93, C - 31, C + 31, C + 93] } else { [C - 72, C, C + 72, 999] };
// --- quick replies
const Q_TOP: i32 = 100;
const Q_PITCH: i32 = 66;
// --- typing
const TYPED_MAX: usize = 100;
const KH: i32 = 58;
/// the voice typing button, right of the typed text
const MIC_X: i32 = 404;
const MIC_Y: i32 = 140;
const ROW_Y: [i32; 4] = [184, 242, 300, 358];
// --- dial
/// The two dials: `#` on the rim switches between them.
/// Held this long, a dial letter types as a capital.

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    List,
    Chat,
    Quick,
    Qwerty,
    Dial,
    /// the watch's emoji, a page of EM_PAGE at a time
    Emoji,
    /// voice typing (cmf_wp2_ui::dictate)
    Voice,
}

#[derive(Clone, Copy, PartialEq)]
enum K {
    Ch(u8),
    Shift,
    Del,
    Sym,
    Space,
    Send,
    /// to the emoji page and back
    Emoji,
    /// to the rotary keyboard
    Dial,
}

/// The emoji page: EM_COLS × EM_ROWS cells of EM_CELL px from EM_TOP, the keys row below.
const EM_COLS: usize = 6;
const EM_ROWS: usize = 3;
const EM_PAGE: usize = EM_COLS * EM_ROWS;
const EM_CELL: i32 = 58;
const EM_TOP: i32 = 166;

/// The emoji page's bottom row.
fn each_emoji_key(mut f: impl FnMut(K, i32, i32, i32)) {
    let keys = [(K::Emoji, 62), (K::Del, 52), (K::Space, 90), (K::Send, 72)];
    let mut x = C - keys.iter().map(|k| k.1).sum::<i32>() / 2;
    for (k, w) in keys {
        f(k, x, ROW_Y[3], w);
        x += w;
    }
}

/// One keyboard row: up to 10 keys `(key, width)`, centred.
struct Row {
    keys: [(K, i32); 10],
    n: usize,
}

fn chars_row(s: &[u8], w: i32) -> Row {
    let mut keys = [(K::Space, 0); 10];
    for (i, &c) in s.iter().enumerate() {
        keys[i] = (K::Ch(c), w);
    }
    Row { keys, n: s.len() }
}

fn row(r: usize, sym: bool) -> Row {
    match (r, sym) {
        (0, false) => chars_row(b"qwertyuiop", 44),
        (1, false) => chars_row(b"asdfghjkl", 44),
        (0, true) => chars_row(b"1234567890", 44),
        (1, true) => chars_row(b"@#&-+()/'", 44),
        (2, _) => {
            let mut row = chars_row(if sym { b"\"*:;!?," } else { b"zxcvbnm" }, 42);
            row.keys.copy_within(0..7, 1);
            row.keys[0] = (if sym { K::Ch(b'.') } else { K::Shift }, 46);
            row.keys[8] = (K::Del, 46);
            row.n = 9;
            row
        }
        _ => {
            let mut row = chars_row(b"", 0);
            if emoji::all().is_empty() {
                row.keys[0] = (K::Sym, 58);
                row.keys[1] = (K::Dial, 54);
                row.keys[2] = (K::Space, 104);
                row.keys[3] = (K::Send, 66);
                row.n = 4;
            } else {
                row.keys[0] = (K::Sym, 54);
                row.keys[1] = (K::Emoji, 46);
                row.keys[2] = (K::Dial, 46);
                row.keys[3] = (K::Space, 82);
                row.keys[4] = (K::Send, 58);
                row.n = 5;
            }
            row
        }
    }
}

/// Every key with its rect, for drawing and for hit tests.
fn each_key(sym: bool, mut f: impl FnMut(K, i32, i32, i32)) {
    for (r, &y) in ROW_Y.iter().enumerate() {
        let row = row(r, sym);
        let total: i32 = row.keys[..row.n].iter().map(|k| k.1).sum();
        let mut x = C - total / 2;
        for &(k, w) in &row.keys[..row.n] {
            f(k, x, y, w);
            x += w;
        }
    }
}

struct Ui {
    api: &'static Api,
    screen: Screen,
    list_scroll: i32,
    chat_scroll: i32,
    chat_max: i32,
    quick_scroll: i32,
    typed: [u8; TYPED_MAX],
    n_typed: usize,
    sym: bool,
    shift: bool,
    /// a key drawn pressed, to draw plain again at this time
    flash: Option<(K, u32)>,
    /// delete held (QWERTY, emoji): it repeats
    rep: Repeat,
    /// the emoji page shown
    em_page: usize,
    /// voice typing, and the keyboard it came from
    dict: Dictate,
    voice_from: Screen,
    /// the rotary keyboard (cmf_wp2_ui::dial)
    dial: Dial,
    motor: Motor,
    /// where a touch on a scrolling screen went down, and when
    down: Option<(i32, i32)>,
    down_at: u32,
    /// a drag up or down under way: how far it has scrolled (px)
    dragged: Option<i32>,
    /// the lift's speed carried on (kinetic scrolling), and a touch that only caught a fling (no tap)
    fling: Fling,
    caught: bool,
    /// the screen kept on while the list, a chat, a picture or an answer is still coming
    awake: Awake,
    /// WhatsApp: the message held (its menu: reactions, Reply), and the one the typing replies to
    menu: Option<u8>,
    /// the menu's second page: Delete for me / for everyone
    del: bool,
    /// Notes, Gemini: the list row held, its deletion to confirm (its id)
    doomed: Option<u8>,
    reply: Option<u8>,
    /// Gemini: a question sent, no answer yet: when, and whether it was sent again
    pending: Option<(u32, u8)>,
    /// Gemini: the phone has the question, the answer has not started
    thinking: bool,
    asked: [u8; MSG_MAX],
    asked_n: usize,
    /// Notes: the kept list is shown, the phone has not answered yet
    syncing: bool,
    /// Notes: the tab shown (notes, to-do lists, reminders)
    tab: u8,
    /// Notes: the watch's own note open (its uid); the phone got what the watch kept this run
    own_open: Option<u16>,
    /// Notes: what the keyboard asks for: 0 more of the note, 1 a new note's title, 2 its text, 3 a new title
    ask: u8,
    /// the list's filter: WhatsApp's All / Chats / Groups (its pill); Notes' All / Pinned / Lists (its row)
    filter: u8,
    /// Notes: the templates are the list (the Templates button), a note's actions are shown (held), the flags of
    /// the note being made (a list)
    tpl: bool,
    acting: Option<u16>,
    making: u8,
    own_synced: bool,
    /// WhatsApp's voice notes: the one playing; the recording under way is one (not voice typing)
    voice: voice::Voice,
    note: bool,
    /// the sync bar as drawn (0..=1000) and when it moves next
    sync_shown: i32,
    sync_at: u32,
    /// a picture loading: the spinner's next frame and its angle
    spin: (u32, u16),
    /// when the last frame was shown; the phone's messages (a chat or a picture coming in pieces) redraw at most
    /// once in FRAME_MS, the rest waits in `due` (the panel takes a frame from the buffer we draw into)
    shown_at: u32,
    due: bool,
    /// the open chat: a draw of only its header (the picture, last seen), and when its `H` came (an empty chat
    /// says so only after a while: its messages may still be coming)
    head_only: bool,
    head_at: u32,
    /// when the list was last asked for: back on the list, and every LIST_MS while it is open, the phone sends it
    /// again (new chats while the app stays open; the phone may have gone quiet meanwhile)
    list_ask: u32,
}

const LIST_MS: u32 = 30_000;

/// Chats and Mail ask for their list again; Notes keep their own, Gemini has none from the phone.
const RELIST: bool = !crate::PLAIN && !crate::ASSISTANT;
/// WhatsApp also every LIST_MS while the list is open (Mail's phone side fetches the server for each ask: on return
/// only).
const PERIODIC: bool = RELIST && matches!(crate::TITLE.as_bytes(), b"WHATSAPP");

/// The least time between two frames that messages bring.
const FRAME_MS: u32 = 80;
const EMPTY_MS: u32 = 1500;

fn main(api: &'static Api) -> i32 {
    api.own_back(true);
    // the lists and the chat scroll under the finger as it moves
    api.touch_moves(true);
    // whole frames to the panel: a list redrawn under the finger never shows half drawn (an older loader, or no
    // memory for the back buffer: drawn as before)
    let _ = api.whole_frames(true);
    // before the emoji take the icon's memory
    logo::load(app_icon_bytes());
    emoji::init(api);
    let mut ui = Ui {
        api,
        screen: Screen::List,
        list_scroll: 0,
        chat_scroll: 0,
        chat_max: 0,
        quick_scroll: 0,
        typed: [0; TYPED_MAX],
        n_typed: 0,
        sym: false,
        em_page: 0,
        dict: Dictate::new(),
        voice_from: Screen::Qwerty,
        shift: true,
        flash: None,
        rep: Repeat::new(),
        dial: Dial::new(),
        motor: Motor::new(api),
        down: None,
        down_at: 0,
        dragged: None,
        fling: Fling::new(),
        caught: false,
        awake: Awake::new(),
        menu: None,
        del: false,
        doomed: None,
        reply: None,
        pending: None,
        thinking: false,
        asked: [0; MSG_MAX],
        asked_n: 0,
        syncing: false,
        tab: 0,
        own_open: None,
        filter: 0,
        tpl: false,
        acting: None,
        making: 0,
        ask: 0,
        own_synced: false,
        voice: voice::Voice::new(),
        note: false,
        sync_shown: 0,
        sync_at: 0,
        spin: (0, 0),
        shown_at: 0,
        due: false,
        head_only: false,
        head_at: 0,
        list_ask: api.now(),
    };
    if crate::PLAIN {
        // the watch's notes at once, with or without the phone (sent to it when it answers)
        // SAFETY: one app thread
        let buf = unsafe { &mut *core::ptr::addr_of_mut!(STORE) };
        let n = api.load(buf);
        if n > 0 {
            own().load(&buf[..n as usize]);
        }
        ui.motor.mute = own().prefs & PREF_QUIET != 0;
        ui.merge();
    }
    ui.draw();
    let _ = api.send(b"R");
    // the phone may still be starting (iOS relaunching CMFX loses the first ask): ask again every 3 s until it
    // answers, at most 20 times
    const RETRY_MS: u32 = 3000;
    /// Gemini: no word of an answer after this long, ask again (once), then say the phone did not answer
    const ASK_AGAIN_MS: u32 = 5000;
    /// times a question is sent again before the watch says the phone did not answer
    const ASK_TIMES: u8 = 3;
    let mut retry: Option<(u32, u8)> = Some((api.now().wrapping_add(RETRY_MS), 20));
    let mut msg = [0u8; MSG_MAX];
    // an event read ahead while crown detents were merged
    let mut ahead: Option<cmf_wp2_app::Event> = None;
    loop {
        let now = api.now();
        let flash = ui.flash.map(|(_, t)| t.wrapping_sub(now).min(1000));
        let hold = if ui.screen == Screen::Dial { ui.dial.hold_wait(now) } else { ui.rep.wait(now) };
        let again = retry.map(|(t, _)| t.wrapping_sub(now).min(RETRY_MS));
        let asked = ui.pending.map(|(t, _)| t.wrapping_add(ASK_AGAIN_MS).wrapping_sub(now).min(ASK_AGAIN_MS));
        let spin = ui.spinning().then(|| {
            let due = ui.spin.0.wrapping_sub(now);
            if due == 0 || due > SPIN_MS {
                ui.spin_frame();
                ui.spin.0 = now.wrapping_add(SPIN_MS);
            }
            SPIN_MS
        });
        // a fling under way: its next frame (an edge, or a screen that doesn't scroll, ends it)
        if ui.fling.active() {
            let d = ui.fling.step(now);
            if !ui.scrolls() || (d != 0 && !ui.drag(d)) {
                ui.fling.stop();
            }
        }
        if ui.due && now.wrapping_sub(ui.shown_at) >= FRAME_MS {
            ui.refresh();
        }
        // (not while the picker is up: it would be replaced)
        let periodic = PERIODIC && ui.screen == Screen::List && model().picker.as_str().is_empty();
        if periodic && now.wrapping_sub(ui.list_ask) >= LIST_MS {
            ui.ask_list();
        }
        let relist = periodic
            .then(|| LIST_MS.saturating_sub(now.wrapping_sub(ui.list_ask)).max(1));
        // an empty chat: "No messages yet" once EMPTY_MS passed
        let mut empty = None;
        if ui.screen == Screen::Chat && model().n_msgs == 0 && model().headed && ui.head_at != 0 {
            let left = EMPTY_MS.saturating_sub(now.wrapping_sub(ui.head_at));
            if left == 0 {
                ui.head_at = 0;
                ui.due = true;
            } else {
                empty = Some(left);
            }
        }
        let paced = ui.due.then(|| FRAME_MS.saturating_sub(now.wrapping_sub(ui.shown_at)).max(1));
        ui.sync_step();
        let loading = ui.loading();
        ui.awake.loading(api, loading, now);
        let sync = (ui.sync_bar() && ui.screen == Screen::List).then_some(SYNC_MS);
        let wait = [ui.fling.wait(), ui.motor.wait(), flash, hold, again, asked, spin, paced, relist, sync, empty, ui.voice.wait().filter(|_| crate::VOICE)].into_iter().flatten().min().unwrap_or(u32::MAX);
        let wait = ui.dict.wait_ms(wait);
        // the right swipe is back on a keyboard (it closes it), else it is no back (only the crown press)
        api.swipe_back(matches!(ui.screen, Screen::Quick | Screen::Qwerty | Screen::Dial | Screen::Emoji | Screen::Voice));
        let mut e = match ahead.take() {
            Some(e) => Some(e),
            None => api.event(wait),
        };
        // crown detents queued while the last frame was drawn become one step: no backlog, no stutter
        if let Some(c) = e.as_mut().filter(|c| c.kind == CROWN && ui.screen != Screen::Dial) {
            while let Some(n) = api.event(0) {
                if n.kind == CROWN && (n.delta > 0) == (c.delta > 0) {
                    c.delta = c.delta.saturating_add(n.delta);
                } else {
                    ahead = Some(n);
                    break;
                }
            }
        }
        ui.motor.update();
        if let Some((t, left)) = retry {
            if api.now().wrapping_sub(t) as i32 >= 0 {
                let _ = api.send(b"R");
                retry = (left > 1).then(|| (api.now().wrapping_add(RETRY_MS), left - 1));
            }
        }
        if let Some((t, again)) = ui.pending {
            if api.now().wrapping_sub(t) >= ASK_AGAIN_MS {
                if again < ASK_TIMES {
                    // the phone may have been asleep and lost it (iOS relaunching CMFX): again
                    let _ = api.send(&ui.asked[..ui.asked_n]);
                    ui.pending = Some((api.now(), again + 1));
                } else {
                    ui.pending = None;
                    let mut m = [0u8; 64];
                    let t = b"No answer from the phone. Is CMFX open?";
                    m[..3].copy_from_slice(&[b'A', 0, 0]);
                    let n = t.len().min(61);
                    m[3..3 + n].copy_from_slice(&t[..n]);
                    model().apply(&m[..3 + n]);
                    ui.motor.play(haptic::DOUBLE);
                    if ui.screen == Screen::Chat {
                        ui.draw();
                    }
                }
            }
        }
        if let Some((k, t)) = ui.flash {
            if api.now().wrapping_sub(t) as i32 >= 0 {
                ui.flash = None;
                if matches!(ui.screen, Screen::Qwerty | Screen::Emoji) {
                    ui.draw_key(k, false);
                    api.show();
                }
            }
        }
        if ui.screen == Screen::Dial {
            // held: the letter becomes a capital (shown in the middle), or delete repeats
            let a = ui.dial.tick(&mut Dot(api), api.now());
            ui.dial_act(a);
        } else if ui.rep.due(api.now()) {
            if ui.n_typed == 0 {
                ui.rep.stop();
            } else {
                ui.motor.play(haptic::TICK);
                ui.typed_again(K::Del);
            }
        }
        if ui.dict.active() {
            let o = ui.dict.tick(api);
            ui.voice_out(o);
        }
        if crate::VOICE && ui.voice.tick(api) && ui.screen == Screen::Chat {
            // the note ended: its bubble's play button again
            ui.refresh();
        }
        let Some(e) = e else { continue };
        if e.kind == TOUCH_UP {
            ui.rep.stop();
        }
        match e.kind {
            TOUCH_UP if ui.screen == Screen::Dial => {
                let a = ui.dial.up(&mut Dot(api), e.x as i32, e.y as i32);
                ui.dial_act(a);
            }
            BUTTON => {
                ui.motor.off();
                ui.dial.cancel();
                match ui.screen {
                    Screen::List if crate::DELETE && ui.doomed.take().is_some() => ui.draw(),
                    Screen::List if crate::PLAIN && ui.acting.take().is_some() => ui.draw(),
                    Screen::List if crate::PLAIN && core::mem::take(&mut ui.tpl) => {
                        ui.merge();
                        ui.draw()
                    }
                    Screen::List if !model().picker.as_str().is_empty() => {
                        // out of the picker: the usual list
                        ui.ask_list();
                        ui.list_scroll = 0;
                        ui.draw();
                    }
                    Screen::List => {
                        if crate::PLAIN {
                            save_own(api);
                        }
                        return 0;
                    }
                    Screen::Chat if ui.menu.take().is_some() => {
                        ui.del = false;
                        ui.draw()
                    }
                    Screen::Chat => ui.go(Screen::List),
                    // Notes: a new note given up before its title goes; after it, its page
                    Screen::Quick | Screen::Qwerty | Screen::Dial if crate::PLAIN && core::mem::take(&mut ui.ask) == 1 => {
                        ui.n_typed = 0;
                        ui.go(Screen::List)
                    }
                    Screen::Quick | Screen::Qwerty | Screen::Dial => ui.go(Screen::Chat),
                    Screen::Emoji => ui.go(Screen::Qwerty),
                    Screen::Voice => {
                        let o = ui.dict.cancel(api);
                        ui.voice_out(o);
                    }
                }
            }
            PAUSE => {
                ui.motor.off();
                // the loader drops the sound while paused: the note stops
                if crate::VOICE {
                    ui.voice.stop(api);
                }
                // the loader stops the mic while paused: dictation ends with it
                if ui.dict.active() {
                    let o = ui.dict.cancel(api);
                    ui.voice_out(o);
                }
                if crate::PLAIN {
                    save_own(api);
                }
                loop {
                    match api.event(u32::MAX) {
                        Some(e) if e.kind == RESUME => break,
                        Some(e) if e.kind == BUTTON => return 0,
                        _ => {}
                    }
                }
            }
            CROWN => ui.crown(e.delta),
            TOUCH_DOWN if ui.scrolls() => {
                ui.down = Some((e.x as i32, e.y as i32));
                ui.down_at = api.now();
                ui.dragged = None;
                // a touch stops a fling where it is (and is no tap)
                ui.caught = ui.fling.active();
                ui.fling.reset();
                ui.fling.track(api.now(), e.y as i32);
            }
            // up or down (not across: a swipe replies), the screen goes with the finger; the emoji turn at the lift
            TOUCH_MOVE if ui.scrolls() && ui.screen != Screen::Emoji => {
                if let Some((x, y)) = ui.down {
                    let (dx, dy) = (e.x as i32 - x, e.y as i32 - y);
                    ui.fling.track(api.now(), e.y as i32);
                    if ui.dragged.is_some() || (dy.abs() > DRAG && dy.abs() >= dx.abs()) {
                        ui.drag(dy - ui.dragged.unwrap_or(0));
                        ui.dragged = Some(dy);
                    }
                }
            }
            TOUCH_UP if ui.scrolls() => {
                if let Some(done) = ui.dragged.take() {
                    // the rest of the way to the lift; never a tap, a hold or a swipe
                    if let Some((_, y)) = ui.down.take().filter(|_| (e.x, e.y) != (0, 0)) {
                        ui.fling.track(api.now(), e.y as i32);
                        ui.drag(e.y as i32 - y - done);
                    }
                    // the finger's speed goes on (not the emoji pages: a page a drag)
                    if ui.screen != Screen::Emoji {
                        ui.fling.release(api.now());
                    }
                } else if core::mem::take(&mut ui.caught) {
                    // the touch stopped a fling: no tap
                    ui.down = None;
                } else if let Some((x, y)) = ui.down.take() {
                    let (dx, dy) = (e.x as i32 - x, e.y as i32 - y);
                    let held = api.now().wrapping_sub(ui.down_at) > 450 && dy.abs() <= DRAG && dx.abs() <= DRAG;
                    // either way across (right to left as WhatsApp on the phone, or left to right)
                    let swipe = dx.abs() > 70 && dy.abs() < 50;
                    let at = if crate::VOICE && ui.screen == Screen::Chat && ui.menu.is_none() && (held || swipe) {
                        ui.msg_at(y)
                    } else {
                        None
                    };
                    // Notes, Gemini: a list row held asks to delete it
                    let row = if crate::DELETE && held && ui.screen == Screen::List && ui.doomed.is_none() && model().picker.as_str().is_empty() {
                        ui.row_at(y)
                    } else {
                        None
                    };
                    if let Some(id) = row {
                        ui.motor.play(haptic::TICK);
                        match ui.own_uid(id).filter(|_| crate::PLAIN && !ui.tpl) {
                            // the watch's note: its actions
                            Some(uid) => ui.acting = Some(uid),
                            None if crate::PLAIN && id >= NEW_LIST => {}
                            None => ui.doomed = Some(id),
                        }
                        ui.draw();
                    } else if let Some(i) = at {
                        // WhatsApp: a swipe across replies to it, a hold opens its menu
                        if swipe {
                            ui.reply_to(i);
                        } else {
                            ui.motor.play(haptic::TICK);
                            ui.menu = Some(i);
                            ui.draw();
                        }
                    } else if dy.abs() > DRAG {
                        ui.drag(dy);
                    } else if dx.abs() <= DRAG {
                        // (a swipe across that wasn't a reply: nothing)
                        ui.tap(x, y);
                    }
                }
            }
            TOUCH_DOWN => ui.tap(e.x as i32, e.y as i32),
            MESSAGE => {
                retry = None;
                let waiting = ui.pending.is_some() || ui.thinking;
                // any message: the phone is there (no asking again); Gemini's own words: the answer has started
                ui.pending = None;
                let mut answer = false;
                let (mut list, mut chat, mut head) = (false, false, false);
                if crate::PLAIN && !ui.own_synced {
                    // the phone is there: what it lacks of the watch's notes, and which the watch keeps
                    ui.own_synced = true;
                    own().sync(|m| {
                        let _ = api.send(m);
                    });
                }
                while let Some(m) = api.recv(&mut msg) {
                    if let Some(o) = ui.dict.message(m) {
                        ui.voice_out(o);
                        continue;
                    }
                    if crate::VOICE && ui.voice.message(m) {
                        continue;
                    }
                    if m.first() == Some(&b'T') || (m.first() == Some(&b'A') && m.get(1) == Some(&0)) {
                        answer = true;
                    }
                    if crate::PLAIN {
                        if let Some(uid) = own().message(m) {
                            // the phone has it, has it as edited there, or deleted it
                            if ui.own_open == Some(uid) && ui.screen == Screen::Chat {
                                if own().items(uid) == 0 {
                                    ui.own_open = None;
                                    ui.go(Screen::List);
                                } else if m[0] == b'u' {
                                    ui.show_own(uid);
                                    chat = true;
                                }
                            }
                            ui.merge();
                            list = true;
                            continue;
                        }
                        if matches!(m.first(), Some(b'L' | b'C')) {
                            phone_row(m);
                            ui.merge();
                            list = true;
                            continue;
                        }
                    }
                    if m.first() == Some(&b'H') {
                        ui.head_at = api.now();
                    }
                    if matches!(m.first(), Some(b'P' | b'W' | b'G' | b'H')) {
                        // the online dot and the title (Notes: a new note's, once named) are in the header
                        head = true;
                    }
                    if m.first() == Some(&b'K') && m.len() > 1 {
                        // a picker answers a row tapped or a search typed (WhatsApp's contacts, Gemini's models):
                        // its list, from the top, whatever screen that left
                        if ui.screen != Screen::List {
                            ui.screen = Screen::List;
                            ui.go(Screen::List);
                        }
                        ui.list_scroll = 0;
                    }
                    let typing = model().typing;
                    let e = model().apply(m);
                    if model().typing != typing {
                        // typing… under the name, the dots in the feed
                        head = true;
                    }
                    match e {
                        Effect::List => list = true,
                        Effect::Chat => chat = true,
                        Effect::Buzz(_) => ui.motor.play(haptic::DOUBLE),
                        Effect::None => {}
                    }
                }
                ui.thinking = waiting && !answer;
                if waiting && answer {
                    // the answer is coming: the header says Gemini again
                    if ui.screen == Screen::Chat {
                        ui.draw();
                    }
                } else if ui.screen == Screen::Chat && (head || chat) {
                    if head {
                        // the picture or last seen: the header alone
                        ui.head_only = true;
                        ui.draw();
                    }
                    if chat {
                        // the newest come first (the phone sends them so): the chat grows upwards
                        if api.now().wrapping_sub(ui.shown_at) >= FRAME_MS {
                            ui.refresh();
                        } else {
                            ui.due = true;
                        }
                    }
                } else if list && ui.screen == Screen::List {
                    if api.now().wrapping_sub(ui.shown_at) >= FRAME_MS {
                        ui.refresh();
                    } else {
                        ui.due = true;
                    }
                }
            }
            _ => {}
        }
    }
}

/// A dotted rule across the panel at `y`.
fn rule(s: &mut impl Surface, y: i32) {
    let (x0, x1) = chord(y, y + 2, 40);
    let mut x = x0;
    while x < x1 {
        Surface::rect(s, x, y, 2, 2, DIM);
        x += 8;
    }
}

impl Ui {
    /// The phone's list again (`R`: it answers with the chats as they are now).
    fn ask_list(&mut self) {
        model().picker.set(b"");
        self.list_ask = self.api.now();
        let _ = self.api.send(b"R");
    }

    /// Notes' list: the phone's rows, with the watch's notes after the + (under Notes) and a row to clean up storage.
    fn merge(&mut self) {
        if !crate::PLAIN {
            return;
        }
        let (m, p, o) = (model(), phone(), own());
        let mut n = 0;
        let put = |c: Chat, n: &mut usize| {
            if *n < ROWS {
                model().chats[*n] = c;
                *n += 1;
            }
        };
        let notes = self.tab == 0 && m.picker.as_str().is_empty();
        let row = |id: u8, name: &[u8], preview: &[u8], n: &mut usize| {
            let mut c = NO_CHAT;
            c.id = id;
            c.name.set(name);
            c.preview.set(preview);
            put(c, n);
        };
        if self.tpl {
            // the Templates button: each a new note like it
            let (uids, k) = o.templates();
            for (i, &uid) in uids[..k].iter().enumerate() {
                let l = o.item(uid, 1).unwrap_or(b"");
                row(TPL_ID + i as u8, o.item(uid, 0).unwrap_or(b""), l.strip_prefix(own::TODO).unwrap_or(l), &mut n);
            }
            m.n_chats = n;
            return;
        }
        if self.tab == SETTINGS_TAB {
            let pr = o.prefs;
            let on = |bit: u8| -> &[u8] { if pr & bit != 0 { b"Off" } else { b"On" } };
            row(SET_ID, b"Sort notes", [&b"Newest first"[..], b"Oldest first", b"A to Z"][usize::from(pr & PREF_SORT).min(2)], &mut n);
            row(SET_ID + 1, b"Previews", on(PREF_NO_PREVIEW), &mut n);
            row(SET_ID + 2, b"Ask before deleting", on(PREF_NO_CONFIRM), &mut n);
            row(SET_ID + 3, b"Haptics", on(PREF_QUIET), &mut n);
            let mut t = [0u8; 40];
            let k = join(&mut t, &[cmf_wp2_ui::text::int(o.templates().1 as i32, &mut [0; 11]).as_bytes(), b" saved \xC2\xB7 Reset"]);
            row(SET_ID + 4, b"Templates", &t[..k], &mut n);
            let k = join(&mut t, &[cmf_wp2_ui::text::int(o.count() as i32 - o.templates().1 as i32, &mut [0; 11]).as_bytes(), b" notes, ",
                cmf_wp2_ui::text::int(((o.bytes() + 1023) / 1024) as i32, &mut [0; 11]).as_bytes(), b" KB \xC2\xB7 Clean up"]);
            row(CLEAN_ID, b"Watch storage", &t[..k], &mut n);
            m.n_chats = n;
            return;
        }
        for c in p.0[..p.1].iter().filter(|c| c.unread == NEW_ROW && !(notes && c.id != NEW_NOTE)) {
            put(*c, &mut n);
        }
        if notes {
            if !p.0[..p.1].iter().any(|c| c.unread == NEW_ROW && c.id == NEW_NOTE) {
                let mut c = NO_CHAT;
                (c.id, c.unread) = (NEW_NOTE, NEW_ROW);
                c.name.set(b"New note");
                put(c, &mut n);
            }
            // + a list, + from a template (the buttons beside New note)
            for (id, t) in [(NEW_LIST, &b"New list"[..]), (TEMPLATES, b"Templates")] {
                let mut c = NO_CHAT;
                (c.id, c.unread) = (id, NEW_ROW);
                c.name.set(t);
                put(c, &mut n);
            }
            let (uids, k) = o.uids();
            if k > 0 {
                row(FILTER_ROW, [&b"Showing all notes"[..], b"Showing pinned", b"Showing lists"][usize::from(self.filter % 3)], b"Tap for all, pinned, lists", &mut n);
            }
            // pinned first, then as Settings sorts them (uids: newest first)
            let pr = o.prefs;
            let mut order = [0usize; own::MAX_NOTES];
            let mut k2 = 0;
            for i in 0..k {
                let f = o.flags(uids[i]);
                if (self.filter == 1 && f & own::PIN == 0) || (self.filter == 2 && f & own::LIST == 0) {
                    continue;
                }
                order[k2] = i;
                k2 += 1;
            }
            let before = |a: usize, b: usize| -> bool {
                let (fa, fb) = (o.flags(uids[a]) & own::PIN, o.flags(uids[b]) & own::PIN);
                if fa != fb {
                    return fa > fb;
                }
                match pr & PREF_SORT {
                    1 => a > b,
                    2 => {
                        let low = |u: u16| o.item(u, 0).unwrap_or(b"").iter().map(u8::to_ascii_lowercase);
                        low(uids[a]).lt(low(uids[b]))
                    }
                    _ => a < b,
                }
            };
            for x in 1..k2 {
                let mut y = x;
                while y > 0 && before(order[y], order[y - 1]) {
                    order.swap(y, y - 1);
                    y -= 1;
                }
            }
            for &i in &order[..k2] {
                let uid = uids[i];
                let mut t = [0u8; 40];
                let preview: &[u8] = if pr & PREF_NO_PREVIEW != 0 {
                    b""
                } else if o.flags(uid) & own::LIST != 0 {
                    // a checklist: how far it is
                    let (mut done, mut all) = (0, 0);
                    for j in 1..o.items(uid) {
                        let l = o.item(uid, j).unwrap_or(b"");
                        all += 1;
                        done += i32::from(l.starts_with(own::DONE));
                    }
                    let k = join(&mut t, &[cmf_wp2_ui::text::int(done, &mut [0; 11]).as_bytes(), b"/", cmf_wp2_ui::text::int(all, &mut [0; 11]).as_bytes(), b" done"]);
                    &t[..k]
                } else if !o.synced(uid) {
                    b"Not synced yet"
                } else {
                    o.item(uid, 1).unwrap_or(b"No text yet")
                };
                row(OWN_ID + i as u8, o.item(uid, 0).filter(|t| !t.is_empty()).unwrap_or(b"Untitled"), preview, &mut n);
            }
        }
        for c in p.0[..p.1].iter().filter(|c| c.unread != NEW_ROW) {
            put(*c, &mut n);
        }
        m.n_chats = n;
    }

    /// The watch's note behind list id `id`.
    fn own_uid(&self, id: u8) -> Option<u16> {
        let (base, (uids, k)) = if id >= TPL_ID { (TPL_ID, own().templates()) } else { (OWN_ID, own().uids()) };
        id.checked_sub(base).map(usize::from).filter(|&i| i < k).map(|i| uids[i])
    }

    /// Notes: what's sent for the watch's notes (an item changed), saved, the list again.
    fn own_sync(&mut self) {
        let api = self.api;
        own().sync(|m| {
            let _ = api.send(m);
        });
        self.own_changed();
    }

    /// Notes: a checklist line ticked or unticked (item k of note uid).
    fn tick_own(&mut self, uid: u16, k: usize) {
        let mut b = [0u8; own::ITEM_MAX];
        let t = own().item(uid, k).unwrap_or(b"");
        let (on, rest) = if let Some(r) = t.strip_prefix(own::TODO) { (true, r) } else { (false, t.strip_prefix(own::DONE).unwrap_or(t)) };
        let n = join(&mut b, &[if on { own::DONE } else { own::TODO }, rest]);
        own().set_item(uid, k, &b[..n]);
        self.own_sync();
        self.show_own(uid);
        self.motor.play(if on { haptic::DONE } else { haptic::TICK });
        self.refresh();
    }

    /// Notes: a note made a checklist (each line to do) or a checklist a note (the boxes gone).
    fn convert_own(&mut self, uid: u16) {
        let o = own();
        let f = o.flags(uid);
        let to_list = f & own::LIST == 0;
        let mut b = [0u8; own::ITEM_MAX];
        for k in 1..o.items(uid) {
            let t = o.item(uid, k).unwrap_or(b"");
            let boxed = t.starts_with(own::TODO) || t.starts_with(own::DONE);
            let n = match (to_list, boxed) {
                (true, false) => join(&mut b, &[own::TODO, t]),
                (false, true) => join(&mut b, &[&t[4..]]),
                _ => continue,
            };
            o.set_item(uid, k, &b[..n]);
        }
        o.set_flags(uid, f ^ own::LIST);
        self.own_sync();
    }

    /// Notes: the Templates button's first ones, when there are none yet (or Settings' Reset: the saved ones go).
    fn seed_templates(&mut self, reset: bool) {
        let o = own();
        if !reset && o.prefs & PREF_SEEDED != 0 {
            return;
        }
        if reset {
            loop {
                let (t, k) = o.templates();
                if k == 0 {
                    break;
                }
                o.delete(t[0]);
            }
        }
        for (title, f, lines) in DEFAULT_TEMPLATES {
            let Some(uid) = o.create(title.as_bytes()) else { break };
            o.set_flags(uid, f | own::TEMPLATE);
            for l in lines {
                o.append(uid, l.as_bytes());
            }
        }
        o.prefs |= PREF_SEEDED;
        self.own_changed();
    }

    /// Notes: a Settings row tapped: the next of its choices.
    fn setting(&mut self, k: u8) {
        let o = own();
        match k {
            0 => o.prefs = (o.prefs & !PREF_SORT) | ((o.prefs & PREF_SORT) + 1) % 3,
            1 => o.prefs ^= PREF_NO_PREVIEW,
            2 => o.prefs ^= PREF_NO_CONFIRM,
            3 => o.prefs ^= PREF_QUIET,
            _ => self.seed_templates(true),
        }
        o.dirty = true;
        self.motor.mute = o.prefs & PREF_QUIET != 0;
        self.motor.play(haptic::TICK);
        self.own_changed();
        self.draw();
    }

    /// Notes: a note's actions (held in the list): Pin, its colour, a list or a note, kept as a template, Delete.
    fn draw_acting(&mut self, uid: u16) {
        let mut s = Dot(self.api);
        Surface::rect(&mut s, 0, 0, 466, 466, 0);
        let o = own();
        let f = o.flags(uid);
        let (t, _) = font::clip(core::str::from_utf8(o.item(uid, 0).unwrap_or(b"")).unwrap_or(""), 280);
        centre(&mut s, C, 66, t, ACCENT.rgb565());
        let mut c = [0u8; 24];
        let k = join(&mut c, &[b"Colour: ", COLOUR_NAMES[colour_of(f)].as_bytes()]);
        let rows = [
            if f & own::PIN != 0 { "Unpin" } else { "Pin to top" },
            core::str::from_utf8(&c[..k]).unwrap_or(""),
            if f & own::LIST != 0 { "Make a note" } else { "Make a checklist" },
            "Save as template",
            "Delete",
        ];
        for (k, t) in rows.iter().enumerate() {
            let y = ACT_Y + k as i32 * ACT_PITCH;
            rrect(&mut s, C - 130, y, 260, ACT_PITCH - 10, (ACT_PITCH - 10) / 2, if k == 4 { RED } else { KEYC }, BLACK);
            if k == 1 {
                disc(&mut s, C - 100, y + (ACT_PITCH - 10) / 2, 10, COLOURS[colour_of(f)], KEYC);
            }
            centre(&mut s, C, y + 13, t, W);
        }
    }

    fn acting_tap(&mut self, uid: u16, y: i32) {
        let k = (y - ACT_Y).div_euclid(ACT_PITCH);
        let o = own();
        let f = o.flags(uid);
        self.motor.play(haptic::TICK);
        match k {
            0 => o.set_flags(uid, f ^ own::PIN),
            1 => o.set_flags(uid, (f & !(7 << own::COLOUR_SHIFT)) | (((colour_of(f) + 1) % COLOURS.len()) as u8) << own::COLOUR_SHIFT),
            2 => self.convert_own(uid),
            3 => {
                let ok = o.copy(uid, own::TEMPLATE | (f & own::LIST)).is_some();
                self.motor.play(if ok { haptic::DONE } else { haptic::DOUBLE });
                self.acting = None;
            }
            4 => {
                self.acting = None;
                if o.prefs & PREF_NO_CONFIRM != 0 {
                    o.delete(uid);
                    self.motor.play(haptic::DONE);
                } else {
                    let (uids, n) = o.uids();
                    if let Some(i) = uids[..n].iter().position(|&u| u == uid) {
                        self.doomed = Some(OWN_ID + i as u8);
                    }
                }
            }
            _ => {
                if y < ACT_Y {
                    return;
                }
                self.acting = None;
            }
        }
        self.own_changed();
        self.list_scroll = self.list_scroll.min(self.list_max());
        self.draw();
    }

    /// The watch's note `uid` into the open chat.
    fn show_own(&mut self, uid: u16) {
        let o = own();
        let (uids, k) = o.uids();
        let Some(i) = uids[..k].iter().position(|&u| u == uid) else { return };
        let mut b = [0u8; 3 + own::ITEM_MAX];
        let t = o.item(uid, 0).unwrap_or(&[]);
        b[..2].copy_from_slice(&[b'H', OWN_ID + i as u8]);
        b[2..2 + t.len()].copy_from_slice(t);
        model().apply(&b[..2 + t.len()]);
        for j in 1..o.items(uid) {
            let t = o.item(uid, j).unwrap_or(&[]);
            // a checklist's line: its box (kind 3 to do, 4 done), not its `[ ] `
            let (kind, t) = match (t.strip_prefix(own::TODO), t.strip_prefix(own::DONE)) {
                (Some(r), _) => (3, r),
                (_, Some(r)) => (4, r),
                _ => (0, t),
            };
            b[..3].copy_from_slice(&[b'A', 0, kind]);
            b[3..3 + t.len()].copy_from_slice(t);
            model().apply(&b[..3 + t.len()]);
        }
        self.head_at = self.api.now();
        self.own_open = Some(uid);
    }

    /// The open note of the watch's renamed: kept, sent to the phone again (its title is its item 0), shown.
    fn rename_own(&mut self, title: &[u8]) {
        let Some(uid) = self.own_open else { return };
        let api = self.api;
        if own().set_title(uid, title) {
            own().ask(uid, 0, |m| {
                let _ = api.send(m);
            });
            self.own_changed();
            self.show_own(uid);
            self.motor.play(haptic::DONE);
        } else {
            self.motor.play(haptic::DOUBLE);
        }
        self.go(Screen::Chat);
    }

    /// Typed into a note of the watch's: a new one's title, a line, or "• Delete note".
    fn write_own(&mut self, id: u8, text: &[u8]) {
        let api = self.api;
        let send = |m: &[u8]| {
            let _ = api.send(m);
        };
        let o = own();
        let full = match self.own_open {
            _ if text.starts_with("\u{2022} ".as_bytes()) && text != "\u{2022} Delete note".as_bytes() => false,
            None if id == NEW_NOTE => match o.create(text) {
                Some(uid) => {
                    o.set_flags(uid, core::mem::take(&mut self.making));
                    o.ask(uid, 0, send);
                    self.show_own(uid);
                    false
                }
                None => true,
            },
            Some(uid) if text == "\u{2022} Delete note".as_bytes() => {
                o.delete(uid);
                o.sync(|m| if m[0] == b'z' { send(m) });
                self.own_open = None;
                self.own_changed();
                self.motor.play(haptic::DONE);
                return self.go(Screen::List);
            }
            Some(uid) => {
                // a checklist's line: one more to do
                let mut b = [0u8; own::ITEM_MAX];
                let list = o.flags(uid) & own::LIST != 0 && !text.starts_with(own::TODO) && !text.starts_with(own::DONE);
                let n = join(&mut b, &[if list { own::TODO } else { b"" }, text]);
                match o.append(uid, &b[..n]) {
                    Some(k) => {
                        o.ask(uid, k, send);
                        self.show_own(uid);
                        false
                    }
                    None => true,
                }
            }
            None => false,
        };
        if full {
            model().apply(b"A\0\0The watch's storage is full: clean it up on the list");
            self.motor.play(haptic::DOUBLE);
        } else {
            self.motor.play(haptic::DONE);
        }
        self.own_changed();
        self.go(Screen::Chat);
    }

    /// The watch's notes changed here: saved, the list again.
    fn own_changed(&mut self) {
        save_own(self.api);
        self.merge();
    }

    fn go(&mut self, to: Screen) {
        if crate::VOICE && to == Screen::List {
            self.voice.stop(self.api);
        }
        if crate::VOICE && matches!(to, Screen::List | Screen::Chat) && self.reply.take().is_some() {
            // the typing that was a reply went: the next message is not one
            let _ = self.api.send(&[b'y', 255]);
        }
        self.menu = None;
        self.del = false;
        self.doomed = None;
        // a touch from the screen before (the swipe that went back) is not a tap on this one
        self.down = None;
        if RELIST && to == Screen::List && self.screen != Screen::List {
            self.ask_list();
        }
        self.screen = to;
        self.rep.stop();
        // the status bar's clock sits on the rotary keyboard's top letter
        self.api.status_bar(to != Screen::Dial);
        match to {
            Screen::Chat => self.chat_scroll = 0,
            Screen::Quick => self.quick_scroll = 0,
            Screen::Emoji => self.flash = None,
            Screen::Voice => {}
            Screen::Qwerty | Screen::Dial => {
                self.sym = false;
                self.shift = self.n_typed == 0;
                self.flash = None;
                self.dial.shift = self.shift;
                self.dial.cancel();
            }
            Screen::List => {}
        }
        self.draw();
    }

    fn draw(&mut self) {
        let mut s = Dot(self.api);
        // the list and a chat clear each part as they draw it (heading, cards or feed, buttons): no frame of a
        // black panel, which flickers
        if !matches!(self.screen, Screen::List | Screen::Chat) {
            Surface::rect(&mut s, 0, 0, 466, 466, 0);
        }
        self.due = false;
        match self.screen {
            Screen::List if let Some(id) = self.doomed.filter(|_| crate::DELETE) => self.draw_doomed(id),
            Screen::List if let Some(uid) = self.acting.filter(|_| crate::PLAIN) => self.draw_acting(uid),
            Screen::List => self.draw_list(),
            Screen::Chat => self.draw_chat(),
            Screen::Quick => self.draw_quick(),
            Screen::Qwerty => self.draw_qwerty(),
            Screen::Dial => self.draw_dial(),
            Screen::Emoji => self.draw_emoji(),
            Screen::Voice => self.dict.draw(&mut s),
        }
        self.api.show();
        self.shown_at = self.api.now();
    }

    // --- list

    fn list_max(&self) -> i32 {
        // room under the last card for the + button
        let room = if self.news().1 > 0 { 70 } else { 0 };
        (self.vis().1 as i32 * PITCH + room - (466 - LIST_TOP - 30)).max(0)
    }

    /// The rows drawn as cards, in order: not the new-chat row (the + button), not the sync line (the bar).
    fn vis(&self) -> ([usize; ROWS], usize) {
        let m = model();
        let mut v = [0; ROWS];
        let mut n = 0;
        for (i, c) in m.chats[..m.n_chats].iter().enumerate() {
            if c.unread != NEW_ROW && !is_sync(c) {
                v[n] = i;
                n += 1;
            }
        }
        (v, n)
    }

    /// The new-chat rows' ids (New chat, New mail; Notes: note, to-do list, reminder), the buttons at the bottom;
    /// none in a picker.
    fn news(&self) -> ([u8; 3], usize) {
        let m = model();
        let mut v = [0; 3];
        let mut n = 0;
        if m.picker.as_str().is_empty() {
            for c in m.chats[..m.n_chats].iter().filter(|c| c.unread == NEW_ROW).take(3) {
                v[n] = c.id;
                n += 1;
            }
        }
        (v, n)
    }

    /// The k-th button's centre (left of the filter pill, with one).
    fn new_x(k: usize, n: usize) -> i32 {
        C + (2 * k as i32 - n as i32 + 1) * 33 - if crate::FILTERS.is_empty() { 0 } else { FILTER_W / 2 + 6 }
    }

    /// WhatsApp's filter pill (All / Chats / Groups) right of the + buttons: its box, none in a picker.
    fn filter_box(&self) -> Option<(i32, i32, i32, i32)> {
        let (_, n) = self.news();
        (!crate::FILTERS.is_empty() && n > 0).then(|| (Self::new_x(n - 1, n) + 40, NEW_Y - 24, FILTER_W, 48))
    }

    /// Waiting for the phone: the list or the open chat not here yet, the catch-up, a picture, an answer.
    fn loading(&self) -> bool {
        let m = model();
        self.sync_bar()
            || self.spinning()
            || self.pending.is_some()
            || self.thinking
            || (!crate::PLAIN && self.screen == Screen::List && m.n_chats == 0)
            || (self.screen == Screen::Chat && m.n_msgs == 0 && !m.headed)
    }

    fn sync_bar(&self) -> bool {
        let m = model();
        m.picker.as_str().is_empty() && m.chats[..m.n_chats].iter().any(is_sync)
    }

    /// The buttons at the bottom, over the cards: +, then a ticked box (a to-do list), a clock (a reminder).
    fn new_button(&self, s: &mut impl Surface) {
        let (ids, n) = self.news();
        for k in 0..n {
            let x = Self::new_x(k, n);
            let y = NEW_Y;
            disc(s, x, y, 32, BLACK, BLACK);
            disc(s, x, y, 28, ACCENT, BLACK);
            match k {
                0 => {
                    Surface::rect(s, x - 11, y - 2, 22, 4, 0);
                    Surface::rect(s, x - 2, y - 11, 4, 22, 0);
                }
                k => icon(s, if crate::PLAIN && ids[k] == TEMPLATES { 4 } else { k as u8 }, x, y, BLACK, ACCENT),
            }
        }
        if let Some((x, y, w, h)) = self.filter_box() {
            // the filter: its name, a dot each for the choices (the chosen one lit)
            // the filter: an icon a choice (all, one person, two people), the chosen one lit
            rrect(s, x - 4, y - 4, w + 8, h + 8, (h + 8) / 2, BLACK, BLACK);
            rrect(s, x, y, w, h, h / 2, KEYC, BLACK);
            let n = crate::FILTERS.len() as i32;
            let sw = w / n;
            for i in 0..n {
                let lit = i == i32::from(self.filter);
                let (cx, cy) = (x + sw * i + sw / 2, y + h / 2);
                let (ink, bg) = if lit { (BLACK, ACCENT) } else { (Rgb(0xC8, 0xC8, 0xC8), KEYC) };
                if lit {
                    rrect(s, x + sw * i + 3, y + 3, sw - 6, h - 6, (h - 6) / 2, ACCENT, KEYC);
                }
                match i {
                    0 => {
                        // all: four chats
                        for (dx, dy) in [(-5, -5), (5, -5), (-5, 5), (5, 5)] {
                            disc(s, cx + dx, cy + dy, 3, ink, bg);
                        }
                    }
                    1 => person(s, cx, cy, ink, bg),
                    _ => {
                        person(s, cx - 5, cy - 1, ink, bg);
                        person(s, cx + 6, cy + 1, ink, bg);
                    }
                }
            }
        }
    }

    /// The sync bar under the title, light green, filling (`sync_shown`).
    fn draw_sync(&self, s: &mut impl Surface) {
        let (x, y, w, h) = (C - 90, 76, 180, 8);
        Surface::rect(s, x - 2, y - 2, w + 4, h + 4, 0);
        rrect(s, x, y, w, h, h / 2, Rgb(0x1C, 0x3A, 0x28), BLACK);
        let f = (w * self.sync_shown / 1000).max(h);
        rrect(s, x, y, f, h, h / 2, SYNC, Rgb(0x1C, 0x3A, 0x28));
    }

    /// The bar a step on: quickly to what the phone said, then creeping on while it works. true: drawn.
    fn sync_step(&mut self) -> bool {
        let now = self.api.now();
        if !self.sync_bar() || self.screen != Screen::List || now.wrapping_sub(self.sync_at) as i32 <= 0 {
            return false;
        }
        self.sync_at = now.wrapping_add(SYNC_MS);
        let goal = i32::from(model().sync) * 10;
        let next = if self.sync_shown < goal { self.sync_shown + ((goal - self.sync_shown) / 6).max(4) } else { (self.sync_shown + 2).min(goal.max(900)) };
        if next == self.sync_shown {
            return false;
        }
        self.sync_shown = next;
        let mut s = Dot(self.api);
        self.draw_sync(&mut s);
        self.api.show();
        true
    }

    /// The open chat shows the typing bubble (WhatsApp's chat, its menu shut).
    fn typing_shown(&self) -> bool {
        crate::VOICE && self.screen == Screen::Chat && self.menu.is_none() && model().typing > 0
    }

    fn draw_list(&self) {
        self.list_cards();
        let mut s = Dot(self.api);
        // the heading over whatever scrolled under it, and the scroll dots on the right rim
        Surface::rect(&mut s, 0, 0, 466, HEAD_H, 0);
        let picker = model().picker.as_str();
        logo::title(&mut s, 30, if !picker.is_empty() { picker } else if crate::PLAIN && self.tpl { "Templates" } else if let Some(t) = crate::TABS.get(usize::from(self.tab)) { t } else { crate::NAME }, ACCENT);
        self.unread_line(&mut s);
        self.scroll_dots(self.list_scroll, self.list_max());
    }

    /// Notes' tabs: Notes | To-do | Reminders, connected, the chosen one filled.
    fn tabs(&self, s: &mut Dot) {
        let n = crate::TABS.len() as i32;
        rrect(s, TAB_X, TAB_Y, TAB_W * n, 32, 16, CARD, BLACK);
        let k = i32::from(self.tab);
        rrect(s, TAB_X + k * TAB_W, TAB_Y, TAB_W, 32, 16, ACCENT, CARD);
        for i in 0..n {
            let (ink, bg) = if i == k { (BLACK, ACCENT) } else { (Rgb(0xC8, 0xC8, 0xC8), CARD) };
            icon(s, i as u8, TAB_X + i * TAB_W + TAB_W / 2, TAB_Y + 16, ink, bg);
        }
    }

    fn unread_line(&self, s: &mut Dot) {
        let m = model();
        if !crate::TABS.is_empty() {
            return self.tabs(s);
        }
        if !m.picker.as_str().is_empty() {
            return;
        }
        if self.sync_bar() {
            return self.draw_sync(s);
        }
        if self.syncing {
            centre(s, C, 70, "Syncing...", ACCENT.rgb565());
            return;
        }
        let unread = m.chats[..m.n_chats].iter().filter(|c| c.unread > 0 && c.unread < NEW_ROW).count();
        if unread > 0 {
            let mut n = [0u8; 11];
            let t = cmf_wp2_ui::text::int(unread as i32, &mut n);
            let w = font::width(t) + font::width(" unread");
            let x = font::draw(s, C - w / 2, 70, t, ACCENT.rgb565());
            font::draw(s, x, 70, " unread", GREY);
        }
    }

    /// The cards, each over the last frame's, the gaps cleared: no black frame between (it flickers).
    fn list_cards(&self) {
        let mut s = Band(self.api, HEAD_H, 466);
        let m = model();
        Surface::rect(&mut s, 0, HEAD_H, 466, LIST_TOP - self.list_scroll - HEAD_H, 0);
        let (v, n) = self.vis();
        for (p, &i) in v[..n].iter().enumerate() {
            let y = LIST_TOP + p as i32 * PITCH - self.list_scroll;
            if y + PITCH < HEAD_H || y > 466 {
                continue;
            }
            Surface::rect(&mut s, 0, y + CARD_H, 466, PITCH - CARD_H, 0);
            let (x0, x1) = chord(y.max(HEAD_H), (y + CARD_H).min(466), 18);
            if x1 - x0 < 160 {
                Surface::rect(&mut s, 0, y, 466, CARD_H, 0);
                continue;
            }
            let c = &m.chats[i];
            // a status line (Syncing...): red, no badge
            let status = c.unread == STATUS_ROW;
            let unread = if status { 0 } else { c.unread };
            surround(&mut s, x0, y, x1 - x0, CARD_H, CARD_H / 2);
            rrect(&mut s, x0, y, x1 - x0, CARD_H, CARD_H / 2, CARD, BLACK);
            let (ax, ay) = (x0 + 46, y + CARD_H / 2);
            // the contact's colour, its initial in dots; a ring of the accent while unread
            if let Some(f) = m.face(c.id).filter(|_| !status) {
                // their picture: 4 px a pixel, the square's corners rounded off, the accent ring while unread
                for (i, &px) in f.iter().enumerate() {
                    let (fx, fy) = ((i % crate::model::DP) as i32, (i / crate::model::DP) as i32);
                    Surface::rect(&mut s, ax - 24 + fx * 4, ay - 24 + fy * 4, 4, 4, px);
                }
                ring(&mut s, ax, ay, 24, 35, CARD, CARD);
                if unread > 0 {
                    ring(&mut s, ax, ay, 24, 27, ACCENT, CARD);
                }
            } else if status {
                ring(&mut s, ax, ay, 25, 27, RED, CARD);
            } else {
                // Notes: the watch's note in its colour, a ring of the accent when pinned
                let f = if crate::PLAIN { self.own_uid(c.id).map(|u| own().flags(u)) } else { None };
                let lit = f.map_or(unread > 0, |f| f & own::PIN != 0);
                let fill = f.map_or(avatar(c.name.as_str()), |f| COLOURS[colour_of(f)]);
                disc(&mut s, ax, ay, 27, if lit { ACCENT } else { CARD }, CARD);
                disc(&mut s, ax, ay, if lit { 23 } else { 27 }, fill, if lit { ACCENT } else { CARD });
            }
            if m.face(c.id).is_none() || status {
                let mut b = [0u8; 4];
                let ch = c.name.as_str().chars().next().unwrap_or('?').to_ascii_uppercase();
                dots_centre(&mut s, ax, ay - 12, ch.encode_utf8(&mut b), 3, 2, W);
            }
            let tx = x0 + 86;
            let right = x1 - if unread > 0 { 52 } else { 24 };
            let ink = if status { RED.rgb565() } else if unread > 0 { W } else { SOFT };
            fitted(&mut s, tx, y + 16, c.name.as_str(), right - tx, ink);
            fitted(&mut s, tx, y + 46, c.preview.as_str(), x1 - 30 - tx, GREY);
            if unread > 0 {
                disc(&mut s, x1 - 32, y + 26, 13, ACCENT, CARD);
                let mut n = [0u8; 11];
                centre(&mut s, x1 - 32, y + 18, cmf_wp2_ui::text::int(unread.min(9) as i32, &mut n), 0);
            }
        }
        let end = LIST_TOP + n as i32 * PITCH - self.list_scroll;
        Surface::rect(&mut s, 0, end.max(HEAD_H), 466, 466 - end.max(HEAD_H), 0);
        self.new_button(&mut s);
        if m.n_chats == 0 {
            centre(&mut s, C, C - 8, "Waiting for phone", GREY);
        }
    }

    /// Seven dots on the right rim; the lit one shows how far down the list is.
    /// The stock lists' round scroll bar (as the Apps menu).
    fn scroll_dots(&self, at: i32, max: i32) {
        cmf_wp2_ui::draw::scroll_bar(&mut Dot(self.api), at, max, 466 - LIST_TOP - 30, BLACK);
    }

    // --- chat

    fn draw_chat(&mut self) {
        if let Some(i) = self.menu.filter(|_| crate::VOICE) {
            return self.draw_menu(i);
        }
        let full = !core::mem::take(&mut self.head_only);
        if full {
            self.feed();
        }
        let mut s = Dot(self.api);
        let m = model();
        Surface::rect(&mut s, 0, 0, 466, FEED_TOP, 0);
        let name = if crate::ASSISTANT {
            if self.pending.is_some() || self.thinking { "Thinking..." } else { "Gemini" }
        } else {
            m.open.and_then(|id| m.chat(id)).map(|c| c.name.as_str()).unwrap_or(m.title.as_str())
        };
        if crate::PLAIN {
            // a note's title, apart from its text (a tap renames it)
            let (t, _) = clip(name, 240);
            centre(&mut s, C, 34, t, ACCENT.rgb565());
            rule(&mut s, FEED_TOP - 12);
            Surface::rect(&mut s, 0, FEED_END, 466, 466 - FEED_END, 0);
            return self.chat_buttons(&mut s);
        }
        // as on the phone: the picture, the name, and under it last seen (online, thinking)
        let (sub, sub_c) = if crate::ASSISTANT {
            if self.pending.is_some() || self.thinking { ("Thinking...", ACCENT.rgb565()) } else { ("AI assistant", GREY) }
        } else if m.typing == 2 {
            ("recording audio...", GREEN.rgb565())
        } else if m.typing == 1 {
            ("typing...", GREEN.rgb565())
        } else if m.online {
            ("online", GREEN.rgb565())
        } else {
            (m.seen.as_str(), GREY)
        };
        let (nm, _) = clip(if crate::ASSISTANT { crate::NAME } else { name }, 200);
        let (sb, _) = clip(sub, 220);
        let tw = font::width(nm).max(font::width(sb));
        let x0 = C - (48 + 12 + tw) / 2;
        let (cx, cy) = (x0 + 24, 54);
        if crate::ASSISTANT {
            logo::draw(&mut s, cx - logo::SIDE / 2, cy - logo::SIDE / 2, ACCENT);
        } else {
            dp(&mut s, m, name, cx, cy);
            if m.online {
                disc(&mut s, cx + 17, cy + 17, 7, GREEN, BLACK);
            }
        }
        let tx = x0 + 60;
        if sb.is_empty() {
            font::draw(&mut s, tx, cy - font::HEIGHT / 2, nm, W);
        } else {
            font::draw(&mut s, tx, cy - font::HEIGHT - 1, nm, W);
            font::draw(&mut s, tx, cy + 2, sb, sub_c);
        }
        if full {
            Surface::rect(&mut s, 0, FEED_END, 466, 466 - FEED_END, 0);
            self.chat_buttons(&mut s);
        }
    }

    /// The messages, each over the last frame's, the gaps between cleared; the heading and buttons left alone.
    fn chat_buttons(&self, s: &mut Dot) {
        // keyboard · quick replies · voice typing (the rotary keyboard is a key on the keyboard)
        disc(s, BTN_X[0], BTN_Y, 26, KEYC, BLACK);
        centre(s, BTN_X[0], BTN_Y - 9, "Aa", W);
        disc(s, BTN_X[1], BTN_Y, 29, ACCENT, BLACK);
        for dx in [-10, 0, 10] {
            disc(s, BTN_X[1] + dx, BTN_Y, 3, BLACK, ACCENT);
        }
        disc(s, BTN_X[2], BTN_Y, 26, KEYC, BLACK);
        mic_glyph(s, BTN_X[2], BTN_Y, WHITE, KEYC);
        if crate::VOICE {
            // a voice note: a red dot to record
            disc(s, BTN_X[3], BTN_Y, 26, KEYC, BLACK);
            disc(s, BTN_X[3], BTN_Y, 11, RED, KEYC);
        }
    }

    /// Where the newest message ends: the feed's foot (chats), or a page's text from the top while it fits (notes).
    fn spinning(&self) -> bool {
        let m = model();
        self.screen == Screen::Chat && m.msgs[..m.n_msgs].iter().any(|msg| msg.pic == 1)
    }

    /// The loading pictures' spinners, one step on (over the bubble the feed drew).
    fn spin_frame(&mut self) {
        let m = model();
        self.spin.1 = self.spin.1.wrapping_add((65536 / 12) as u16);
        let mut s = Dot(self.api);
        let mut bottom = self.feed_bottom();
        for i in (0..m.n_msgs).rev() {
            let h = bubble_h(&m.msgs[i]);
            let top = bottom - h;
            if bottom < FEED_TOP {
                break;
            }
            let msg = &m.msgs[i];
            if msg.pic == 1 && top >= FEED_TOP && bottom <= FEED_END {
                let cx = if msg.me { BUBBLE_X1 - SPIN_W / 2 } else { BUBBLE_X0 + SPIN_W / 2 };
                let cy = top + (LINE + 18) / 2;
                let bg = if msg.me { MINE } else { THEIRS };
                arc(&mut s, cx, cy, 9, 13, 0, 65536, Rgb(0x40, 0x40, 0x40), None, bg);
                arc(&mut s, cx, cy, 9, 13, self.spin.1, 65536 / 4, ACCENT, None, bg);
            }
            bottom = top - GAP;
        }
        self.api.show();
    }

    fn feed_bottom(&self) -> i32 {
        let m = model();
        if crate::PLAIN {
            let total: i32 = m.msgs[..m.n_msgs].iter().map(|msg| bubble_h(msg) + GAP).sum();
            if total <= FEED_END - FEED_TOP - 16 {
                return FEED_TOP + 14 + total - GAP;
            }
        }
        FEED_END - 6 + self.chat_scroll
    }

    fn feed(&mut self) {
        let mut s = Band(self.api, FEED_TOP, FEED_END);
        let m = model();
        let mut bottom = self.feed_bottom();
        Surface::rect(&mut s, 0, bottom, 466, FEED_END - bottom, 0);
        let mut total = 0;
        if self.typing_shown() {
            // they are typing: the dots under the last message
            let top = bottom - TYPING_H;
            if top < FEED_END && bottom > FEED_TOP {
                Surface::rect(&mut s, 0, top, 466, TYPING_H, 0);
                typing_bubble(&mut s, top);
            }
            Surface::rect(&mut s, 0, top - GAP, 466, GAP, 0);
            bottom = top - GAP;
            total += TYPING_H + GAP;
        }
        for msg in m.msgs[..m.n_msgs].iter().rev() {
            if msg.kind == crate::model::NOT_YET {
                continue;
            }
            let h = bubble_h(msg);
            let top = bottom - h;
            if top < FEED_END && bottom > FEED_TOP {
                let i = (msg as *const Msg as usize - m.msgs.as_ptr() as usize) / core::mem::size_of::<Msg>();
                draw_bubble(&mut s, m, msg, top, self.voice.idx == Some(i as u8));
                if crate::VOICE && msg.react != 0 {
                    // the reaction on the bubble's lower corner
                    let (x, y) = (if msg.me { BUBBLE_X1 - 26 } else { BUBBLE_X0 + 26 }, top + h - 13);
                    disc(&mut s, x, y, 15, BLACK, BLACK);
                    disc(&mut s, x, y, 13, KEYC, BLACK);
                    emoji::draw_scaled(msg.react, x - 11, y - 11, 1, &mut |x, y, w, h, c| Surface::rect(&mut s, x, y, w, h, c));
                }
            }
            Surface::rect(&mut s, 0, top - GAP, 466, GAP, 0);
            bottom = top - GAP;
            total += h + GAP;
        }
        Surface::rect(&mut s, 0, FEED_TOP, 466, bottom - FEED_TOP, 0);
        self.chat_max = (total - (FEED_END - FEED_TOP)).max(0);
        if m.n_msgs == 0 {
            let late = self.head_at == 0 || self.api.now().wrapping_sub(self.head_at) >= EMPTY_MS;
            let t = if m.headed && late && crate::EMPTY == "Loading" { "No messages yet" } else { crate::EMPTY };
            centre(&mut s, C, C - 8, t, GREY);
        }
    }

    /// Redraws what changed on the open screen without a clear (scrolls, new messages).
    fn refresh(&mut self) {
        match self.screen {
            Screen::List => {
                self.list_cards();
                let mut s = Dot(self.api);
                // the title too: a picker came, or went
                Surface::rect(&mut s, 0, 0, 466, HEAD_H, 0);
                let picker = model().picker.as_str();
                logo::title(&mut s, 30, if !picker.is_empty() { picker } else if crate::PLAIN && self.tpl { "Templates" } else if let Some(t) = crate::TABS.get(usize::from(self.tab)) { t } else { crate::NAME }, ACCENT);
                self.unread_line(&mut s);
                self.scroll_dots(self.list_scroll, self.list_max());
            }
            Screen::Chat => self.feed(),
            _ => return self.draw(),
        }
        self.due = false;
        self.api.show();
        self.shown_at = self.api.now();
    }

    // --- quick replies

    fn draw_quick(&self) {
        let mut s = Dot(self.api);
        let m = model();
        for i in 0..m.n_quick {
            let y = Q_TOP + i as i32 * Q_PITCH - self.quick_scroll;
            if y + 54 < 90 || y > 466 {
                continue;
            }
            let (x0, x1) = chord(y.max(90), (y + 54).min(466), 26);
            if x1 - x0 < 120 {
                continue;
            }
            rrect(&mut s, x0, y, x1 - x0, 54, 27, MINE, BLACK);
            let (t, _) = clip(m.quick[i].as_str(), x1 - x0 - 28);
            centre(&mut s, C, y + 19, t, W);
        }
        Surface::rect(&mut s, 0, 0, 466, 90, 0);
        logo::title(&mut s, 30, crate::QUICK_TITLE, ACCENT);
    }

    fn quick_max(&self) -> i32 {
        (model().n_quick as i32 * Q_PITCH - (466 - Q_TOP - 40)).max(0)
    }

    // --- what is typed (both keyboards)

    fn draw_typed(&self, y0: i32, rows: usize, px: i32) {
        let mut s = Dot(self.api);
        let typed = fit(&self.typed[..self.n_typed], TYPED_MAX);
        if typed.is_empty() {
            let hint = match self.ask {
                _ if !crate::PLAIN => "Message",
                1 | 3 => "Title",
                2 => "Write the note",
                _ => "More of the note",
            };
            centre(&mut s, C, y0, hint, DIM);
            Surface::rect(&mut s, C - font::width(hint) / 2 - 8, y0 - 2, 3, 20, ACCENT.rgb565());
            return;
        }
        let mut lines = [""; 8];
        let n = wrap(typed, px, &mut lines);
        // the last `rows` lines, the newest at the bottom
        let first = n.saturating_sub(rows);
        let mut last_w = 0;
        let mut last_y = y0;
        for (i, l) in lines[first..n].iter().enumerate() {
            let (l, _) = clip(l, px);
            let w = font::width(l);
            let y = y0 + i as i32 * LINE;
            Surface::text(&mut s, C - w / 2, y, l, W);
            last_w = w;
            last_y = y;
        }
        let trailing = typed.ends_with(' ') as i32 * font::advance(' ');
        Surface::rect(&mut s, C + last_w / 2 + trailing + 2, last_y - 2, 3, 20, ACCENT.rgb565());
    }

    fn redraw_typed(&self) {
        let mut s = Dot(self.api);
        match self.screen {
            Screen::Qwerty => {
                Surface::rect(&mut s, 0, 64, 380, 108, 0);
                self.draw_typed(76, 3, 290);
            }
            Screen::Emoji => {
                Surface::rect(&mut s, 0, 64, 380, 84, 0);
                self.draw_typed(76, 2, 290);
            }
            _ => {
                // the box inside the dial's letters only
                Surface::rect(&mut s, C - dial::TEXT_PX / 2 - 6, dial::TEXT_Y - 6, dial::TEXT_PX + 12, dial::TEXT_ROWS as i32 * LINE + 8, 0);
                self.draw_typed(dial::TEXT_Y, dial::TEXT_ROWS, dial::TEXT_PX);
            }
        }
    }

    // --- QWERTY

    fn draw_qwerty(&self) {
        let mut s = Dot(self.api);
        let m = model();
        let to = if crate::ASSISTANT { "Gemini" } else { m.open.and_then(|id| m.chat(id)).map(|c| c.name.as_str()).unwrap_or("") };
        // a reply: what it answers
        let (lead, to) = match self.reply.and_then(|i| m.msgs.get(usize::from(i))) {
            Some(r) if crate::VOICE => ("Reply ", if r.text.as_str().is_empty() { "Photo" } else { quote(r).1 }),
            // Notes: what is asked for
            _ if crate::PLAIN && self.ask == 1 => ("New note: ", "title"),
            _ if crate::PLAIN && self.ask == 2 => ("New note: ", "text"),
            _ if crate::PLAIN && self.ask == 3 => ("Rename ", "note"),
            _ if crate::PLAIN => ("Add to ", to),
            _ => ("To ", to),
        };
        let (to, _) = clip(to, 200);
        let w = font::width(lead) + font::width(to);
        let x = font::draw(&mut s, C - w / 2, 32, lead, GREY);
        font::draw(&mut s, x, 32, to, SOFT);
        self.draw_typed(76, 3, 290);
        rule(&mut s, 172);
        each_key(self.sym, |k, _, _, _| self.draw_key(k, false));
        cmf_wp2_ui::dictate::mic_button(&mut s, MIC_X, MIC_Y);
    }

    /// The mic button beside the typed text: voice typing.
    fn mic_tap(&mut self, x: i32, y: i32) -> bool {
        if !cmf_wp2_ui::dictate::mic_hit(MIC_X, MIC_Y, x, y) {
            return false;
        }
        self.motor.play(haptic::TICK);
        self.voice_from = self.screen;
        self.dict.start(self.api, false);
        self.go(Screen::Voice);
        true
    }

    fn draw_key(&self, key: K, pressed: bool) {
        let mut s = Dot(self.api);
        let (sym, shift) = (self.sym, self.shift);
        let each = |f: &mut dyn FnMut(K, i32, i32, i32)| {
            if self.screen == Screen::Emoji {
                each_emoji_key(|k, x, y, w| f(k, x, y, w));
            } else {
                each_key(sym, |k, x, y, w| f(k, x, y, w));
            }
        };
        each(&mut |k, x, y, w| {
            if k != key {
                return;
            }
            let fill = match (pressed, k) {
                (true, _) => WHITE,
                (_, K::Send) => ACCENT,
                (_, K::Shift) if shift => WHITE,
                (_, K::Ch(_)) => KEYC,
                _ => CARD,
            };
            Surface::rect(&mut s, x, y, w, KH, 0);
            rrect(&mut s, x + 3, y + 3, w - 6, KH - 6, 14, fill, BLACK);
            let ink = if pressed || (k == K::Shift && shift) { 0 } else { W };
            let mut b = [0u8; 4];
            let label: &str = match k {
                K::Ch(c) => {
                    let c = if shift && !sym { c.to_ascii_uppercase() } else { c };
                    (c as char).encode_utf8(&mut b)
                }
                K::Shift => "^",
                K::Del => "<",
                K::Sym if sym => "abc",
                K::Sym => "?12",
                K::Space => "space",
                K::Send => ">",
                K::Emoji if self.screen == Screen::Emoji => "abc",
                K::Emoji | K::Dial => "",
            };
            if k == K::Dial {
                // the rotary keyboard: a ring with its marker
                let (cx, cy) = (x + w / 2, y + KH / 2);
                ring(&mut s, cx, cy, 9, 11, if pressed { BLACK } else { WHITE }, fill);
                disc(&mut s, cx, cy - 14, 3, ACCENT, fill);
                return;
            }

            if k == K::Emoji && self.screen != Screen::Emoji {
                // a small smiling face
                let cx = x + w / 2;
                let cy = y + KH / 2;
                let face = 0x1F603;
                if !emoji::draw_scaled(face, cx - emoji::SIZE / 2, cy - emoji::SIZE / 2, 1, &mut |x, y, w, h, c| {
                    Surface::rect(&mut s, x, y, w, h, c)
                }) {
                    centre(&mut s, cx, cy - 8, ":)", ink);
                }
                return;
            }
            let ink = if k == K::Space && !pressed { GREY } else if k == K::Send && !pressed { 0 } else { ink };
            centre(&mut s, x + w / 2, y + KH / 2 - 8, label, ink);
        });
    }

    fn qwerty_tap(&mut self, x: i32, y: i32) {
        if self.mic_tap(x, y) {
            return;
        }
        let mut hit = None;
        each_key(self.sym, |k, kx, ky, w| {
            if (kx..kx + w).contains(&x) && (ky..ky + KH).contains(&y) {
                hit = Some(k);
            }
        });
        let Some(k) = hit else { return };
        self.motor.play(haptic::TICK);
        // a key still shown pressed goes plain first
        if let Some((old, _)) = self.flash.take() {
            self.draw_key(old, false);
        }
        match k {
            K::Send => return self.send_typed(),
            K::Dial => return self.go(Screen::Dial),
            K::Emoji => {
                self.em_page = 0;
                return self.go(Screen::Emoji);
            }

            K::Sym => {
                self.sym = !self.sym;
                return self.draw();
            }
            K::Shift => {
                self.shift = !self.shift;
                return self.draw();
            }
            _ => {}
        }
        if k == K::Del {
            self.rep.start(self.api.now());
        }
        self.typed_again(k);
    }

    /// `k` typed (a tap, or delete held): the text again, the key pressed for a moment.
    fn typed_again(&mut self, k: K) {
        if let Some((old, _)) = self.flash.take() {
            self.draw_key(old, false);
        }
        let was_shift = self.shift;
        self.type_key(k);
        // a press shows as a white key for a moment; the shifted letters change back after one
        if was_shift != self.shift && self.screen == Screen::Qwerty {
            self.draw();
        } else {
            self.redraw_typed();
        }
        self.draw_key(k, true);
        self.api.show();
        self.flash = Some((k, self.api.now().wrapping_add(110)));
    }

    fn type_key(&mut self, k: K) {
        match k {
            K::Del => {
                let t = fit(&self.typed[..self.n_typed], TYPED_MAX);
                self.n_typed = t.char_indices().last().map_or(0, |(i, _)| i);
                self.shift = self.n_typed == 0;
            }
            K::Space | K::Ch(_) if self.n_typed < TYPED_MAX => {
                let c = match k {
                    K::Ch(c) if self.shift => c.to_ascii_uppercase(),
                    K::Ch(c) => c,
                    _ => b' ',
                };
                self.typed[self.n_typed] = c;
                self.n_typed += 1;
                // capital after the end of a sentence
                self.shift = c == b' ' && self.n_typed >= 2 && matches!(self.typed[self.n_typed - 2], b'.' | b'?' | b'!');
            }
            _ => {}
        }
    }

    // --- voice typing

    /// What the dictation screen asks for.
    fn voice_out(&mut self, o: DictOut) {
        match o {
            DictOut::None => {}
            DictOut::Redraw => {
                if self.screen == Screen::Voice {
                    self.draw();
                }
            }
            DictOut::Done | DictOut::Cancel if self.note => {
                // a voice note: the phone sends it and the chat comes again with it
                self.note = false;
                self.go(Screen::Chat);
            }
            DictOut::Done => {
                // the words after what is typed, a space between
                let t = self.dict.text().trim_matches(|c: char| c == ' ' || c == '\n');
                let mut n = self.n_typed;
                if n > 0 && self.typed[n - 1] != b' ' && !t.is_empty() && n < TYPED_MAX {
                    self.typed[n] = b' ';
                    n += 1;
                }
                let fits = fit(t.as_bytes(), TYPED_MAX - n);
                self.typed[n..n + fits.len()].copy_from_slice(fits.as_bytes());
                self.n_typed = n + fits.len();
                self.motor.play(haptic::TICK);
                // from the chat: into the keyboard, to send or change
                self.go(if self.voice_from == Screen::Chat { Screen::Qwerty } else { self.voice_from });
            }
            DictOut::Cancel => self.go(self.voice_from),
        }
    }

    // --- emoji

    fn em_pages(&self) -> usize {
        emoji::all().len().div_ceil(EM_PAGE).max(1)
    }

    fn draw_emoji(&self) {
        let mut s = Dot(self.api);
        self.draw_typed(76, 2, 290);
        let all = emoji::all();
        let from = self.em_page * EM_PAGE;
        let x0 = C - EM_CELL * EM_COLS as i32 / 2;
        let big = emoji::SIZE * 2;
        for (i, &cp) in all.iter().enumerate().skip(from).take(EM_PAGE) {
            let (col, row) = ((i - from) % EM_COLS, (i - from) / EM_COLS);
            let x = x0 + col as i32 * EM_CELL + (EM_CELL - big) / 2;
            let y = EM_TOP + row as i32 * EM_CELL + (EM_CELL - big) / 2;
            emoji::draw_scaled(cp, x, y, 2, &mut |x, y, w, h, c| Surface::rect(&mut s, x, y, w, h, c));
        }
        // which page: dots, the crown or a drag turns them
        let n = self.em_pages() as i32;
        for p in 0..n {
            let on = p as usize == self.em_page;
            Surface::rect(&mut s, C - n * 8 + p * 16 + 4, EM_TOP - 12, 6, 6, if on { W } else { GREY });
        }
        each_emoji_key(|k, _, _, _| self.draw_key(k, false));
        cmf_wp2_ui::dictate::mic_button(&mut s, MIC_X, MIC_Y);
    }

    fn em_turn(&mut self, d: i32) {
        let p = (self.em_page as i32 + d).clamp(0, self.em_pages() as i32 - 1) as usize;
        if p != self.em_page {
            self.em_page = p;
            self.motor.play(haptic::TICK);
            self.draw();
        }
    }

    fn emoji_tap(&mut self, x: i32, y: i32) {
        if self.mic_tap(x, y) {
            return;
        }
        if y >= ROW_Y[3] {
            let mut hit = None;
            each_emoji_key(|k, kx, ky, w| {
                if (kx..kx + w).contains(&x) && (ky..ky + KH).contains(&y) {
                    hit = Some(k);
                }
            });
            let Some(k) = hit else { return };
            self.motor.play(haptic::TICK);
            if let Some((old, _)) = self.flash.take() {
                self.draw_key(old, false);
            }
            match k {
                K::Send => return self.send_typed(),
                K::Emoji => return self.go(Screen::Qwerty),
                K::Del => self.rep.start(self.api.now()),
                _ => {}
            }
            return self.typed_again(k);
        }
        let x0 = C - EM_CELL * EM_COLS as i32 / 2;
        let (col, row) = ((x - x0).div_euclid(EM_CELL), (y - EM_TOP).div_euclid(EM_CELL));
        if !(0..EM_COLS as i32).contains(&col) || !(0..EM_ROWS as i32).contains(&row) {
            return;
        }
        let i = self.em_page * EM_PAGE + row as usize * EM_COLS + col as usize;
        let Some(&cp) = emoji::all().get(i) else { return };
        let Some(ch) = char::from_u32(cp) else { return };
        let mut b = [0u8; 4];
        let b = ch.encode_utf8(&mut b).as_bytes();
        if self.n_typed + b.len() > TYPED_MAX {
            return;
        }
        self.typed[self.n_typed..self.n_typed + b.len()].copy_from_slice(b);
        self.n_typed += b.len();
        self.shift = false;
        self.motor.play(haptic::TICK);
        self.redraw_typed();
        self.api.show();
    }

    // --- rotary dial

    fn draw_dial(&self) {
        self.draw_typed(dial::TEXT_Y, dial::TEXT_ROWS, dial::TEXT_PX);
        self.dial.draw(&mut Dot(self.api));
    }

    /// What the keyboard said: typed into the text here (sentence capitals kept), or sent.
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
                match k {
                    Key::Send => return self.send_typed(),
                    Key::Del => self.type_key(K::Del),
                    Key::Space => {
                        self.shift = false;
                        self.type_key(K::Space);
                    }
                    Key::Ch(c) => {
                        // already in its case
                        self.shift = false;
                        self.type_key(K::Ch(c));
                    }
                }
                self.dial.shift = self.shift;
                self.redraw_typed();
                self.dial.draw_centre(&mut Dot(self.api));
                self.api.show();
            }
        }
    }

    // --- sending

    fn send_bytes(&mut self, text: &[u8]) {
        let Some(id) = model().open else { return };
        let n = text.len().min(MSG_MAX - 2);
        if n == 0 {
            return;
        }
        let ask = if crate::PLAIN { core::mem::take(&mut self.ask) } else { 0 };
        if crate::PLAIN && self.tab == 0 && (id == NEW_NOTE || self.own_open.is_some()) {
            if ask == 3 {
                return self.rename_own(&text[..n]);
            }
            self.write_own(id, &text[..n]);
            if ask == 1 && self.own_open.is_some() {
                // the title is in: now the note itself
                self.ask = 2;
                self.go(Screen::Qwerty);
            }
            return;
        }
        let mut out = [0u8; MSG_MAX];
        out[0] = b's';
        out[1] = id;
        // Notes: a phone's note renamed (its action, as "• Delete note")
        let lead: &[u8] = if ask == 3 { "\u{2022} Title: ".as_bytes() } else { b"" };
        let n = n.min(MSG_MAX - 2 - lead.len());
        out[2..2 + lead.len()].copy_from_slice(lead);
        out[2 + lead.len()..2 + lead.len() + n].copy_from_slice(&text[..n]);
        let n = lead.len() + n;
        let _ = self.api.send(&out[..2 + n]);
        self.reply = None;
        // Gemini's "• Model …" and "• Thinking …" (its … menu): the phone answers with a picker, not an answer
        let action = crate::ASSISTANT && text.starts_with("\u{2022} ".as_bytes());
        if crate::ASSISTANT && !action {
            self.asked = out;
            self.asked_n = 2 + n;
            self.pending = Some((self.api.now(), 0));
        }
        if !crate::PLAIN && !action {
            model().append_local(&text[..n]);
        }
        self.motor.play(haptic::DONE);
        self.go(Screen::Chat);
    }

    /// The message under y in the open chat's feed.
    fn msg_at(&self, y: i32) -> Option<u8> {
        let m = model();
        let mut bottom = self.feed_bottom();
        for i in (0..m.n_msgs).rev() {
            if m.msgs[i].kind == crate::model::NOT_YET {
                continue;
            }
            let top = bottom - bubble_h(&m.msgs[i]);
            if (top..bottom).contains(&y) {
                // a gap bar is no message: nothing to reply to or react on
                return (m.msgs[i].kind != GAP_KIND).then_some(i as u8);
            }
            bottom = top - GAP;
        }
        None
    }

    /// WhatsApp: the keyboard, to answer message i (the phone quotes it with the next message).
    fn reply_to(&mut self, i: u8) {
        self.motor.play(haptic::TICK);
        let _ = self.api.send(&[b'y', i]);
        self.go(Screen::Qwerty);
        self.reply = Some(i);
        self.draw();
    }

    /// WhatsApp: a held message's menu: six reactions (the one on it lit), then Reply.
    fn draw_menu(&mut self, i: u8) {
        let mut s = Dot(self.api);
        Surface::rect(&mut s, 0, 0, 466, 466, 0);
        if self.del {
            centre(&mut s, C, 120, "Delete", SOFT);
            let mine = model().msgs[usize::from(i)].me;
            for (k, t) in ["Delete for me", "Delete for everyone"].iter().take(1 + usize::from(mine)).enumerate() {
                let y = 190 + k as i32 * 80;
                rrect(&mut s, C - 150, y, 300, 60, 30, if k == 1 { RED } else { KEYC }, BLACK);
                centre(&mut s, C, y + 18, t, W);
            }
            return;
        }
        centre(&mut s, C, 100, "React", SOFT);
        let on = model().msgs[usize::from(i)].react;
        for (k, &cp) in REACTS.iter().enumerate() {
            let (x, y) = (C - 80 + (k as i32 % 3) * 80, 190 + (k as i32 / 3) * 70);
            disc(&mut s, x, y, 30, if cp == on { ACCENT } else { KEYC }, BLACK);
            emoji::draw_scaled(cp, x - emoji::SIZE / 2, y - emoji::SIZE / 2, 1, &mut |x, y, w, h, c| {
                Surface::rect(&mut s, x, y, w, h, c)
            });
        }
        for (x, t) in [(C - 145, "Reply"), (C + 5, "Delete")] {
            rrect(&mut s, x, 330, 140, 52, 26, KEYC, BLACK);
            centre(&mut s, x + 70, 344, t, W);
        }
    }

    fn menu_tap(&mut self, x: i32, y: i32) {
        let Some(i) = self.menu.take() else { return };
        if core::mem::take(&mut self.del) {
            // `d idx 0` for me, `d idx 1` for everyone: hidden here at once (its slot kept, as the phone's index)
            let k = (y - 180).div_euclid(80);
            let msg = &mut model().msgs[usize::from(i)];
            if (x - C).abs() < 160 && (k == 0 || (k == 1 && msg.me)) {
                let _ = self.api.send(&[b'd', i, k as u8]);
                if k == 0 {
                    msg.kind = crate::model::NOT_YET;
                } else {
                    msg.text.set(b"This message was deleted");
                    msg.kind = 0;
                    msg.img = None;
                    msg.react = 0;
                }
                self.motor.play(haptic::DONE);
            }
            return self.draw();
        }
        let (k, r) = ((x - C + 120).div_euclid(80), (y - 155).div_euclid(70));
        if (316..396).contains(&y) && (x - C).abs() < 150 {
            if x < C {
                return self.reply_to(i);
            }
            self.menu = Some(i);
            self.del = true;
            return self.draw();
        }
        if (0..3).contains(&k) && (0..2).contains(&r) {
            // its reaction; the same one again takes it back
            let msg = &mut model().msgs[usize::from(i)];
            let cp = REACTS[(r * 3 + k) as usize];
            msg.react = if msg.react == cp { 0 } else { cp };
            let mut out = [b'k', i, 0, 0, 0, 0];
            let n = char::from_u32(msg.react).map_or(0, |c| c.encode_utf8(&mut out[2..]).len());
            let _ = self.api.send(&out[..2 + n]);
            self.motor.play(haptic::DONE);
        }
        self.draw();
    }

    fn send_typed(&mut self) {
        let (t, n) = (self.typed, self.n_typed);
        self.n_typed = 0;
        self.send_bytes(&t[..n]);
    }

    // --- input

    /// Screens that scroll: a drag scrolls them, a tap acts on TOUCH_UP.
    fn scrolls(&self) -> bool {
        matches!(self.screen, Screen::List | Screen::Chat | Screen::Quick | Screen::Emoji)
    }

    /// A drag of `dy` px (down > 0): the content follows the finger.
    #[inline(never)]
    /// `false`: it went no further (an end, or a screen that doesn't scroll).
    fn drag(&mut self, dy: i32) -> bool {
        match self.screen {
            Screen::List => {
                let next = (self.list_scroll - dy).clamp(0, self.list_max());
                if next == self.list_scroll {
                    return false;
                }
                self.list_scroll = next;
            }
            Screen::Chat => {
                // chat_scroll counts up towards older messages, which sit above
                let next = (self.chat_scroll + dy).clamp(0, self.chat_max);
                if next == self.chat_scroll {
                    return false;
                }
                self.chat_scroll = next;
            }
            Screen::Quick => {
                let next = (self.quick_scroll - dy).clamp(0, self.quick_max());
                if next == self.quick_scroll {
                    return false;
                }
                self.quick_scroll = next;
            }
            // up: the next page
            Screen::Emoji => {
                self.em_turn(if dy < 0 { 1 } else { -1 });
                return true;
            }
            _ => return false,
        }
        self.refresh();
        true
    }

    fn crown(&mut self, d: i16) {
        // merged detents (main loop) scroll as far as they add up, a few at most
        let d = if self.screen == Screen::Dial { d.signum() as i32 } else { (d as i32).clamp(-4, 4) };
        match self.screen {
            Screen::List => {
                let next = (self.list_scroll + 47 * d).clamp(0, self.list_max());
                if next == self.list_scroll {
                    return;
                }
                self.list_scroll = next;
            }
            Screen::Chat => {
                // up = older
                let next = (self.chat_scroll + 60 * d).clamp(0, self.chat_max);
                if next == self.chat_scroll {
                    return;
                }
                self.chat_scroll = next;
            }
            Screen::Quick => {
                let next = (self.quick_scroll + Q_PITCH * d).clamp(0, self.quick_max());
                if next == self.quick_scroll {
                    return;
                }
                self.quick_scroll = next;
            }
            Screen::Dial => {
                if self.dial.crown(&mut Dot(self.api), d, self.api.now()) == Act::Show {
                    self.motor.play(haptic::TICK);
                    self.api.show();
                }
                return;
            }
            Screen::Qwerty => return,
            Screen::Emoji => return self.em_turn(d.signum()),
            Screen::Voice => return,
        }
        self.refresh();
    }

    /// Notes, Gemini: the list row at y (its id), not the status row.
    fn row_at(&self, y: i32) -> Option<u8> {
        let p = (y - LIST_TOP + self.list_scroll).div_euclid(PITCH);
        let (v, n) = self.vis();
        let m = model();
        if y < HEAD_H || p < 0 || p as usize >= n || (y - LIST_TOP + self.list_scroll) % PITCH > CARD_H {
            return None;
        }
        let c = &m.chats[v[p as usize]];
        (c.unread != STATUS_ROW).then_some(c.id)
    }

    /// Notes, Gemini: delete the row held? Delete (red) or Cancel.
    fn draw_doomed(&mut self, id: u8) {
        let mut s = Dot(self.api);
        Surface::rect(&mut s, 0, 0, 466, 466, 0);
        let m = model();
        let name = m.chats[..m.n_chats].iter().find(|c| c.id == id).map_or("", |c| c.name.as_str());
        let clean = crate::PLAIN && id == CLEAN_ID;
        centre(&mut s, C, 110, if clean { "Clean up storage?" } else { "Delete?" }, SOFT);
        let (t, _) = font::clip(if clean { "Synced notes leave the watch" } else { name }, 320);
        centre(&mut s, C, 160, t, W);
        for (k, t) in [if clean { "Clean up" } else { "Delete" }, "Cancel"].iter().enumerate() {
            let y = 240 + k as i32 * 80;
            rrect(&mut s, C - 120, y, 240, 60, 30, if k == 0 { RED } else { KEYC }, BLACK);
            centre(&mut s, C, y + 18, t, W);
        }
    }

    fn tap(&mut self, x: i32, y: i32) {
        if let Some(uid) = self.acting.filter(|_| crate::PLAIN && self.screen == Screen::List) {
            return self.acting_tap(uid, y);
        }
        if let Some(id) = self.doomed.take().filter(|_| crate::DELETE) {
            if (x - C).abs() < 130 && (240..300).contains(&y) && crate::PLAIN && (id == CLEAN_ID || self.own_uid(id).is_some()) {
                // the watch's: cleaned up (the phone keeps them), or deleted (the phone told)
                match self.own_uid(id) {
                    Some(uid) => own().delete(uid),
                    None => {
                        own().clean();
                    }
                }
                self.own_changed();
                self.list_scroll = self.list_scroll.min(self.list_max());
                self.motor.play(haptic::DONE);
            } else if (x - C).abs() < 130 && (240..300).contains(&y) {
                // `D id`: the phone deletes it and sends the list; gone here at once
                let _ = self.api.send(&[b'D', id]);
                if crate::PLAIN {
                    let p = phone();
                    if let Some(i) = p.0[..p.1].iter().position(|c| c.id == id) {
                        p.0.copy_within(i + 1..p.1, i);
                        p.1 -= 1;
                    }
                }
                let m = model();
                if let Some(i) = m.chats[..m.n_chats].iter().position(|c| c.id == id) {
                    m.chats.copy_within(i + 1..m.n_chats, i);
                    m.n_chats -= 1;
                }
                self.list_scroll = self.list_scroll.min(self.list_max());
                self.motor.play(haptic::DONE);
            }
            return self.draw();
        }
        match self.screen {
            Screen::List => {
                if y < HEAD_H {
                    let k = (x - TAB_X).div_euclid(TAB_W);
                    if (TAB_Y - 6..TAB_Y + 38).contains(&y) && (0..crate::TABS.len() as i32).contains(&k) && k as u8 != self.tab {
                        // another tab: the phone sends its list (and its + makes one of those)
                        self.tab = k as u8;
                        self.motor.play(haptic::TICK);
                        if !(crate::PLAIN && self.tab == SETTINGS_TAB) {
                            let _ = self.api.send(&[b'f', self.tab]);
                        }
                        self.list_scroll = 0;
                        if crate::PLAIN {
                            self.tpl = false;
                        }
                        if crate::PLAIN {
                            // the watch's notes only under Notes; the phone's rows of the last tab till its come
                            phone().1 = 0;
                            self.merge();
                        }
                        self.draw();
                    }
                    return;
                }
                if let Some((fx, fy, fw, fh)) = self.filter_box() {
                    if (fx - 6..fx + fw + 6).contains(&x) && (fy - 8..fy + fh + 8).contains(&y) {
                        // the filter tapped: the phone sends its list
                        let n = crate::FILTERS.len() as i32;
                        self.filter = ((x - fx) * n / fw).clamp(0, n - 1) as u8;
                        self.motor.play(haptic::TICK);
                        let _ = self.api.send(&[b'f', self.filter]);
                        self.list_scroll = 0;
                        self.list_ask = self.api.now();
                        return self.draw();
                    }
                }
                let (news, n) = self.news();
                let hit = (0..n).find(|&k| (x - Self::new_x(k, n)).pow(2) + (y - NEW_Y).pow(2) <= 32 * 32);
                if let Some(id) = hit.map(|k| news[k]) {
                    if crate::PLAIN {
                        self.own_open = None;
                    }
                    if crate::PLAIN && id == TEMPLATES {
                        // the templates as the list (the crown button: the notes again)
                        self.motor.play(haptic::TICK);
                        self.seed_templates(false);
                        self.tpl = true;
                        self.list_scroll = 0;
                        self.merge();
                        return self.draw();
                    }
                    if crate::PLAIN && self.tab == 0 && matches!(id, NEW_NOTE | NEW_LIST) {
                        // a note (a checklist) of the watch's, no phone needed: the keyboard asks its title, then its
                        // text (its first line to do)
                        self.motor.play(haptic::TICK);
                        self.making = if id == NEW_LIST { own::LIST } else { 0 };
                        model().apply(if id == NEW_LIST { b"H\x01New list" } else { b"H\x01New note" });
                        self.head_at = self.api.now();
                        self.ask = 1;
                        self.n_typed = 0;
                        return self.go(Screen::Qwerty);
                    }
                    // + : a new chat (Gemini, Notes), whom to write to (WhatsApp, Mail: the phone's picker)
                    let _ = self.api.send(&[b'o', id]);
                    self.motor.play(haptic::TICK);
                    if RELIST {
                        // WhatsApp, Mail: the phone's picker comes as a list (K)
                        self.list_ask = self.api.now();
                        return;
                    }
                    let m = model();
                    m.open = Some(id);
                    m.headed = false;
                    m.n_msgs = 0;
                    return self.go(Screen::Chat);
                }
                let p = (y - LIST_TOP + self.list_scroll).div_euclid(PITCH);
                let (v, n) = self.vis();
                let m = model();
                if p < 0 || p as usize >= n || (y - LIST_TOP + self.list_scroll) % PITCH > CARD_H {
                    return;
                }
                let i = v[p as usize];
                if m.chats[i].unread == STATUS_ROW {
                    return;
                }
                let id = m.chats[i].id;
                if crate::PLAIN {
                    self.own_open = None;
                    if id >= SET_ID {
                        return self.setting(id - SET_ID);
                    }
                    if id == FILTER_ROW {
                        self.filter = (self.filter + 1) % 3;
                        self.motor.play(haptic::TICK);
                        self.merge();
                        self.list_scroll = 0;
                        return self.draw();
                    }
                    if self.tpl {
                        // a template: a new note like it
                        let Some(t) = self.own_uid(id) else { return };
                        let f = own().flags(t) & own::LIST;
                        self.tpl = false;
                        match own().copy(t, f) {
                            Some(uid) => {
                                self.own_sync();
                                self.show_own(uid);
                                self.motor.play(haptic::DONE);
                                return self.go(Screen::Chat);
                            }
                            None => {
                                self.motor.play(haptic::DOUBLE);
                                self.merge();
                                return self.draw();
                            }
                        }
                    }
                    if id == CLEAN_ID {
                        self.motor.play(haptic::TICK);
                        self.doomed = Some(id);
                        return self.draw();
                    }
                    if let Some(uid) = self.own_uid(id) {
                        // the watch's own: from storage
                        self.show_own(uid);
                        self.motor.play(haptic::TICK);
                        return self.go(Screen::Chat);
                    }
                }
                m.chats[i].unread = 0;
                m.open = Some(id);
                m.headed = false;
                m.n_msgs = 0;
                let _ = self.api.send(&[b'o', id]);
                self.motor.play(haptic::TICK);
                self.go(Screen::Chat);
            }
            Screen::Chat if crate::VOICE && self.menu.is_some() => self.menu_tap(x, y),
            Screen::Chat => {
                if y < FEED_TOP {
                    if crate::PLAIN && self.tab == 0 && model().open.is_some_and(|id| id != NEW_NOTE) {
                        // a note's title: a new one, typed over the old
                        self.motor.play(haptic::TICK);
                        let m = model();
                        let t = m.open.and_then(|id| m.chat(id)).map(|c| c.name).unwrap_or(m.title);
                        let t = t.as_str().as_bytes();
                        let n = t.len().min(TYPED_MAX);
                        self.typed[..n].copy_from_slice(&t[..n]);
                        self.n_typed = n;
                        self.ask = 3;
                        return self.go(Screen::Qwerty);
                    }
                    self.go(Screen::List);
                    return;
                }
                if y < FEED_END {
                    // a tap on a message: the phone decides (Notes: ticks a reminder; Mail, chats: nothing)
                    let m = model();
                    if let Some(i) = self.msg_at(y) {
                        let i = usize::from(i);
                        {
                            self.motor.play(haptic::TICK);
                            if crate::VOICE && m.msgs[i].kind == VOICE_KIND {
                                // play it, or stop it
                                if self.voice.idx == Some(i as u8) {
                                    self.voice.stop(self.api);
                                } else {
                                    self.voice.start(self.api, i as u8);
                                }
                                self.refresh();
                                return;
                            }
                            if let Some(uid) = self.own_open.filter(|_| crate::PLAIN) {
                                // the watch's checklist: ticked here (item i + 1: its title is item 0)
                                if matches!(m.msgs[i].kind, 3 | 4) {
                                    self.tick_own(uid, i + 1);
                                }
                                return;
                            }
                            let _ = self.api.send(&[b't', i as u8]);
                            if matches!(m.msgs[i].kind, 1 | 2) && m.msgs[i].img.is_none() {
                                m.msgs[i].pic = 1;
                                self.refresh();
                            }
                        }
                    }
                    return;
                }
                if let Some(b) = BTN_X.iter().position(|&bx| (x - bx).abs() < 30) {
                    self.motor.play(haptic::TICK);
                    if b == 3 {
                        // a voice note: recorded, sent by the phone when it ends
                        self.voice.stop(self.api);
                        self.note = true;
                        self.voice_from = Screen::Chat;
                        self.dict.start(self.api, true);
                        return self.go(Screen::Voice);
                    }
                    if b == 2 {
                        // voice typing: the words come into the keyboard, to send or change
                        self.voice_from = Screen::Chat;
                        self.dict.start(self.api, false);
                        return self.go(Screen::Voice);
                    }
                    self.go([Screen::Qwerty, Screen::Quick][b]);
                }
            }
            Screen::Quick => {
                let i = (y - Q_TOP + self.quick_scroll).div_euclid(Q_PITCH);
                let m = model();
                if y < 90 || i < 0 || i as usize >= m.n_quick {
                    return;
                }
                let q = m.quick[i as usize];
                self.send_bytes(q.as_str().as_bytes());
            }
            Screen::Qwerty => self.qwerty_tap(x, y),
            Screen::Emoji => self.emoji_tap(x, y),
            Screen::Voice => {
                let o = self.dict.tap(self.api, x, y);
                self.voice_out(o);
            }
            Screen::Dial => {
                let a = self.dial.down(&mut Dot(self.api), x, y, self.api.now());
                self.dial_act(a);
            }
        }
    }
}

struct Lines<'a> {
    l: [&'a str; 8],
    n: usize,
}

/// Notes: text from x 72, 322 px wide (the round screen's width at the feed's top and bottom); a checklist line
/// starts at 106.
const PLAIN_X: i32 = 72;
const PLAIN_W: i32 = 322;
const CHECK_X: i32 = 106;

fn text_w(msg: &Msg) -> i32 {
    if !crate::PLAIN {
        TEXT_W
    } else if matches!(msg.kind, 3 | 4) {
        PLAIN_X + PLAIN_W - CHECK_X
    } else {
        PLAIN_W
    }
}

/// WhatsApp's filter: a person (a head over shoulders), ~14 px.
fn person(s: &mut impl Surface, x: i32, y: i32, ink: Rgb, bg: Rgb) {
    disc(s, x, y - 4, 4, ink, bg);
    rrect(s, x - 6, y + 2, 12, 8, 4, ink, bg);
}

/// Notes' icons, ~24 px: 0 a note (a page's lines), 1 a to-do (a ticked box), 2 a reminder (a clock).
fn icon(s: &mut impl Surface, k: u8, x: i32, y: i32, ink: Rgb, bg: Rgb) {
    let c = ink.rgb565();
    match k {
        0 => {
            for (ry, rw) in [(-9, 20), (-3, 20), (3, 20), (9, 12)] {
                Surface::rect(s, x - 10, y + ry - 1, rw, 3, c);
            }
        }
        1 => {
            for (rx, ry, rw, rh) in [(-11, -11, 22, 3), (-11, 8, 22, 3), (-11, -11, 3, 22), (8, -11, 3, 22)] {
                Surface::rect(s, x + rx, y + ry, rw, rh, c);
            }
            // the tick
            for j in 0..4 {
                Surface::rect(s, x - 6 + j, y - 1 + j, 3, 3, c);
            }
            for j in 0..8 {
                Surface::rect(s, x - 3 + j, y + 2 - j, 3, 3, c);
            }
        }
        2 => {
            ring(s, x, y, 9, 12, ink, bg);
            Surface::rect(s, x - 1, y - 7, 3, 8, c);
            Surface::rect(s, x - 1, y - 1, 7, 3, c);
        }
        3 => {
            // settings: a cog (a ring, eight teeth)
            ring(s, x, y, 4, 8, ink, bg);
            for (dx, dy) in [(0, -11), (0, 11), (-11, 0), (11, 0), (-8, -8), (8, 8), (-8, 8), (8, -8)] {
                Surface::rect(s, x + dx - 2, y + dy - 2, 5, 5, c);
            }
        }
        _ => {
            // templates: two pages, one behind the other
            for (ox, oy) in [(-4, -4), (3, 3)] {
                for (rx, ry, rw, rh) in [(-7, -9, 14, 2), (-7, 7, 14, 2), (-7, -9, 2, 18), (5, -9, 2, 18)] {
                    Surface::rect(s, x + ox + rx, y + oy + ry, rw, rh, c);
                }
            }
        }
    }
}

fn lines(msg: &Msg) -> Lines<'_> {
    let mut l = [""; 8];
    let n = wrap(quote(msg).1, text_w(msg), &mut l);
    Lines { l, n }
}

/// WhatsApp: a reply's text starts with what it answers, `\x1E who \x1F text \x1E` (the phone, from WhatsApp's
/// quote): (who, quoted) and the reply's own text.
fn quote(msg: &Msg) -> (Option<(&str, &str)>, &str) {
    let t = msg.text.as_str();
    if crate::VOICE && msg.kind == 0 {
        if let Some(r) = t.strip_prefix('\u{1E}') {
            if let Some((q, body)) = r.split_once('\u{1E}') {
                return (Some(q.split_once('\u{1F}').unwrap_or(("", q))), body);
            }
        }
    }
    (None, t)
}

/// A quote's box at the top of its reply: who, then the quoted line.
const QUOTE_H: i32 = 2 * LINE + 14;

/// WhatsApp's reactions, as the watch's emoji font has them: 👍 💗 (❤) 😂 😱 (😮) 😭 (😢) 🙏; the phone swaps
/// the stand-ins for WhatsApp's own both ways
const REACTS: [u32; 6] = [0x1F44D, 0x1F497, 0x1F602, 0x1F631, 0x1F62D, 0x1F64F];
/// room under a bubble for its reaction
const REACT_H: i32 = 14;

fn bubble_h(msg: &Msg) -> i32 {
    if msg.kind == crate::model::NOT_YET {
        // not come yet: nothing, its gap taken back
        return -GAP;
    }
    if crate::VOICE && msg.kind == GAP_KIND {
        return GAP_H;
    }
    (if crate::VOICE && msg.react != 0 { REACT_H } else { 0 }) + match msg.img.filter(|i| i.ok) {
        Some(img) => img.size().1 + if msg.text.as_str().is_empty() { 0 } else { LINE + 8 },
        None if crate::PLAIN => lines(msg).n.max(1) as i32 * LINE + if matches!(msg.kind, 3 | 4) { 12 } else { 2 },
        None => lines(msg).n.max(1) as i32 * LINE + 20 + if quote(msg).0.is_some() { QUOTE_H } else { 0 },
    }
}

/// A voice note's kind (WhatsApp): its text the length.
const VOICE_KIND: u8 = 5;
/// WhatsApp: where the phone's catch-up after a long time away left messages out; its text the note.
const GAP_KIND: u8 = 6;
const GAP_H: i32 = 48;

/// A gap: a dotted bar across the feed, its note under it in grey (no bubble: it is nobody's message).
fn gap_bar(s: &mut Band, msg: &Msg, top: i32) {
    Surface::rect(s, 0, top, 466, GAP_H, 0);
    for k in -7..=7 {
        Surface::rect(s, C + k * 14 - 2, top + 6, 4, 4, GREY);
    }
    let (t, _) = clip(msg.text.as_str(), 300);
    centre(s, C, top + 18, t, GREY);
}
const VOICE_W: i32 = 230;

/// A voice note: play (or stop, while it plays), a waveform, its length.
fn voice_bubble(s: &mut Band, msg: &Msg, top: i32, playing: bool) {
    let h = LINE + 18;
    let x = if msg.me { BUBBLE_X1 - VOICE_W } else { BUBBLE_X0 };
    let fill = if msg.me { MINE } else { THEIRS };
    surround(s, x, top, VOICE_W, h, 20);
    let rest = bubble_h(msg) - h;
    if rest > 0 {
        Surface::rect(s, 0, top + h, 466, rest, 0);
    }
    rrect(s, x, top, VOICE_W, h, 20, fill, BLACK);
    let (cx, cy) = (x + 24, top + h / 2);
    disc(s, cx, cy, 15, ACCENT, fill);
    if playing {
        Surface::rect(s, cx - 6, cy - 6, 12, 12, 0);
    } else {
        for k in 0..12 {
            Surface::rect(s, cx - 4 + k / 2, cy - 6 + k / 2, 1, 12 - k, 0);
        }
    }
    // the waveform: bars from the text's bytes (the same note, the same look)
    let mut seed = msg.text.as_str().bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(u32::from(b)));
    for k in 0..18 {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let bh = 4 + (seed >> 16) as i32 % 18;
        Surface::rect(s, x + 48 + k * 6, cy - bh / 2, 3, bh, if playing { ACCENT.rgb565() } else { SOFT });
    }
    font::draw(s, x + VOICE_W - 50, top + 9, msg.text.as_str(), GREY);
}

/// Their side's bubble with three dots (WhatsApp's typing).
fn typing_bubble(s: &mut Band, top: i32) {
    rrect(s, BUBBLE_X0, top, TYPING_W, TYPING_H, TYPING_H / 2, THEIRS, BLACK);
    for i in 0..3 {
        disc(s, BUBBLE_X0 + 22 + i * 20, top + TYPING_H / 2, 5, Rgb(0xB0, 0xB0, 0xB0), THEIRS);
    }
}

fn draw_bubble(s: &mut Band, m: &Model, msg: &Msg, top: i32, playing: bool) {
    if crate::VOICE && msg.kind == VOICE_KIND {
        return voice_bubble(s, msg, top, playing);
    }
    if crate::VOICE && msg.kind == GAP_KIND {
        return gap_bar(s, msg, top);
    }
    if let Some(img) = msg.img.filter(|i| i.ok) {
        let (w, h) = img.size();
        let x = if msg.me { BUBBLE_X1 - w } else { BUBBLE_X0 };
        surround(s, x, top, w, h, 0);
        let rest = bubble_h(msg) - h;
        if rest > 0 {
            Surface::rect(s, 0, top + h, 466, rest, 0);
        }
        let mut d = Decoder::new();
        if d.start(&img.header, x, top, img.header[5]) {
            d.feed(m.tokens(&img), &mut Rle(s.0));
        }
        if !msg.text.as_str().is_empty() {
            fitted(s, x, top + h + 6, msg.text.as_str(), w.max(120), GREY);
        }
        return;
    }
    if crate::PLAIN {
        // a page: plain lines, a checklist line with its box; the band is cleared under it
        let h = bubble_h(msg);
        Surface::rect(s, 0, top, 466, h, 0);
        let ls = lines(msg);
        let check = matches!(msg.kind, 3 | 4);
        let x = if check { CHECK_X } else { PLAIN_X };
        if check {
            let cy = top + LINE / 2 + 2;
            ring(s, PLAIN_X + 12, cy, 9, 11, WHITE, BLACK);
            if msg.kind == 4 {
                disc(s, PLAIN_X + 12, cy, 6, ACCENT, BLACK);
            }
        }
        let c = if msg.kind == 4 { GREY } else { W };
        for (i, l) in ls.l[..ls.n].iter().enumerate() {
            fitted(s, x, top + i as i32 * LINE, l, text_w(msg), c);
        }
        return;
    }
    // a tap asks the phone for the picture
    let placeholder = match (msg.kind, msg.pic) {
        (1 | 2, 1) => "",
        (1 | 2, 2) => "No picture",
        (1, _) => "Sticker: tap",
        (2, _) => "Photo: tap",
        _ => "",
    };
    let ls = if placeholder.is_empty() { lines(msg) } else { Lines { l: [placeholder, "", "", "", "", "", "", ""], n: 1 } };
    let n = ls.n.max(1);
    let q = quote(msg).0;
    let qw = q.map_or(0, |(who, t)| font::width(who).max(font::width(t)) + 20);
    let widest = ls.l[..n].iter().map(|l| font::width(l)).max().unwrap_or(0).max(qw).min(TEXT_W);
    let qh = if q.is_some() { QUOTE_H } else { 0 };
    let (w, h) = (if msg.pic == 1 && matches!(msg.kind, 1 | 2) { SPIN_W } else { widest.max(24) + 32 }, n as i32 * LINE + 18 + qh);
    let x = if msg.me { BUBBLE_X1 - w } else { BUBBLE_X0 };
    let (fill, ink) = if msg.me { (MINE, W) } else { (THEIRS, W) };
    surround(s, x, top, w, h, 20);
    let rest = bubble_h(msg) - h;
    if rest > 0 {
        Surface::rect(s, 0, top + h, 466, rest, 0);
    }
    rrect(s, x, top, w, h, 20, fill, BLACK);
    if let Some((who, t)) = q {
        // what it answers: a darker box, a bar down its left, the name in the accent, the line in grey
        let dark = Rgb(fill.0 / 2, fill.1 / 2, fill.2 / 2);
        rrect(s, x + 8, top + 8, w - 16, QUOTE_H - 6, 10, dark, fill);
        Surface::rect(s, x + 8, top + 12, 4, QUOTE_H - 14, ACCENT.rgb565());
        fitted(s, x + 20, top + 11, if who.is_empty() { "Reply" } else { who }, w - 36, ACCENT.rgb565());
        fitted(s, x + 20, top + 11 + LINE, t, w - 36, GREY);
    }
    for (i, l) in ls.l[..n].iter().enumerate() {
        let c = if placeholder.is_empty() { ink } else { GREY };
        fitted(s, x + 16, top + 8 + qh + i as i32 * LINE, l, TEXT_W, c);
    }
    if msg.me && !crate::ASSISTANT {
        // at the top, left of our bubble: . delivered, .. read (blue)
        for k in 0..msg.state.min(2) as i32 {
            disc(s, x - 10 - k * 12, top + 10, 4, if msg.state >= 2 { READ } else { Rgb(0x8A, 0x8A, 0x8A) }, BLACK);
        }
    }
}

/// pixview's decoder drawing through the Api, kept inside the feed.
struct Rle(&'static Api);
impl rle::Surface for Rle {
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u16) {
        if y + h > FEED_TOP && y < FEED_END {
            Surface::rect(&mut self.0, x, y, w, h, c);
        }
    }
}

const _: () = assert!(MAX_MSGS <= 255);
