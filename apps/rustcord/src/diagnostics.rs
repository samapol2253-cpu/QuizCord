//! Local diagnostics: a log file, panic reports and (on Windows) native crash
//! reports. Nothing leaves the machine. Never log tokens or message content.

use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static STARTED: OnceLock<std::time::Instant> = OnceLock::new();

/// Milliseconds since RustCord started (for the start-up timings in the log).
pub fn ms_since_start() -> u128 {
    STARTED.get().map_or(0, |t| t.elapsed().as_millis())
}

pub fn log_path() -> Option<&'static PathBuf> {
    LOG_PATH.get()
}

/// Writes every log line to stderr and to the log file.
struct Tee {
    file: Option<Mutex<File>>,
}

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Some(f) = &self.file {
            if let Ok(mut f) = f.lock() {
                let _ = f.write_all(buf);
            }
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        if let Some(f) = &self.file {
            if let Ok(mut f) = f.lock() {
                let _ = f.flush();
            }
        }
        Ok(())
    }
}

/// Developer hooks (`RUSTCORD_DEV_VIEW`, `RUSTCORD_DEV_INPUT`, `RUSTCORD_DUMP_API`…)
/// work in debug builds, or a release built with `--features dev-hooks`. In a
/// normal release build they are ignored: some of them can act as you (replay
/// clicks and typing from a file) or write account data to disk.
const DEV_HOOKS: bool = cfg!(any(debug_assertions, feature = "dev-hooks"));

/// A developer hook's environment variable (see [`DEV_HOOKS`]).
pub fn dev_var(name: &str) -> Result<String, std::env::VarError> {
    if DEV_HOOKS {
        std::env::var(name)
    } else {
        Err(std::env::VarError::NotPresent)
    }
}

/// [`dev_var`], as an OS string (for "is it set at all").
pub fn dev_var_os(name: &str) -> Option<std::ffi::OsString> {
    if DEV_HOOKS {
        std::env::var_os(name)
    } else {
        None
    }
}

/// Debug logging on or off (off: info and above, the default). `RUST_LOG`, when set,
/// decides instead.
pub fn set_debug(on: bool) {
    if std::env::var_os("RUST_LOG").is_none() {
        log::set_max_level(if on { log::LevelFilter::Debug } else { log::LevelFilter::Info });
    }
}

/// Set up logging (stderr + `<config>/rustcord.log`, fresh each run), the panic
/// hook and the Windows crash handler.
pub fn init() {
    STARTED.get_or_init(std::time::Instant::now);
    let dir = crate::paths::config_dir();
    // A side-by-side test window (`RUSTCORD_KEEP_OTHERS`) logs to `rustcord-test.log` in its
    // own config folder (see `paths`). If the usual file cannot be replaced (left behind by
    // another account or a sandbox), a second name is used.
    let names: &[&str] =
        if std::env::var_os("RUSTCORD_KEEP_OTHERS").is_some() { &["rustcord-test.log"] } else { &["rustcord.log", "rustcord-2.log"] };
    let file = dir.and_then(|d| {
        let _ = std::fs::create_dir_all(&d);
        names.iter().find_map(|name| {
            let path = d.join(name);
            // The last run's log is kept once (`rustcord-previous.log`): a call that
            // misbehaved yesterday can still be read after a restart.
            if *name == "rustcord.log" && std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
                let _ = std::fs::rename(&path, d.join("rustcord-previous.log"));
            }
            let f = File::create(&path).ok()?;
            let _ = LOG_PATH.set(path);
            Some(f)
        })
    });
    // (RustCord's own crates are let through at debug, for Settings → Voice & Video →
    // Debug logging; `set_debug` holds everything at info until that is switched on.)
    let mut builder = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info,rustcord=debug,discord=debug,voice=debug,rencord=debug,wgpu=warn,naga=warn"));
    // The network libraries never log below info, whatever RUST_LOG says: at
    // trace they write whole frames and requests, and the gateway's IDENTIFY
    // and RESUME carry the login token.
    for module in ["tungstenite", "tokio_tungstenite", "hyper", "hyper_util", "reqwest", "h2", "rustls", "wreq", "http2"] {
        builder.filter_module(module, log::LevelFilter::Info);
    }
    // D-Bus on Linux (the keyring, accessibility) logs every socket read at info,
    // raw bytes included, and the keyring's traffic carries the login: warnings only.
    for module in ["zbus", "zvariant", "tracing"] {
        builder.filter_module(module, log::LevelFilter::Warn);
    }
    builder
        .target(env_logger::Target::Pipe(Box::new(Tee { file: file.map(Mutex::new) })))
        .format_timestamp_millis()
        .init();
    log::info!("RustCord {} starting (pid {})", env!("CARGO_PKG_VERSION"), std::process::id());
    if std::env::var_os("RUSTCORD_KEEP_OTHERS").is_some() {
        let folder = crate::paths::config_dir().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()));
        log::info!("test window: settings kept apart from the RustCord in use, in {}", folder.as_deref().unwrap_or("no folder"));
    }

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        log::error!("PANIC on thread '{thread}': {info}\n{}", std::backtrace::Backtrace::force_capture());
        #[cfg(windows)]
        if !cfg!(debug_assertions) && thread == "main" {
            show_startup_error(&info.to_string());
        }
        default_hook(info);
    }));

    #[cfg(windows)]
    windows_crash::install();
}

/// Show a Windows error dialog when RustCord fails to start or panics on the
/// main thread in a release build (where `windows_subsystem = "windows"` hides stderr).
#[cfg(windows)]
pub fn show_startup_error(detail: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND};
    static SHOWN: AtomicBool = AtomicBool::new(false);
    if SHOWN.swap(true, Ordering::AcqRel) {
        return;
    }
    let log = log_path()
        .map(|p| format!("\n\nLog: {}", p.display()))
        .unwrap_or_default();
    let msg = format!(
        "QuizCord couldn't start.\n\n{detail}\n\nIf this mentions graphics or OpenGL, try updating your graphics driver.{log}"
    );
    let to_wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let text = to_wide(&msg);
    let title = to_wide("QuizCord");
    // SAFETY: NUL-terminated UTF-16 strings and null owner HWND.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
}

#[cfg(windows)]
mod windows_crash {
    use std::io::Write;
    use windows_sys::Win32::Foundation::HMODULE;
    /// Let Windows carry on with its normal crash handling after RustCord has logged.
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    use windows_sys::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };

    pub fn install() {
        unsafe {
            SetUnhandledExceptionFilter(Some(filter));
        }
    }

    /// Best effort: record the exception code and which DLL it happened in.
    unsafe extern "system" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
        let (code, address) = if info.is_null() || (*info).ExceptionRecord.is_null() {
            (0u32, std::ptr::null_mut())
        } else {
            let rec = &*(*info).ExceptionRecord;
            (rec.ExceptionCode as u32, rec.ExceptionAddress)
        };
        let mut module: HMODULE = std::ptr::null_mut();
        let mut name = [0u16; 260];
        let mut module_name = String::from("unknown");
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            address as *const u16,
            &mut module,
        ) != 0
        {
            let len = GetModuleFileNameW(module, name.as_mut_ptr(), name.len() as u32) as usize;
            module_name = String::from_utf16_lossy(&name[..len]);
        }
        let line = format!(
            "NATIVE CRASH: exception 0x{code:08X} at {address:?} in {module_name} (module base {module:?})\n"
        );
        if let Some(path) = super::log_path() {
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
                let _ = f.write_all(line.as_bytes());
            }
        }
        let _ = std::io::stderr().write_all(line.as_bytes());
        EXCEPTION_CONTINUE_SEARCH
    }
}

/// Close other running RustCord windows (asked politely first, then forced).
/// Skipped when `RUSTCORD_KEEP_OTHERS` is set (used for side-by-side testing).
pub fn close_other_instances() {
    if std::env::var_os("RUSTCORD_KEEP_OTHERS").is_some() {
        return;
    }
    #[cfg(target_os = "linux")]
    crate::linux::replace_running();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Through their tray icon first: the one polite close that makes a
        // RustCord quit rather than go to the tray (see `tray::ask_others_to_quit`).
        let quitting = crate::tray::ask_others_to_quit();
        if quitting > 0 {
            log::info!("asked {quitting} older RustCord window(s) to close");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while crate::tray::others_running() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let me = std::process::id().to_string();
        let run = |force: bool| {
            // Exactly this program: not its setup, uninstaller or anything
            // else whose name starts the same.
            let mut args = vec!["/FI", "IMAGENAME eq rustcord.exe"];
            let pid_filter = format!("PID ne {me}");
            args.push("/FI");
            args.push(&pid_filter);
            if force {
                args.push("/F");
            }
            // taskkill exits 0 even when nothing matched ("INFO: No tasks
            // running…"), so only a SUCCESS line means a window was asked to
            // close; otherwise there's nothing to wait for.
            // Windows' own taskkill, by its full path (not whatever PATH finds).
            let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            std::process::Command::new(std::path::Path::new(&system).join(r"System32\taskkill.exe"))
                .args(&args)
                .creation_flags(CREATE_NO_WINDOW)
                .stderr(std::process::Stdio::null())
                .output()
                .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SUCCESS"))
                .unwrap_or(false)
        };
        // Then taskkill for any left (versions before 0.4.41): a polite close
        // (WM_CLOSE) so settings get saved, then forced.
        if run(false) {
            log::info!("asked older RustCord windows to close");
            std::thread::sleep(std::time::Duration::from_millis(1500));
            run(true);
        }
    }
}

/// The allocator's own view of memory, for the perf log: what is committed
/// now and at its peak.
pub fn heap_summary() -> String {
    let (mut rss, mut peak_rss, mut commit, mut peak_commit) = (0usize, 0usize, 0usize, 0usize);
    let (mut a, mut b, mut c, mut d) = (0usize, 0usize, 0usize, 0usize);
    unsafe { libmimalloc_sys::mi_process_info(&mut a, &mut b, &mut c, &mut rss, &mut peak_rss, &mut commit, &mut peak_commit, &mut d) };
    let mb = |v: usize| v as f64 / (1024.0 * 1024.0);
    format!("process: rss {:.0} MB (peak {:.0}), commit {:.0} MB (peak {:.0})", mb(rss), mb(peak_rss), mb(commit), mb(peak_commit))
}

/// Hand memory the allocator is holding but not using back to the system.
/// Cheap when there is nothing to return; called while the app is idle.
pub fn release_unused_memory() {
    unsafe { libmimalloc_sys::mi_collect(true) };
    // On Linux the C libraries (GTK, the graphics driver, fontconfig) allocate
    // with glibc's malloc, which keeps what they free for reuse rather than
    // returning it; this hands those pages back too.
    // SAFETY: malloc_trim only releases free memory; any thread may call it.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::malloc_trim(0);
    }
}

/// How much of RustCord is in RAM right now (its working set), in MB.
pub fn working_set_mb() -> u64 {
    #[cfg(windows)]
    {
        let mut c = win_mem::Counters { cb: std::mem::size_of::<win_mem::Counters>() as u32, ..Default::default() };
        // SAFETY: `c` is a correctly sized PROCESS_MEMORY_COUNTERS for this call.
        if unsafe { win_mem::K32GetProcessMemoryInfo(win_mem::GetCurrentProcess(), &mut c, c.cb) } != 0 {
            return (c.working_set / (1024 * 1024)) as u64;
        }
    }
    #[cfg(target_os = "linux")]
    if let Some(p) = linux_proc::read(std::process::id()) {
        return p.working_set / (1024 * 1024);
    }
    #[cfg(target_os = "macos")]
    if let Some(p) = mac_proc::read_self() {
        return p.working_set / (1024 * 1024);
    }
    0
}

/// Hand back the free memory in Windows' own heap, the one system libraries
/// allocate from (Media Foundation's video decoder: 5-10 MB a clip, which the
/// heap otherwise keeps in RAM after the decoder is gone). A fraction of a
/// millisecond; called after a video decode.
pub fn compact_system_heap() {
    #[cfg(windows)]
    // SAFETY: the process heap is valid for the life of the process, and
    // HeapCompact only coalesces and decommits free blocks.
    unsafe {
        win_mem::HeapCompact(win_mem::GetProcessHeap(), 0);
    }
}

/// Let Windows take back the RAM pages RustCord isn't using. What is in
/// use comes straight back as it is touched (the pages stay cached), so
/// only what nothing touches stays out: font files, spell-check
/// dictionaries and program code that other software read in (a virus
/// scanner's sweep of the process pages all of it in at start-up, about
/// 150 MB that RustCord itself never looks at), and memory from start-up.
pub fn trim_working_set() {
    #[cfg(windows)]
    // SAFETY: (-1, -1) is the documented "empty the working set" request
    // for the calling process; it changes no limits.
    unsafe {
        win_mem::SetProcessWorkingSetSize(win_mem::GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Start-up's first trim, as soon as the window and its graphics are set
/// up (before the app is built). Loading the graphics driver touches memory
/// that nothing touches again, and so does the driver compiling RustCord's
/// shader on the first run from a folder (~55 MB). Handed back before the
/// account is read in, it no longer adds to start-up's peak: 92 -> 72 MB,
/// and 145 -> 95 MB on a first run. The trim takes ~15 ms, so it runs on a
/// thread of its own and the first frame doesn't wait for it.
pub fn trim_after_graphics_setup() {
    #[cfg(windows)]
    let _ = std::thread::Builder::new().name("rustcord-trim".into()).spawn(trim_working_set);
}

/// Hand RAM back to Windows whenever RustCord sits idle, from a thread of its
/// own: a minimised or tray-hidden window may draw no frames at all, so the
/// UI thread can't be the one to notice. The UI thread only reports each
/// frame (`note`) whether there was input, whether RustCord is the window in
/// front, whether something short-lived is busy (playing sound, an open
/// picker) and whether a call or stream is on.
///
/// A call or stream keeps touching its own memory, but leaves behind what
/// joining and decoding set up once (watching a stream took a 200 MB working
/// set down to 85 MB). Those pages are released too, on a slower clock: a
/// minute in, then after a real regrowth once you stop clicking around, and
/// once more a moment after the call ends. Pages another program reads in are
/// handed back during a call as at any other time: a voice call itself holds
/// only ~5 MB, and a call left at 200 MB was mostly such pages. What the call
/// still uses comes straight back from Windows' standby list (a soft fault,
/// microseconds), so audio and video carry on undisturbed.
pub mod idle {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
    use std::time::Duration;

    /// Idle this long in the background (another window in front,
    /// minimised, in the tray) / in front but untouched.
    const BACKGROUND_SECS: u64 = 60;
    const FOREGROUND_SECS: u64 = 300;
    /// While still idle, again only after it has grown this much since.
    const REGROW_MB: u64 = 64;
    const REGROW_SECS: u64 = 300;
    /// In a call: the first release this long after it started (joining and
    /// the first decoded pictures have settled by then), and again after a
    /// regrowth once this long has passed and nothing was clicked or typed
    /// for `CALL_QUIET_SECS` (chats being opened bring their pages straight
    /// back). A watched 1080p stream keeps about 100 MB in use.
    const CALL_SETTLE_SECS: u64 = 60;
    const CALL_REGROW_SECS: u64 = 60;
    const CALL_QUIET_SECS: u64 = 10;
    /// After a call or stream ends: one release this long after it (its
    /// threads and buffers are gone by then). What it left behind would
    /// otherwise wait for the next idle release, a minute or more away.
    const CALL_ENDED_SECS: u64 = 3;

    /// After a menu, popout or player closed (see `decompress`): a trim at
    /// most this often. A trim brings what is still in use back in with page
    /// faults, so a burst of closes is one trim, at the end of the gap.
    const STOPPED_GAP_SECS: u64 = 8;

    static LAST_INPUT: AtomicU64 = AtomicU64::new(0);
    static FOREGROUND: AtomicBool = AtomicBool::new(true);
    static BUSY: AtomicBool = AtomicBool::new(false);
    static IN_CALL: AtomicBool = AtomicBool::new(false);
    /// MB the working set grew while what just closed was open (0: nothing
    /// to hand back), for the idle thread's next look.
    static STOPPED_MB: AtomicU64 = AtomicU64::new(0);

    /// From the UI thread: something heavy closed and its pictures were
    /// dropped (`decompress`). Its pages are handed back on the next look,
    /// within a second.
    pub fn stopped(grew_mb: u64) {
        STOPPED_MB.fetch_max(grew_mb.max(1), Relaxed);
    }

    /// Whether a trim asked for by [`stopped`] may run now.
    fn stopped_due(now: u64, last: u64, busy: bool) -> bool {
        !busy && (last == 0 || now >= last + STOPPED_GAP_SECS)
    }

    fn now() -> u64 {
        (super::ms_since_start() / 1000) as u64
    }

    /// From the UI thread, every frame.
    pub fn note(input: bool, foreground: bool, busy: bool, in_call: bool) {
        if input {
            LAST_INPUT.store(now(), Relaxed);
        }
        FOREGROUND.store(foreground, Relaxed);
        BUSY.store(busy, Relaxed);
        IN_CALL.store(in_call, Relaxed);
    }

    /// Releases during one call or stream: a minute in, then again whenever it
    /// has regrown well past the least it needed since the last release.
    #[derive(Default)]
    struct CallReleases {
        /// When the call started and the last release (seconds since start;
        /// 0: not yet).
        started: u64,
        released: u64,
        /// The least in RAM (MB) at any look since the last release (0: none
        /// yet). The first look alone was the baseline before: taken while
        /// chats were being opened, it sat so high that a call stayed at
        /// 200 MB for good.
        floor: u64,
    }

    impl CallReleases {
        /// Whether to release now, with `size` MB in RAM; `quiet`: nothing
        /// clicked or typed for a while.
        fn due(&mut self, now: u64, size: u64, quiet: bool) -> bool {
            if self.started == 0 {
                self.started = now;
            }
            if now < self.started + CALL_SETTLE_SECS {
                return false;
            }
            if self.released == 0 {
                return true;
            }
            self.floor = if self.floor == 0 { size } else { self.floor.min(size) };
            quiet && size >= self.floor + REGROW_MB && now >= self.released + CALL_REGROW_SECS
        }

        fn released(&mut self, now: u64) {
            (self.released, self.floor) = (now, 0);
        }
    }

    /// Notices a call or stream ending, for one release `CALL_ENDED_SECS`
    /// later (none if another starts before then).
    #[derive(Default)]
    struct CallEnd {
        in_call: bool,
        /// When the last one ended (seconds since start), until released.
        ended: Option<u64>,
    }

    impl CallEnd {
        /// Looked at every second: whether to release now.
        fn due(&mut self, now: u64, in_call: bool) -> bool {
            if std::mem::replace(&mut self.in_call, in_call) && !in_call {
                self.ended = Some(now);
            }
            if in_call {
                self.ended = None;
            }
            let due = self.ended.is_some_and(|at| now >= at + CALL_ENDED_SECS);
            if due {
                self.ended = None;
            }
            due
        }
    }

    /// Pages another program read into RustCord's memory. A virus scanner
    /// reading the process (seen a few seconds after start, and now and then
    /// later) makes every page RustCord has reserved resident at once: the
    /// graphics driver's untouched buffers (~80 MB), DLLs and fonts, 150-250 MB
    /// that RustCord itself never looks at, and that would otherwise stay
    /// counted against it until the next idle release. It shows as the working
    /// set climbing without the commit (memory RustCord asked for) climbing
    /// with it; once the climb stops, those pages are handed straight back.
    #[cfg(windows)]
    #[derive(Default)]
    struct PageIns {
        /// Working set and commit (MB) at the last look.
        last: (u64, u64),
        /// The same just before the climb under way began.
        from: Option<(u64, u64)>,
        /// When the last of these was handed back (seconds since start).
        released: u64,
    }

    #[cfg(windows)]
    impl PageIns {
        /// A climb: at least this much more in RAM since the last look (1 s).
        const STEP_MB: u64 = 4;
        /// Handed back when at least this much of a climb wasn't asked for.
        const MIN_MB: u64 = 40;
        /// And not more often than this.
        const GAP_SECS: u64 = 30;

        /// Look at the working set and commit (MB); the MB read in from
        /// outside when they are to be handed back now.
        fn look(&mut self, now: u64, ws: u64, commit: u64) -> Option<u64> {
            let (last_ws, last_commit) = std::mem::replace(&mut self.last, (ws, commit));
            if ws >= last_ws + Self::STEP_MB {
                self.from.get_or_insert((last_ws, last_commit));
                return None;
            }
            let (from_ws, from_commit) = self.from.take()?;
            let read_in = ws.saturating_sub(from_ws).saturating_sub(commit.saturating_sub(from_commit));
            if read_in < Self::MIN_MB || (self.released > 0 && now < self.released + Self::GAP_SECS) {
                return None;
            }
            self.released = now;
            Some(read_in)
        }
    }

    #[cfg(all(test, windows))]
    #[test]
    fn page_ins_are_handed_back_once_the_climb_stops() {
        let mut p = PageIns::default();
        // Start-up: RustCord's own memory (commit) grows with the working set.
        assert_eq!(p.look(1, 120, 200), None);
        assert_eq!(p.look(2, 220, 310), None);
        assert_eq!(p.look(3, 160, 250), None, "its own growth is not handed back");
        // An outside read: the working set climbs over two looks, commit doesn't.
        assert_eq!(p.look(4, 230, 250), None, "not while it is still climbing");
        assert_eq!(p.look(5, 300, 251), None);
        assert_eq!(p.look(6, 302, 251), Some(141));
        // Again soon after: left for the next time.
        assert_eq!(p.look(10, 100, 251), None);
        assert_eq!(p.look(11, 200, 251), None);
        assert_eq!(p.look(12, 200, 251), None, "not within half a minute of the last");
        // Small climbs (a font read in, a settings page's code) are left alone.
        assert_eq!(p.look(60, 210, 251), None);
        assert_eq!(p.look(61, 230, 251), None);
        assert_eq!(p.look(62, 231, 251), None);
    }

    #[cfg(test)]
    #[test]
    fn call_releases_settle_then_wait_for_regrowth() {
        let mut call = CallReleases::default();
        assert!(!call.due(100, 200, true), "not while joining");
        assert!(!call.due(150, 200, true));
        assert!(call.due(160, 200, true), "a minute in");
        call.released(160);
        assert!(!call.due(170, 180, false), "straight back while chats open");
        assert!(!call.due(180, 90, true), "then settles at 90 MB");
        assert!(!call.due(190, 140, true), "50 MB regrowth is not enough");
        assert!(!call.due(200, 160, true), "nor before a minute has passed");
        assert!(!call.due(220, 160, false), "nor while in use");
        assert!(call.due(230, 160, true));
        call.released(230);
        assert!(!call.due(240, 200, true), "the first look after a release is no baseline");
        assert!(!call.due(250, 120, true));
        assert!(call.due(300, 190, true), "regrown 70 MB from the least it needed");
    }

    #[cfg(test)]
    #[test]
    fn a_release_follows_the_end_of_a_call() {
        let mut end = CallEnd::default();
        assert!(!end.due(10, false), "no call, nothing to release");
        assert!(!end.due(11, true));
        assert!(!end.due(100, false), "just ended: its threads are still closing");
        assert!(!end.due(102, false));
        assert!(end.due(103, false));
        assert!(!end.due(104, false), "once");
        assert!(!end.due(200, true));
        assert!(!end.due(201, false));
        assert!(!end.due(202, true), "rejoined straight away");
        assert!(!end.due(210, true));
    }

    #[cfg(test)]
    #[test]
    fn a_burst_of_closes_is_one_trim() {
        assert!(stopped_due(100, 0, false), "nothing released yet");
        assert!(!stopped_due(100, 95, false), "five seconds after the last");
        assert!(stopped_due(103, 95, false));
        assert!(!stopped_due(200, 0, true), "not while a sound plays or a picker is open");
    }

    /// Start watching (once, at start-up).
    pub fn start() {
        let _ = std::thread::Builder::new().name("idle-memory".into()).spawn(|| {
            // (Seconds since start of the last release, and its size soon after.)
            let (mut released_at, mut settled) = (0u64, 0u64);
            let mut call: Option<CallReleases> = None;
            let mut call_end = CallEnd::default();
            // When the last trim after a close ran (see `stopped`).
            let mut stopped_at = 0u64;
            #[cfg(windows)]
            let mut page_ins = PageIns::default();
            let mut tick = 0u64;
            loop {
                // A quick look every second for outside page-ins (Windows
                // only: elsewhere there's nothing to hand back on its own),
                // the rest every ten.
                const LOOK_SECS: u64 = if cfg!(windows) { 1 } else { 10 };
                std::thread::sleep(Duration::from_secs(LOOK_SECS));
                tick += LOOK_SECS;
                // Memory any thread freed and handed back to the allocator
                // leaves RAM once its short delay is up, but only when some
                // thread next calls into the allocator; a window with nothing
                // to do may not for a long time. This is that call, and costs
                // next to nothing when there is nothing to hand back.
                unsafe { libmimalloc_sys::mi_collect(false) };
                if STOPPED_MB.load(Relaxed) > 0 && stopped_due(now(), stopped_at, BUSY.load(Relaxed)) {
                    let grew = STOPPED_MB.swap(0, Relaxed);
                    let size = super::working_set_mb();
                    super::release_unused_memory();
                    super::compact_system_heap();
                    super::trim_working_set();
                    log::info!("memory: closed something that took {grew} MB, {size} MB in RAM, unused pages handed back to the system");
                    stopped_at = now();
                    (released_at, settled) = (stopped_at, 0);
                    if let Some(call) = call.as_mut() {
                        call.released(now());
                    }
                    continue;
                }
                if call_end.due(now(), IN_CALL.load(Relaxed)) {
                    let size = super::working_set_mb();
                    super::release_unused_memory();
                    super::trim_working_set();
                    log::info!("memory: call ended with {size} MB in RAM, unused pages handed back to the system");
                    // It stands in for this idle stretch's release.
                    (released_at, settled) = (now(), 0);
                    continue;
                }
                // In a call too: a call that was swept stayed ~150 MB up until
                // it ended, because the in-call release waits for a regrowth.
                #[cfg(windows)]
                if let Some((ws, commit)) = super::win_mem::own_usage() {
                    let mb = |b: u64| b / (1024 * 1024);
                    if let Some(read_in) = page_ins.look(now(), mb(ws), mb(commit)) {
                        super::trim_working_set();
                        log::info!("memory: {read_in} MB read into RustCord's memory from outside (a virus scan?), handed back to the system");
                        if let Some(call) = call.as_mut() {
                            call.released(now());
                        }
                    }
                }
                if !tick.is_multiple_of(10) {
                    continue;
                }
                let now = now();
                if !IN_CALL.load(Relaxed) {
                    call = None;
                } else if !BUSY.load(Relaxed) {
                    let size = super::working_set_mb();
                    let call = call.get_or_insert_default();
                    let quiet = now >= LAST_INPUT.load(Relaxed) + CALL_QUIET_SECS;
                    if call.due(now, size, quiet) {
                        super::release_unused_memory();
                        super::trim_working_set();
                        log::info!("memory: in a call with {size} MB in RAM, unused pages handed back to the system");
                        call.released(now);
                    }
                    continue;
                }
                let last_input = LAST_INPUT.load(Relaxed);
                if released_at > 0 && last_input > released_at {
                    // Used again since: the next idle stretch gets its own release.
                    released_at = 0;
                }
                let wait = if FOREGROUND.load(Relaxed) { FOREGROUND_SECS } else { BACKGROUND_SECS };
                if now < 30 || BUSY.load(Relaxed) || IN_CALL.load(Relaxed) || now < last_input + wait {
                    continue;
                }
                let size = super::working_set_mb();
                if released_at > 0 {
                    if settled == 0 {
                        settled = size;
                    }
                    if size < settled + REGROW_MB || now < released_at + REGROW_SECS {
                        continue;
                    }
                }
                super::release_unused_memory();
                super::trim_working_set();
                log::info!("memory: idle {} s with {size} MB in RAM, unused pages handed back to the system", now - last_input);
                (released_at, settled) = (now, 0);
            }
        });
    }
}

/// One process in the Process Viewer: RustCord itself or a helper it started.
#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub threads: u32,
    /// In RAM right now (working set) and its highest so far, in bytes.
    pub working_set: u64,
    pub peak_working_set: u64,
    /// The part of that only this process uses: Task Manager's "Memory".
    /// None when Windows wouldn't say.
    pub private_working_set: Option<u64>,
    /// Memory reserved for it, in RAM or not (commit).
    pub committed: u64,
    pub handles: u32,
    /// Processor time used since it started, in seconds.
    pub cpu_seconds: f64,
    /// An embedded browser process's command line (WebView2's say what each
    /// one does and whose profile it serves); `None` for anything else.
    pub command_line: Option<String>,
}

/// RustCord's process and every process under it (the embedded browser
/// behind the login page and embed players runs as helpers), RustCord first.
pub fn process_tree() -> Vec<ProcessInfo> {
    #[cfg(windows)]
    {
        win_mem::process_tree()
    }
    #[cfg(target_os = "linux")]
    {
        linux_proc::process_tree()
    }
    #[cfg(target_os = "macos")]
    {
        mac_proc::read_self().into_iter().collect()
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Vec::new()
    }
}

/// The Process Viewer's numbers on macOS. RustCord alone: the WebKit
/// processes behind its web pages are started by the system, not by RustCord.
#[cfg(target_os = "macos")]
mod mac_proc {
    use super::ProcessInfo;

    pub fn read_self() -> Option<ProcessInfo> {
        let pid = std::process::id();
        // SAFETY (the three zeroed structs): plain C structs of integers, for
        // which all zeroes is a valid value.
        let mut usage: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        // SAFETY: `usage` is the rusage_info_v4 that RUSAGE_INFO_V4 fills.
        if unsafe { libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, (&mut usage as *mut libc::rusage_info_v4).cast()) } != 0 {
            return None;
        }
        let mut task: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
        // SAFETY: `task` is a proc_taskinfo of the size passed.
        let filled = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDTASKINFO, 0, (&mut task as *mut libc::proc_taskinfo).cast(), size) };
        let mut own: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `own` is the rusage getrusage fills.
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut own) };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        Some(ProcessInfo {
            pid,
            parent: std::os::unix::process::parent_id(),
            name: std::env::current_exe().ok().and_then(|p| Some(p.file_name()?.to_str()?.to_owned())).unwrap_or_else(|| "rustcord".into()),
            threads: if filled == size { task.pti_threadnum.max(0) as u32 } else { 0 },
            working_set: usage.ri_resident_size,
            // (Bytes on macOS, kilobytes on Linux.)
            peak_working_set: own.ru_maxrss.max(0) as u64,
            // The physical footprint: Activity Monitor's "Memory".
            private_working_set: Some(usage.ri_phys_footprint),
            committed: usage.ri_phys_footprint,
            handles: std::fs::read_dir("/dev/fd").map(|d| d.count() as u32).unwrap_or(0),
            cpu_seconds: seconds(own.ru_utime) + seconds(own.ru_stime),
            command_line: None,
        })
    }
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod process_tests {
    /// The Process Viewer finds RustCord's own process, with real figures.
    #[test]
    fn process_tree_starts_with_this_process() {
        let tree = super::process_tree();
        let me = tree.first().expect("this process");
        assert_eq!(me.pid, std::process::id());
        assert!(me.working_set > 0 && me.threads > 0, "{me:?}");
    }
}

/// The Process Viewer's numbers on Linux, from /proc.
#[cfg(target_os = "linux")]
mod linux_proc {
    use super::ProcessInfo;

    /// The kernel's clock ticks per second for /proc's processor times
    /// (USER_HZ, 100 on every Linux in use).
    const TICKS: f64 = 100.0;

    /// One process; None once it has gone.
    pub fn read(pid: u32) -> Option<ProcessInfo> {
        let dir = std::path::PathBuf::from(format!("/proc/{pid}"));
        let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
        // The name sits in parentheses and may itself contain them: the
        // fields after it start past the last ')'.
        let fields: Vec<&str> = stat.get(stat.rfind(')')? + 2..)?.split_whitespace().collect();
        let field = |i: usize| fields.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
        let kb = |key: &str| {
            status.lines().find_map(|l| l.strip_prefix(key)?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()).map(|v| v * 1024)
        };
        Some(ProcessInfo {
            pid,
            // (state, ppid, …: fields 3 and 4 of `stat`, counted from 1.)
            parent: field(1) as u32,
            name: std::fs::read_to_string(dir.join("comm")).map(|s| s.trim().to_string()).unwrap_or_default(),
            threads: field(17) as u32,
            working_set: kb("VmRSS:").unwrap_or(0),
            peak_working_set: kb("VmHWM:").unwrap_or(0),
            private_working_set: kb("RssAnon:"),
            committed: kb("VmData:").unwrap_or(0),
            handles: std::fs::read_dir(dir.join("fd")).map(|d| d.count() as u32).unwrap_or(0),
            cpu_seconds: (field(11) + field(12)) as f64 / TICKS,
            command_line: None,
        })
    }

    /// RustCord and everything it started (the WebKit helpers behind its web
    /// pages), RustCord first.
    pub fn process_tree() -> Vec<ProcessInfo> {
        let me = std::process::id();
        let Some(first) = read(me) else { return Vec::new() };
        let all: Vec<ProcessInfo> = std::fs::read_dir("/proc")
            .map(|d| d.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()).filter(|&p| p != me).filter_map(read).collect())
            .unwrap_or_default();
        let mut tree = vec![first];
        let mut i = 0;
        while i < tree.len() {
            let parent = tree[i].pid;
            tree.extend(all.iter().filter(|p| p.parent == parent).cloned());
            i += 1;
        }
        tree
    }
}

#[cfg(windows)]
mod win_mem {
    use super::ProcessInfo;

    /// PROCESSENTRY32W.
    #[repr(C)]
    struct Entry {
        size: u32,
        usage: u32,
        pid: u32,
        default_heap: usize,
        module: u32,
        threads: u32,
        parent: u32,
        priority: i32,
        flags: u32,
        exe: [u16; 260],
    }

    /// PROCESS_MEMORY_COUNTERS_EX.
    #[repr(C)]
    #[derive(Default)]
    struct CountersEx {
        base: Counters,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Process32FirstW(snapshot: isize, entry: *mut Entry) -> i32;
        fn Process32NextW(snapshot: isize, entry: *mut Entry) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
        fn CloseHandle(handle: isize) -> i32;
        fn GetProcessTimes(process: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        fn GetProcessHandleCount(process: isize, count: *mut u32) -> i32;
        fn K32QueryWorkingSet(process: isize, info: *mut usize, cb: u32) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(process: isize, class: u32, info: *mut u8, len: u32, returned: *mut u32) -> i32;
    }

    /// Bytes of the working set no other process shares (what Task Manager
    /// lists as a process's memory): the pages not flagged Shared.
    fn private_working_set(process: isize, working_set: usize) -> Option<u64> {
        // One word per page, after a count; room to spare as it can grow.
        let mut buf = vec![0usize; working_set / 4096 + 4096];
        // SAFETY: the buffer is `buf.len()` words and Windows is told so.
        if unsafe { K32QueryWorkingSet(process, buf.as_mut_ptr(), (buf.len() * std::mem::size_of::<usize>()) as u32) } == 0 {
            return None;
        }
        let n = buf[0].min(buf.len() - 1);
        Some(buf[1..=n].iter().filter(|e| **e & 0x100 == 0).count() as u64 * 4096)
    }

    fn fill(info: &mut ProcessInfo, process: isize) {
        let mut c = CountersEx::default();
        c.base.cb = std::mem::size_of::<CountersEx>() as u32;
        let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: every out-pointer is a live local of the type the call fills.
        unsafe {
            if K32GetProcessMemoryInfo(process, &mut c as *mut CountersEx as *mut Counters, c.base.cb) != 0 {
                info.working_set = c.base.working_set as u64;
                info.peak_working_set = c.base.peak_working_set as u64;
                info.committed = c.private_usage as u64;
                info.private_working_set = private_working_set(process, c.base.working_set);
            }
            if GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) != 0 {
                // (FILETIMEs: 100 ns units.)
                info.cpu_seconds = (kernel + user) as f64 / 1e7;
            }
            GetProcessHandleCount(process, &mut info.handles);
        }
    }

    /// A process's command line (ProcessCommandLineInformation, which needs
    /// only the limited query right): a UNICODE_STRING whose text follows it
    /// in the same buffer.
    fn command_line(process: isize) -> Option<String> {
        const CLASS: u32 = 60;
        let mut needed = 0u32;
        // SAFETY: a size query (no buffer); `needed` is a live local.
        unsafe { NtQueryInformationProcess(process, CLASS, std::ptr::null_mut(), 0, &mut needed) };
        if !(16..=1 << 20).contains(&needed) {
            return None;
        }
        // (u64s: the UNICODE_STRING at its start wants pointer alignment.)
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        // SAFETY: `buf` holds `needed` bytes, as the call was told.
        if unsafe { NtQueryInformationProcess(process, CLASS, buf.as_mut_ptr().cast(), needed, &mut needed) } < 0 {
            return None;
        }
        #[repr(C)]
        struct UnicodeString {
            bytes: u16,
            _max: u16,
            text: *const u16,
        }
        // SAFETY: the call filled the buffer, which starts with a
        // UNICODE_STRING and is at least as big (checked above).
        let s = unsafe { buf.as_ptr().cast::<UnicodeString>().read() };
        let (start, end) = (buf.as_ptr() as usize, buf.as_ptr() as usize + buf.len() * 8);
        let len = s.bytes as usize / 2;
        // Its text must lie inside this same buffer.
        if s.text.is_null() || (s.text as usize) < start || s.text as usize + len * 2 > end {
            return None;
        }
        // SAFETY: `len` u16s at `text`, inside `buf` (checked just above).
        Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s.text, len) }))
    }

    /// RustCord's own working set and commit, in bytes.
    pub fn own_usage() -> Option<(u64, u64)> {
        let mut c = CountersEx::default();
        c.base.cb = std::mem::size_of::<CountersEx>() as u32;
        // SAFETY: `c` is a correctly sized PROCESS_MEMORY_COUNTERS_EX for this call.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut CountersEx as *mut Counters, c.base.cb) } != 0;
        ok.then_some((c.base.working_set as u64, c.private_usage as u64))
    }

    pub fn process_tree() -> Vec<ProcessInfo> {
        let mut all: Vec<ProcessInfo> = Vec::new();
        // SAFETY: a process snapshot (TH32CS_SNAPPROCESS) walked with a
        // correctly sized entry, then closed.
        unsafe {
            let snap = CreateToolhelp32Snapshot(2, 0);
            if snap == -1 {
                return all;
            }
            let mut e: Entry = std::mem::zeroed();
            e.size = std::mem::size_of::<Entry>() as u32;
            let mut more = Process32FirstW(snap, &mut e);
            while more != 0 {
                let len = e.exe.iter().position(|c| *c == 0).unwrap_or(e.exe.len());
                all.push(ProcessInfo { pid: e.pid, parent: e.parent, name: String::from_utf16_lossy(&e.exe[..len]), threads: e.threads, ..Default::default() });
                more = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        // RustCord's process, then whatever descends from it.
        let me = unsafe { GetCurrentProcessId() };
        let mut tree: Vec<ProcessInfo> = all.iter().filter(|p| p.pid == me).cloned().collect();
        let mut i = 0;
        while i < tree.len() {
            let parent = tree[i].pid;
            let known: Vec<u32> = tree.iter().map(|p| p.pid).collect();
            tree.extend(all.iter().filter(|p| p.parent == parent && p.pid != 0 && !known.contains(&p.pid)).cloned());
            i += 1;
        }
        for p in &mut tree {
            // SAFETY: the handle is checked, used for queries only, and closed.
            unsafe {
                if p.pid == me {
                    fill(p, GetCurrentProcess());
                    continue;
                }
                // PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, else the limited query right.
                let mut h = OpenProcess(0x0400 | 0x0010, 0, p.pid);
                if h == 0 {
                    h = OpenProcess(0x1000, 0, p.pid);
                }
                if h != 0 {
                    fill(p, h);
                    if p.name.eq_ignore_ascii_case("msedgewebview2.exe") {
                        p.command_line = command_line(h);
                    }
                    CloseHandle(h);
                }
            }
        }
        tree
    }

    /// PROCESS_MEMORY_COUNTERS.
    #[repr(C)]
    #[derive(Default)]
    pub struct Counters {
        pub cb: u32,
        pub page_fault_count: u32,
        pub peak_working_set: usize,
        pub working_set: usize,
        pub quota_peak_paged_pool: usize,
        pub quota_paged_pool: usize,
        pub quota_peak_non_paged_pool: usize,
        pub quota_non_paged_pool: usize,
        pub pagefile: usize,
        pub peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetCurrentProcess() -> isize;
        pub fn SetProcessWorkingSetSize(process: isize, min: usize, max: usize) -> i32;
        pub fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
        pub fn GetProcessHeap() -> isize;
        pub fn HeapCompact(heap: isize, flags: u32) -> usize;
    }
}

/// The same, for the thread that calls it, at most every 15 seconds (sooner
/// after [`release_everywhere`]), and in between at most once a second the
/// lighter [`tidy_this_thread`]. The allocator keeps a heap per thread and
/// only that thread can tidy it: the network and decoder threads build big
/// short-lived things (the account as JSON, pictures, clips) that other
/// threads free, and their emptied pages then sat committed for good.
/// Called by those threads when they go idle (the network threads every
/// time they wait for something to do).
pub fn release_this_threads_memory() {
    use std::cell::Cell;
    use std::time::{Duration, Instant};
    thread_local! {
        /// (The last full release, the last tidy, and the round of
        /// [`release_everywhere`] the last full release was in.)
        static LAST: Cell<(Option<Instant>, Option<Instant>, u64)> = const { Cell::new((None, None, 0)) };
    }
    let _ = LAST.try_with(|last| {
        let now = Instant::now();
        let since = |t: Option<Instant>, d: u64| t.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(d));
        let (full, tidy, seen) = last.get();
        let round = RELEASE_ROUND.load(std::sync::atomic::Ordering::Relaxed);
        if since(full, 15) || round != seen {
            last.set((Some(now), Some(now), round));
            unsafe { libmimalloc_sys::mi_collect(true) };
        } else if since(tidy, 1) {
            last.set((full, Some(now), seen));
            tidy_this_thread();
        }
    });
}

/// Bumped by [`release_everywhere`].
static RELEASE_ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Have each thread do its full [`release_this_threads_memory`] the next
/// time it calls it, not up to 15 seconds later: for when something big that
/// one thread built has just been freed by another. The light tidy doesn't
/// reach it: pages that were full when they were freed into wait for the
/// full one (READY's ~20 MB, built by the network thread and freed once the
/// account is saved, stayed in RAM until start-up's last trim).
pub fn release_everywhere() {
    RELEASE_ROUND.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Lighter than [`release_this_threads_memory`], for a thread that has just
/// finished a big job (decoding a picture or a clip): the pages the job
/// emptied go back to the allocator now, and leave RAM a moment later,
/// rather than at the next full release up to 15 seconds away.
pub fn tidy_this_thread() {
    unsafe { libmimalloc_sys::mi_collect(false) };
}

/// Allocator settings for a small idle footprint, set before anything much
/// is allocated. Measured on a 132-server account (release, idle on Home):
/// private memory 263 MB -> ~200 MB.
///
/// * commit page memory when it is first touched, not a whole page run up
///   front (most of the saving: start-up touches many size classes once);
/// * return freed memory to the system at once, not a second later. The
///   decoders free a buffer of up to a megabyte for every frame, and each
///   one waited out the delay elsewhere in the allocator's memory: 20-30 MB
///   of them at a time while the GIF picker filled, and ~10 MB at start-up.
///   (A delay of 100 ms kept most of that; none costs no measurable
///   processor time.)
pub fn tune_allocator() {
    // mimalloc v3 option numbers (mimalloc.h `mi_option_e`).
    const PURGE_DELAY: i32 = 15;
    const PAGE_COMMIT_ON_DEMAND: i32 = 40;
    unsafe {
        libmimalloc_sys::mi_option_set(PAGE_COMMIT_ON_DEMAND as _, 1);
        libmimalloc_sys::mi_option_set(PURGE_DELAY as _, 0);
    }
}
