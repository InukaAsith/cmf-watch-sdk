//! Notepad's own notes: the ones made on the watch, kept on it (one storage blob) and worked on with no phone. The
//! phone gets them when it is there and keeps them with its notes; the watch keeps only these (the phone's own notes
//! show while it answers). "Clean up storage" drops the ones the phone has whole.
//!
//! A note is its items: its title (item 0), then its lines. Sync, every message ≤ 128 B (uid u16 LE):
//!
//! - watch → phone: `w uid k text…` item k (k 0: the title, a new note); `z uid` the watch deleted it; `j uid…` the
//!   notes it keeps (the phone sends each back as it has it, and leaves them out of its list).
//! - phone → watch: `a uid k` it has item k; `x uid` it has no such note (deleted on the phone): gone here too;
//!   `U uid title…`, `V uid line…` (each in order), `u uid` a note as the phone has it (edited there), replacing
//!   the watch's when the phone had all of it.
//!
//! Every ask is idempotent: the watch sends again whatever is not acknowledged, at each start and whenever the
//! phone is back. An item changed in place (a checklist line ticked, a note turned into a list) is sent again as
//! `w uid k`: the phone puts it in its place.
//!
//! Kept on the watch only: each note's flags (pinned, a list, its colour; a template, which never goes to the phone)
//! and Notes' settings (`prefs`), after the notes in the blob.

/// Bytes of the notes (the blob is STORE_MAX: these, the deleted ones and a header).
pub const CAP: usize = 3900;
pub const MAX_NOTES: usize = 16;
const GONE_MAX: usize = 16;
/// An item's bytes at most (a message's text on the watch).
pub const ITEM_MAX: usize = 120;
/// A note's header: uid u16, items acknowledged u8, items u8, bytes of its items u16.
const HEAD: usize = 6;

/// A note's flags: pinned (first in the list), a checklist (its lines `[ ] `/`[x] `), a template (not a note: the
/// Templates button's, never synced); its colour (COLOURS) in bits 3–5.
pub const PIN: u8 = 1;
pub const LIST: u8 = 2;
pub const TEMPLATE: u8 = 4;
pub const COLOUR_SHIFT: u8 = 3;
/// A checklist line's start: to do, done.
pub const TODO: &[u8] = b"[ ] ";
pub const DONE: &[u8] = b"[x] ";

pub struct Own {
    b: [u8; CAP],
    n: usize,
    /// deleted here after the phone had them: `z` till it answers
    gone: [u16; GONE_MAX],
    n_gone: usize,
    next_uid: u16,
    /// a `U` under way: the note being replaced
    taking: Option<u16>,
    pub dirty: bool,
    /// each note's flags (PIN, LIST, TEMPLATE, colour), by uid; none: 0
    flags: [(u16, u8); MAX_NOTES],
    n_flags: usize,
    /// Notes' settings, the watch's (ui.rs: PREF_*)
    pub prefs: u8,
}

#[derive(Clone, Copy)]
struct At {
    o: usize,
    uid: u16,
    sent: usize,
    items: usize,
    size: usize,
}

impl Own {
    pub const fn new() -> Self {
        Own { b: [0; CAP], n: 0, gone: [0; GONE_MAX], n_gone: 0, next_uid: 1, taking: None, dirty: false, flags: [(0, 0); MAX_NOTES], n_flags: 0, prefs: 0 }
    }

    fn at(&self, o: usize) -> At {
        let b = &self.b[o..o + HEAD];
        At { o, uid: u16::from_le_bytes([b[0], b[1]]), sent: b[2].into(), items: b[3].into(), size: u16::from_le_bytes([b[4], b[5]]).into() }
    }

    fn put(&mut self, a: At) {
        let [u0, u1] = a.uid.to_le_bytes();
        let [s0, s1] = (a.size as u16).to_le_bytes();
        self.b[a.o..a.o + HEAD].copy_from_slice(&[u0, u1, a.sent as u8, a.items as u8, s0, s1]);
    }

    /// The notes, oldest first.
    fn each(&self) -> impl Iterator<Item = At> + '_ {
        let mut o = 0;
        core::iter::from_fn(move || {
            (o + HEAD <= self.n).then(|| {
                let a = self.at(o);
                o += HEAD + a.size;
                a
            })
        })
    }

    fn find(&self, uid: u16) -> Option<At> {
        self.each().find(|a| a.uid == uid)
    }

    pub fn count(&self) -> usize {
        self.each().count()
    }

    /// No notes, nothing deleted for the phone to hear of: nothing to keep.
    pub fn empty(&self) -> bool {
        self.n == 0 && self.n_gone == 0 && self.prefs == 0
    }

    pub fn bytes(&self) -> usize {
        self.n
    }

    /// The notes' uids, newest first (not the templates).
    pub fn uids(&self) -> ([u16; MAX_NOTES], usize) {
        self.kept(false)
    }

    /// The templates' uids, newest first.
    pub fn templates(&self) -> ([u16; MAX_NOTES], usize) {
        self.kept(true)
    }

    fn kept(&self, templates: bool) -> ([u16; MAX_NOTES], usize) {
        let mut v = [0; MAX_NOTES];
        let mut k = 0;
        for a in self.each() {
            if k < MAX_NOTES && (self.flags(a.uid) & TEMPLATE != 0) == templates {
                v[k] = a.uid;
                k += 1;
            }
        }
        v[..k].reverse();
        (v, k)
    }

    /// Item k of note uid.
    pub fn item(&self, uid: u16, k: usize) -> Option<&[u8]> {
        let a = self.find(uid)?;
        let mut i = a.o + HEAD;
        for j in 0..a.items {
            let len = usize::from(self.b[i]);
            if j == k {
                return Some(&self.b[i + 1..i + 1 + len]);
            }
            i += 1 + len;
        }
        None
    }

    pub fn items(&self, uid: u16) -> usize {
        self.find(uid).map_or(0, |a| a.items)
    }

    /// Note uid's flags (PIN, LIST, TEMPLATE, its colour).
    pub fn flags(&self, uid: u16) -> u8 {
        self.flags[..self.n_flags].iter().find(|f| f.0 == uid).map_or(0, |f| f.1)
    }

    pub fn set_flags(&mut self, uid: u16, f: u8) {
        self.dirty = true;
        if let Some(i) = self.flags[..self.n_flags].iter().position(|g| g.0 == uid) {
            if f == 0 {
                self.flags.copy_within(i + 1..self.n_flags, i);
                self.n_flags -= 1;
            } else {
                self.flags[i].1 = f;
            }
        } else if f != 0 && self.n_flags < MAX_NOTES {
            self.flags[self.n_flags] = (uid, f);
            self.n_flags += 1;
        }
    }

    /// Item k of note uid replaced in place (false: none, no room); the phone gets it again. The title (k 0): every
    /// item again (the phone takes item 0 as the new title, the lines in their places).
    pub fn set_item(&mut self, uid: u16, k: usize, text: &[u8]) -> bool {
        let t = cut(text);
        let Some(mut a) = self.find(uid) else { return false };
        if k >= a.items {
            return false;
        }
        let mut at = a.o + HEAD;
        for _ in 0..k {
            at += 1 + usize::from(self.b[at]);
        }
        let old = usize::from(self.b[at]);
        if self.n - old + t.len() > CAP {
            return false;
        }
        let (end, new_end) = (at + 1 + old, at + 1 + t.len());
        self.b.copy_within(end..self.n, new_end);
        self.b[at] = t.len() as u8;
        self.b[at + 1..new_end].copy_from_slice(t);
        self.n = self.n - old + t.len();
        a.size = a.size - old + t.len();
        a.sent = if k == 0 { 0 } else { a.sent.min(k) };
        self.put(a);
        self.dirty = true;
        true
    }

    /// A copy of note uid as a new note (a template's, or a note kept as a template): its uid, None (no room).
    pub fn copy(&mut self, uid: u16, flags: u8) -> Option<u16> {
        let mut b = [0u8; ITEM_MAX];
        let n = self.items(uid);
        let t = self.item(uid, 0)?;
        b[..t.len()].copy_from_slice(t);
        let new = self.create(&b[..t.len()])?;
        for k in 1..n {
            let t = self.item(uid, k).unwrap_or(&[]);
            let l = t.len();
            b[..l].copy_from_slice(t);
            if self.append(new, &b[..l]).is_none() {
                break;
            }
        }
        self.set_flags(new, flags);
        Some(new)
    }

    /// Whether the phone has all of it.
    pub fn synced(&self, uid: u16) -> bool {
        self.find(uid).is_some_and(|a| a.sent >= a.items)
    }

    /// A new note (newest): its uid, or None when there is no room.
    pub fn create(&mut self, title: &[u8]) -> Option<u16> {
        let t = cut(title);
        if self.count() >= MAX_NOTES || self.n + HEAD + 1 + t.len() > CAP {
            return None;
        }
        let mut uid = self.next_uid.max(1);
        while self.find(uid).is_some() || self.gone[..self.n_gone].contains(&uid) {
            uid = uid.wrapping_add(1).max(1);
        }
        self.next_uid = uid.wrapping_add(1).max(1);
        let o = self.n;
        self.put(At { o, uid, sent: 0, items: 1, size: 1 + t.len() });
        self.b[o + HEAD] = t.len() as u8;
        self.b[o + HEAD + 1..o + HEAD + 1 + t.len()].copy_from_slice(t);
        self.n += HEAD + 1 + t.len();
        self.dirty = true;
        Some(uid)
    }

    /// Note `uid`'s title replaced (false: no note, no room). The phone gets all its items again: it takes item 0 as
    /// the new title and keeps the lines it has once.
    pub fn set_title(&mut self, uid: u16, title: &[u8]) -> bool {
        self.set_item(uid, 0, title)
    }

    /// One more line: its item number, or None (no note, no room).
    pub fn append(&mut self, uid: u16, line: &[u8]) -> Option<usize> {
        let t = cut(line);
        let mut a = self.find(uid)?;
        if a.items >= 255 || self.n + 1 + t.len() > CAP {
            return None;
        }
        let end = a.o + HEAD + a.size;
        self.b.copy_within(end..self.n, end + 1 + t.len());
        self.b[end] = t.len() as u8;
        self.b[end + 1..end + 1 + t.len()].copy_from_slice(t);
        self.n += 1 + t.len();
        a.items += 1;
        a.size += 1 + t.len();
        self.put(a);
        self.dirty = true;
        Some(a.items - 1)
    }

    fn remove(&mut self, a: At) {
        let end = a.o + HEAD + a.size;
        self.b.copy_within(end..self.n, a.o);
        self.n -= HEAD + a.size;
        self.dirty = true;
    }

    /// Deleted on the watch: the phone is told (`z`) if it had it.
    pub fn delete(&mut self, uid: u16) {
        let Some(a) = self.find(uid) else { return };
        self.remove(a);
        self.set_flags(uid, 0);
        if a.sent > 0 && self.n_gone < GONE_MAX {
            self.gone[self.n_gone] = uid;
            self.n_gone += 1;
        }
    }

    /// Clean up: the notes the phone has whole leave the watch (they stay on the phone); how many went.
    pub fn clean(&mut self) -> usize {
        let mut k = 0;
        loop {
            let Some(a) = self.each().find(|a| a.sent >= a.items && self.flags(a.uid) & TEMPLATE == 0) else { break };
            self.remove(a);
            self.set_flags(a.uid, 0);
            k += 1;
        }
        k
    }

    /// The next asks for the phone, in order: deletions, then every item it lacks, then `j`, each
    /// message's bytes passed to `send`.
    pub fn sync(&self, mut send: impl FnMut(&[u8])) {
        for &uid in &self.gone[..self.n_gone] {
            let [u0, u1] = uid.to_le_bytes();
            send(&[b'z', u0, u1]);
        }
        let mut m = [0u8; 4 + ITEM_MAX];
        for a in self.each().filter(|a| self.flags(a.uid) & TEMPLATE == 0) {
            let [u0, u1] = a.uid.to_le_bytes();
            for k in a.sent..a.items {
                let t = self.item(a.uid, k).unwrap_or(&[]);
                m[..4].copy_from_slice(&[b'w', u0, u1, k as u8]);
                m[4..4 + t.len()].copy_from_slice(t);
                send(&m[..4 + t.len()]);
            }
        }
        let (uids, k) = self.uids();
        let mut j = [0u8; 1 + 2 * MAX_NOTES];
        j[0] = b'j';
        for (i, u) in uids[..k].iter().enumerate() {
            j[1 + 2 * i..3 + 2 * i].copy_from_slice(&u.to_le_bytes());
        }
        send(&j[..1 + 2 * k]);
    }

    /// `w uid k text` for item k (just made).
    pub fn ask(&self, uid: u16, k: usize, mut send: impl FnMut(&[u8])) {
        let Some(t) = self.item(uid, k) else { return };
        let [u0, u1] = uid.to_le_bytes();
        let mut m = [0u8; 4 + ITEM_MAX];
        m[..4].copy_from_slice(&[b'w', u0, u1, k as u8]);
        m[4..4 + t.len()].copy_from_slice(t);
        send(&m[..4 + t.len()]);
    }

    /// A message from the phone: Some(uid) when it was one of the sync's (that note changed or went), else None.
    pub fn message(&mut self, m: &[u8]) -> Option<u16> {
        let (&op, a) = m.split_first()?;
        if !matches!(op, b'a' | b'x' | b'U' | b'V' | b'u') || a.len() < 2 {
            return None;
        }
        let uid = u16::from_le_bytes([a[0], a[1]]);
        let rest = &a[2..];
        match op {
            b'a' if rest.len() == 1 => {
                let mut n = self.find(uid)?;
                let k = usize::from(rest[0]);
                if k == n.sent && n.sent < n.items {
                    n.sent += 1;
                    self.put(n);
                    self.dirty = true;
                }
            }
            b'x' => {
                if let Some(n) = self.find(uid) {
                    self.remove(n);
                }
                if let Some(i) = self.gone[..self.n_gone].iter().position(|&g| g == uid) {
                    self.gone.copy_within(i + 1..self.n_gone, i);
                    self.n_gone -= 1;
                    self.dirty = true;
                }
            }
            b'U' => {
                // only when the phone had all of ours (else ours go to it first, next time)
                let n = self.find(uid).filter(|n| n.sent >= n.items)?;
                self.remove(n);
                let t = cut(rest);
                // back in its place: last, as the newest
                if self.n + HEAD + 1 + t.len() > CAP {
                    self.taking = None;
                    return Some(uid);
                }
                let o = self.n;
                self.put(At { o, uid, sent: 1, items: 1, size: 1 + t.len() });
                self.b[o + HEAD] = t.len() as u8;
                self.b[o + HEAD + 1..o + HEAD + 1 + t.len()].copy_from_slice(t);
                self.n += HEAD + 1 + t.len();
                self.taking = Some(uid);
            }
            b'V' if self.taking == Some(uid) => {
                // (what doesn't fit is left out: the phone keeps it)
                if self.append(uid, rest).is_some() {
                    let mut n = self.find(uid)?;
                    n.sent = n.items;
                    self.put(n);
                }
            }
            b'u' => {
                self.taking = None;
            }
            _ => return None,
        }
        self.dirty = true;
        Some(uid)
    }

    /// `O 1 next_uid n_gone gone… n:u16 notes…`
    pub fn save(&mut self, out: &mut [u8]) -> usize {
        let mut k = 0;
        let mut put = |b: &[u8]| {
            out[k..k + b.len()].copy_from_slice(b);
            k += b.len();
        };
        put(&[b'O', 1]);
        put(&self.next_uid.to_le_bytes());
        put(&[self.n_gone as u8]);
        for g in &self.gone[..self.n_gone] {
            put(&g.to_le_bytes());
        }
        put(&(self.n as u16).to_le_bytes());
        put(&self.b[..self.n]);
        // the watch's own: `F n (uid flags)… prefs`
        put(&[b'F', self.n_flags as u8]);
        for &(u, f) in &self.flags[..self.n_flags] {
            put(&u.to_le_bytes());
            put(&[f]);
        }
        put(&[self.prefs]);
        self.dirty = false;
        k
    }

    pub fn load(&mut self, d: &[u8]) -> bool {
        if d.len() < 5 || d[0] != b'O' || d[1] != 1 {
            return false;
        }
        let ng = usize::from(d[4]).min(GONE_MAX);
        let at = 5 + 2 * ng;
        let Some(nb) = d.get(at..at + 2) else { return false };
        let n = usize::from(u16::from_le_bytes([nb[0], nb[1]])).min(CAP);
        let Some(notes) = d.get(at + 2..at + 2 + n) else { return false };
        self.next_uid = u16::from_le_bytes([d[2], d[3]]);
        for i in 0..ng {
            self.gone[i] = u16::from_le_bytes([d[5 + 2 * i], d[6 + 2 * i]]);
        }
        self.n_gone = ng;
        self.b[..n].copy_from_slice(notes);
        self.n = n;
        // a note cut short (a bad blob): the ones before it stay
        let mut o = 0;
        while o + HEAD <= self.n {
            let a = self.at(o);
            if o + HEAD + a.size > self.n || a.sent > a.items {
                self.n = o;
                break;
            }
            o += HEAD + a.size;
        }
        self.n = self.n.min(o);
        // the flags and settings after them (none in a blob from before them)
        let mut t = at + 2 + n;
        if d.get(t) == Some(&b'F') {
            let k = usize::from(*d.get(t + 1).unwrap_or(&0)).min(MAX_NOTES);
            t += 2;
            self.n_flags = 0;
            for _ in 0..k {
                let Some(f) = d.get(t..t + 3) else { break };
                self.flags[self.n_flags] = (u16::from_le_bytes([f[0], f[1]]), f[2]);
                self.n_flags += 1;
                t += 3;
            }
            self.prefs = *d.get(t).unwrap_or(&0);
        }
        true
    }
}

/// At most ITEM_MAX bytes, cut on a character.
fn cut(t: &[u8]) -> &[u8] {
    if t.len() <= ITEM_MAX {
        return t;
    }
    let mut n = ITEM_MAX;
    while n > 0 && t[n] & 0xC0 == 0x80 {
        n -= 1;
    }
    &t[..n]
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::boxed::Box;
    use std::vec::Vec;

    fn asks(o: &Own) -> Vec<Vec<u8>> {
        let mut v = Vec::new();
        o.sync(|m| v.push(m.to_vec()));
        v
    }

    #[test]
    fn renames_and_sends_again() {
        let mut o = Box::new(Own::new());
        let a = o.create(b"Shop").unwrap();
        o.append(a, b"milk").unwrap();
        let b = o.create(b"Later").unwrap();
        o.message(&[b'a', a as u8, (a >> 8) as u8, 1]);
        assert!(o.set_title(a, b"Groceries for the week"));
        assert_eq!(o.item(a, 0).unwrap(), b"Groceries for the week");
        assert_eq!(o.item(a, 1).unwrap(), b"milk");
        assert_eq!(o.item(b, 0).unwrap(), b"Later");
        assert!(!o.synced(a));
        assert!(o.set_title(a, b"Go"));
        assert_eq!(o.item(a, 0).unwrap(), b"Go");
        assert_eq!(o.item(b, 0).unwrap(), b"Later");
        assert!(!o.set_title(999, b"x"));
    }

    #[test]
    fn made_offline_then_synced() {
        let mut o = Box::new(Own::new());
        let u = o.create(b"Shopping").unwrap();
        assert_eq!(o.append(u, b"milk"), Some(1));
        assert_eq!(o.append(u, b"eggs"), Some(2));
        let a = asks(&o);
        assert_eq!(a[0], [&[b'w', 1, 0, 0][..], b"Shopping"].concat());
        assert_eq!(a[2], [&[b'w', 1, 0, 2][..], b"eggs"].concat());
        assert_eq!(a[3], [b'j', 1, 0]);
        for k in 0..3 {
            o.message(&[b'a', 1, 0, k]);
        }
        assert!(o.synced(u));
        assert_eq!(asks(&o), [std::vec![b'j', 1, 0]]);
        // a second ack of the same item changes nothing
        o.message(&[b'a', 1, 0, 2]);
        assert_eq!(o.items(u), 3);
    }

    #[test]
    fn delete_tells_the_phone_once_it_had_it() {
        let mut o = Box::new(Own::new());
        let a = o.create(b"a").unwrap();
        let b = o.create(b"b").unwrap();
        o.message(&[b'a', a as u8, 0, 0]);
        o.delete(a);
        o.delete(b);
        assert_eq!(asks(&o), [std::vec![b'z', 1, 0], std::vec![b'j']]);
        o.message(&[b'x', 1, 0]);
        assert_eq!(asks(&o), [std::vec![b'j']]);
        // the uid isn't used again while the phone may still have it
        assert_eq!(o.create(b"c"), Some(3));
    }

    #[test]
    fn the_phones_copy_replaces_a_synced_one() {
        let mut o = Box::new(Own::new());
        let u = o.create(b"t").unwrap();
        o.message(&[b'a', 1, 0, 0]);
        o.message(&[&[b'U', 1, 0][..], b"Title"].concat());
        o.message(&[&[b'V', 1, 0][..], b"one"].concat());
        o.message(&[&[b'V', 1, 0][..], b"two"].concat());
        o.message(&[b'u', 1, 0]);
        assert_eq!(o.item(u, 0), Some(&b"Title"[..]));
        assert_eq!(o.item(u, 2), Some(&b"two"[..]));
        assert!(o.synced(u));
        // not while ours are still going to it
        o.append(u, b"three");
        assert_eq!(o.message(&[&[b'U', 1, 0][..], b"Other"].concat()), None);
        assert_eq!(o.item(u, 0), Some(&b"Title"[..]));
        // deleted on the phone
        o.message(&[b'x', 1, 0]);
        assert_eq!(o.count(), 0);
    }

    #[test]
    fn clean_keeps_what_the_phone_lacks() {
        let mut o = Box::new(Own::new());
        let a = o.create(b"a").unwrap();
        let b = o.create(b"b").unwrap();
        o.message(&[b'a', a as u8, 0, 0]);
        assert_eq!(o.clean(), 1);
        assert_eq!(o.uids().1, 1);
        assert!(o.item(b, 0).is_some());
        assert!(asks(&o).iter().all(|m| m[0] != b'z'));
    }

    #[test]
    fn saved_and_loaded() {
        let mut o = Box::new(Own::new());
        let u = o.create(b"x").unwrap();
        o.append(u, "é".repeat(80).as_bytes());
        let y = o.create(b"y").unwrap();
        o.delete(y);
        let mut buf = std::vec![0u8; 4096];
        let n = o.save(&mut buf);
        let mut p = Box::new(Own::new());
        assert!(p.load(&buf[..n]));
        assert_eq!(p.item(u, 1).unwrap().len(), 120);
        assert_eq!(p.uids().1, 1);
        assert!(!p.load(&buf[..4]));
    }

    #[test]
    fn full_is_refused() {
        let mut o = Box::new(Own::new());
        for _ in 0..MAX_NOTES {
            assert!(o.create(b"n").is_some());
        }
        assert!(o.create(b"n").is_none());
        let u = o.uids().0[0];
        while o.append(u, &[b'a'; 120]).is_some() {}
        assert!(o.bytes() <= CAP);
    }

    #[test]
    fn a_line_ticked_goes_again_in_its_place() {
        let mut o = Box::new(Own::new());
        let u = o.create(b"Shop").unwrap();
        o.append(u, b"[ ] milk").unwrap();
        o.append(u, b"[ ] eggs").unwrap();
        for k in 0..3 {
            o.message(&[b'a', 1, 0, k]);
        }
        assert!(o.synced(u));
        assert!(o.set_item(u, 1, b"[x] milk"));
        assert_eq!(o.item(u, 1).unwrap(), b"[x] milk");
        assert_eq!(o.item(u, 2).unwrap(), b"[ ] eggs");
        // from item 1 again (the phone puts each in its place)
        let a = asks(&o);
        assert_eq!(a[0], [&[b'w', 1, 0, 1][..], b"[x] milk"].concat());
        assert_eq!(a.len(), 3);
        assert!(!o.set_item(u, 3, b"x"));
    }

    #[test]
    fn templates_stay_on_the_watch() {
        let mut o = Box::new(Own::new());
        let n = o.create(b"Trip").unwrap();
        o.append(n, b"[ ] passport").unwrap();
        o.set_flags(n, PIN | LIST | (3 << COLOUR_SHIFT));
        let t = o.copy(n, TEMPLATE | LIST).unwrap();
        assert_eq!(o.item(t, 1).unwrap(), b"[ ] passport");
        assert_eq!(o.uids().1, 1);
        assert_eq!(o.templates(), ({ let mut v = [0; MAX_NOTES]; v[0] = t; v }, 1));
        // not sent, not in the phone's `j`, not cleaned up
        assert!(asks(&o).iter().all(|m| m[1..3] != t.to_le_bytes() && (m[0] != b'j' || m.len() == 3)));
        for k in 0..2 {
            o.message(&[b'a', n as u8, 0, k]);
        }
        assert_eq!(o.clean(), 1);
        assert_eq!(o.templates().1, 1);
        // flags and settings kept in the blob
        o.prefs = 5;
        let u = o.copy(t, LIST).unwrap();
        o.set_flags(u, LIST | PIN);
        let mut buf = std::vec![0u8; 4096];
        let k = o.save(&mut buf);
        let mut p = Box::new(Own::new());
        assert!(p.load(&buf[..k]));
        assert_eq!((p.flags(t), p.flags(u), p.prefs), (TEMPLATE | LIST, LIST | PIN, 5));
        p.delete(u);
        assert_eq!(p.flags(u), 0);
    }
}
