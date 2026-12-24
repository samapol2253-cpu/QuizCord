//! Keys read system-wide (also while RustCord isn't the focused window):
//! Push-to-Talk's shortcut, and the Toggle Mute / Toggle Deafen keybinds.
//! Windows only; elsewhere nothing is ever pressed.
//!
//! One small thread looks at the keys (GetAsyncKeyState, which only reads
//! them: every app still gets them, as with Discord's keybinds). While Push
//! to Talk is on it looks every 8 ms and tells the voice engine whether to
//! send; with only a toggle keybind set, every 20 ms. With neither, it is
//! parked until one is set.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The Push-to-Talk key (a Windows virtual-key code); 0 = voice activity.
static PTT_KEY: AtomicU32 = AtomicU32::new(0);
/// The key thread, once started (`None` if it couldn't start).
static WATCHER: OnceLock<Option<std::thread::Thread>> = OnceLock::new();

/// Custom Keybinds' toggles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Mute,
    Deafen,
}

impl Toggle {
    fn bit(self) -> u8 {
        match self {
            Toggle::Mute => 1,
            Toggle::Deafen => 2,
        }
    }
}

/// The toggle keybinds, Mute then Deafen: the virtual key with the modifier
/// bits (`overlay::MOD_*`) shifted above it; 0 = not set.
static TOGGLE_KEYS: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// Toggle keybinds pressed since RustCord's frame last looked ([`Toggle::bit`]s).
static PRESSED: AtomicU8 = AtomicU8::new(0);
/// RustCord's window, woken when a toggle keybind is pressed.
static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// Lets a toggle keybind wake RustCord's window (called once at start).
pub fn install(ctx: &eframe::egui::Context) {
    let _ = CTX.set(ctx.clone());
}

/// The toggle keybinds pressed since the last call: (mute, deafen).
pub fn take_toggles() -> (bool, bool) {
    let bits = PRESSED.swap(0, Ordering::AcqRel);
    (bits & Toggle::Mute.bit() != 0, bits & Toggle::Deafen.bit() != 0)
}

/// System → Custom Keybinds: the Toggle Mute and Toggle Deafen shortcuts, as
/// (virtual key, `overlay::MOD_*` modifier bits); `None` for one not set.
/// Cheap when nothing changed (it's called with every settings change).
#[cfg(windows)]
pub fn set_toggle_keys(mute: Option<(u32, u32)>, deafen: Option<(u32, u32)>) {
    let pack = |combo: Option<(u32, u32)>| combo.map_or(0, |(key, mods)| (key & 0xffff) | mods << 16);
    let mut changed = false;
    for (slot, combo) in TOGGLE_KEYS.iter().zip([mute, deafen]) {
        changed |= slot.swap(pack(combo), Ordering::AcqRel) != pack(combo);
    }
    if changed && (mute.is_some() || deafen.is_some()) {
        wake_watcher();
    }
}

#[cfg(not(windows))]
pub fn set_toggle_keys(_: Option<(u32, u32)>, _: Option<(u32, u32)>) {}

/// The toggle keybinds as (which, (key, modifiers)) while set.
fn toggle_keys() -> [(Toggle, Option<(u32, u32)>); 2] {
    let unpack = |slot: &AtomicU32| {
        let v = slot.load(Ordering::Acquire);
        (v != 0).then_some((v & 0xffff, v >> 16))
    };
    [(Toggle::Mute, unpack(&TOGGLE_KEYS[0])), (Toggle::Deafen, unpack(&TOGGLE_KEYS[1]))]
}

/// The modifiers held right now, as `overlay::MOD_*` bits (Alt, Ctrl, Shift).
#[cfg(windows)]
fn held_modifiers() -> u32 {
    use crate::overlay::{MOD_ALT, MOD_CONTROL, MOD_SHIFT};
    [(0x12, MOD_ALT), (0x11, MOD_CONTROL), (0x10, MOD_SHIFT)].into_iter().filter(|(vk, _)| pressed(*vk)).fold(0, |m, (_, bit)| m | bit)
}

#[cfg(not(windows))]
fn held_modifiers() -> u32 {
    0
}

/// How long you keep sending after letting go (Discord's default release delay).
const RELEASE_MS: u64 = 20;
/// How often the keys are looked at: with Push to Talk on, and with only a
/// toggle keybind set (a key press lasts far longer).
const PTT_POLL: Duration = Duration::from_millis(8);
const TOGGLE_POLL: Duration = Duration::from_millis(20);

#[cfg(windows)]
pub fn pressed(vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    vk != 0 && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0
}

#[cfg(not(windows))]
pub fn pressed(_: u32) -> bool {
    false
}

/// A key or extra mouse button that is down right now (for recording a
/// shortcut). The left and right mouse buttons don't count: they're how you
/// click the button that records.
pub fn any_pressed() -> Option<u32> {
    // 4 middle button, 5/6 side buttons, 8.. keyboard. The generic Shift /
    // Ctrl / Alt codes (0x10–0x12) are skipped for their left/right ones.
    (4..=254u32).filter(|vk| !matches!(vk, 7 | 0x10..=0x12)).find(|vk| pressed(*vk))
}

/// The middle mouse button's code.
pub const MIDDLE_BUTTON: u32 = 4;

/// The middle and side mouse buttons' codes (Windows' VK_MBUTTON,
/// VK_XBUTTON1 "Mouse 4", VK_XBUTTON2 "Mouse 5").
const MOUSE_BUTTONS: [u32; 3] = [MIDDLE_BUTTON, 5, 6];

fn is_mouse_button(vk: u32) -> bool {
    MOUSE_BUTTONS.contains(&vk)
}

/// A Toggle Mute / Toggle Deafen shortcut being pressed right now (for
/// recording it), as (key, modifiers): what the overlay's lock shortcut
/// takes ([`crate::overlay::combo_pressed`]: a key with Shift, Ctrl or Alt,
/// or an F key), or a middle or side mouse button, which may be one on its
/// own: it types nothing.
#[cfg(windows)]
pub fn toggle_combo_pressed() -> Option<(u32, u32)> {
    match MOUSE_BUTTONS.into_iter().find(|vk| pressed(*vk)) {
        Some(button) => Some((button, held_modifiers())),
        None => crate::overlay::combo_pressed(),
    }
}

/// Whether `vk` is the Push-to-Talk key right now.
pub fn is_push_to_talk(vk: u32) -> bool {
    vk != 0 && PTT_KEY.load(Ordering::Acquire) == vk
}

/// What to call a key in the settings.
pub fn name(vk: u32) -> String {
    match vk {
        0 => crate::i18n::tr("None").into(),
        MIDDLE_BUTTON => crate::i18n::tr("Middle Mouse").into(),
        5 => crate::i18n::tr("Mouse 4").into(),
        6 => crate::i18n::tr("Mouse 5").into(),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0d => "Enter".into(),
        0x13 => "Pause".into(),
        0x14 => "Caps Lock".into(),
        0x1b => "Esc".into(),
        0x20 => crate::i18n::tr("Space").into(),
        0x21 => "Page Up".into(),
        0x22 => "Page Down".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2d => "Insert".into(),
        0x2e => "Delete".into(),
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(vk).map(String::from).unwrap_or_default(),
        0x60..=0x69 => crate::i18n::trf("Numpad {n}", &[("n", &(vk - 0x60))]),
        0x6a => "Numpad *".into(),
        0x6b => "Numpad +".into(),
        0x6d => "Numpad -".into(),
        0x6e => "Numpad .".into(),
        0x6f => "Numpad /".into(),
        0x70..=0x87 => format!("F{}", vk - 0x6f),
        0x90 => "Num Lock".into(),
        0x91 => "Scroll Lock".into(),
        0xa0 => "Left Shift".into(),
        0xa1 => "Right Shift".into(),
        0xa2 => "Left Ctrl".into(),
        0xa3 => "Right Ctrl".into(),
        0xa4 => "Left Alt".into(),
        0xa5 => "Right Alt".into(),
        0xba => ";".into(),
        0xbb => "=".into(),
        0xbc => ",".into(),
        0xbd => "-".into(),
        0xbe => ".".into(),
        0xbf => "/".into(),
        0xc0 => "`".into(),
        0xdb => "[".into(),
        0xdc => "\\".into(),
        0xdd => "]".into(),
        0xde => "'".into(),
        other => crate::i18n::trf("Key {code}", &[("code", &format_args!("{other:#04x}"))]),
    }
}

/// Voice & Video → Input Mode: `Some(key)` sends your microphone only while
/// that key is held; `None` goes back to voice activity.
pub fn set_push_to_talk(key: Option<u32>) {
    let key = key.filter(|k| *k != 0);
    let before = PTT_KEY.swap(key.unwrap_or(0), Ordering::AcqRel);
    if key.is_none() {
        voice::set_push_to_talk(None);
        return;
    }
    // (Called again with the same key, e.g. while a volume slider moves: a
    // held key must stay held, and the thread is already looking.)
    if before == 0 {
        voice::set_push_to_talk(Some(false));
        wake_watcher();
    }
}

/// Starts the key thread the first time; wakes it if it is parked.
fn wake_watcher() {
    let watcher = WATCHER.get_or_init(|| match std::thread::Builder::new().name("rustcord-keys".into()).spawn(watch) {
        Ok(handle) => Some(handle.thread().clone()),
        Err(e) => {
            log::warn!("keys: couldn't start: {e}");
            None
        }
    });
    if let Some(thread) = watcher {
        thread.unpark();
    }
}

/// The key thread: Push to Talk's key held or not, and toggle keybinds
/// pressed. A toggle counts once per press, when its key goes down while
/// exactly its modifiers are held (holding it doesn't repeat).
fn watch() {
    let mut released_at: Option<Instant> = None;
    let mut sending = false;
    // Toggle keys that were down at the last look ([`Toggle::bit`]s).
    let mut down = 0u8;
    loop {
        let ptt = PTT_KEY.load(Ordering::Acquire);
        let toggles = toggle_keys();
        if ptt == 0 && toggles.iter().all(|(_, combo)| combo.is_none()) {
            (sending, released_at, down) = (false, None, 0);
            // (Unparked by set_push_to_talk / set_toggle_keys; a wake-up with
            // nothing set just parks again.)
            std::thread::park();
            continue;
        }
        if ptt == 0 {
            sending = false;
        } else {
            let want = if pressed(ptt) {
                released_at = None;
                true
            } else {
                let since = *released_at.get_or_insert_with(Instant::now);
                sending && since.elapsed() < Duration::from_millis(RELEASE_MS)
            };
            if want != sending {
                sending = want;
                // (Checked again: the mode may have changed while RustCord looked.)
                if PTT_KEY.load(Ordering::Acquire) != 0 {
                    voice::set_push_to_talk(Some(sending));
                }
            }
        }
        let hit = toggle_hits(toggles, &mut down, pressed, held_modifiers);
        if hit != 0 {
            PRESSED.fetch_or(hit, Ordering::AcqRel);
            if let Some(ctx) = CTX.get() {
                ctx.request_repaint();
            }
        }
        std::thread::sleep(if ptt != 0 { PTT_POLL } else { TOGGLE_POLL });
    }
}

/// One look at the toggle keybinds: the ones ([`Toggle::bit`]s) whose key
/// went down since the last look while exactly their modifiers are held (a
/// mouse button set on its own counts with any: Shift held to run in a
/// game mustn't stop it). `down` keeps which of their keys are down between
/// looks.
fn toggle_hits(toggles: [(Toggle, Option<(u32, u32)>); 2], down: &mut u8, key_down: impl Fn(u32) -> bool, modifiers: impl Fn() -> u32) -> u8 {
    let mut hit = 0;
    for (which, combo) in toggles {
        match combo {
            Some((key, mods)) if key_down(key) => {
                let held = |m: u32| m == mods || (mods == 0 && is_mouse_button(key));
                if *down & which.bit() == 0 && held(modifiers()) {
                    hit |= which.bit();
                }
                *down |= which.bit();
            }
            _ => *down &= !which.bit(),
        }
    }
    hit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_toggle_counts_once_per_press_and_only_with_its_modifiers() {
        // Toggle Mute on Shift+M (0x4d), Toggle Deafen not set.
        let keys = [(Toggle::Mute, Some((0x4d, 4))), (Toggle::Deafen, None)];
        let mut down = 0;
        let look = |down: &mut u8, m: bool, mods: u32| toggle_hits(keys, down, |vk| m && vk == 0x4d, || mods);
        assert_eq!(look(&mut down, true, 4), Toggle::Mute.bit());
        // Held down: no repeat.
        assert_eq!(look(&mut down, true, 4), 0);
        assert_eq!(look(&mut down, false, 4), 0);
        // M alone, or with Ctrl too, is just typing.
        assert_eq!(look(&mut down, true, 0), 0);
        assert_eq!(look(&mut down, false, 0), 0);
        assert_eq!(look(&mut down, true, 4 | 2), 0);
        // Shift pressed after M went down doesn't count either.
        assert_eq!(look(&mut down, true, 4), 0);
        assert_eq!(look(&mut down, false, 0), 0);
        assert_eq!(look(&mut down, true, 4), Toggle::Mute.bit());
    }

    #[test]
    fn a_mouse_button_on_its_own_toggles_with_any_modifier_held() {
        // Toggle Mute on Mouse 4, Toggle Deafen on Ctrl + Mouse 5.
        let keys = [(Toggle::Mute, Some((5, 0))), (Toggle::Deafen, Some((6, 2)))];
        let mut down = 0;
        let look = |down: &mut u8, button: u32, mods: u32| toggle_hits(keys, down, |vk| vk == button, || mods);
        assert_eq!(look(&mut down, 5, 0), Toggle::Mute.bit());
        assert_eq!(look(&mut down, 0, 0), 0);
        // Shift held (running in a game): still toggles.
        assert_eq!(look(&mut down, 5, 4), Toggle::Mute.bit());
        assert_eq!(look(&mut down, 0, 0), 0);
        // A combination with a mouse button still wants its modifiers.
        assert_eq!(look(&mut down, 6, 0), 0);
        assert_eq!(look(&mut down, 0, 0), 0);
        assert_eq!(look(&mut down, 6, 2), Toggle::Deafen.bit());
        assert!(is_mouse_button(5) && is_mouse_button(MIDDLE_BUTTON) && !is_mouse_button(0x4d));
    }
}
