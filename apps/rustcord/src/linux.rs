//! What RustCord needs on Linux that Windows does by itself.
//!
//! The embedded web pages (Discord's login page, captchas, media players) are
//! WebKitGTK views. wry places them inside RustCord's window through X11, so
//! RustCord runs as an X11 window (XWayland on a Wayland desktop), and GTK has
//! to be started on the UI thread and given its events every frame.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static GTK_READY: AtomicBool = AtomicBool::new(false);

static FORCED_X11: AtomicBool = AtomicBool::new(false);

/// The variables `prefer_x11` changed, with the values they had before (`None`:
/// not set). The programs RustCord starts get these back: a browser opened
/// from a link would otherwise inherit GDK_BACKEND=x11 and no WAYLAND_DISPLAY,
/// and run under XWayland too.
static DESKTOP_ENV: OnceLock<Vec<(&'static str, Option<OsString>)>> = OnceLock::new();

/// First thing in `main`, before any other thread exists (changing the
/// environment isn't safe once one does): winit and GTK pick Wayland when they
/// can, and the child web views need X11.
pub fn prefer_x11() {
    let mut changed = Vec::new();
    // WebKitGTK's DMA-BUF renderer fails inside an X11 window on some setups
    // (NVIDIA under XWayland: GLXBadWindow as the login page opens, issue
    // #15); its older renderer draws the pages fine. A value the person set
    // themselves is kept.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        changed.push(("WEBKIT_DISABLE_DMABUF_RENDERER", None));
    }
    if let (Some(wayland), Some(_)) = (std::env::var_os("WAYLAND_DISPLAY"), std::env::var_os("DISPLAY")) {
        changed.push(("WAYLAND_DISPLAY", Some(wayland)));
        changed.push(("GDK_BACKEND", std::env::var_os("GDK_BACKEND")));
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("GDK_BACKEND", "x11");
        FORCED_X11.store(true, Ordering::Relaxed);
    }
    let _ = DESKTOP_ENV.set(changed);
}

/// A command for another program, or for a fresh RustCord, with the
/// environment RustCord was started with instead of the X11 one `prefer_x11`
/// made for its own window. (A fresh RustCord started with that one would find
/// nothing to record, and its links would open under XWayland again.)
pub fn desktop_command(program: impl AsRef<OsStr>) -> std::process::Command {
    with_env(std::process::Command::new(program), DESKTOP_ENV.get().map(Vec::as_slice).unwrap_or_default())
}

fn with_env(mut cmd: std::process::Command, env: &[(&str, Option<OsString>)]) -> std::process::Command {
    for (name, value) in env {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        };
    }
    cmd
}

/// Before the window exists, on the UI thread: start GTK. Without it (no
/// display, libraries missing) everything but the embedded pages still works.
pub fn init() {
    if FORCED_X11.load(Ordering::Relaxed) {
        log::info!("linux: running as an X11 window (XWayland), for the embedded web pages");
    }
    match gtk::init() {
        Ok(()) => GTK_READY.store(true, Ordering::Relaxed),
        Err(e) => log::warn!("linux: GTK didn't start ({e}); Discord's login page and web players are unavailable"),
    }
}

/// As the window opens: X errors on any connection but the window's own are
/// left to GTK (the embedded web pages talk to X through a connection of
/// their own). Xlib has a single error handler for the whole process, winit's,
/// and winit keeps the last error it sees for its own next check; a stray
/// error from WebKitGTK as the login page opened (GLXBadWindow under
/// XWayland) made winit panic with "Failed to focus input context".
pub fn keep_x_errors_apart(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    let Ok(handle) = cc.display_handle() else { return };
    let RawDisplayHandle::Xlib(xlib) = handle.as_raw() else { return };
    let Some(display) = xlib.display else { return };
    // (As a number: the hook must be Send, and only compares it.)
    let window_display = display.as_ptr() as usize;
    static LOGGED: AtomicBool = AtomicBool::new(false);
    winit::platform::x11::register_xlib_error_hook(Box::new(move |display, _event| {
        let others = display as usize != window_display;
        if others && !LOGGED.swap(true, Ordering::Relaxed) {
            log::info!("linux: an X error on the web pages' connection was left to GTK");
        }
        others
    }));
}

/// `Err` with a message for the person when web pages can't be shown.
pub fn web_pages_available() -> Result<(), String> {
    if GTK_READY.load(Ordering::Relaxed) {
        Ok(())
    } else {
        Err(crate::i18n::tr("Web pages need GTK and WebKitGTK (webkit2gtk 4.1), which couldn't be started.").into())
    }
}

/// Each frame: hand GTK its pending events. While a web page is open the
/// window keeps drawing (about 60 times a second) so the page stays live.
pub fn pump(ctx: &eframe::egui::Context, web_page_open: bool) {
    if !GTK_READY.load(Ordering::Relaxed) {
        return;
    }
    while gtk::events_pending() {
        gtk::main_iteration_do(false);
    }
    if web_page_open {
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

/// Open a folder in the file manager.
pub fn open_folder(dir: &std::path::Path) {
    let _ = desktop_command("xdg-open").arg(dir).spawn();
}

/// Open a web link in the person's browser. `false` when xdg-open couldn't be
/// started, so the caller can fall back to egui's opener.
pub fn open_url(url: &str) -> bool {
    match desktop_command("xdg-open").arg(url).spawn() {
        Ok(_) => true,
        Err(e) => {
            log::warn!("linux: xdg-open couldn't be started ({e})");
            false
        }
    }
}

/// Another launch asked this RustCord to quit (see `replace_running`).
static QUIT_ASKED: AtomicBool = AtomicBool::new(false);

/// The UI to wake when one does: the window may be hidden in the tray.
static UI: OnceLock<eframe::egui::Context> = OnceLock::new();

/// What a launch sends the RustCord already running.
const QUIT: &[u8] = b"quit\n";

/// A second launch replaces the RustCord already running, as on Windows
/// (`diagnostics::close_other_instances`), so only one ever runs: launching
/// RustCord from the app menu while it was in the tray opened a second one
/// (issue #206). The launch asks the one running to quit as the tray's Quit
/// does, with its settings saved, waits for it to go, and from then on
/// answers such requests itself.
pub fn replace_running() {
    // SAFETY: getuid has no preconditions and can't fail.
    let uid = unsafe { libc::getuid() };
    // An abstract socket: it exists only while its process runs, so nothing
    // is left behind after a crash.
    let Ok(name) = SocketAddr::from_abstract_name(format!("rustcord-{uid}")) else { return };
    let asked = ask_to_quit(&name);
    if asked {
        log::info!("asked the RustCord already running to close");
    }
    let mut listener = take(&name, if asked { Duration::from_secs(3) } else { Duration::ZERO });
    // Any left: versions before 0.4.45 don't listen, or one didn't close in
    // time. Closed the way a plain `kill` does.
    let older = other_rustcords(uid);
    for &pid in &older {
        log::info!("closing the older RustCord (process {pid})");
        // SAFETY: a plain system call with a process id and a signal number.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    if listener.is_err() && !older.is_empty() {
        listener = take(&name, Duration::from_millis(1500));
    }
    let listener = match listener {
        Ok(listener) => listener,
        Err(e) => {
            log::warn!("linux: another launch won't be able to close this RustCord ({e})");
            return;
        }
    };
    let spawned = std::thread::Builder::new().name("rustcord-instance".into()).spawn(move || loop {
        wait_for_quit_request(&listener, uid);
        log::info!("RustCord was launched again: closing this one");
        QUIT_ASKED.store(true, Ordering::Relaxed);
        if let Some(ui) = UI.get() {
            ui.request_repaint();
        }
    });
    if let Err(e) = spawned {
        log::warn!("linux: another launch won't be able to close this RustCord ({e})");
    }
}

/// As the window opens: the UI to wake when another launch asks this
/// RustCord to quit.
pub fn wake_on_quit_request(ui: &eframe::egui::Context) {
    let _ = UI.set(ui.clone());
}

/// Each frame: whether another launch asked this RustCord to quit (`true`
/// once per request).
pub fn quit_asked() -> bool {
    QUIT_ASKED.swap(false, Ordering::Relaxed)
}

/// Ask the RustCord listening on `name` to quit. `false` when none is.
fn ask_to_quit(name: &SocketAddr) -> bool {
    UnixStream::connect_addr(name).and_then(|mut running| running.write_all(QUIT)).is_ok()
}

/// Listen on `name` once it's free, waiting up to `wait` for the RustCord
/// holding it to exit.
fn take(name: &SocketAddr, wait: Duration) -> std::io::Result<UnixListener> {
    let deadline = Instant::now() + wait;
    loop {
        match UnixListener::bind_addr(name) {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            taken => return taken,
        }
    }
}

/// Blocks until a program of this user's sends `QUIT`. Other users'
/// programs can reach an abstract socket too, and are ignored.
fn wait_for_quit_request(listener: &UnixListener, uid: u32) {
    loop {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) => {
                log::warn!("linux: the launch socket failed ({e})");
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };
        if peer_uid(&stream) != Some(uid) {
            continue;
        }
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let mut word = [0; QUIT.len()];
        if stream.read_exact(&mut word).is_ok() && word[..] == *QUIT {
            return;
        }
    }
}

/// The user id of the process at the other end.
fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the kernel writes at most `len` bytes into `cred`, which is
    // that size.
    let got = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, std::ptr::addr_of_mut!(cred).cast(), &mut len)
    };
    (got == 0).then_some(cred.uid)
}

/// Other RustCords of this user's that are running, by process id. (A
/// program's process name is its file name, "rustcord".)
fn other_rustcords(uid: u32) -> Vec<i32> {
    let me = std::process::id();
    let Ok(processes) = std::fs::read_dir("/proc") else { return Vec::new() };
    processes
        .flatten()
        .filter_map(|p| p.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&pid| pid != me)
        .filter(|pid| std::fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == uid))
        .filter(|pid| std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|name| name.trim_end() == "rustcord"))
        .filter_map(|pid| i32::try_from(pid).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_asks_the_running_one_to_quit_and_takes_over() {
        let name = SocketAddr::from_abstract_name(format!("rustcord-test-{}", std::process::id())).unwrap();
        // SAFETY: as in `replace_running`.
        let uid = unsafe { libc::getuid() };
        // Nothing running yet.
        assert!(!ask_to_quit(&name));
        let running = take(&name, Duration::ZERO).unwrap();
        // The name is held while it runs.
        assert!(take(&name, Duration::from_millis(100)).is_err());
        let answered = std::thread::spawn(move || {
            wait_for_quit_request(&running, uid);
            // Exiting lets go of the name.
            drop(running);
        });
        // Anything but the request is ignored.
        let mut other = UnixStream::connect_addr(&name).unwrap();
        other.write_all(b"hello").unwrap();
        drop(other);
        assert!(ask_to_quit(&name));
        answered.join().unwrap();
        // The new launch then takes the name.
        assert!(take(&name, Duration::from_secs(3)).is_ok());
    }

    #[test]
    fn programs_rustcord_starts_get_the_desktop_environment_back() {
        // What `prefer_x11` records on a Wayland desktop where the person had
        // set GDK_BACKEND themselves but not WEBKIT_DISABLE_DMABUF_RENDERER.
        let env = [
            ("WEBKIT_DISABLE_DMABUF_RENDERER", None),
            ("WAYLAND_DISPLAY", Some(OsString::from("wayland-1"))),
            ("GDK_BACKEND", Some(OsString::from("wayland,x11"))),
        ];
        let cmd = with_env(std::process::Command::new("xdg-open"), &env);
        let got: Vec<_> = cmd.get_envs().collect();
        assert!(got.contains(&(OsStr::new("WAYLAND_DISPLAY"), Some(OsStr::new("wayland-1")))));
        assert!(got.contains(&(OsStr::new("GDK_BACKEND"), Some(OsStr::new("wayland,x11")))));
        // Set by RustCord, so taken away again.
        assert!(got.contains(&(OsStr::new("WEBKIT_DISABLE_DMABUF_RENDERER"), None)));

        // Unset before: removed rather than left as x11.
        let cmd = with_env(std::process::Command::new("xdg-open"), &[("GDK_BACKEND", None)]);
        let got: Vec<_> = cmd.get_envs().collect();
        assert_eq!(got.len(), 1);
        assert!(got.contains(&(OsStr::new("GDK_BACKEND"), None)));
    }

    #[test]
    fn this_process_is_never_an_older_rustcord() {
        // SAFETY: as in `replace_running`.
        let uid = unsafe { libc::getuid() };
        let me = i32::try_from(std::process::id()).unwrap();
        assert!(!other_rustcords(uid).contains(&me));
    }
}
