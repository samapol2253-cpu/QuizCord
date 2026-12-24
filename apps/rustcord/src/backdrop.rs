//! The macOS UI theme's see-through window: Windows 11's own Acrylic
//! material (what is behind the window, blurred and tinted) under RustCord's
//! translucent panels.
//!
//! RustCord's OpenGL picture always has an alpha channel, but Windows only
//! uses it once blur-behind is switched on for the window (that is how
//! winit's transparent windows work). With it on, the system backdrop shows
//! wherever RustCord paints less than opaque. Both can be switched while the
//! window is open, so changing themes needs no restart, and Classic's window
//! stays exactly as it always was.
//!
//! Windows turns its Acrylic solid while another window is active, as on its
//! own see-through windows, and nothing asks it not to. A window that stays
//! see-through then takes the window accent's acrylic instead, the older
//! blur the taskbar uses, which ignores focus.
//!
//! Windows 10 and other systems have no such backdrop: `set` says so and the
//! theme keeps its panels opaque there.

/// Turns the see-through window on or off. `dark` picks a dark or light
/// tint, and `unfocused` keeps the window see-through while another window
/// is active. Returns whether the window is now see-through.
#[cfg(windows)]
pub fn set(hwnd: isize, on: bool, dark: bool, unfocused: bool) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_AUTO, DWMSBT_NONE, DWMSBT_TRANSIENTWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
    };
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject};
    use windows_sys::Win32::UI::Controls::MARGINS;

    if hwnd == 0 {
        return false;
    }
    let hwnd = hwnd as HWND;
    let attribute = |which: i32, value: i32| unsafe { DwmSetWindowAttribute(hwnd, which as u32, &value as *const i32 as *const core::ffi::c_void, 4) >= 0 };
    unsafe {
        if on {
            // Windows 11 22H2 and later; earlier versions refuse the attribute.
            if !attribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW) {
                return false;
            }
            attribute(DWMWA_USE_IMMERSIVE_DARK_MODE, dark as i32);
            // The backdrop is drawn in the window's frame; this makes the
            // whole window frame as far as it is concerned.
            let all = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
            DwmExtendFrameIntoClientArea(hwnd, &all);
            // An empty blur region: no blur of Windows 7's kind, only the
            // picture's alpha honoured.
            let region = CreateRectRgn(0, 0, -1, -1);
            let behind = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: 1, hRgnBlur: region, fTransitionOnMaximized: 0 };
            let ok = DwmEnableBlurBehindWindow(hwnd, &behind) >= 0;
            DeleteObject(region);
            if !ok {
                set(hwnd as isize, false, dark, false);
                return false;
            }
            // Staying see-through: the accent's acrylic in place of the
            // system backdrop (one of them at a time). Where the accent
            // fails, the system backdrop stays.
            if unfocused && accent(hwnd, Accent::Acrylic { dark }) {
                attribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_NONE);
            } else {
                accent(hwnd, Accent::Off);
            }
            true
        } else {
            accent(hwnd, Accent::Off);
            let behind = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE, fEnable: 0, hRgnBlur: std::ptr::null_mut(), fTransitionOnMaximized: 0 };
            DwmEnableBlurBehindWindow(hwnd, &behind);
            let none = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 0 };
            DwmExtendFrameIntoClientArea(hwnd, &none);
            attribute(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_AUTO);
            false
        }
    }
}

#[cfg(not(windows))]
pub fn set(_hwnd: isize, _on: bool, _dark: bool, _unfocused: bool) -> bool {
    false
}

/// The window accent's effect.
#[cfg(windows)]
#[derive(Clone, Copy)]
enum Accent {
    Off,
    /// Blurred, with RustCord's tint over it.
    Acrylic { dark: bool },
}

/// Sets the window accent through `SetWindowCompositionAttribute`: user32
/// exports it by name since Windows 10 without documenting it, so it is
/// looked up at run time. Returns whether Windows took it.
#[cfg(windows)]
fn accent(hwnd: windows_sys::Win32::Foundation::HWND, effect: Accent) -> bool {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        /// 0xAABBGGRR.
        tint: u32,
        animation: u32,
    }
    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut core::ffi::c_void,
        size: usize,
    }
    /// `WCA_ACCENT_POLICY`.
    const ACCENT_POLICY: u32 = 19;
    /// `ACCENT_DISABLED`, `ACCENT_ENABLE_ACRYLICBLURBEHIND`.
    const DISABLED: u32 = 0;
    const ACRYLIC: u32 = 4;
    /// About as much tint as Windows' own Acrylic puts over what is behind
    /// (its dark or light grey at 60 %); RustCord's panels add their own.
    const DARK_TINT: u32 = 0x9920_2020;
    const LIGHT_TINT: u32 = 0x99F3_F3F3;

    let (state, tint) = match effect {
        Accent::Off => (DISABLED, 0),
        Accent::Acrylic { dark } => (ACRYLIC, if dark { DARK_TINT } else { LIGHT_TINT }),
    };
    let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    // SAFETY: user32 is loaded in every process with a window, and the
    // function has this signature on every Windows that exports it. Both
    // structures outlive the call.
    unsafe {
        let module = GetModuleHandleW(user32.as_ptr());
        if module.is_null() {
            return false;
        }
        let Some(f) = GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr().cast()) else {
            return false;
        };
        let set_attribute: unsafe extern "system" fn(HWND, *mut CompositionData) -> i32 = std::mem::transmute(f);
        let mut policy = AccentPolicy { state, flags: 0, tint, animation: 0 };
        let mut data = CompositionData { attribute: ACCENT_POLICY, data: (&raw mut policy).cast(), size: size_of::<AccentPolicy>() };
        set_attribute(hwnd, &mut data) != 0
    }
}
