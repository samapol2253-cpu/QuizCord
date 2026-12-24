//! Windows' own title bar for PCs whose graphics driver can't draw RustCord's.
//!
//! RustCord's window has no Windows frame: winit keeps the frame's styles
//! (for snapping and the minimize animation) and gives the frame's room to
//! the client area in `WM_NCCALCSIZE`. Some OpenGL drivers ignore that and
//! put the picture where a framed window's client area would start: below a
//! title bar that isn't there (8 px right and 31 px down at 100 %, 23 px
//! down when maximized), while clicks land where Windows says the window is.
//! That is the black bar at the top and the clicks landing below the pointer
//! of issues #23, #93 and #94 (Intel HD Graphics 2500 on #23). Firefox
//! (bug 1323049) and ImHex (#1625, Intel HD 3000 to UHD 620) met the same
//! driver bug; a framed window is the way out.
//!
//! So, once per graphics driver, RustCord paints a small marker in its top-left
//! corner for a few frames and reads that corner back from the desktop.
//! A marker at the framed offset switches the window to
//! Windows' title bar (`LocalPrefs::windows_title_bar`); Settings → System
//! can switch it either way.

use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, Id, LayerId, Order, Rect};

/// The marker, in screen pixels: a magenta block with a green one on its
/// right, colours RustCord's own UI never puts side by side.
const BLOCK: [usize; 2] = [8, 6];
// Stay clear of rounded corners. The screen capture starts at the same inset.
const INSET: i32 = 12;
const MAGENTA: Color32 = Color32::from_rgb(255, 0, 255);
const GREEN: Color32 = Color32::from_rgb(0, 255, 0);
/// How long the marker is shown before the corner is read back.
const SHOW_FOR: Duration = Duration::from_millis(60);
const SHOW_FRAMES: u32 = 3;
/// The first try waits for the window to settle; a try that finds no marker
/// (the window minimized, an odd capture) is repeated a few times.
const FIRST_TRY: Duration = Duration::from_millis(1500);
const RETRY: Duration = Duration::from_secs(3);
const TRIES: u8 = 3;

/// What a check saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The picture is where the window is.
    InPlace,
    /// The picture is this many pixels right and down of the window's
    /// client area.
    OutOfPlace(i32, i32),
    /// No marker was found (the capture didn't work, or something covered
    /// the corner); nothing is known.
    Unknown,
}

/// One check, run a frame at a time from `RustCord::update`.
pub struct Check {
    next_try: Instant,
    tries: u8,
    /// The marker is on screen: since when, for how many frames, and the
    /// read-back once it has been asked for.
    showing: Option<(Instant, u32, Option<ReadBack>)>,
}

/// The worker thread's answer: where it found the marker, if it did.
type ReadBack = std::sync::mpsc::Receiver<Option<(i32, i32)>>;

impl Check {
    pub fn new(after: Duration) -> Self {
        Self { next_try: Instant::now() + after, tries: 0, showing: None }
    }

    pub fn soon() -> Self {
        Self::new(FIRST_TRY)
    }

    /// Paint the marker while needed and look at the read-back. `ready`: the
    /// window is on screen (not minimized or in the tray). Returns the
    /// outcome once there is one; `Unknown` only after the last try.
    pub fn step(&mut self, ctx: &egui::Context, hwnd: isize, ready: bool) -> Option<Outcome> {
        let now = Instant::now();
        let Some((since, frames, reply)) = &mut self.showing else {
            // Not ready: no frames asked for (the window may sit in the tray
            // for hours); the next one that comes looks again.
            if now < self.next_try && ready {
                ctx.request_repaint_after(self.next_try - now);
            }
            if now < self.next_try || !ready {
                return None;
            }
            self.showing = Some((now, 0, None));
            return self.step(ctx, hwnd, ready);
        };
        paint_marker(ctx);
        *frames += 1;
        if reply.is_none() && *frames >= SHOW_FRAMES && since.elapsed() >= SHOW_FOR {
            let (tx, rx) = std::sync::mpsc::channel();
            // Unsent (no thread), the reply comes back as no marker found.
            let _ = std::thread::Builder::new().name("window check".into()).spawn(move || {
                let _ = tx.send(read_back(hwnd));
            });
            *reply = Some(rx);
        }
        let found = match reply.as_ref().map(|r| r.try_recv()) {
            Some(Ok(found)) => found,
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => None,
            _ => {
                ctx.request_repaint();
                return None;
            }
        };
        self.showing = None;
        self.tries += 1;
        log::debug!("window: check {} found the marker at {found:?}", self.tries);
        let outcome = match found {
            Some((x, y)) if x.abs() <= 1 && y.abs() <= 1 => Outcome::InPlace,
            Some((x, y)) => Outcome::OutOfPlace(x, y),
            None if self.tries >= TRIES => Outcome::Unknown,
            None => {
                self.next_try = now + RETRY;
                ctx.request_repaint_after(RETRY);
                return None;
            }
        };
        // The marker leaves the screen.
        ctx.request_repaint();
        Some(outcome)
    }
}

fn paint_marker(ctx: &egui::Context) {
    let px = 1.0 / ctx.pixels_per_point();
    let block = vec2(BLOCK[0] as f32 * px, BLOCK[1] as f32 * px);
    let painter = ctx.layer_painter(LayerId::new(Order::Debug, Id::new("window_frame_check")));
    let start = pos2(INSET as f32 * px, INSET as f32 * px);
    painter.rect_filled(Rect::from_min_size(start, block), 0.0, MAGENTA);
    painter.rect_filled(Rect::from_min_size(start + vec2(block.x, 0.0), block), 0.0, GREEN);
}

/// Where the marker's top-left corner is in a top-down BGRA picture
/// `width` px wide: (0, 0) unless the picture is out of place. None unless
/// both blocks are found, whole, side by side.
fn find_marker(bgra: &[u8], width: usize) -> Option<(i32, i32)> {
    let magenta = |p: &[u8]| p[2] >= 200 && p[1] <= 80 && p[0] >= 200;
    let green = |p: &[u8]| p[2] <= 80 && p[1] >= 200 && p[0] <= 80;
    let block = |is: &dyn Fn(&[u8]) -> bool| -> Option<[usize; 4]> {
        let (mut x0, mut y0, mut x1, mut y1, mut n) = (usize::MAX, usize::MAX, 0, 0, 0);
        for (i, p) in bgra.as_chunks::<4>().0.iter().enumerate() {
            if is(p) {
                let (x, y) = (i % width, i / width);
                (x0, y0, x1, y1, n) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y), n + 1);
            }
        }
        let (w, h) = (x1.checked_sub(x0)? + 1, y1.checked_sub(y0)? + 1);
        // Whole (its edges may blend into what's around), and alone.
        let size_ok = |got: usize, want: usize| got + 2 >= want && got <= want;
        (size_ok(w, BLOCK[0]) && size_ok(h, BLOCK[1]) && n * 10 >= w * h * 9).then_some([x0, y0, w, h])
    };
    let [mx, my, mw, mh] = block(&magenta)?;
    let [gx, gy, ..] = block(&green)?;
    if gx < mx + mw || gx > mx + mw + 2 || gy.abs_diff(my) > 1 {
        return None;
    }
    // From the block's middle, which a blended edge doesn't move.
    let corner = |at: usize, len: usize, want: usize| ((2 * at + len) as i32 - want as i32) / 2;
    Some((corner(mx, mw, BLOCK[0]), corner(my, mh, BLOCK[1])))
}

/// A desktop capture can include other windows. Only accept the expected
/// positions, allowing for a blended edge at either one.
#[cfg(any(windows, test))]
fn screen_offset(picture: &[u8], width: usize, (dx, dy): (i32, i32)) -> Option<(i32, i32)> {
    let (x, y) = find_marker(picture, width)?;
    if (x.abs() <= 1 && y.abs() <= 1) || ((x - dx).abs() <= 1 && (y - dy).abs() <= 1) {
        Some((x, y))
    } else {
        None
    }
}

/// PrintWindow asks for a rendering of the window. For #440 the position
/// that matters is where the driver actually presented it on the desktop.
#[cfg(windows)]
fn read_back(hwnd: isize) -> Option<(i32, i32)> {
    let geometry = win::geometry(hwnd)?;
    let (dx, dy) = geometry.driver_offset();
    // Room for the marker where it should be and where those drivers put it.
    let width = dx.max(0) + 3 * BLOCK[0] as i32;
    let height = dy.max(0) + 2 * BLOCK[1] as i32;
    if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let (left, top) = geometry.origin;
    let picture = win::capture(left + INSET, top + INSET, width, height)?;
    // Moving or maximizing during capture can mimic a driver offset.
    if win::geometry(hwnd)? != geometry {
        return None;
    }
    let (mut x, mut y) = screen_offset(&picture, width, (dx, dy))?;
    // Developer hook: act as one of those drivers would.
    if crate::diagnostics::dev_var_os("RUSTCORD_DEV_FRAME_SHIFT").is_some() {
        (x, y) = (x + dx, y + dy);
    }
    Some((x, y))
}

#[cfg(not(windows))]
fn read_back(_: isize) -> Option<(i32, i32)> {
    None
}

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongW, GetWindowRect, GWL_EXSTYLE, GWL_STYLE};

    #[derive(PartialEq, Eq)]
    pub struct Geometry {
        /// Client origin in desktop pixels, possibly on a secondary monitor.
        pub origin: (i32, i32),
        /// Where the client area starts in the window.
        pub client: (i32, i32),
        /// Where a framed window with the same styles would have it.
        pub framed: (i32, i32),
    }

    impl Geometry {
        /// How far right and down of the client area a driver that ignores
        /// `WM_NCCALCSIZE` puts the picture: (0, 0) for a framed window.
        pub fn driver_offset(&self) -> (i32, i32) {
            (self.framed.0 - self.client.0, self.framed.1 - self.client.1)
        }
    }

    pub fn geometry(hwnd: isize) -> Option<Geometry> {
        unsafe {
            let h = hwnd as HWND;
            let mut window = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let mut origin = POINT { x: 0, y: 0 };
            if GetWindowRect(h, &mut window) == 0 || ClientToScreen(h, &mut origin) == 0 {
                return None;
            }
            let mut frame = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            let (style, ex_style) = (GetWindowLongW(h, GWL_STYLE) as u32, GetWindowLongW(h, GWL_EXSTYLE) as u32);
            if AdjustWindowRectExForDpi(&mut frame, style, 0, ex_style, GetDpiForWindow(h)) == 0 {
                return None;
            }
            Some(Geometry {
                origin: (origin.x, origin.y),
                client: (origin.x - window.left, origin.y - window.top),
                framed: (-frame.left, -frame.top),
            })
        }
    }

    /// Just the visible marker search area, top-down BGRA.
    pub fn capture(left: i32, top: i32, width: usize, height: usize) -> Option<Vec<u8>> {
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            if dc.is_null() {
                ReleaseDC(std::ptr::null_mut(), screen);
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut picture = None;
            if !bitmap.is_null() && !bits.is_null() {
                let old = SelectObject(dc, bitmap);
                let copied = !old.is_null() && BitBlt(dc, 0, 0, width as i32, height as i32, screen, left, top, SRCCOPY | CAPTUREBLT) != 0;
                if copied && GdiFlush() != 0 {
                    picture = Some(std::slice::from_raw_parts(bits as *const u8, width * height * 4).to_vec());
                }
                SelectObject(dc, old);
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
            picture
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{find_marker, screen_offset, BLOCK};

    const W: usize = 64;
    const H: usize = 64;

    /// A dark title bar with the marker's top-left corner at (x, y).
    fn picture(x: usize, y: usize) -> Vec<u8> {
        let mut p: Vec<u8> = [34, 31, 30, 255].repeat(W * H);
        for (dx, bgr) in [(0, [255, 0, 255]), (BLOCK[0], [0, 255, 0])] {
            for yy in y..y + BLOCK[1] {
                for xx in x + dx..x + dx + BLOCK[0] {
                    p[(yy * W + xx) * 4..][..3].copy_from_slice(&bgr);
                }
            }
        }
        p
    }

    #[test]
    fn desktop_marker_must_match_client_or_frame() {
        for offset in [(8, 31), (0, 23), (12, 47)] {
            assert_eq!(screen_offset(&picture(0, 0), W, offset), Some((0, 0)));
            let shifted = picture(offset.0 as usize, offset.1 as usize);
            assert_eq!(screen_offset(&shifted, W, offset), Some(offset));
        }
        assert_eq!(screen_offset(&picture(8, 31), W, (0, 0)), None);
        assert_eq!(screen_offset(&picture(5, 15), W, (8, 31)), None);
        assert_eq!(screen_offset(&[0; W * H * 4], W, (8, 31)), None);
    }

    #[test]
    fn in_place() {
        assert_eq!(find_marker(&picture(0, 0), W), Some((0, 0)));
    }

    #[test]
    fn where_those_drivers_put_it() {
        // Restored at 100 %: 8 px right, 31 down.
        assert_eq!(find_marker(&picture(8, 31), W), Some((8, 31)));
    }

    #[test]
    fn blended_edges_dont_move_it() {
        let mut p = picture(8, 31);
        // The block's outer columns and rows half covered.
        for y in 31..31 + BLOCK[1] {
            p[(y * W + 8) * 4..][..3].copy_from_slice(&[150, 30, 150]);
        }
        for x in 8..8 + BLOCK[0] {
            p[(31 * W + x) * 4..][..3].copy_from_slice(&[150, 30, 150]);
        }
        assert_eq!(find_marker(&p, W), Some((8, 31)));
    }

    #[test]
    fn nothing_without_the_whole_marker() {
        // No marker at all (a black capture).
        assert_eq!(find_marker(&[0u8, 0, 0, 255].repeat(W * H), W), None);
        // Magenta elsewhere too: not sure which is the marker.
        let mut p = picture(0, 0);
        p[(50 * W + 50) * 4..][..3].copy_from_slice(&[255, 0, 255]);
        assert_eq!(find_marker(&p, W), None);
        // The green block missing.
        let mut p = picture(0, 0);
        for px in p.as_chunks_mut::<4>().0 {
            if px[..3] == [0, 255, 0] {
                px[..3].copy_from_slice(&[34, 31, 30]);
            }
        }
        assert_eq!(find_marker(&p, W), None);
    }
}
