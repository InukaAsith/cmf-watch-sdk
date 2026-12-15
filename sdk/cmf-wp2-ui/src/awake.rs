//! The screen kept on for as long as any of an app's reasons holds (navigating, something loading …): each reason is
//! a bit, the loader is told only when the screen should change.

use cmf_wp2_app::Api;

/// Something is loading or coming from the phone (a list, a map, a picture).
pub const LOADING: u8 = 1;
/// The app's own reason (Maps: navigating).
pub const OWN: u8 = 2;

#[derive(Clone, Copy, Default)]
pub struct Awake {
    reasons: u8,
    /// when the loading began (it holds the screen at most LOAD_MS: a phone that never answers can't drain the watch)
    since: Option<u32>,
}

/// The longest one loading keeps the screen on.
pub const LOAD_MS: u32 = 45_000;

impl Awake {
    pub const fn new() -> Awake {
        Awake { reasons: 0, since: None }
    }

    /// Reason `bit` holds (`on`) or not: the screen is kept on while any holds.
    pub fn set(&mut self, api: &Api, bit: u8, on: bool) {
        let next = if on { self.reasons | bit } else { self.reasons & !bit };
        if (next != 0) != (self.reasons != 0) {
            api.keep_screen_on(next != 0);
        }
        self.reasons = next;
    }

    /// Something loading (`on`) at `now`: the screen kept on while it lasts, LOAD_MS at most.
    pub fn loading(&mut self, api: &Api, on: bool, now: u32) {
        let since = if on { *self.since.get_or_insert(now) } else { now };
        if !on {
            self.since = None;
        }
        self.set(api, LOADING, on && now.wrapping_sub(since) < LOAD_MS);
    }

    pub fn on(&self) -> bool {
        self.reasons != 0
    }
}
