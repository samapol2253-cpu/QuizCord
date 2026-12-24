//! The notification-area (tray) icon, like Discord's: click it to bring
//! RustCord up; right-click for its menu (dark, laid out like Discord's: the
//! name, Open RustCord, the call's Mute / Deafen / voice settings while in
//! one, Check For Updates..., then RustCord's own About, Reset RustCord and
//! Restart, and Quit RustCord). On Windows the icon also shows how you are,
//! as Discord's does. Also: closing the window to it on Windows, and
//! Windows 11's rounded corners for the frameless window.
//!
//! The icon lives on its own thread with a hidden window for its messages
//! (plain Win32: Shell_NotifyIcon, TrackPopupMenu); picks reach the app over a
//! channel and wake it. On Linux it is a StatusNotifierItem on the session bus
//! (`ksni`), which is what KDE, XFCE and Cinnamon panels show.

#[cfg(not(any(windows, target_os = "linux")))]
use std::sync::mpsc::Receiver;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Open,
    About,
    /// "Check For Updates...": Settings → About, checking right away.
    CheckForUpdates,
    /// The call's items (Windows, while in a call).
    #[cfg(windows)]
    ToggleMute,
    #[cfg(windows)]
    ToggleDeafen,
    #[cfg(windows)]
    VoiceSettings,
    /// Confirmed: log out, clear RustCord's settings and cache, restart.
    Reset,
    Restart,
    Quit,
    /// A RustCord notification was clicked.
    Notification,
    /// Linux: the desktop started showing status notifier items again.
    #[cfg(target_os = "linux")]
    TrayUp,
    /// Linux: the desktop stopped showing them (a panel restart, or GNOME
    /// without the AppIndicator extension). The window must not stay hidden.
    #[cfg(target_os = "linux")]
    TrayDown,
}

#[cfg(windows)]
pub use win::{ask_other_to_show, ask_others_to_quit, cloak, flash_taskbar, from_tray, has_taskbar_button, is_foreground, notify, others_running, remove, round_corners, set_badge, set_quitting, set_tray_state, taskbar_restarted, set_window_icons, start, start_minimized, system_animations, system_high_contrast, system_light_theme, take_keyboard_focus, to_tray};
#[cfg(target_os = "linux")]
pub use linux::{remove, start};

#[cfg(not(any(windows, target_os = "linux")))]
pub fn start(_: eframe::egui::Context) -> Option<Receiver<TrayAction>> {
    None
}
#[cfg(not(any(windows, target_os = "linux")))]
pub fn remove() {}
#[cfg(not(windows))]
pub fn round_corners(_: isize) {}
#[cfg(not(windows))]
pub fn to_tray(_: isize) {}
#[cfg(not(windows))]
pub fn from_tray(_: isize) {}
#[cfg(not(windows))]
pub fn cloak(_: isize, _: bool) {}
#[cfg(not(windows))]
pub fn start_minimized(_: isize, _: bool, _: bool) {}
#[cfg(not(windows))]
pub fn is_foreground(_: isize) -> Option<bool> {
    None
}
#[cfg(not(windows))]
pub fn take_keyboard_focus(_: isize) {}
#[cfg(not(windows))]
pub fn set_quitting() {}
#[cfg(not(windows))]
pub fn set_window_icons(_: isize) {}
#[cfg(not(windows))]
pub fn notify(_: &str, _: &str) {}
#[cfg(not(windows))]
pub fn flash_taskbar(_: isize) {}
#[cfg(not(windows))]
pub fn set_tray_state(_: TrayState) {}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn set_badge(_: isize, _: Badge) {}
/// (Elsewhere the badge has nothing to lose it.)
#[cfg(not(windows))]
pub fn has_taskbar_button(_: isize) -> bool {
    true
}
#[cfg(not(windows))]
pub fn taskbar_restarted() -> bool {
    false
}

/// macOS: the badge on RustCord's Dock icon, as Discord's app shows it: the
/// mention count, or a dot for unread messages.
#[cfg(target_os = "macos")]
pub fn set_badge(_: isize, badge: Badge) {
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    // The Dock is reached from the main thread, which the UI runs on.
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    let label = match badge {
        Badge::None => None,
        Badge::Dot => Some(NSString::from_str("•")),
        Badge::Count(n) => Some(NSString::from_str(&n.to_string())),
    };
    NSApplication::sharedApplication(mtm).dockTile().setBadgeLabel(label.as_deref());
}

/// macOS: an Edit menu (Undo, Redo, Cut, Copy, Paste, Select All) in the
/// menu bar. Web views (the login page, captchas) only get Cmd+C / Cmd+V
/// through one (#21). RustCord's own text fields read those keys
/// themselves: the items are off while nothing in the window answers them,
/// so the keys reach the window as before.
#[cfg(target_os = "macos")]
pub fn add_edit_menu() {
    use objc2::{sel, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;
    let Some(mtm) = objc2::MainThreadMarker::new() else { return };
    // winit's menu bar (the app menu) is there once the app has launched.
    let Some(bar) = NSApplication::sharedApplication(mtm).mainMenu() else { return };
    let edit = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Edit"));
    let items = [
        Some(("Undo", sel!(undo:), "z")),
        // An upper-case key means Shift too.
        Some(("Redo", sel!(redo:), "Z")),
        None,
        Some(("Cut", sel!(cut:), "x")),
        Some(("Copy", sel!(copy:), "c")),
        Some(("Paste", sel!(paste:), "v")),
        Some(("Select All", sel!(selectAll:), "a")),
    ];
    for item in items {
        let item = match item {
            // SAFETY: standard responder actions, sent to whatever is focused.
            Some((title, action, key)) => unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(action), &NSString::from_str(key))
            },
            None => NSMenuItem::separatorItem(mtm),
        };
        edit.addItem(&item);
    }
    let holder = NSMenuItem::new(mtm);
    holder.setSubmenu(Some(&edit));
    bar.addItem(&holder);
}
#[cfg(not(windows))]
pub fn system_animations() -> bool {
    true
}
#[cfg(not(windows))]
pub fn system_light_theme() -> bool {
    false
}
#[cfg(not(windows))]
pub fn system_high_contrast() -> bool {
    false
}

/// Linux: the notification-area icon, a StatusNotifierItem on D-Bus (what
/// KDE, XFCE and Cinnamon show; GNOME needs the AppIndicator extension).
#[cfg(target_os = "linux")]
mod linux {
    use super::TrayAction;
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Mutex, OnceLock};

    /// The running tray service, kept so it can be taken down before exiting.
    static TRAY: OnceLock<Mutex<Option<ksni::blocking::Handle<Tray>>>> = OnceLock::new();

    struct Tray {
        tx: Sender<TrayAction>,
        ctx: eframe::egui::Context,
    }

    impl Tray {
        fn send(&self, action: TrayAction) {
            let _ = self.tx.send(action);
            // The window may be hidden: wake the UI so it sees the pick.
            self.ctx.request_repaint();
        }
    }

    impl ksni::Tray for Tray {
        fn id(&self) -> String {
            "rustcord".into()
        }
        fn title(&self) -> String {
            "QuizCord".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            icon()
        }
        /// Left click, like Windows' tray icon: bring RustCord up.
        fn activate(&mut self, _x: i32, _y: i32) {
            self.send(TrayAction::Open);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::{MenuItem, StandardItem};
            // Laid out like Discord's, the name on top and greyed. (Windows
            // also offers Reset; its native message box asks first. There's
            // no confirmation dialog here yet, so it's left out.)
            vec![
                StandardItem { label: "QuizCord".into(), enabled: false, ..Default::default() }.into(),
                MenuItem::Separator,
                StandardItem { label: crate::i18n::tr("Open QuizCord").into(), activate: Box::new(|t: &mut Tray| t.send(TrayAction::Open)), ..Default::default() }.into(),
                MenuItem::Separator,
                StandardItem { label: crate::i18n::tr("Check For Updates...").into(), activate: Box::new(|t: &mut Tray| t.send(TrayAction::CheckForUpdates)), ..Default::default() }.into(),
                StandardItem { label: crate::i18n::tr("About").into(), activate: Box::new(|t: &mut Tray| t.send(TrayAction::About)), ..Default::default() }.into(),
                StandardItem { label: crate::i18n::tr("Restart").into(), activate: Box::new(|t: &mut Tray| t.send(TrayAction::Restart)), ..Default::default() }.into(),
                MenuItem::Separator,
                StandardItem { label: crate::i18n::tr("Quit QuizCord").into(), activate: Box::new(|t: &mut Tray| t.send(TrayAction::Quit)), ..Default::default() }.into(),
            ]
        }
        /// A panel restart takes the watcher away for a moment: keep the
        /// service waiting, and tell the app so a hidden window comes back.
        fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
            self.send(TrayAction::TrayDown);
            true
        }
        fn watcher_online(&self) {
            self.send(TrayAction::TrayUp);
        }
    }

    /// RustCord's icon at the sizes panels ask for. A host scales whatever it
    /// gets, but a few exact sizes stay crisp.
    fn icon() -> Vec<ksni::Icon> {
        static ICON: OnceLock<Vec<ksni::Icon>> = OnceLock::new();
        ICON.get_or_init(|| {
            let img = match image::load_from_memory(include_bytes!("../assets/icon-256.png")) {
                Ok(img) => img,
                Err(e) => {
                    log::warn!("tray: couldn't decode the icon ({e})");
                    return Vec::new();
                }
            };
            [16u32, 22, 24, 32, 48]
                .into_iter()
                .map(|size| {
                    let img = img.resize_exact(size, size, image::imageops::FilterType::Lanczos3).into_rgba8();
                    let (width, height) = img.dimensions();
                    let mut data = img.into_vec();
                    // ksni wants ARGB32 in network byte order; image gives RGBA.
                    for pixel in data.as_chunks_mut::<4>().0 {
                        pixel.rotate_right(1);
                    }
                    ksni::Icon { width: width as i32, height: height as i32, data }
                })
                .collect()
        })
        .clone()
    }

    /// Start the tray icon. Picks arrive on the returned channel. `None` when
    /// the desktop has no StatusNotifier host.
    pub fn start(ctx: eframe::egui::Context) -> Option<Receiver<TrayAction>> {
        use ksni::blocking::TrayMethods;
        let (tx, rx) = std::sync::mpsc::channel();
        match (Tray { tx, ctx }).spawn() {
            Ok(handle) => {
                *TRAY.get_or_init(|| Mutex::new(None)).lock().ok()? = Some(handle);
                log::info!("tray: Linux status notifier started");
                Some(rx)
            }
            Err(e) => {
                // GNOME without its AppIndicator extension is the usual case.
                log::info!("tray: no notification-area icon on this desktop ({e})");
                None
            }
        }
    }

    /// Take the icon away before exiting.
    pub fn remove() {
        if let Some(handle) = TRAY.get().and_then(|t| t.lock().ok()).and_then(|mut slot| slot.take()) {
            let _ = handle.shutdown();
        }
    }
}

/// What the taskbar button's badge shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    None,
    /// Unread messages, no mentions.
    Dot,
    /// This many mentions and DMs.
    Count(u32),
}

/// What the tray shows, as Discord's SystemTrayManager hands it to its tray:
/// how you are in the call you're in, and whether anything is unread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrayState {
    /// None out of a call.
    pub call: Option<CallState>,
    /// The call hears you right now.
    pub speaking: bool,
    /// Something is unread (Discord's: only while the unread badge is on).
    pub unread: bool,
}

/// You in the call you're in: the tray menu's Mute and Deafen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct CallState {
    /// Muted, by yourself or by deafening.
    pub muted: bool,
    pub deafened: bool,
    /// A moderator's mute or deafen: the item is greyed, as in Discord.
    pub server_muted: bool,
    pub server_deafened: bool,
}

/// The tray icon's picture, Discord's six (Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum TrayIcon {
    Normal,
    Unread,
    Connected,
    Speaking,
    Muted,
    Deafened,
}

impl TrayState {
    /// Discord's choice: in a call deafened, else muted, else speaking, else
    /// just there (a moderator's mute or deafen counts too); out of one,
    /// unread or not.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn icon(&self) -> TrayIcon {
        match self.call {
            Some(c) if c.deafened || c.server_deafened => TrayIcon::Deafened,
            Some(c) if c.muted || c.server_muted => TrayIcon::Muted,
            Some(_) if self.speaking => TrayIcon::Speaking,
            Some(_) => TrayIcon::Connected,
            None if self.unread => TrayIcon::Unread,
            None => TrayIcon::Normal,
        }
    }
}

#[cfg(windows)]
mod win {
    use super::TrayAction;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::{Mutex, OnceLock};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    const ID_OPEN: usize = 1;
    const ID_ABOUT: usize = 2;
    const ID_RESET: usize = 3;
    const ID_RESTART: usize = 4;
    const ID_QUIT: usize = 5;
    const ID_UPDATES: usize = 6;
    const ID_MUTE: usize = 7;
    const ID_DEAFEN: usize = 8;
    const ID_VOICE_SETTINGS: usize = 9;

    static TX: OnceLock<Mutex<Sender<TrayAction>>> = OnceLock::new();
    static CTX: OnceLock<eframe::egui::Context> = OnceLock::new();
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: AtomicIsize = AtomicIsize::new(0);
    /// Explorer restarted since [`taskbar_restarted`] last asked (the badge went with it).
    static TASKBAR_RESTARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// What another RustCord program (a second launch, the installer) sends
    /// this window to have RustCord quit as the tray menu's Quit does, with
    /// its settings saved; the answer 1 means it is quitting (versions before
    /// 0.4.41 answer 0). taskkill's polite close can't do that: it only
    /// sends the window to the tray ("Minimize QuizCord to System Tray"),
    /// and once it's there it doesn't reach it at all. (The setup sends it
    /// too: apps/setup/src/lib.rs.)
    const QUIT_MESSAGE: &str = "RustCordQuit";
    /// What a second launch sends this window to have RustCord show its
    /// window, as clicking the tray icon does, instead of being replaced
    /// (#343); the answer 1 means it will. One that is quitting answers 0, so
    /// a restart's or an update's new RustCord isn't sent back to it, and
    /// versions before this message answer 0 too: the launch replaces them.
    const SHOW_MESSAGE: &str = "RustCordShow";
    const CLASS: &str = "RustCordTrayWindow";
    static QUIT: AtomicIsize = AtomicIsize::new(0);
    static SHOW: AtomicIsize = AtomicIsize::new(0);
    static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// The window's extended style from before it went to the tray.
    static EX_STYLE: AtomicIsize = AtomicIsize::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn send(a: TrayAction) {
        if let Some(tx) = TX.get().and_then(|t| t.lock().ok()) {
            let _ = tx.send(a);
        }
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }

    /// Start the tray icon. Picks arrive on the returned channel.
    pub fn start(ctx: eframe::egui::Context) -> Option<Receiver<TrayAction>> {
        let (tx, rx) = std::sync::mpsc::channel();
        TX.set(Mutex::new(tx)).ok()?;
        let _ = CTX.set(ctx);
        std::thread::Builder::new().name("rustcord-tray".into()).spawn(|| unsafe { run() }).ok()?;
        Some(rx)
    }

    /// Other RustCords' tray windows on this desktop, with their process ids.
    fn other_tray_windows() -> Vec<(HWND, u32)> {
        let class = wide(CLASS);
        let mut found = Vec::new();
        let mut after: HWND = std::ptr::null_mut();
        loop {
            after = unsafe { FindWindowExW(std::ptr::null_mut(), after, class.as_ptr(), std::ptr::null()) };
            if after.is_null() {
                return found;
            }
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(after, &mut pid) };
            if pid != std::process::id() {
                found.push((after, pid));
            }
        }
    }

    /// Ask every other RustCord to quit, with its settings saved. How many
    /// are quitting (versions before 0.4.41 don't know the message).
    pub fn ask_others_to_quit() -> usize {
        let name = wide(QUIT_MESSAGE);
        let quit = unsafe { RegisterWindowMessageW(name.as_ptr()) };
        let mut quitting = 0;
        for (window, _) in other_tray_windows() {
            let mut answer = 0;
            unsafe { SendMessageTimeoutW(window, quit, 0, 0, SMTO_ABORTIFHUNG, 1000, &mut answer) };
            quitting += usize::from(answer == 1);
        }
        quitting
    }

    /// Ask a RustCord already running to show its window (a second launch).
    /// Whether one will. It is let take the foreground first: Windows only
    /// lets the program the user just started hand that over.
    pub fn ask_other_to_show() -> bool {
        let name = wide(SHOW_MESSAGE);
        let show = unsafe { RegisterWindowMessageW(name.as_ptr()) };
        other_tray_windows().into_iter().any(|(window, pid)| {
            let mut answer = 0;
            unsafe {
                AllowSetForegroundWindow(pid);
                SendMessageTimeoutW(window, show, 0, 0, SMTO_ABORTIFHUNG, 1000, &mut answer);
            }
            answer == 1
        })
    }

    /// RustCord is quitting: a launch from now on starts as usual.
    pub fn set_quitting() {
        QUITTING.store(true, Ordering::Release);
    }

    /// Whether another RustCord is still running (its tray window goes away
    /// as it quits).
    pub fn others_running() -> bool {
        !other_tray_windows().is_empty()
    }

    /// Take the icon away (before exiting, so no "ghost" icon stays behind).
    pub fn remove() {
        let h = TRAY_HWND.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
    }

    /// A Windows notification from the tray icon (silent: RustCord plays its
    /// own sound). Clicking it sends [`TrayAction::Notification`].
    pub fn notify(title: &str, text: &str) {
        let h = TRAY_HWND.load(Ordering::Acquire);
        if h == 0 {
            return;
        }
        unsafe {
            let mut nid = icon_data(h as HWND);
            nid.uFlags = NIF_INFO;
            nid.dwInfoFlags = NIIF_USER | NIIF_NOSOUND;
            let put = |text: &str, out: &mut [u16]| {
                let max = out.len() - 1;
                for (i, c) in text.encode_utf16().take(max).enumerate() {
                    out[i] = c;
                }
            };
            put(title, &mut nid.szInfoTitle);
            // An empty text would remove the notification instead of showing it.
            put(if text.is_empty() { " " } else { text }, &mut nid.szInfo);
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// Windows' "Animation effects" (Settings → Accessibility → Visual effects).
    pub fn system_animations() -> bool {
        let mut on: i32 = 1;
        unsafe {
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut core::ffi::c_void, 0);
        }
        on != 0
    }

    /// A Windows contrast theme is on (Settings → Accessibility → Contrast themes).
    pub fn system_high_contrast() -> bool {
        // HIGHCONTRASTW
        #[repr(C)]
        struct HighContrast {
            size: u32,
            flags: u32,
            scheme: *mut u16,
        }
        let mut hc = HighContrast { size: std::mem::size_of::<HighContrast>() as u32, flags: 0, scheme: std::ptr::null_mut() };
        // SPI_GETHIGHCONTRAST = 0x42, HCF_HIGHCONTRASTON = 1.
        let ok = unsafe { SystemParametersInfoW(0x42, hc.size, &mut hc as *mut HighContrast as *mut core::ffi::c_void, 0) };
        ok != 0 && hc.flags & 1 != 0
    }

    /// Windows' app mode is Light (Settings → Personalisation → Colours).
    pub fn system_light_theme() -> bool {
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut value: u32 = 0;
        let mut size = 4u32;
        let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut value as *mut u32 as *mut core::ffi::c_void, &mut size) };
        ok == 0 && value != 0
    }

    /// Where `text` is inked when Windows draws it in Segoe UI with greyscale
    /// smoothing: an `n`×`n` grid of coverage (0–255), the ink centred, made
    /// smaller until it is at most 3/4 of `n` wide (Discord's "9+"). Regular
    /// at 16 and 20 px, where Discord's strokes are one pixel; Semibold above.
    unsafe fn text_coverage(text: &str, n: usize) -> Vec<u8> {
        use windows_sys::Win32::Graphics::Gdi::*;
        let mut out = vec![0u8; n * n];
        // Drawn on a grid twice the size, so the ink can be found and centred.
        let s = n * 2;
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = s as i32;
        info.bmiHeader.biHeight = -(s as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if dc.is_null() || dib.is_null() || bits.is_null() {
            if !dib.is_null() {
                DeleteObject(dib);
            }
            if !dc.is_null() {
                DeleteDC(dc);
            }
            return out;
        }
        let old = SelectObject(dc, dib);
        SetBkMode(dc, TRANSPARENT as _);
        SetTextColor(dc, 0x00ff_ffff);
        let face = wide("Segoe UI");
        let chars: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the DIB section is s×s pixels of 4 bytes, alive until DeleteObject below.
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, s * s * 4);
        let weight = if n < 24 { FW_NORMAL } else { FW_SEMIBOLD };
        let mut em = (n as f32 * 0.66).round() as i32;
        let ink = loop {
            px.fill(0);
            let font = CreateFontW(-em, 0, 0, 0, weight as _, 0, 0, 0, DEFAULT_CHARSET as _, OUT_DEFAULT_PRECIS as _, CLIP_DEFAULT_PRECIS as _, ANTIALIASED_QUALITY as _, DEFAULT_PITCH as _, face.as_ptr());
            let prev = SelectObject(dc, font);
            TextOutW(dc, (n / 4) as i32, (n / 4) as i32, chars.as_ptr(), chars.len() as i32);
            GdiFlush();
            SelectObject(dc, prev);
            DeleteObject(font);
            // White text on black: the green channel is the coverage.
            let (mut x0, mut y0, mut x1, mut y1) = (s, s, 0, 0);
            for y in 0..s {
                for x in 0..s {
                    if px[(y * s + x) * 4 + 1] > 0 {
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                    }
                }
            }
            if x1 < x0 {
                break None;
            }
            if (x1 - x0 + 1) * 4 <= n * 3 || em <= 6 {
                break Some((x0, y0, (x1 - x0 + 1).min(n), (y1 - y0 + 1).min(n)));
            }
            em -= 1;
        };
        if let Some((x0, y0, w, h)) = ink {
            let (ox, oy) = ((n - w).div_ceil(2), (n - h).div_ceil(2));
            for y in 0..h {
                for x in 0..w {
                    out[(oy + y) * n + ox + x] = px[((y0 + y) * s + x0 + x) * 4 + 1];
                }
            }
        }
        SelectObject(dc, old);
        DeleteObject(dib);
        DeleteDC(dc);
        out
    }

    /// The badge as Discord's taskbar badge: a coral circle 7/8 of the icon
    /// with the count ("9+" past nine) or a dot in it, drawn at the size the
    /// taskbar shows it (16 px at 100 %), so it isn't shrunk and blurred.
    unsafe fn badge_icon(badge: super::Badge) -> HICON {
        let n = small_icon_size();
        let mut cv = Canvas::new(n);
        let c = n as f32 / 2.0 - 0.5;
        cv.shape(Some([0xf3, 0x5a, 0x5a]), 1.0, circle(c, c, n as f32 * 0.4375));
        match badge {
            super::Badge::Count(k) => {
                let text = if k > 9 { "9+".to_string() } else { k.max(1).to_string() };
                cv.ink(&text_coverage(&text, n), [255, 255, 255]);
            }
            _ => cv.shape(Some([255, 255, 255]), 1.0, circle(c, c, n as f32 * 0.1875)),
        }
        cv.icon()
    }

    /// The notification area's (and the badge's) icon size: 16 px at 100 %.
    fn small_icon_size() -> usize {
        // SAFETY: a plain system metric.
        unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as usize
    }

    /// How far (x, y) is outside a circle; negative inside.
    fn circle(cx: f32, cy: f32, r: f32) -> impl Fn(f32, f32) -> f32 {
        move |x, y| ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() - r
    }

    /// A small icon being drawn, in premultiplied BGRA.
    struct Canvas {
        n: usize,
        px: Vec<u8>,
    }

    impl Canvas {
        fn new(n: usize) -> Self {
            Canvas { n, px: vec![0; n * n * 4] }
        }

        /// Lay `color` over pixel (x, y) at opacity `a`.
        fn put(&mut self, x: usize, y: usize, [r, g, b]: [u8; 3], a: f32) {
            let i = (y * self.n + x) * 4;
            let a = a.clamp(0.0, 1.0);
            let old = self.px[i + 3] as f32 / 255.0;
            let out = a + old * (1.0 - a);
            if out <= 0.0 {
                return;
            }
            for (k, c) in [b, g, r].into_iter().enumerate() {
                let prev = self.px[i + k] as f32;
                self.px[i + k] = (c as f32 * a + prev * (1.0 - a)).round() as u8;
            }
            self.px[i + 3] = (out * 255.0).round() as u8;
        }

        /// Paint `color` at `alpha` (or, with None, cut the icon away)
        /// wherever `outside(x, y)`, a shape's distance (negative inside), is
        /// under half a pixel: smooth edges.
        fn shape(&mut self, color: Option<[u8; 3]>, alpha: f32, outside: impl Fn(f32, f32) -> f32) {
            for y in 0..self.n {
                for x in 0..self.n {
                    let a = (0.5 - outside(x as f32, y as f32)).clamp(0.0, 1.0) * alpha;
                    if a <= 0.0 {
                        continue;
                    }
                    match color {
                        Some(c) => self.put(x, y, c, a),
                        None => {
                            let i = (y * self.n + x) * 4;
                            for v in &mut self.px[i..i + 4] {
                                *v = (*v as f32 * (1.0 - a)).round() as u8;
                            }
                        }
                    }
                }
            }
        }

        /// Coverage (0–255 a pixel, row by row) inked in `color`.
        fn ink(&mut self, coverage: &[u8], color: [u8; 3]) {
            for (i, &v) in coverage.iter().enumerate() {
                if v > 0 {
                    self.put(i % self.n, i / self.n, color, v as f32 / 255.0);
                }
            }
        }

        /// The drawing as an icon (the caller destroys it, or keeps it for good).
        unsafe fn icon(&self) -> HICON {
            use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
            let n = self.n as i32;
            let color = CreateBitmap(n, n, 1, 32, self.px.as_ptr() as *const core::ffi::c_void);
            // A 1-bit bitmap's rows are padded to 16 bits.
            let mask_bits = vec![0u8; self.n.div_ceil(16) * 2 * self.n];
            let mask = CreateBitmap(n, n, 1, 1, mask_bits.as_ptr() as *const core::ffi::c_void);
            let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color as _);
            DeleteObject(mask as _);
            icon
        }
    }

    /// One of Discord's icons from RustCord's icon font (which fills its em
    /// box) at `n` px: coverage 0–255, row by row. Drawn with ab_glyph, as
    /// egui draws that font: Windows' own font loader won't take it.
    fn icon_coverage(glyph: char, n: usize) -> Vec<u8> {
        use ab_glyph::{point, Font, FontRef, PxScale};
        let mut out = vec![0u8; n * n];
        let Ok(font) = FontRef::try_from_slice(crate::style::DISCORD_ICONS) else { return out };
        // Its ascent is the em and its descent 0: the baseline is the bottom.
        let g = font.glyph_id(glyph).with_scale_and_position(PxScale::from(n as f32), point(0.0, n as f32));
        if let Some(outline) = font.outline_glyph(g) {
            let b = outline.px_bounds();
            outline.draw(|x, y, c| {
                let (x, y) = (b.min.x as i64 + x as i64, b.min.y as i64 + y as i64);
                if (0..n as i64).contains(&x) && (0..n as i64).contains(&y) {
                    out[y as usize * n + x as usize] = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            });
        }
        out
    }

    /// The exe's icon (rustcord.rc: resource 1) at `n` px.
    unsafe fn exe_icon(n: usize) -> HICON {
        LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as *const u16, IMAGE_ICON, n as i32, n as i32, LR_DEFAULTCOLOR) as HICON
    }

    /// The exe's icon as `n`×`n` straight BGRA, None if it can't be read.
    unsafe fn exe_icon_pixels(n: usize) -> Option<Vec<u8>> {
        use windows_sys::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
        let icon = exe_icon(n);
        if icon.is_null() {
            return None;
        }
        let mut ii: ICONINFO = std::mem::zeroed();
        let ok = GetIconInfo(icon, &mut ii) != 0;
        DestroyIcon(icon);
        if !ok {
            return None;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = n as i32;
        info.bmiHeader.biHeight = -(n as i32);
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut px = vec![0u8; n * n * 4];
        let dc = GetDC(std::ptr::null_mut());
        let rows = GetDIBits(dc, ii.hbmColor, 0, n as u32, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), dc);
        DeleteObject(ii.hbmColor as _);
        DeleteObject(ii.hbmMask as _);
        (rows == n as i32).then_some(px)
    }

    /// Discord's red, of its tray's unread dot and slashes.
    const TRAY_RED: [u8; 3] = [0xf0, 0x47, 0x47];

    /// RustCord's tray icon in Discord's other states, drawn at `n` px: its
    /// red dot on RustCord's icon for unread messages, its green circle in a
    /// call (solid while you speak), and its slashed mic and headphones.
    unsafe fn tray_canvas(icon: super::TrayIcon, n: usize) -> Canvas {
        use super::TrayIcon::*;
        let mut cv = Canvas::new(n);
        let f = n as f32;
        let c = f / 2.0 - 0.5;
        match icon {
            Normal | Unread => {
                if let Some(logo) = exe_icon_pixels(n) {
                    for (i, p) in logo.chunks_exact(4).enumerate() {
                        cv.put(i % n, i / n, [p[2], p[1], p[0]], p[3] as f32 / 255.0);
                    }
                }
                if icon == Unread {
                    // Top right, cut out of the icon.
                    let (x, y, r) = (f * 0.78, f * 0.19, f * 0.17);
                    cv.shape(None, 1.0, circle(x, y, r + f * 0.07));
                    cv.shape(Some(TRAY_RED), 1.0, circle(x, y, r));
                }
            }
            Connected | Speaking => {
                let r = f * 0.4375;
                let shine = if icon == Speaking {
                    cv.shape(Some([0x43, 0xb5, 0x81]), 1.0, circle(c, c, r));
                    ([0xb3, 0xe1, 0xcc], 1.0)
                } else {
                    // A dark green ring round a see-through green.
                    let inner = r - f * 0.06;
                    cv.shape(Some([0x2e, 0x7c, 0x58]), 0.95, circle(c, c, r));
                    cv.shape(None, 1.0, circle(c, c, inner));
                    cv.shape(Some([0x44, 0xb4, 0x82]), 0.4, circle(c, c, inner));
                    ([0xca, 0xea, 0xdb], 0.7)
                };
                // The shine: a thin quarter ring, up and to the left.
                let (ring, half) = (f * 0.2, f * 0.025);
                cv.shape(Some(shine.0), shine.1, move |x, y| if x > c + 0.5 || y > c + 0.5 { f32::MAX } else { (((x - c).powi(2) + (y - c).powi(2)).sqrt() - ring).abs() - half });
            }
            Muted | Deafened => {
                // Discord's mic and headphones (RustCord's icon font: icon::MIC, icon::HEADPHONES).
                cv.ink(&icon_coverage(if icon == Muted { '\u{E720}' } else { '\u{E7F6}' }, n), [255, 255, 255]);
                // The slash, top left to bottom right, cut into the icon.
                let (a, b) = (f * 0.1, f * 0.88);
                let along = move |x: f32, y: f32| {
                    let t = (((x - a) + (y - a)) / (2.0 * (b - a))).clamp(0.0, 1.0);
                    let p = a + t * (b - a);
                    ((x - p).powi(2) + (y - p).powi(2)).sqrt()
                };
                let half = f * 0.045;
                cv.shape(None, 1.0, move |x, y| along(x, y) - half - f * 0.06);
                cv.shape(Some(TRAY_RED), 1.0, move |x, y| along(x, y) - half);
            }
        }
        cv
    }

    /// The tray icon for `icon`, made the first time it is shown and kept
    /// (six at most), so a state that flips often costs no drawing.
    fn tray_icon(icon: super::TrayIcon) -> HICON {
        static MADE: [OnceLock<isize>; 6] = [const { OnceLock::new() }; 6];
        *MADE[icon as usize].get_or_init(|| {
            let n = small_icon_size();
            // SAFETY: GDI and resource calls on objects made here; the icon is kept for good.
            unsafe { (if icon == super::TrayIcon::Normal { exe_icon(n) } else { tray_canvas(icon, n).icon() }) as isize }
        }) as HICON
    }

    /// What the tray shows now (the menu reads it when it opens).
    static STATE: Mutex<super::TrayState> = Mutex::new(super::TrayState { call: None, speaking: false, unread: false });

    /// Show `state`: the icon changes only when its picture does.
    pub fn set_tray_state(state: super::TrayState) {
        let Ok(mut current) = STATE.lock() else { return };
        let before = current.icon();
        *current = state;
        drop(current);
        let h = TRAY_HWND.load(Ordering::Acquire);
        if state.icon() == before || h == 0 {
            return;
        }
        // SAFETY: the tray window's own icon, changed in place.
        unsafe {
            let mut nid = icon_data(h as HWND);
            nid.uFlags = NIF_ICON;
            nid.hIcon = tray_icon(state.icon());
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    /// Does the window have a taskbar button now (shown, maybe minimized)?
    /// Not before it's first shown, nor while it's in the tray: a badge set
    /// then is dropped. In the tray the window is still "visible" (minimized
    /// off the screen, see [`to_tray`]) but a tool window, which has no button.
    pub fn has_taskbar_button(hwnd: isize) -> bool {
        // SAFETY: plain queries on RustCord's own window.
        hwnd != 0 && unsafe { IsWindowVisible(hwnd as HWND) != 0 && GetWindowLongW(hwnd as HWND, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as i32 == 0 }
    }

    /// Whether Explorer restarted since this was last asked.
    pub fn taskbar_restarted() -> bool {
        TASKBAR_RESTARTED.swap(false, Ordering::AcqRel)
    }

    /// Flash RustCord's taskbar button, as Discord's window does for a
    /// notification (Chromium's `FlashFrame`): four flashes, then the button
    /// stays highlighted until the window is brought up, when Windows clears it.
    pub fn flash_taskbar(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let info = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: hwnd as HWND, dwFlags: FLASHW_TRAY, uCount: 4, dwTimeout: 0 };
        // SAFETY: a filled-in FLASHWINFO naming RustCord's own window.
        unsafe { FlashWindowEx(&info) };
    }

    /// Put the badge on RustCord's taskbar button (call from the UI thread).
    pub fn set_badge(hwnd: isize, badge: super::Badge) {
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
        thread_local! {
            static TASKBAR: Option<ITaskbarList3> = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok() };
        }
        TASKBAR.with(|tb| {
            let Some(tb) = tb else { return };
            unsafe {
                let h = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);
                if badge == super::Badge::None {
                    let _ = tb.SetOverlayIcon(h, windows::Win32::UI::WindowsAndMessaging::HICON::default(), windows::core::PCWSTR::null());
                    return;
                }
                let icon = badge_icon(badge);
                if icon.is_null() {
                    return;
                }
                let text = wide(crate::i18n::tr("Unread messages"));
                let _ = tb.SetOverlayIcon(h, windows::Win32::UI::WindowsAndMessaging::HICON(icon as *mut core::ffi::c_void), windows::core::PCWSTR(text.as_ptr()));
                DestroyIcon(icon);
            }
        });
    }

    /// Is `hwnd` (or a window it owns, like a menu) the one the user is
    /// using? Windows' own answer; None when there is no foreground window
    /// (switching, the lock screen), when nothing can be said.
    pub fn is_foreground(hwnd: isize) -> Option<bool> {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() {
                return None;
            }
            Some(fg as isize == hwnd || GetAncestor(fg, GA_ROOTOWNER) as isize == hwnd)
        }
    }

    /// Give `hwnd` the keyboard back if a child window (an embedded player's
    /// WebView2) has it. Only while RustCord is the foreground window.
    pub fn take_keyboard_focus(hwnd: isize) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
        unsafe {
            let f = GetFocus();
            if f as isize != hwnd {
                SetFocus(hwnd as HWND);
            }
        }
    }

    /// "Minimize QuizCord to System Tray": the window leaves the taskbar and
    /// Alt+Tab (it becomes a tool window) and is minimized. It isn't hidden:
    /// Windows sends a hidden window no paint messages, and RustCord's frames
    /// run on those, so it would stop handling anything (its connection, the
    /// tray's own menu) until it came back. The taskbar only looks at the
    /// style when a window is shown, hence hiding it for that moment.
    pub fn to_tray(hwnd: isize) {
        // SAFETY: a question about RustCord's own window.
        let maximized = unsafe { IsZoomed(hwnd as HWND) } != 0;
        park(hwnd, maximized);
    }

    /// `to_tray`, for a window that comes back maximized or not.
    fn park(hwnd: isize, maximized: bool) {
        // SAFETY: RustCord's own window; its extended style is put back by
        // `from_tray`.
        unsafe {
            let h = hwnd as HWND;
            let ex = GetWindowLongW(h, GWL_EXSTYLE);
            EX_STYLE.store(ex as isize, Ordering::Relaxed);
            ShowWindow(h, SW_HIDE);
            SetWindowLongW(h, GWL_EXSTYLE, (ex | WS_EX_TOOLWINDOW as i32) & !(WS_EX_APPWINDOW as i32));
            // Minimized off the screen, where Windows keeps minimized windows
            // that are on the taskbar: one that isn't would otherwise sit as
            // a small bar above the taskbar.
            minimize(h, maximized, true);
        }
    }

    /// Minimize the window without activating anything, coming back
    /// maximized or not; `off_screen`: kept at -32000 while minimized.
    unsafe fn minimize(h: HWND, maximized: bool, off_screen: bool) {
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(h, &mut wp) == 0 {
            ShowWindow(h, SW_SHOWMINNOACTIVE);
            return;
        }
        wp.showCmd = SW_SHOWMINNOACTIVE as u32;
        wp.flags = if maximized { WPF_RESTORETOMAXIMIZED } else { 0 };
        if off_screen {
            wp.flags |= WPF_SETMINPOSITION;
            wp.ptMinPosition = POINT { x: -32000, y: -32000 };
        }
        SetWindowPlacement(h, &wp);
    }

    /// Take the window off the screen, or put it back, while Windows still
    /// counts it as shown (DWM cloaking): it keeps getting paint messages.
    pub fn cloak(hwnd: isize, on: bool) {
        use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
        if hwnd == 0 {
            return;
        }
        let on = i32::from(on);
        // SAFETY: a BOOL and its size, for RustCord's own window.
        unsafe { DwmSetWindowAttribute(hwnd as HWND, DWMWA_CLOAK as u32, (&on as *const i32).cast(), 4) };
    }

    /// "Start QuizCord minimized", once eframe has shown the window (cloaked,
    /// see `RustCord::update`): to the tray, as `to_tray` does, or with no
    /// tray minimized on the taskbar, without activating anything; then
    /// uncloaked where it went. `maximized`: it comes back maximized.
    pub fn start_minimized(hwnd: isize, to_tray: bool, maximized: bool) {
        if hwnd == 0 {
            return;
        }
        if to_tray {
            park(hwnd, maximized);
        } else {
            // SAFETY: RustCord's own window.
            unsafe { minimize(hwnd as HWND, maximized, false) };
        }
        cloak(hwnd, false);
    }

    /// Back from the tray: on the taskbar again, as it was (maximized or not).
    pub fn from_tray(hwnd: isize) {
        unsafe {
            let h = hwnd as HWND;
            ShowWindow(h, SW_HIDE);
            SetWindowLongW(h, GWL_EXSTYLE, EX_STYLE.load(Ordering::Relaxed) as i32);
            ShowWindow(h, SW_RESTORE);
        }
    }

    /// Windows 11 rounds a frameless window's corners only when asked.
    pub fn round_corners(hwnd: isize) {
        use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
        let pref = DWMWCP_ROUND;
        unsafe {
            DwmSetWindowAttribute(hwnd as HWND, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &pref as *const _ as *const core::ffi::c_void, std::mem::size_of_val(&pref) as u32);
        }
    }

    /// The window's taskbar / Alt+Tab (big) and title (small) icons, taken
    /// from the exe's own icon at exactly the sizes Windows asks for: the
    /// one eframe sets is a single 256 px image Windows scales down roughly.
    pub fn set_window_icons(hwnd: isize) {
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            for (kind, cx, cy) in [(ICON_BIG, SM_CXICON, SM_CYICON), (ICON_SMALL, SM_CXSMICON, SM_CYSMICON)] {
                let icon = LoadImageW(hinst, 1 as *const u16, IMAGE_ICON, GetSystemMetrics(cx), GetSystemMetrics(cy), LR_DEFAULTCOLOR);
                if !icon.is_null() {
                    SendMessageW(hwnd as HWND, WM_SETICON, kind as WPARAM, icon as LPARAM);
                }
            }
        }
    }

    unsafe fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid
    }

    unsafe fn add_icon(hwnd: HWND) {
        // (Also after Explorer restarts: the state shown before comes back.)
        let icon = STATE.lock().map(|s| s.icon()).unwrap_or(super::TrayIcon::Normal);
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = tray_icon(icon);
        let tip = wide("QuizCord");
        for (i, c) in tip.iter().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = *c;
        }
        Shell_NotifyIconW(NIM_ADD, &nid);
    }

    /// The menu, laid out like Discord's: its name greyed on top, Open, the
    /// call's Mute, Deafen and voice settings while you're in one (greyed and
    /// ticked while a moderator has you muted or deafened), Check For
    /// Updates..., then RustCord's own About, Reset and Restart, and Quit.
    unsafe fn show_menu(hwnd: HWND) {
        use crate::i18n::tr;
        let call = STATE.lock().ok().and_then(|s| s.call);
        let menu = CreatePopupMenu();
        let add = |flags: MENU_ITEM_FLAGS, id: usize, label: &str| {
            // A lone "&" would underline the next letter ("Voice & Video").
            let w = wide(&label.replace('&', "&&"));
            AppendMenuW(menu, flags, id, w.as_ptr());
        };
        let separator = || AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        add(MF_STRING | MF_GRAYED, 0, "QuizCord");
        separator();
        add(MF_STRING, ID_OPEN, tr("Open QuizCord"));
        if let Some(call) = call {
            separator();
            let ticked = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
            if call.server_muted {
                add(MF_STRING | MF_GRAYED | MF_CHECKED, ID_MUTE, tr("Server Muted"));
            } else {
                add(MF_STRING | ticked(call.muted), ID_MUTE, tr("Mute"));
            }
            if call.server_deafened {
                add(MF_STRING | MF_GRAYED | MF_CHECKED, ID_DEAFEN, tr("Server Deafened"));
            } else {
                add(MF_STRING | ticked(call.deafened), ID_DEAFEN, tr("Deafen"));
            }
            add(MF_STRING, ID_VOICE_SETTINGS, tr("Open Voice & Video Settings"));
        }
        separator();
        add(MF_STRING, ID_UPDATES, tr("Check For Updates..."));
        add(MF_STRING, ID_ABOUT, tr("About"));
        add(MF_STRING, ID_RESET, tr("Reset QuizCord"));
        separator();
        add(MF_STRING, ID_RESTART, tr("Restart"));
        add(MF_STRING, ID_QUIT, tr("Quit QuizCord"));
        SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Without this the menu doesn't close when you click elsewhere.
        SetForegroundWindow(hwnd);
        TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            WM_TRAY => {
                match (lparam & 0xffff) as u32 {
                    WM_LBUTTONUP => send(TrayAction::Open),
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                    // NIN_BALLOONUSERCLICK: RustCord's notification was clicked.
                    0x0405 => send(TrayAction::Notification),
                    _ => {}
                }
                0
            }
            WM_COMMAND => {
                match wparam & 0xffff {
                    ID_OPEN => send(TrayAction::Open),
                    ID_ABOUT => send(TrayAction::About),
                    ID_UPDATES => send(TrayAction::CheckForUpdates),
                    ID_MUTE => send(TrayAction::ToggleMute),
                    ID_DEAFEN => send(TrayAction::ToggleDeafen),
                    ID_VOICE_SETTINGS => send(TrayAction::VoiceSettings),
                    ID_RESET => {
                        let text = wide(crate::i18n::tr("Reset QuizCord?\n\nThis logs you out, clears QuizCord's cache and resets all of its settings. QuizCord restarts afterwards."));
                        let title = wide(crate::i18n::tr("Reset QuizCord"));
                        if MessageBoxW(hwnd, text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND) == IDYES {
                            send(TrayAction::Reset);
                        }
                    }
                    ID_RESTART => send(TrayAction::Restart),
                    ID_QUIT => send(TrayAction::Quit),
                    _ => {}
                }
                0
            }
            WM_CLOSE => {
                let nid = icon_data(hwnd);
                Shell_NotifyIconW(NIM_DELETE, &nid);
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            m if m != 0 && m as isize == QUIT.load(Ordering::Relaxed) => {
                set_quitting();
                send(TrayAction::Quit);
                1
            }
            m if m != 0 && m as isize == SHOW.load(Ordering::Relaxed) => {
                // (A demo, test window or developer build isn't the user's
                // RustCord: the launch starts and replaces it, as before.)
                if QUITTING.load(Ordering::Acquire) || !crate::app::single_instance() {
                    0
                } else {
                    send(TrayAction::Open);
                    1
                }
            }
            // Explorer restarted: the icon has to be added again, and the badge set again.
            m if m != 0 && m as isize == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                add_icon(hwnd);
                TASKBAR_RESTARTED.store(true, Ordering::Release);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// Dark context menus, like Discord's: Windows themes a process's popup
    /// menus dark only when it opts in through uxtheme's SetPreferredAppMode
    /// (ordinal 135, Windows 10 1903+; "ForceDark" = 2) and AllowDarkModeForWindow
    /// (133) on the menu's owner; FlushMenuThemes (136) applies it. Only
    /// exported by ordinal, so looked up at run time; older Windows keeps
    /// light menus.
    unsafe fn dark_menus(hwnd: HWND) {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let name = wide("uxtheme.dll");
        let ux = LoadLibraryW(name.as_ptr());
        if ux.is_null() {
            return;
        }
        let ordinal = |n: usize| GetProcAddress(ux, n as *const u8);
        if let Some(f) = ordinal(135) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(2);
        }
        if let Some(f) = ordinal(133) {
            let allow: unsafe extern "system" fn(HWND, i32) -> i32 = std::mem::transmute(f);
            allow(hwnd, 1);
        }
        if let Some(f) = ordinal(136) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }

    unsafe fn run() {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide(CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let title = wide("QuizCord tray");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPED, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        if hwnd.is_null() {
            log::warn!("tray: couldn't create the tray window");
            return;
        }
        TRAY_HWND.store(hwnd as isize, Ordering::Release);
        dark_menus(hwnd);
        let tc = wide("TaskbarCreated");
        TASKBAR_CREATED.store(RegisterWindowMessageW(tc.as_ptr()) as isize, Ordering::Relaxed);
        let quit = wide(QUIT_MESSAGE);
        QUIT.store(RegisterWindowMessageW(quit.as_ptr()) as isize, Ordering::Relaxed);
        let show = wide(SHOW_MESSAGE);
        SHOW.store(RegisterWindowMessageW(show.as_ptr()) as isize, Ordering::Relaxed);
        add_icon(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        TRAY_HWND.store(0, Ordering::Release);
    }

    #[cfg(test)]
    mod badge_tests {
        #[test]
        fn tray_icons_are_drawn() {
            use crate::tray::TrayIcon::*;
            for n in [16usize, 24] {
                for glyph in ['\u{E720}', '\u{E7F6}'] {
                    let cov = super::icon_coverage(glyph, n);
                    assert!(cov.iter().filter(|&&v| v > 160).count() > n, "{glyph:?} at {n} px is barely inked");
                }
                for icon in [Unread, Connected, Speaking, Muted, Deafened] {
                    // SAFETY: GDI calls on objects made here; the icon is destroyed again.
                    unsafe {
                        let cv = super::tray_canvas(icon, n);
                        assert!(cv.px.chunks_exact(4).filter(|p| p[3] > 200).count() > n, "{icon:?} at {n} px is nearly empty");
                        let made = cv.icon();
                        assert!(!made.is_null(), "{icon:?} at {n} px");
                        super::DestroyIcon(made);
                    }
                }
            }
        }

        #[test]
        fn badge_numbers_are_inked_inside_the_circle() {
            for n in [16usize, 24, 32] {
                for text in ["1", "3", "8", "9+"] {
                    // SAFETY: GDI calls on objects the function makes and frees itself.
                    let cov = unsafe { super::text_coverage(text, n) };
                    assert!(cov.iter().any(|&v| v > 160), "{text} at {n} px has no ink");
                    let c = n as f32 / 2.0 - 0.5;
                    for (i, &v) in cov.iter().enumerate() {
                        let d = (((i % n) as f32 - c).powi(2) + ((i / n) as f32 - c).powi(2)).sqrt();
                        assert!(v == 0 || d < n as f32 * 0.4375, "{text} at {n} px inks outside the circle");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CallState, TrayIcon, TrayState};

    #[test]
    fn the_tray_icon_follows_discords_order() {
        let call = |muted, deafened, server_muted, server_deafened| Some(CallState { muted, deafened, server_muted, server_deafened });
        let icon = |call, speaking, unread| TrayState { call, speaking, unread }.icon();
        assert_eq!(icon(call(true, true, false, false), true, true), TrayIcon::Deafened);
        assert_eq!(icon(call(false, false, true, true), true, true), TrayIcon::Deafened);
        assert_eq!(icon(call(true, false, false, false), true, true), TrayIcon::Muted);
        assert_eq!(icon(call(false, false, true, false), true, true), TrayIcon::Muted);
        assert_eq!(icon(call(false, false, false, false), true, true), TrayIcon::Speaking);
        assert_eq!(icon(call(false, false, false, false), false, true), TrayIcon::Connected);
        // Out of a call only unread shows.
        assert_eq!(icon(None, false, true), TrayIcon::Unread);
        assert_eq!(icon(None, false, false), TrayIcon::Normal);
    }
}
