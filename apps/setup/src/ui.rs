//! The installer's and uninstaller's window: one dark window drawn with
//! Direct2D, with RustCord's logo at the top and its orange on the buttons.
//! Its page changes in place (options → progress → result) without the
//! window closing in between. Keyboard: Tab / Shift+Tab move between
//! controls, Enter and Space press them, Esc cancels.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Brush, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_CAP_STYLE_ROUND, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeHighQualityCubic,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, KillTimer, LoadCursorW, LoadIconW, PostQuitMessage, RegisterClassExW, SetCursor,
    SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CW_USEDEFAULT, GWLP_USERDATA, HTCAPTION, HTCLIENT, IDC_ARROW, IDC_HAND, MSG, SWP_NOACTIVATE, SWP_NOZORDER, SW_MINIMIZE,
    SW_SHOWDEFAULT, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_NCMOUSEMOVE, WM_PAINT,
    WM_SETCURSOR, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
};

use crate::APP;

/// The Cancel button, also what Esc and the window's X press.
pub const CANCEL: i32 = 2;

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    /// No badge: the logo at the top says enough.
    App,
    /// Finished well: an orange tick.
    Done,
    Info,
    Warning,
    Error,
}

/// The "where it goes" box: clicking it presses `button`.
pub struct Folder {
    pub path: String,
    /// A line under the box (space needed and free).
    pub note: String,
    pub button: i32,
}

/// An on/off switch with a label.
pub struct Toggle {
    pub id: i32,
    pub label: String,
    pub detail: String,
    pub on: bool,
}

/// One page of the window.
pub struct Page {
    pub icon: Icon,
    pub heading: String,
    pub text: String,
    /// Which of the window's steps (see [`set_header`]) this page is.
    pub step: Option<usize>,
    pub folder: Option<Folder>,
    pub toggles: Vec<Toggle>,
    pub progress: bool,
    /// (id, label). The first is the main (orange) one, drawn rightmost and
    /// pressed by Enter, unless it is [`CANCEL`]. Ids are the caller's own,
    /// except [`CANCEL`].
    pub buttons: Vec<(i32, String)>,
    /// The main button deletes something: red, not orange.
    pub danger: bool,
}

impl Page {
    pub fn new(icon: Icon, heading: impl Into<String>, text: impl Into<String>) -> Self {
        Self { icon, heading: heading.into(), text: text.into(), step: None, folder: None, toggles: Vec::new(), progress: false, buttons: Vec::new(), danger: false }
    }

    pub fn button(mut self, id: i32, label: &str) -> Self {
        self.buttons.push((id, label.to_string()));
        self
    }

    pub fn toggle(mut self, id: i32, label: &str, detail: &str, on: bool) -> Self {
        self.toggles.push(Toggle { id, label: label.into(), detail: detail.into(), on });
        self
    }

    pub fn folder(mut self, path: impl Into<String>, note: impl Into<String>, button: i32) -> Self {
        self.folder = Some(Folder { path: path.into(), note: note.into(), button });
        self
    }

    pub fn step(mut self, step: usize) -> Self {
        self.step = Some(step);
        self
    }

    pub fn progress(mut self) -> Self {
        self.progress = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

/// RustCord's own font (the installer has it in its archive, see
/// `archive_fonts`), for the windows opened after this; without it they use
/// Segoe UI. (Font files are not built into the program itself: a few hundred
/// kilobytes of them made Microsoft Defender's machine learning call the
/// installer a trojan.)
pub fn set_fonts(fonts: Vec<Vec<u8>>) {
    FONT_FILES.with(|f| *f.borrow_mut() = fonts);
}

/// What the top of every window of this program says under "RustCord", and
/// the steps shown under it (none: no step bar).
pub fn set_header(subtitle: &str, steps: &[&str]) {
    HEADER.with(|h| *h.borrow_mut() = (subtitle.to_string(), steps.iter().map(|s| s.to_string()).collect()));
}

thread_local! {
    static HEADER: RefCell<(String, Vec<String>)> = const { RefCell::new((String::new(), Vec::new())) };
    static FONT_FILES: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

/// What a window does when something happens in it.
pub trait Handler {
    /// A button was pressed: true closes the window.
    fn clicked(&mut self, ui: &Ui, button: i32) -> bool;
    /// A switch was flipped.
    fn toggled(&mut self, _id: i32, _on: bool) {}
    /// Called about five times a second.
    fn tick(&mut self, _ui: &Ui) {}
}

/// The open window, as a [`Handler`] sees it.
pub struct Ui<'a> {
    hwnd: HWND,
    view: &'a RefCell<View>,
}

impl Ui<'_> {
    /// Replace the window's page (it slides in, unless only its details changed).
    pub fn navigate(&self, page: Page) {
        self.view.borrow_mut().set_page(page);
        animate(self.hwnd);
    }

    /// The progress bar, 0 to 1000.
    pub fn set_progress(&self, thousandths: u32) {
        self.view.borrow_mut().progress = thousandths.min(1000) as f32 / 1000.0;
        animate(self.hwnd);
    }

    pub fn enable(&self, button: i32, enabled: bool) {
        let mut view = self.view.borrow_mut();
        view.disabled.retain(|b| *b != button);
        if !enabled {
            view.disabled.push(button);
        }
        drop(view);
        animate(self.hwnd);
    }

    /// For windows opened on top of this one.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

/// Show a window starting at `page` until a button closes it; returns that
/// button ([`CANCEL`] if the window couldn't be shown) and whether each
/// switch of the last page was on.
pub fn run(page: Page, handler: &mut dyn Handler) -> (i32, Vec<bool>) {
    let fallback = page.toggles.iter().map(|t| t.on).collect();
    let Some(res) = Resources::new() else {
        return (CANCEL, fallback);
    };
    let state = State { view: RefCell::new(View::new(page)), res, handler: RefCell::new(handler), busy: Cell::new(false), closed_with: Cell::new(CANCEL) };
    // SAFETY: the window only uses `state` while it exists, and it is
    // destroyed before this function returns (the message loop below ends
    // with it).
    unsafe {
        if create_window(&state).is_err() {
            return (CANCEL, fallback);
        }
        let mut msg = MSG::default();
        // (GetMessage answers -1 on failure, 0 once the window is gone.)
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    let toggles = state.view.borrow().page.toggles.iter().map(|t| t.on).collect();
    (state.closed_with.get(), toggles)
}

/// A one-page window: the button that closed it, and its switches.
pub fn show(page: Page) -> (i32, Vec<bool>) {
    struct Simple;
    impl Handler for Simple {
        fn clicked(&mut self, _ui: &Ui, _button: i32) -> bool {
            true
        }
    }
    run(page, &mut Simple)
}

pub fn info(heading: &str, text: &str) {
    show(Page::new(Icon::Done, heading, text).button(1, crate::tr("Close")));
}

pub fn error(heading: &str, text: &str) {
    show(Page::new(Icon::Error, heading, text).button(1, crate::tr("Close")));
}

/// Retry / Cancel.
pub fn retry(heading: &str, text: &str) -> bool {
    show(Page::new(Icon::Warning, heading, text).button(1, crate::tr("Retry")).button(CANCEL, crate::tr("Cancel"))).0 == 1
}

// ---------------------------------------------------------------------------
// Look: sizes in device-independent pixels, colours as 0xRRGGBB.

const WIDTH: f32 = 520.0;
const HEIGHT: f32 = 620.0;
const MARGIN: f32 = 32.0;
const FOOTER: f32 = 76.0;
/// The top of the window drags it (except its buttons).
const DRAG: f32 = 92.0;
const TITLE_BUTTON: (f32, f32) = (46.0, 34.0);

const BACKGROUND: u32 = 0x16171a;
const FOOTER_BG: u32 = 0x111214;
const FIELD: u32 = 0x0e0f11;
const LINE: u32 = 0x2b2d31;
const TEXT: u32 = 0xf2f3f5;
const TEXT_SOFT: u32 = 0xb5bac1;
const TEXT_MUTED: u32 = 0x949ba4;
const TEXT_FAINT: u32 = 0x6d6f78;
/// The logo's orange.
const ORANGE: u32 = 0xf74c00;
const ORANGE_LIGHT: u32 = 0xff7a33;
const ORANGE_TOP: u32 = 0xff6a1f;
const ORANGE_BOTTOM: u32 = 0xe54700;
const RED_TOP: u32 = 0xec4f54;
const RED_BOTTOM: u32 = 0xc9343a;
const YELLOW: u32 = 0xf0b232;
const SECONDARY: u32 = 0x2b2d31;
const SECONDARY_HOVER: u32 = 0x36383e;
const SWITCH_OFF: u32 = 0x4e5058;
const CLOSE_HOVER: u32 = 0xe81123;

/// The logo, drawn at the window's top left directly from the PNG.
const LOGO_PNG: &[u8] = include_bytes!("../../rustcord/assets/icon-256.png");

const REGULAR: u32 = 400;
const MEDIUM: u32 = 500;
const SEMIBOLD: u32 = 600;
const BOLD: u32 = 700;

fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    let c = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r: c(16), g: c(8), b: c(0), a: alpha.clamp(0.0, 1.0) }
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << shift
    };
    ch(16) | ch(8) | ch(0)
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Overshoots a little before settling: for things that pop in.
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.2 * t * t * t + 1.2 * t * t
}

#[derive(Clone, Copy, Default)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    fn inflate(&self, d: f32) -> Self {
        Self::new(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d)
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
    fn round(&self, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: self.d2d(), radiusX: r, radiusY: r }
    }
}

fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

// ---------------------------------------------------------------------------
// State.

/// Something on the window that reacts to the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Hit {
    Button(i32),
    Folder,
    Toggle(usize),
    Minimize,
    Close,
}

impl Hit {
    /// Reached with Tab (the title bar's buttons aren't: Alt+Space and
    /// Alt+F4 do what they do).
    fn focusable(self) -> bool {
        !matches!(self, Hit::Minimize | Hit::Close)
    }
}

struct View {
    page: Page,
    disabled: Vec<i32>,
    /// When the page came in (it fades and slides in from there).
    shown: Instant,
    /// 0 to 1, as set; `progress_shown` follows it smoothly.
    progress: f32,
    progress_shown: f32,
    /// Hover and press highlights, faded in and out.
    hover: Option<Hit>,
    pressed: Option<Hit>,
    glow: HashMap<Hit, f32>,
    /// How far each switch is towards "on" (0 to 1), for its slide.
    switches: Vec<f32>,
    focus: Option<Hit>,
    /// Focus rings show once the keyboard is used, not after clicks.
    keyboard: bool,
    /// Where the controls were drawn last, in Tab order.
    targets: Vec<(Hit, Rect)>,
    last_frame: Instant,
    started: Instant,
    dpi: f32,
}

impl View {
    fn new(page: Page) -> Self {
        let now = Instant::now();
        let switches = page.toggles.iter().map(|t| if t.on { 1.0 } else { 0.0 }).collect();
        Self {
            page,
            disabled: Vec::new(),
            shown: now,
            progress: 0.0,
            progress_shown: 0.0,
            hover: None,
            pressed: None,
            glow: HashMap::new(),
            switches,
            focus: None,
            keyboard: false,
            targets: Vec::new(),
            last_frame: now,
            started: now,
            dpi: 96.0,
        }
    }

    fn set_page(&mut self, page: Page) {
        // The same page with new details (another folder) stays put; a new
        // one slides in and starts with nothing pressed or focused.
        let same = page.heading == self.page.heading && page.icon == self.page.icon && page.progress == self.page.progress;
        if !same {
            self.shown = Instant::now();
            self.focus = None;
            self.pressed = None;
            self.disabled.clear();
            self.progress = 0.0;
            self.progress_shown = 0.0;
        }
        self.switches = page.toggles.iter().map(|t| if t.on { 1.0 } else { 0.0 }).collect();
        self.page = page;
    }

    fn enabled(&self, hit: Hit) -> bool {
        match hit {
            Hit::Button(id) => !self.disabled.contains(&id),
            Hit::Folder => self.page.folder.as_ref().is_some_and(|f| !self.disabled.contains(&f.button)),
            _ => true,
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.targets.iter().rev().find(|(hit, r)| r.contains(x, y) && self.enabled(*hit)).map(|(hit, _)| *hit)
    }
}

struct State<'a> {
    view: RefCell<View>,
    res: Resources,
    handler: RefCell<&'a mut dyn Handler>,
    /// A handler is running (it may have a window of its own open, during
    /// which this one keeps getting messages): don't start another.
    busy: Cell<bool>,
    closed_with: Cell<i32>,
}

impl State<'_> {
    fn ui(&self, hwnd: HWND) -> Ui<'_> {
        Ui { hwnd, view: &self.view }
    }

    fn press(&self, hwnd: HWND, hit: Hit) {
        if !self.view.borrow().enabled(hit) {
            return;
        }
        match hit {
            Hit::Minimize => unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            },
            Hit::Close => self.close(hwnd),
            Hit::Toggle(i) => {
                if self.busy.get() {
                    return;
                }
                let Some((id, on)) = self.view.borrow_mut().page.toggles.get_mut(i).map(|t| {
                    t.on = !t.on;
                    (t.id, t.on)
                }) else {
                    return;
                };
                animate(hwnd);
                self.busy.set(true);
                self.handler.borrow_mut().toggled(id, on);
                self.busy.set(false);
            }
            Hit::Folder => {
                let button = self.view.borrow().page.folder.as_ref().map(|f| f.button);
                if let Some(button) = button {
                    self.click(hwnd, button);
                }
            }
            Hit::Button(id) => self.click(hwnd, id),
        }
    }

    fn click(&self, hwnd: HWND, button: i32) {
        if self.busy.replace(true) {
            return;
        }
        let close = self.handler.borrow_mut().clicked(&self.ui(hwnd), button);
        self.busy.set(false);
        if close {
            self.closed_with.set(button);
            // SAFETY: this program's own window.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    /// The window's X, Alt+F4 and Esc: Cancel where the page has one, else
    /// its last button (Close / Finish).
    fn close(&self, hwnd: HWND) {
        let button = {
            let view = self.view.borrow();
            let buttons = &view.page.buttons;
            if buttons.iter().any(|(id, _)| *id == CANCEL) {
                view.enabled(Hit::Button(CANCEL)).then_some(CANCEL)
            } else {
                buttons.last().map(|(id, _)| *id)
            }
        };
        if let Some(button) = button {
            self.click(hwnd, button);
        }
    }

    fn key(&self, hwnd: HWND, key: u16) {
        let mut view = self.view.borrow_mut();
        if key == VK_TAB.0 {
            let back = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            let order: Vec<Hit> = view.targets.iter().map(|(h, _)| *h).filter(|h| h.focusable() && view.enabled(*h)).collect();
            if order.is_empty() {
                return;
            }
            let at = view.focus.and_then(|f| order.iter().position(|h| *h == f));
            let next = match (at, back) {
                (None, false) => 0,
                (None, true) => order.len() - 1,
                (Some(i), false) => (i + 1) % order.len(),
                (Some(i), true) => (i + order.len() - 1) % order.len(),
            };
            view.focus = Some(order[next]);
            view.keyboard = true;
            drop(view);
            animate(hwnd);
        } else if key == VK_RETURN.0 || key == VK_SPACE.0 {
            // Enter with nothing focused presses the main button.
            let main = view.page.buttons.first().map(|(id, _)| *id).filter(|id| *id != CANCEL);
            let target = view.focus.or_else(|| if key == VK_RETURN.0 { main.map(Hit::Button) } else { None });
            drop(view);
            if let Some(hit) = target {
                self.press(hwnd, hit);
            }
        } else if key == VK_ESCAPE.0 {
            drop(view);
            self.close(hwnd);
        }
    }
}

/// Keep drawing frames until everything moving has settled.
fn animate(hwnd: HWND) {
    // SAFETY: this program's own window.
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
        SetTimer(hwnd, ANIMATION_TIMER, 15, None);
    }
}

const TICK_TIMER: usize = 1;
const ANIMATION_TIMER: usize = 2;

// ---------------------------------------------------------------------------
// The window.

unsafe fn create_window(state: &State) -> windows::core::Result<HWND> {
    let module = GetModuleHandleW(None)?;
    let class = w!("RustCordSetupWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: module.into(),
        // (Its icon: resource number 1, RustCord's.)
        hIcon: LoadIconW(module, PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default(),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        lpszClassName: class,
        ..Default::default()
    };
    RegisterClassExW(&wc);
    let title = HSTRING::from(format!("{APP} {}", HEADER.with(|h| h.borrow().0.split(" · ").next().unwrap_or_default().to_string())));
    let hwnd = CreateWindowExW(Default::default(), class, &title, WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, CW_USEDEFAULT, CW_USEDEFAULT, 0, 0, None, None, module, None)?;
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as *const State as isize);

    // Dark, rounded (Windows 11), with the shadow a framed window has.
    let on = BOOL(1);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
    let round = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
    let border = COLORREF(0x2e2b2a);
    let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
    let _ = DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });

    // Centred on the screen the mouse is on, at that screen's scale.
    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
    let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
    if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_err() {
        dpi_x = GetDpiForWindow(hwnd).max(96);
    }
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let work = info.rcWork;
    let scale = dpi_x as f32 / 96.0;
    let (w, h) = ((WIDTH * scale).round() as i32, (HEIGHT * scale).round() as i32);
    let mut x = work.left + ((work.right - work.left) - w) / 2;
    let mut y = work.top + ((work.bottom - work.top) - h) / 2;
    // (A debug build's preview can be put somewhere: "x,y" in screen pixels.)
    if cfg!(debug_assertions) {
        if let Some((px, py)) = std::env::var("RUSTCORD_SETUP_PREVIEW_AT").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)))) {
            (x, y) = (px, py);
        }
    }
    state.view.borrow_mut().dpi = dpi_x as f32;
    let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    // (The window may have landed on a screen with another scale.)
    state.view.borrow_mut().dpi = GetDpiForWindow(hwnd).max(96) as f32;
    SetTimer(hwnd, TICK_TIMER, 200, None);
    SetTimer(hwnd, ANIMATION_TIMER, 15, None);
    // (How the program was started decides: normally shown and in front.)
    let _ = ShowWindow(hwnd, SW_SHOWDEFAULT);
    Ok(hwnd)
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // No title bar or borders of Windows' own: the page fills the window.
    if message == WM_NCCALCSIZE && wparam.0 != 0 {
        return LRESULT(0);
    }
    let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State;
    if state.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    // SAFETY: set by `create_window` from the State `run` keeps alive for
    // as long as the window exists.
    let state = &*state;
    let dpi = || state.view.borrow().dpi / 96.0;
    let point = |lparam: LPARAM| {
        let (x, y) = ((lparam.0 & 0xffff) as i16 as f32, ((lparam.0 >> 16) & 0xffff) as i16 as f32);
        (x / dpi(), y / dpi())
    };
    match message {
        WM_NCACTIVATE => {
            // (-1: don't draw a title bar over the page while switching windows.)
            return DefWindowProcW(hwnd, message, wparam, LPARAM(-1));
        }
        WM_NCHITTEST => {
            let mut p = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
            let (x, y) = (p.x as f32 / dpi(), p.y as f32 / dpi());
            let over_control = state.view.borrow().hit(x, y).is_some();
            return LRESULT(if y < DRAG && !over_control { HTCAPTION as isize } else { HTCLIENT as isize });
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let moving = paint(state, hwnd);
            let _ = EndPaint(hwnd, &ps);
            if !moving {
                let _ = KillTimer(hwnd, ANIMATION_TIMER);
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0 == TICK_TIMER {
                if !state.busy.replace(true) {
                    state.handler.borrow_mut().tick(&state.ui(hwnd));
                    state.busy.set(false);
                }
            } else {
                let _ = InvalidateRect(hwnd, None, false);
            }
            return LRESULT(0);
        }
        WM_SIZE => {
            if let Some(target) = state.res.target.borrow().as_ref() {
                let size = D2D_SIZE_U { width: (lparam.0 & 0xffff) as u32, height: ((lparam.0 >> 16) & 0xffff) as u32 };
                let _ = target.Resize(&size);
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xffff) as f32;
            state.view.borrow_mut().dpi = new_dpi;
            *state.res.background.borrow_mut() = None;
            if let Some(target) = state.res.target.borrow().as_ref() {
                target.SetDpi(new_dpi, new_dpi);
            }
            // Where Windows suggests, at this program's own size for the new
            // scale (its suggested size would scale a size that may already
            // be right, when the window is put on that screen on purpose).
            let r = &*(lparam.0 as *const RECT);
            let scale = new_dpi / 96.0;
            let _ = SetWindowPos(hwnd, None, r.left, r.top, (WIDTH * scale).round() as i32, (HEIGHT * scale).round() as i32, SWP_NOZORDER | SWP_NOACTIVATE);
            animate(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lparam);
            let mut view = state.view.borrow_mut();
            let hover = view.hit(x, y);
            if hover != view.hover {
                view.hover = hover;
                drop(view);
                animate(hwnd);
            }
            let mut track = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            return LRESULT(0);
        }
        WM_MOUSELEAVE | WM_NCMOUSEMOVE => {
            let mut view = state.view.borrow_mut();
            if view.hover.is_some() {
                view.hover = None;
                drop(view);
                animate(hwnd);
            }
            if message == WM_NCMOUSEMOVE {
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lparam);
            let mut view = state.view.borrow_mut();
            view.pressed = view.hit(x, y);
            view.keyboard = false;
            view.focus = view.pressed.filter(|h| h.focusable());
            drop(view);
            SetCapture(hwnd);
            animate(hwnd);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let (x, y) = point(lparam);
            let pressed = state.view.borrow_mut().pressed.take();
            animate(hwnd);
            if let Some(hit) = pressed.filter(|h| state.view.borrow().hit(x, y) == Some(*h)) {
                state.press(hwnd, hit);
            }
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xffff) as u32 == HTCLIENT {
                let pointing = state.view.borrow().hover.is_some();
                let _ = SetCursor(LoadCursorW(None, if pointing { IDC_HAND } else { IDC_ARROW }).unwrap_or_default());
                return LRESULT(1);
            }
        }
        WM_KEYDOWN => {
            state.key(hwnd, wparam.0 as u16);
            return LRESULT(0);
        }
        WM_CLOSE => {
            state.close(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let _ = KillTimer(hwnd, TICK_TIMER);
            let _ = KillTimer(hwnd, ANIMATION_TIMER);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

// ---------------------------------------------------------------------------
// Drawing.

/// Direct2D, DirectWrite and the logo: made once per window.
struct Resources {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    /// RustCord's font, if it is built in and this Windows can load it.
    fonts: Option<(IDWriteFontCollection, String)>,
    /// The system font for each weight: Segoe UI Variable (Windows 11) or Segoe UI.
    system_font: String,
    formats: RefCell<HashMap<(u32, u32), IDWriteTextFormat>>,
    /// Laid-out text, kept between frames (a page shows the same few lines).
    layouts: RefCell<HashMap<LayoutKey, IDWriteTextLayout>>,
    round_stroke: Option<ID2D1StrokeStyle>,
    /// What depends on the window: made at the first paint, again after
    /// the graphics device is lost.
    target: RefCell<Option<ID2D1HwndRenderTarget>>,
    brush: RefCell<Option<ID2D1SolidColorBrush>>,
    /// The background with its glows, drawn once (they cost the most to draw).
    background: RefCell<Option<ID2D1Bitmap>>,
    /// The logo bitmap scaled to the exact physical pixel size for the current DPI.
    logo: RefCell<Option<(u32, ID2D1Bitmap)>>,
}

impl Resources {
    fn new() -> Option<Self> {
        // SAFETY: plain factory calls.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let fonts = built_in_fonts(&dwrite);
            let system_font = if has_family(&dwrite, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" }.to_string();
            let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
            let round_stroke = d2d.CreateStrokeStyle(&props, None).ok();
            Some(Self {
                d2d,
                dwrite,
                fonts,
                system_font,
                formats: RefCell::new(HashMap::new()),
                layouts: RefCell::new(HashMap::new()),
                round_stroke,
                target: RefCell::new(None),
                brush: RefCell::new(None),
                background: RefCell::new(None),
                logo: RefCell::new(None),
            })
        }
    }

    fn format(&self, size: f32, weight: u32) -> Option<IDWriteTextFormat> {
        let key = ((size * 4.0) as u32, weight);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let (family, collection) = match &self.fonts {
            Some((collection, family)) => (family.as_str(), Some(collection)),
            None => (self.system_font.as_str(), None),
        };
        // SAFETY: plain DirectWrite calls.
        let format = unsafe {
            self.dwrite.CreateTextFormat(&HSTRING::from(family), collection, DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from(crate::i18n::language())).ok()?
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Some(format)
    }

    fn layout(&self, text: &str, size: f32, weight: u32, max_width: f32, wrap: bool) -> Option<IDWriteTextLayout> {
        let key = LayoutKey { text: text.to_string(), size: size.to_bits(), weight, width: max_width.to_bits(), wrap };
        if let Some(layout) = self.layouts.borrow().get(&key) {
            return Some(layout.clone());
        }
        let layout = self.new_layout(text, size, weight, max_width, wrap)?;
        let mut layouts = self.layouts.borrow_mut();
        // (Old pages' text goes from time to time.)
        if layouts.len() > 200 {
            layouts.clear();
        }
        layouts.insert(key, layout.clone());
        Some(layout)
    }

    fn new_layout(&self, text: &str, size: f32, weight: u32, max_width: f32, wrap: bool) -> Option<IDWriteTextLayout> {
        let format = self.format(size, weight)?;
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: plain DirectWrite calls.
        unsafe {
            let layout = self.dwrite.CreateTextLayout(&text, &format, max_width, 10_000.0).ok()?;
            if !wrap {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let sign = self.dwrite.CreateEllipsisTrimmingSign(&format).ok();
                let _ = layout.SetTrimming(&trimming, sign.as_ref());
            }
            Some(layout)
        }
    }

    /// Width and height of `text` laid out at most `max_width` wide.
    fn measure(&self, text: &str, size: f32, weight: u32, max_width: f32, wrap: bool) -> (f32, f32) {
        let Some(layout) = self.layout(text, size, weight, max_width, wrap) else {
            return (0.0, 0.0);
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a plain DirectWrite call.
        unsafe {
            let _ = layout.GetMetrics(&mut m);
        }
        (m.widthIncludingTrailingWhitespace, m.height)
    }
}

#[derive(PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    size: u32,
    weight: u32,
    width: u32,
    wrap: bool,
}

/// Is there a font family by this name on this PC?
unsafe fn has_family(dwrite: &IDWriteFactory, name: &str) -> bool {
    let mut collection = None;
    if dwrite.GetSystemFontCollection(&mut collection, false).is_err() {
        return false;
    }
    let Some(collection) = collection else {
        return false;
    };
    let (mut index, mut exists) = (0u32, BOOL(0));
    collection.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok() && exists.as_bool()
}

/// The fonts given to [`set_fonts`] as a font collection, and their family name.
unsafe fn built_in_fonts(dwrite: &IDWriteFactory) -> Option<(IDWriteFontCollection, String)> {
    let fonts = FONT_FILES.with(|f| f.borrow().clone());
    if fonts.is_empty() {
        return None;
    }
    // (Windows 10 1703 and later can load fonts from memory.)
    let factory: IDWriteFactory5 = dwrite.cast().ok()?;
    let loader = factory.CreateInMemoryFontFileLoader().ok()?;
    factory.RegisterFontFileLoader(&loader).ok()?;
    let builder = factory.CreateFontSetBuilder().ok()?;
    for data in &fonts {
        // (With no owner object, DirectWrite keeps a copy of the data.)
        let file = loader.CreateInMemoryFontFileReference(&factory, data.as_ptr() as *const _, data.len() as u32, None).ok()?;
        builder.AddFontFile(&file).ok()?;
    }
    let set = builder.CreateFontSet().ok()?;
    let collection: IDWriteFontCollection = factory.CreateFontCollectionFromFontSet(&set).ok()?.cast().ok()?;
    let family = collection.GetFontFamily(0).ok()?;
    let names = family.GetFamilyNames().ok()?;
    let len = names.GetStringLength(0).ok()? as usize;
    let mut buf = vec![0u16; len + 1];
    names.GetString(0, &mut buf).ok()?;
    Some((collection, String::from_utf16_lossy(&buf[..len])))
}

/// Draw the window; true while something is still moving.
fn paint(state: &State, hwnd: HWND) -> bool {
    let res = &state.res;
    let dpi = state.view.borrow().dpi;
    // SAFETY: Direct2D calls on this window's render target.
    unsafe {
        if res.target.borrow().is_none() {
            let mut rc = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U { width: (rc.right - rc.left) as u32, height: (rc.bottom - rc.top) as u32 },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            let Ok(target) = res.d2d.CreateHwndRenderTarget(&props, &hwnd_props) else {
                return false;
            };
            *res.brush.borrow_mut() = target.CreateSolidColorBrush(&color(0, 1.0), None).ok();
            *res.target.borrow_mut() = Some(target);
            *res.logo.borrow_mut() = None;
            *res.background.borrow_mut() = None;
        }
        let target = res.target.borrow().clone();
        let brush = res.brush.borrow().clone();
        let (Some(target), Some(brush)) = (target, brush) else {
            return false;
        };
        target.BeginDraw();
        target.SetTransform(&Matrix3x2::identity());
        let mut painter = Painter { res, rt: target.clone().into(), brush, alpha: 1.0, center: false };
        let moving = {
            let mut view = state.view.borrow_mut();
            draw(&mut painter, &mut view)
        };
        if target.EndDraw(None, None).is_err() {
            // The graphics device went away (driver update, remote desktop):
            // start over at the next paint.
            *res.target.borrow_mut() = None;
            *res.brush.borrow_mut() = None;
            *res.logo.borrow_mut() = None;
            *res.background.borrow_mut() = None;
            let _ = InvalidateRect(hwnd, None, false);
            return true;
        }
        moving
    }
}

struct Painter<'a> {
    res: &'a Resources,
    rt: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    /// How visible the page is (it fades in).
    alpha: f32,
    /// Text is centred in its width.
    center: bool,
}

impl Painter<'_> {
    fn solid(&self, rgb: u32, alpha: f32) -> &ID2D1SolidColorBrush {
        // SAFETY: plain Direct2D call.
        unsafe { self.brush.SetColor(&color(rgb, alpha * self.alpha)) };
        &self.brush
    }

    fn fill(&self, r: Rect, radius: f32, rgb: u32, alpha: f32) {
        // SAFETY: plain Direct2D calls.
        unsafe {
            if radius > 0.0 {
                self.rt.FillRoundedRectangle(&r.round(radius), self.solid(rgb, alpha));
            } else {
                self.rt.FillRectangle(&r.d2d(), self.solid(rgb, alpha));
            }
        }
    }

    fn outline(&self, r: Rect, radius: f32, rgb: u32, alpha: f32, width: f32) {
        // SAFETY: plain Direct2D call.
        unsafe { self.rt.DrawRoundedRectangle(&r.round(radius), self.solid(rgb, alpha), width, None) };
    }

    fn gradient(&self, from: D2D_POINT_2F, to: D2D_POINT_2F, stops: &[(f32, u32, f32)]) -> Option<ID2D1Brush> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(at, rgb, a)| D2D1_GRADIENT_STOP { position: *at, color: color(*rgb, a * self.alpha) }).collect();
        // SAFETY: plain Direct2D calls.
        unsafe {
            let collection = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: from, endPoint: to };
            self.rt.CreateLinearGradientBrush(&props, None, &collection).ok()?.cast().ok()
        }
    }

    fn glow(&self, center: D2D_POINT_2F, rx: f32, ry: f32, rgb: u32, alpha: f32) {
        let stops = [(0.0, rgb, alpha), (0.45, rgb, alpha * 0.35), (1.0, rgb, 0.0)];
        let stops: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(at, rgb, a)| D2D1_GRADIENT_STOP { position: *at, color: color(*rgb, *a) }).collect();
        // SAFETY: plain Direct2D calls.
        unsafe {
            let Ok(collection) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else {
                return;
            };
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center, gradientOriginOffset: pt(0.0, 0.0), radiusX: rx, radiusY: ry };
            if let Ok(brush) = self.rt.CreateRadialGradientBrush(&props, None, &collection) {
                self.rt.FillEllipse(&D2D1_ELLIPSE { point: center, radiusX: rx, radiusY: ry }, &brush);
            }
        }
    }

    fn circle(&self, cx: f32, cy: f32, r: f32, rgb: u32, alpha: f32) {
        // SAFETY: plain Direct2D call.
        unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: pt(cx, cy), radiusX: r, radiusY: r }, self.solid(rgb, alpha)) };
    }

    fn line(&self, a: D2D_POINT_2F, b: D2D_POINT_2F, rgb: u32, alpha: f32, width: f32) {
        // SAFETY: plain Direct2D call.
        unsafe { self.rt.DrawLine(a, b, self.solid(rgb, alpha), width, self.res.round_stroke.as_ref()) };
    }

    /// A line through `points`, drawn up to `t` (0 to 1) of its length.
    fn polyline(&self, points: &[D2D_POINT_2F], t: f32, rgb: u32, alpha: f32, width: f32) {
        let lengths: Vec<f32> = points.windows(2).map(|p| ((p[1].x - p[0].x).powi(2) + (p[1].y - p[0].y).powi(2)).sqrt()).collect();
        let mut left = lengths.iter().sum::<f32>() * t.clamp(0.0, 1.0);
        let mut drawn = vec![points[0]];
        for (seg, len) in points.windows(2).zip(&lengths) {
            if left <= 0.0 {
                break;
            }
            let f = (left / len).min(1.0);
            drawn.push(pt(seg[0].x + (seg[1].x - seg[0].x) * f, seg[0].y + (seg[1].y - seg[0].y) * f));
            left -= len;
        }
        if drawn.len() < 2 {
            return;
        }
        // SAFETY: plain Direct2D calls.
        unsafe {
            let Ok(path) = self.res.d2d.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(drawn[0], D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&drawn[1..]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            self.rt.DrawGeometry(&path, self.solid(rgb, alpha), width, self.res.round_stroke.as_ref());
        }
    }

    /// Text at (x, y), at most `max_width` wide; returns its height.
    #[allow(clippy::too_many_arguments)]
    fn text(&self, s: &str, x: f32, y: f32, max_width: f32, size: f32, weight: u32, rgb: u32, alpha: f32, wrap: bool) -> f32 {
        let Some(layout) = self.res.layout(s, size, weight, max_width, wrap) else {
            return 0.0;
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: plain DirectWrite / Direct2D calls.
        unsafe {
            let _ = layout.SetTextAlignment(if self.center { DWRITE_TEXT_ALIGNMENT_CENTER } else { DWRITE_TEXT_ALIGNMENT_LEADING });
            let _ = layout.GetMetrics(&mut m);
            self.rt.DrawTextLayout(pt(x, y), &layout, self.solid(rgb, alpha), D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        m.height
    }

    /// The window's background: dark, with the logo's glow top left and a
    /// faint one bottom right. Drawn into a bitmap once, then copied.
    fn background(&self) {
        let mut cached = self.res.background.borrow_mut();
        if cached.is_none() {
            // SAFETY: plain Direct2D calls.
            *cached = unsafe {
                self.rt.CreateCompatibleRenderTarget(Some(&D2D_SIZE_F { width: WIDTH, height: HEIGHT }), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE).ok().and_then(|rt| {
                    rt.BeginDraw();
                    rt.Clear(Some(&color(BACKGROUND, 1.0)));
                    let painter = Painter { res: self.res, rt: rt.clone().into(), brush: self.brush.clone(), alpha: 1.0, center: false };
                    painter.glow(pt(70.0, 40.0), 360.0, 260.0, ORANGE, 0.20);
                    painter.glow(pt(WIDTH + 30.0, HEIGHT * 0.70), 280.0, 300.0, ORANGE, 0.05);
                    rt.EndDraw(None, None).ok()?;
                    rt.GetBitmap().ok()
                })
            };
        }
        // SAFETY: plain Direct2D calls.
        unsafe {
            match cached.as_ref() {
                Some(bitmap) => self.rt.DrawBitmap(bitmap, Some(&Rect::new(0.0, 0.0, WIDTH, HEIGHT).d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None),
                None => self.rt.Clear(Some(&color(BACKGROUND, 1.0))),
            }
        }
    }

    /// The logo in the square `r`, high-quality scaled to exact physical pixels
    /// via WIC (avoiding jagged Direct2D bilinear downscaling from 256px to 48px).
    fn logo(&self, r: Rect) {
        let (mut dpi_x, mut dpi_y) = (96.0f32, 96.0f32);
        // SAFETY: plain Direct2D call reading current render target DPI.
        unsafe { self.rt.GetDpi(&mut dpi_x, &mut dpi_y) };
        let scale = (dpi_x / 96.0).max(1.0);
        let px = (r.w * scale).round().max(1.0) as u32;
        let mut cached = self.res.logo.borrow_mut();
        if cached.as_ref().is_none_or(|(size, _)| *size != px) {
            // SAFETY: COM/WIC/Direct2D calls on static PNG bytes.
            let bitmap = unsafe {
                (|| -> Option<ID2D1Bitmap> {
                    let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
                    let stream = factory.CreateStream().ok()?;
                    stream.InitializeFromMemory(LOGO_PNG).ok()?;
                    let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
                    let frame = decoder.GetFrame(0).ok()?;
                    let converter = factory.CreateFormatConverter().ok()?;
                    converter.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
                    let scaler = factory.CreateBitmapScaler().ok()?;
                    scaler.Initialize(&converter, px, px, WICBitmapInterpolationModeHighQualityCubic).ok()?;
                    self.rt.CreateBitmapFromWicBitmap(&scaler, None).ok()
                })()
            };
            *cached = bitmap.map(|b| (px, b));
        }
        if let Some((_, bitmap)) = cached.as_ref() {
            // Snap destination to whole physical pixels for crisp 1:1 drawing.
            let x = (r.x * scale).round() / scale;
            let y = (r.y * scale).round() / scale;
            let w = px as f32 / scale;
            let snapped = Rect::new(x, y, w, w);
            // SAFETY: plain Direct2D call with valid bitmap and destination rect.
            unsafe {
                self.rt.DrawBitmap(bitmap, Some(&snapped.d2d()), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            }
        }
    }
}

/// Draw everything; true while something is still moving.
fn draw(p: &mut Painter, view: &mut View) -> bool {
    let now = Instant::now();
    let dt = now.duration_since(view.last_frame).as_secs_f32().min(0.05);
    view.last_frame = now;
    let mut moving = false;
    let mut approach = |value: &mut f32, target: f32, per_second: f32| {
        let step = per_second * dt;
        if (*value - target).abs() <= step {
            *value = target;
        } else {
            *value += step * (target - *value).signum();
            moving = true;
        }
    };

    // Hover / press highlights, switch slides and the progress bar ease
    // towards where they should be.
    let mut glow = std::mem::take(&mut view.glow);
    let mut seen: Vec<Hit> = view.targets.iter().map(|(h, _)| *h).collect();
    seen.extend(glow.keys().copied());
    seen.sort_by_key(|h| format!("{h:?}"));
    seen.dedup();
    for hit in seen {
        let target = if view.pressed == Some(hit) {
            2.0
        } else if view.hover == Some(hit) {
            1.0
        } else {
            0.0
        };
        let value = glow.entry(hit).or_insert(0.0);
        approach(value, target, 9.0);
    }
    glow.retain(|_, v| *v > 0.0);
    view.glow = glow;
    for (i, t) in view.page.toggles.iter().enumerate() {
        if let Some(s) = view.switches.get_mut(i) {
            approach(s, if t.on { 1.0 } else { 0.0 }, 7.0);
        }
    }
    let gap = view.progress - view.progress_shown;
    if gap.abs() > 0.001 {
        view.progress_shown += gap * (1.0 - (-dt * 10.0).exp());
        moving = true;
    } else {
        view.progress_shown = view.progress;
    }
    let since = now.duration_since(view.shown).as_secs_f32();
    let fade = ease_out(since / 0.28);
    if since < 0.8 || view.page.progress {
        // (The progress bar's shine keeps moving while it is there.)
        moving = true;
    }
    let h = |hit: Hit| view.glow.get(&hit).copied().unwrap_or(0.0);
    let time = now.duration_since(view.started).as_secs_f32();

    p.background();

    let mut targets: Vec<(Hit, Rect)> = Vec::new();
    // Title bar buttons.
    let (bw, bh) = TITLE_BUTTON;
    let close = Rect::new(WIDTH - bw, 0.0, bw, bh);
    let minimize = Rect::new(WIDTH - 2.0 * bw, 0.0, bw, bh);
    p.fill(minimize, 0.0, 0xffffff, 0.08 * h(Hit::Minimize).min(1.0));
    p.fill(close, 0.0, CLOSE_HOVER, h(Hit::Close).min(1.0));
    let glyph = mix(TEXT_SOFT, 0xffffff, h(Hit::Close));
    let (cx, cy) = (close.x + bw / 2.0, bh / 2.0);
    p.line(pt(cx - 5.0, cy - 5.0), pt(cx + 5.0, cy + 5.0), glyph, 1.0, 1.1);
    p.line(pt(cx + 5.0, cy - 5.0), pt(cx - 5.0, cy + 5.0), glyph, 1.0, 1.1);
    let mx = minimize.x + bw / 2.0;
    p.line(pt(mx - 5.0, cy), pt(mx + 5.0, cy), TEXT_SOFT, 1.0, 1.1);

    // Header: the logo, the name, what this program is.
    let (subtitle, steps) = HEADER.with(|h| h.borrow().clone());
    p.logo(Rect::new(MARGIN - 4.0, 26.0, 48.0, 48.0));
    p.text(APP, MARGIN + 56.0, 27.0, 300.0, 22.0, BOLD, TEXT, 1.0, false);
    p.text(&subtitle, MARGIN + 56.0, 54.0, 300.0, 13.0, MEDIUM, TEXT_MUTED, 1.0, false);

    let content_w = WIDTH - 2.0 * MARGIN;
    let mut y = 108.0;
    if let (Some(step), false) = (view.page.step, steps.is_empty()) {
        let n = steps.len() as f32;
        let seg = (content_w - 10.0 * (n - 1.0)) / n;
        for (i, label) in steps.iter().enumerate() {
            let x = MARGIN + i as f32 * (seg + 10.0);
            let (bar, bar_a, text, weight) = match i.cmp(&step) {
                std::cmp::Ordering::Less => (ORANGE, 0.55, TEXT_MUTED, MEDIUM),
                std::cmp::Ordering::Equal => (ORANGE, 1.0, TEXT, SEMIBOLD),
                std::cmp::Ordering::Greater => (LINE, 1.0, TEXT_FAINT, MEDIUM),
            };
            p.fill(Rect::new(x, y, seg, 4.0), 2.0, bar, bar_a);
            p.text(&format!("{}  {label}", i + 1), x, y + 11.0, seg, 12.5, weight, text, 1.0, false);
        }
        y += 52.0;
    } else {
        y += 8.0;
    }

    // The page fades in and slides up a little.
    p.alpha = fade;
    y += (1.0 - fade) * 12.0;
    let page = &view.page;
    // A heading too long for one line (some languages' are) gets a little
    // smaller before it wraps.
    let mut heading_size: f32 = 25.0;
    while heading_size > 20.0 && p.res.measure(&page.heading, heading_size, BOLD, 10_000.0, false).0 > content_w {
        heading_size -= 1.0;
    }

    // A page that only says how things went sits in the middle, centred.
    let result = page.icon != Icon::App && page.folder.is_none() && page.toggles.is_empty() && !page.progress;
    if result {
        let mut height = 56.0 + 20.0 + p.res.measure(&page.heading, heading_size, BOLD, content_w, true).1;
        if !page.text.is_empty() {
            height += 8.0 + p.res.measure(&page.text, 14.5, REGULAR, content_w, true).1;
        }
        let bottom = HEIGHT - FOOTER;
        y = (y + (bottom - y - height) / 2.0 - 16.0).max(y);
        p.center = true;
    }

    if page.icon != Icon::App {
        let pop = ease_out_back(since / 0.45);
        let cx = if result { WIDTH / 2.0 } else { MARGIN + 28.0 };
        let (cy, r) = (y + 28.0, 28.0 * pop.max(0.0));
        let (fill, mark) = match page.icon {
            Icon::Done => (ORANGE, 0xffffff),
            Icon::Error => (RED_BOTTOM, 0xffffff),
            Icon::Warning => (YELLOW, 0x1e1f22),
            _ => (0x3a3c43, 0xffffff),
        };
        p.glow(pt(cx, cy), 70.0, 70.0, fill, 0.22);
        p.circle(cx, cy, r, fill, 1.0);
        let draw_t = ease_out((since - 0.15) / 0.35);
        match page.icon {
            Icon::Done => p.polyline(&[pt(cx - 11.0, cy + 1.0), pt(cx - 3.5, cy + 8.5), pt(cx + 12.0, cy - 8.0)], draw_t, mark, 1.0, 4.0),
            Icon::Info => {
                p.circle(cx, cy - 9.0, 2.6 * draw_t, mark, 1.0);
                p.polyline(&[pt(cx, cy - 2.0), pt(cx, cy + 11.0)], draw_t, mark, 1.0, 4.0);
            }
            _ => {
                p.polyline(&[pt(cx, cy - 12.0), pt(cx, cy + 3.0)], draw_t, mark, 1.0, 4.0);
                p.circle(cx, cy + 11.0, 2.6 * draw_t, mark, 1.0);
            }
        }
        y += 56.0 + 20.0;
    }

    y += p.text(&page.heading, MARGIN, y, content_w, heading_size, BOLD, TEXT, 1.0, true) + 8.0;
    if !page.text.is_empty() {
        y += p.text(&page.text, MARGIN, y, content_w, 14.5, REGULAR, TEXT_SOFT, 1.0, true);
    }
    p.center = false;
    y += 24.0;

    if let Some(folder) = &page.folder {
        p.text(crate::tr("INSTALL LOCATION"), MARGIN, y, content_w, 12.0, BOLD, TEXT_MUTED, 1.0, false);
        y += 22.0;
        let field = Rect::new(MARGIN, y, content_w, 48.0);
        let hover = h(Hit::Folder).min(1.0);
        p.fill(field, 10.0, FIELD, 1.0);
        p.outline(field.inflate(-0.5), 9.5, mix(LINE, ORANGE, hover * 0.8), 1.0, 1.0);
        // A folder.
        let (fx, fy) = (field.x + 16.0, field.y + 16.0);
        p.fill(Rect::new(fx, fy, 8.0, 5.0), 1.5, ORANGE, 1.0);
        p.fill(Rect::new(fx, fy + 2.5, 18.0, 13.0), 2.5, ORANGE, 1.0);
        p.fill(Rect::new(fx + 1.5, fy + 6.0, 15.0, 1.2), 0.0, 0xffffff, 0.35);
        let change = crate::tr("Change");
        let (cw, _) = p.res.measure(change, 14.0, SEMIBOLD, 200.0, false);
        let path_x = field.x + 46.0;
        let path_w = field.w - 46.0 - cw - 32.0;
        let shown = fit_path(p.res, &folder.path, path_w);
        p.text(&shown, path_x, field.y + 14.0, path_w, 14.5, MEDIUM, TEXT, 1.0, false);
        p.text(change, field.x + field.w - 16.0 - cw, field.y + 14.5, cw + 2.0, 14.0, SEMIBOLD, mix(ORANGE_LIGHT, 0xffa070, hover), 1.0, false);
        targets.push((Hit::Folder, field));
        y += 48.0 + 8.0;
        if !folder.note.is_empty() {
            y += p.text(&folder.note, MARGIN + 2.0, y, content_w, 12.5, MEDIUM, TEXT_MUTED, 1.0, false);
        }
        y += 18.0;
    }

    for (i, toggle) in page.toggles.iter().enumerate() {
        let text_w = content_w - 64.0;
        // A long translation wraps, and its row grows to fit.
        let label_extra = (p.res.measure(&toggle.label, 15.0, MEDIUM, text_w, true).1 - p.res.measure("A", 15.0, MEDIUM, text_w, false).1).max(0.0);
        let detail_h = p.res.measure(&toggle.detail, 13.0, REGULAR, text_w, true).1;
        let row_h = (32.0 + label_extra + detail_h + 10.0).max(60.0);
        let row = Rect::new(MARGIN - 12.0, y, content_w + 24.0, row_h);
        let hover = h(Hit::Toggle(i)).min(1.0);
        p.fill(row, 10.0, 0xffffff, 0.035 * hover);
        if i > 0 {
            p.fill(Rect::new(MARGIN, y, content_w, 1.0), 0.0, 0xffffff, 0.06);
        }
        p.text(&toggle.label, MARGIN, y + 11.0, text_w, 15.0, MEDIUM, TEXT, 1.0, true);
        p.text(&toggle.detail, MARGIN, y + 32.0 + label_extra, text_w, 13.0, REGULAR, TEXT_MUTED, 1.0, true);
        // The switch: grey with a cross when off, orange with a tick when on.
        let on = view.switches.get(i).copied().unwrap_or(0.0);
        let s = Rect::new(MARGIN + content_w - 42.0, y + (row_h - 24.0) / 2.0, 42.0, 24.0);
        p.fill(s, 12.0, mix(SWITCH_OFF, ORANGE, on), 1.0);
        let knob_x = s.x + 12.0 + (s.w - 24.0) * ease_out(on);
        p.circle(knob_x, s.y + 12.0, 9.0, 0xffffff, 1.0);
        let mark = mix(SWITCH_OFF, ORANGE, on);
        if on > 0.5 {
            let (kx, ky) = (knob_x, s.y + 12.0);
            p.polyline(&[pt(kx - 4.0, ky), pt(kx - 1.0, ky + 3.0), pt(kx + 4.0, ky - 3.0)], 1.0, mark, 1.0, 1.8);
        } else {
            let (kx, ky) = (knob_x, s.y + 12.0);
            p.line(pt(kx - 3.0, ky - 3.0), pt(kx + 3.0, ky + 3.0), mark, 1.0, 1.8);
            p.line(pt(kx + 3.0, ky - 3.0), pt(kx - 3.0, ky + 3.0), mark, 1.0, 1.8);
        }
        targets.push((Hit::Toggle(i), row));
        y += row_h;
    }

    if page.progress {
        let percent = format!("{}%", (view.progress_shown * 100.0).round() as u32);
        let (pw, _) = p.res.measure(&percent, 14.0, SEMIBOLD, 100.0, false);
        p.text(&percent, MARGIN + content_w - pw, y, pw + 2.0, 14.0, SEMIBOLD, TEXT, 1.0, false);
        p.text(crate::tr("Progress"), MARGIN, y, content_w - pw - 16.0, 14.0, MEDIUM, TEXT_MUTED, 1.0, false);
        y += 28.0;
        let track = Rect::new(MARGIN, y, content_w, 10.0);
        p.fill(track, 5.0, LINE, 1.0);
        let done_w = (content_w * view.progress_shown).max(10.0);
        let bar = Rect::new(MARGIN, y, done_w, 10.0);
        if let Some(brush) = p.gradient(pt(bar.x, 0.0), pt(bar.x + content_w, 0.0), &[(0.0, ORANGE, 1.0), (1.0, ORANGE_LIGHT, 1.0)]) {
            // SAFETY: plain Direct2D call.
            unsafe { p.rt.FillRoundedRectangle(&bar.round(5.0), &brush) };
        }
        // A shine sweeping along the filled part.
        let sweep = (time * 0.9).fract();
        let sx = bar.x - 80.0 + (bar.w + 160.0) * sweep;
        if let Some(brush) = p.gradient(pt(sx - 60.0, 0.0), pt(sx + 60.0, 0.0), &[(0.0, 0xffffff, 0.0), (0.5, 0xffffff, 0.35), (1.0, 0xffffff, 0.0)]) {
            // SAFETY: plain Direct2D calls.
            unsafe {
                p.rt.PushAxisAlignedClip(&bar.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                p.rt.FillRoundedRectangle(&bar.round(5.0), &brush);
                p.rt.PopAxisAlignedClip();
            }
        }
        p.glow(pt(bar.x + bar.w, y + 5.0), 28.0, 12.0, ORANGE_LIGHT, 0.3);
    }

    // Footer with the buttons, the main one rightmost.
    p.alpha = 1.0;
    let footer = Rect::new(0.0, HEIGHT - FOOTER, WIDTH, FOOTER);
    p.fill(footer, 0.0, FOOTER_BG, 0.85);
    p.fill(Rect::new(0.0, footer.y, WIDTH, 1.0), 0.0, 0xffffff, 0.05);
    p.alpha = fade;
    let mut x = WIDTH - MARGIN + 8.0;
    let by = footer.y + (FOOTER - 40.0) / 2.0;
    let mut buttons: Vec<(Hit, Rect)> = Vec::new();
    for (i, (id, label)) in page.buttons.iter().enumerate() {
        let main = i == 0 && *id != CANCEL;
        let (tw, _) = p.res.measure(label, 14.5, SEMIBOLD, 400.0, false);
        let bw = (tw + 44.0).max(if main { 120.0 } else { 96.0 });
        x -= bw + if i == 0 { 8.0 } else { 10.0 };
        let r = Rect::new(x, by, bw, 40.0);
        let hit = Hit::Button(*id);
        let enabled = view.enabled(hit);
        let (hover, press) = (h(hit).min(1.0), (h(hit) - 1.0).max(0.0));
        let a = if enabled { 1.0 } else { 0.45 };
        if main {
            let (top, bottom) = if page.danger { (RED_TOP, RED_BOTTOM) } else { (ORANGE_TOP, ORANGE_BOTTOM) };
            let lift = hover * 0.12 - press * 0.15;
            let (top, bottom) = (lighten(top, lift), lighten(bottom, lift));
            p.glow(pt(r.x + r.w / 2.0, r.y + r.h / 2.0 + 6.0), r.w * 0.7, 30.0, if page.danger { RED_BOTTOM } else { ORANGE }, (0.18 + 0.22 * hover) * a);
            if let Some(brush) = p.gradient(pt(0.0, r.y), pt(0.0, r.y + r.h), &[(0.0, top, a), (1.0, bottom, a)]) {
                // SAFETY: plain Direct2D call.
                unsafe { p.rt.FillRoundedRectangle(&r.round(9.0), &brush) };
            }
            // A thin highlight along the top edge.
            p.fill(Rect::new(r.x + 8.0, r.y + 1.0, r.w - 16.0, 1.0), 0.0, 0xffffff, 0.25 * a);
            p.text(label, r.x + (r.w - tw) / 2.0, r.y + 10.5, tw + 2.0, 14.5, SEMIBOLD, 0xffffff, a, false);
        } else {
            p.fill(r, 9.0, mix(SECONDARY, SECONDARY_HOVER, hover - press * 0.5), a);
            p.outline(r.inflate(-0.5), 8.5, 0xffffff, 0.07 * a, 1.0);
            p.text(label, r.x + (r.w - tw) / 2.0, r.y + 10.5, tw + 2.0, 14.5, SEMIBOLD, 0xdbdee1, a, false);
        }
        buttons.push((hit, r));
    }
    // (Tab goes left to right, as they are seen.)
    buttons.reverse();
    targets.extend(buttons);
    targets.push((Hit::Minimize, minimize));
    targets.push((Hit::Close, close));

    // The keyboard's place.
    if view.keyboard {
        if let Some((hit, r)) = targets.iter().find(|(hit, _)| Some(*hit) == view.focus) {
            let radius = if matches!(hit, Hit::Toggle(_) | Hit::Folder) { 12.0 } else { 11.0 };
            p.outline(r.inflate(3.0), radius, ORANGE_LIGHT, 1.0, 2.0);
        }
    }
    view.targets = targets;
    moving
}

/// `rgb` made lighter (`amount` > 0) or darker (< 0).
fn lighten(rgb: u32, amount: f32) -> u32 {
    if amount >= 0.0 {
        mix(rgb, 0xffffff, amount)
    } else {
        mix(rgb, 0x000000, -amount)
    }
}

/// A folder path short enough for `width`: folders in the middle give way
/// to "…" first, so the drive and the last folders stay readable.
fn fit_path(res: &Resources, path: &str, width: f32) -> String {
    let fits = |s: &str| res.measure(s, 14.5, MEDIUM, 10_000.0, false).0 <= width;
    if fits(path) {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split('\\').collect();
    for skip in 1..parts.len().saturating_sub(1) {
        let mut shown = vec![parts[0], "…"];
        shown.extend(&parts[1 + skip..]);
        let candidate = shown.join("\\");
        if fits(&candidate) {
            return candidate;
        }
    }
    path.to_string()
}
