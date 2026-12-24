//! What RustCord's installer and uninstaller share: where things go, the
//! shortcuts, the "Installed apps" entry, finding a running RustCord, and the
//! windows they show. Everything is per user (no administrator rights): the
//! program in `%LOCALAPPDATA%\Programs\RustCord`, shortcuts in the user's
//! Start menu and desktop, and the uninstall entry under HKEY_CURRENT_USER.
#![cfg(windows)]

pub mod archive;
pub mod i18n;
mod ui;

pub use i18n::{tr, trf};
pub use ui::*;

use std::path::{Path, PathBuf};
use windows::core::{w, Interface, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_MORE_DATA, ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::RestartManager::{RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY, RM_PROCESS_INFO};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_RoamingAppData, FOLDERID_UserProgramFiles, FileOpenDialog, IFileOpenDialog, IShellItem, IShellLinkW, SHChangeNotify, SHCreateItemFromParsingName,
    SHGetKnownFolderPath, ShellLink, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, KF_FLAG_CREATE, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, FindWindowExW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_CLOSE};

pub const APP: &str = "QuizCord";
/// Folder name under `%APPDATA%`/`%LOCALAPPDATA%` and value name in the Windows
/// `Run` key that `rustcord.exe` actually writes to.
const DATA_APP: &str = "RustCord";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const EXE: &str = "rustcord.exe";
pub const UNINSTALLER: &str = "rustcord-uninstall.exe";
/// ANGLE DLLs (OpenGL ES over Direct3D 11 / WARP) unpacked beside rustcord.exe
/// as a fallback for PCs without an OpenGL 2.0+ graphics driver.
pub const ANGLE_FILES: [&str; 2] = ["libEGL.dll", "libGLESv2.dll"];
/// RustCord's home page (its repository), and what it is in one line (the
/// repository's description): the website and comment that Installed apps
/// and uninstaller tools show next to RustCord.
pub const WEBSITE: &str = "https://github.com/VRonGitHub/RustCord";
pub const DESCRIPTION: &str = "Lightweight native Discord client for Windows, Linux and macOS, written in Rust. No Electron, no browser engine.";
/// RustCord's font for the installer's window (gg sans, the files the app
/// builds in from apps/rustcord/fonts/rrsans), packed next to the programs
/// when the building checkout has it: `fonts/<file>` in the archive.
pub const FONT_FILES: [&str; 4] = ["rrsans.ttf", "rrsansmedium.ttf", "rrsanssemibold.ttf", "rrsansbold.ttf"];
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\QuizCord";
/// What the installer and RustCord both read: `AutoUpdate` (a DWORD, 0 = off;
/// missing = on).
const SETTINGS_KEY: &str = "Software\\RustCord";
const AUTO_UPDATE: &str = "AutoUpdate";
/// Windows' list of what starts when you sign in, where RustCord's
/// "Automatically open RustCord when your computer starts up" puts it (a
/// `RustCord` value, see apps/rustcord/src/autostart.rs), and Task Manager's
/// "Disabled" marks for that list.
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const STARTUP_APPROVED_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
/// RustCord's Discord logins in Windows' Credential Manager: one per account,
/// `discord-token:<id>.RustCord`, and `discord-token.RustCord` from versions
/// with a single login (see apps/rustcord/src/accounts.rs).
const LEGACY_LOGIN: &str = "discord-token.RustCord";
fn login_name(id: u64) -> String {
    format!("discord-token:{id}.RustCord")
}

/// Command-line switches both programs understand.
pub struct Options {
    /// `/S`: no questions, no messages (for scripts).
    pub silent: bool,
    /// `--dir <folder>`: install somewhere other than the default.
    pub dir: Option<PathBuf>,
    /// `--no-desktop`: no desktop shortcut.
    pub no_desktop: bool,
    /// `--no-launch`: don't offer to start RustCord afterwards.
    pub no_launch: bool,
    /// `--auto-update` / `--no-auto-update`: whether RustCord updates itself
    /// (a silent install otherwise keeps what was chosen before).
    pub auto_update: Option<bool>,
    /// Uninstaller: also delete settings, cache and the saved login.
    pub delete_data: bool,
    /// Uninstaller only: the copy in %TEMP% removing this folder.
    pub remove: Option<PathBuf>,
}

impl Options {
    pub fn from_args() -> Self {
        let mut o = Self { silent: false, dir: None, no_desktop: false, no_launch: false, auto_update: None, delete_data: false, remove: None };
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            match a.to_ascii_lowercase().as_str() {
                "/s" | "-s" | "--silent" => o.silent = true,
                "--dir" => o.dir = args.next().map(|d| absolute(Path::new(&d))),
                "--no-desktop" => o.no_desktop = true,
                "--no-launch" => o.no_launch = true,
                "--auto-update" => o.auto_update = Some(true),
                "--no-auto-update" => o.auto_update = Some(false),
                "--delete-data" => o.delete_data = true,
                "--remove" => o.remove = args.next().map(PathBuf::from),
                _ => {}
            }
        }
        o
    }
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The same folder? (Windows paths: case and a trailing `\` don't matter.)
pub fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| absolute(p).to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    norm(a) == norm(b)
}

/// DLLs that Windows' own parts load by name later on (the dialogs, the shell)
/// come from System32 only, never from the folder this program was saved to
/// (Downloads, %TEMP%). The first thing each program does.
pub fn system_dlls_only() {
    // SAFETY: a process-wide setting with no pointers involved.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}

pub fn init_com() {
    // SAFETY: once per thread that uses COM.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the returned string is copied, then freed as the API requires.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// `%LOCALAPPDATA%\Programs\RustCord`.
pub fn default_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_UserProgramFiles).map(|p| p.join(APP))
}

pub fn start_menu_link() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).map(|p| p.join("QuizCord.lnk"))
}

pub fn desktop_link() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop).map(|p| p.join("QuizCord.lnk"))
}

/// A shortcut (.lnk) at `link` to `target`, starting in the target's folder.
pub fn create_shortcut(link: &Path, target: &Path) -> Result<(), String> {
    let wide = |p: &Path| HSTRING::from(p.as_os_str());
    // SAFETY: plain COM calls with valid, NUL-terminated strings.
    unsafe {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        sl.SetPath(&wide(target)).map_err(|e| e.to_string())?;
        if let Some(dir) = target.parent() {
            sl.SetWorkingDirectory(&wide(dir)).map_err(|e| e.to_string())?;
        }
        sl.SetDescription(&HSTRING::from("QuizCord: a native Discord client")).map_err(|e| e.to_string())?;
        sl.SetIconLocation(&wide(target), 0).map_err(|e| e.to_string())?;
        let file: IPersistFile = sl.cast().map_err(|e| e.to_string())?;
        file.Save(&wide(link), true).map_err(|e| e.to_string())
    }
}

/// Make Explorer drop its cached icons: after an update the shortcuts, the
/// Start menu and the taskbar would otherwise keep showing the old icon of
/// the exe they point at.
pub fn refresh_icons() {
    // SAFETY: a notification with no item lists.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) }
}

fn set_value(key: HKEY, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    // SAFETY: `key` is open for writing; the data slice outlives the call.
    unsafe { RegSetValueExW(key, &HSTRING::from(name), 0, kind, Some(data)).ok().map_err(|e| e.to_string()) }
}

/// The entry in Settings → Apps → Installed apps (and Control Panel).
pub fn register_uninstaller(dir: &Path, size_kb: u32) -> Result<(), String> {
    let mut key = HKEY::default();
    // SAFETY: creates (or opens) a key under the user's own hive.
    unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).ok().map_err(|e| e.to_string())?;
    }
    let exe = dir.join(EXE);
    let uninstall = dir.join(UNINSTALLER);
    let strings = [
        ("DisplayName", APP.to_string()),
        ("DisplayVersion", VERSION.to_string()),
        ("Publisher", "QuizCord".to_string()),
        ("Comments", DESCRIPTION.to_string()),
        ("URLInfoAbout", WEBSITE.to_string()),
        ("HelpLink", format!("{WEBSITE}/issues")),
        ("URLUpdateInfo", format!("{WEBSITE}/releases")),
        ("DisplayIcon", format!("{},0", exe.display())),
        ("InstallLocation", dir.display().to_string()),
        ("UninstallString", format!("\"{}\"", uninstall.display())),
        ("QuietUninstallString", format!("\"{}\" /S", uninstall.display())),
    ];
    let mut result = Ok(());
    for (name, value) in strings {
        // REG_SZ: UTF-16 with its terminating NUL.
        let bytes: Vec<u8> = value.encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect();
        result = result.and(set_value(key, name, REG_SZ, &bytes));
    }
    for (name, value) in [("NoModify", 1u32), ("NoRepair", 1), ("EstimatedSize", size_kb)] {
        result = result.and(set_value(key, name, REG_DWORD, &value.to_le_bytes()));
    }
    // SAFETY: the key opened above.
    unsafe {
        let _ = RegCloseKey(key);
    }
    result
}

pub fn unregister_uninstaller() {
    // SAFETY: removes only RustCord's own key.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
    }
}

/// Whether RustCord keeps itself up to date (disabled by default in this
/// custom build so upstream releases don't overwrite it).
pub fn auto_update() -> bool {
    false
}

pub fn set_auto_update(on: bool) -> Result<(), String> {
    let mut key = HKEY::default();
    // SAFETY: creates (or opens) RustCord's own key under the user's hive.
    unsafe {
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(SETTINGS_KEY), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).ok().map_err(|e| e.to_string())?;
    }
    let result = set_value(key, AUTO_UPDATE, REG_DWORD, &u32::from(on).to_le_bytes());
    // SAFETY: the key opened above.
    unsafe {
        let _ = RegCloseKey(key);
    }
    result
}

/// A text value under HKEY_CURRENT_USER, if it is there.
fn text_value(key: &str, value: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the buffer and its size in bytes are passed together.
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)).ok().ok()?;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]);
    (!s.is_empty()).then_some(s)
}

/// A text value of the Installed apps entry, if RustCord is installed.
fn registered(value: &str) -> Option<String> {
    text_value(UNINSTALL_KEY, value)
}

/// The program a command from the sign-in list starts:
/// `"C:\…\rustcord.exe" --start-minimized` starts `C:\…\rustcord.exe`.
fn started_program(command: &str) -> Option<PathBuf> {
    let command = command.trim_start();
    let exe = match command.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => command.split(' ').next()?,
    };
    (!exe.is_empty()).then(|| PathBuf::from(exe))
}

/// Take RustCord out of what Windows starts when you sign in, when its
/// entry starts the program in `dir` (another install's entry stays).
pub fn remove_from_startup(dir: &Path) {
    for name in [DATA_APP, APP] {
        let Some(exe) = text_value(RUN_KEY, name).and_then(|c| started_program(&c)) else {
            continue;
        };
        if !same_path(&exe, &dir.join(EXE)) {
            continue;
        }
        for key in [RUN_KEY, STARTUP_APPROVED_KEY] {
            // SAFETY: removes only our own value under the user's hive.
            unsafe {
                let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
            }
        }
    }
}

/// The folder the Installed apps entry points at: where RustCord was
/// installed last, if it was.
pub fn registered_dir() -> Option<PathBuf> {
    registered("InstallLocation").map(PathBuf::from)
}

/// The version installed in `dir`, when the Installed apps entry is about
/// that folder.
pub fn installed_version(dir: &Path) -> Option<String> {
    registered_dir().filter(|d| same_path(d, dir)).and_then(|_| registered("DisplayVersion"))
}

/// Is version `a` older than `b`? ("0.9.2" is older than "0.10".) A
/// pre-release comes before its version ("0.4.50-beta.1" is older than
/// "0.4.50", newer than "0.4.49"), as RustCord's updater orders them.
pub fn older(a: &str, b: &str) -> bool {
    use std::cmp::Ordering;
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        let v = v.split('+').next().unwrap_or(v);
        let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
        let num = core.split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
        (num, pre.map(str::to_string))
    };
    let ((mut a_num, a_pre), (mut b_num, b_pre)) = (split(a), split(b));
    let len = a_num.len().max(b_num.len());
    a_num.resize(len, 0);
    b_num.resize(len, 0);
    let order = a_num.cmp(&b_num).then_with(|| match (&a_pre, &b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            let ident = |s: &str| s.parse::<u64>().map_or((1, 0, s.to_string()), |n| (0, n, String::new()));
            a.split('.').map(ident).cmp(b.split('.').map(ident))
        }
    });
    order == Ordering::Less
}

/// The process ids of RustCord running from `dir` (other RustCords, such as
/// a development build elsewhere, are none of the installer's business), as
/// Windows' Restart Manager reports them: the programs using those files,
/// the way installers find what they have to close before replacing them.
pub fn running_from(dir: &Path) -> Vec<u32> {
    // (One that was open during a silent update runs from the file that was
    // moved aside for it.)
    let files: Vec<HSTRING> = [dir.join(EXE), dir.join(EXE).with_extension("old"), dir.join(EXE).with_extension("old2")].iter().filter(|f| f.exists()).map(|f| HSTRING::from(f.as_os_str())).collect();
    if files.is_empty() {
        return Vec::new();
    }
    let names: Vec<PCWSTR> = files.iter().map(|f| PCWSTR(f.as_ptr())).collect();
    let mut pids = Vec::new();
    let mut session = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: the session is ended before returning; the names outlive the
    // calls, and the list's buffer goes with its length.
    unsafe {
        if RmStartSession(&mut session, 0, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return pids;
        }
        if RmRegisterResources(session, Some(&names), None, None) == ERROR_SUCCESS {
            let mut room = 4u32;
            // (More may start between asking how many and asking for them.)
            for _ in 0..3 {
                let mut list = vec![RM_PROCESS_INFO::default(); room as usize];
                let (mut needed, mut count, mut reasons) = (0u32, room, 0u32);
                let result = RmGetList(session, &mut needed, &mut count, Some(list.as_mut_ptr()), &mut reasons);
                if result == ERROR_SUCCESS {
                    pids = list[..count.min(room) as usize].iter().map(|p| p.Process.dwProcessId).collect();
                    break;
                }
                if result != ERROR_MORE_DATA {
                    break;
                }
                room = needed.max(room) + 4;
            }
        }
        let _ = RmEndSession(session);
    }
    pids
}

/// Ask the RustCords with these process ids to quit as their tray menu's
/// Quit does, saving their settings: a message to their tray window (see
/// `QUIT_MESSAGE` in apps/rustcord/src/tray.rs). Closing their window can't
/// do that: it only sends RustCord to the tray. Whether any is quitting
/// (versions before 0.4.41 don't know the message).
fn ask_to_quit(pids: &[u32]) -> bool {
    let mut quitting = false;
    // SAFETY: plain window lookups and a message with no pointers in it.
    unsafe {
        let quit = RegisterWindowMessageW(w!("RustCordQuit"));
        let mut after = HWND::default();
        while let Ok(window) = FindWindowExW(None, after, w!("RustCordTrayWindow"), None) {
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pids.contains(&pid) {
                let mut answer = 0;
                SendMessageTimeoutW(window, quit, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, Some(&mut answer));
                quitting |= answer == 1;
            }
            after = window;
        }
    }
    quitting
}

/// Ask the windows of these processes to close, as their X button does
/// (versions before 0.4.41 quit on it).
fn close_windows(pids: &[u32]) {
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` points at the list close_windows holds for the whole enumeration.
        let pids = unsafe { *(data.0 as *const &[u32]) };
        let mut pid = 0;
        // SAFETY: a window Windows is enumerating, and a message with no pointers in it.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pids.contains(&pid) {
                let _ = PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        BOOL(1)
    }
    // SAFETY: `pids` outlives the enumeration, which ends before this returns.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&pids as *const &[u32] as isize));
    }
}

/// End these processes, for when they won't close.
fn end_processes(pids: &[u32]) {
    for &pid in pids {
        // SAFETY: the handle is closed after use.
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(process, 1);
                let _ = CloseHandle(process);
            }
        }
    }
}

/// The ways `close_running` tries, in order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Close {
    Tray,
    Window,
    End,
}

/// Close RustCord running from `dir`: asked politely first (so it saves its
/// settings), through its tray window and then its window (versions before
/// 0.4.41), then ended. True once none is left.
pub fn close_running(dir: &Path) -> bool {
    for (step, wait) in [(Close::Tray, 20), (Close::Window, 20), (Close::End, 20)] {
        let pids = running_from(dir);
        if pids.is_empty() {
            return true;
        }
        match step {
            Close::Tray => {
                if !ask_to_quit(&pids) {
                    continue;
                }
            }
            Close::Window => close_windows(&pids),
            Close::End => end_processes(&pids),
        }
        for _ in 0..wait {
            if running_from(dir).is_empty() {
                // (Windows lets go of the .exe a moment after the process ends.)
                std::thread::sleep(std::time::Duration::from_millis(150));
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    }
    running_from(dir).is_empty()
}

/// Delete what RustCord saved for this user: settings and cache (the
/// `RustCord` folders under %APPDATA% and %LOCALAPPDATA%, and its registry
/// key) and the Discord logins in Windows' Credential Manager.
pub fn delete_user_data() {
    let root = |var: &str| std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    let (roaming, local) = (root("APPDATA"), root("LOCALAPPDATA"));
    // (Read before the folders that say which accounts there are go.)
    let accounts = saved_accounts(roaming.as_deref(), local.as_deref());
    for dir in [&roaming, &local].into_iter().flatten() {
        for name in [DATA_APP, APP] {
            let _ = std::fs::remove_dir_all(dir.join(name));
        }
    }
    // The logins belong to the real Windows profile: when %APPDATA% points
    // somewhere else (a sandbox, a test), they aren't this run's to delete.
    if let (Some(roaming), Some(real)) = (roaming, known_folder(&FOLDERID_RoamingAppData)) {
        if same_path(&roaming, &real) {
            // SAFETY: removes only RustCord's own key.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(SETTINGS_KEY));
            }
            for name in accounts.into_iter().map(login_name).chain([LEGACY_LOGIN.to_string()]) {
                // SAFETY: a valid, NUL-terminated name. (One that isn't
                // there just isn't found.)
                unsafe {
                    let _ = CredDeleteW(&HSTRING::from(name), CRED_TYPE_GENERIC, 0);
                }
            }
        }
    }
}

/// The Discord ids of the accounts RustCord saved on this PC (its logins are
/// named after them): those in its account list, and those with a folder
/// of their own.
fn saved_accounts(roaming: Option<&Path>, local: Option<&Path>) -> Vec<u64> {
    // (Where RustCord keeps its config and cache: see `config_dir` in
    // apps/rustcord/src/accounts.rs and `cache_root` in cache.rs.)
    let mut ids = Vec::new();
    for name in [DATA_APP, APP] {
        let config = roaming.map(|r| r.join(name).join(name).join("config"));
        let cache = local.map(|l| l.join(name).join(name).join("cache"));
        if let Some(list) = config.as_ref().and_then(|c| std::fs::read_to_string(c.join("accounts.json")).ok()) {
            ids.extend(account_ids(&list));
        }
        for folder in [config, cache].into_iter().flatten() {
            if let Ok(accounts) = std::fs::read_dir(folder.join("accounts")) {
                ids.extend(accounts.flatten().filter_map(|a| a.file_name().to_str()?.parse::<u64>().ok()));
            }
        }
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The ids in RustCord's accounts.json: Discord ids are its only long runs
/// of digits. (Anything else that looks like one names a login that isn't
/// there.)
fn account_ids(list: &str) -> impl Iterator<Item = u64> + '_ {
    list.split(|c: char| !c.is_ascii_digit()).filter(|run| (15..=20).contains(&run.len())).filter_map(|run| run.parse().ok())
}

/// Log every saved account out at Discord (so their tokens stop working)
/// with `rustcord.exe --logout-all` from the install in `dir`. Waits up to
/// 20 seconds; a PC that is offline just keeps going.
pub fn log_out_everywhere(dir: &Path) {
    let exe = dir.join(EXE);
    if !exe.is_file() {
        return;
    }
    let Ok(mut child) = std::process::Command::new(&exe).arg("--logout-all").spawn() else {
        return;
    };
    for _ in 0..80 {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let _ = child.kill();
}

/// Where the uninstaller copies itself to remove the install folder (it
/// can't remove the folder it runs from): %TEMP%, named after the process
/// that made the copy.
pub fn temp_uninstaller() -> PathBuf {
    std::env::temp_dir().join(format!("rustcord-uninstall-{}.exe", std::process::id()))
}

/// Delete the copies earlier uninstalls left in %TEMP%. (A program can't
/// delete its own file while it runs, so each stays until the next setup
/// or uninstall; one still running is left alone, as it can't be deleted.)
pub fn remove_old_uninstallers() {
    let Ok(list) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let me = std::env::current_exe().ok();
    for file in list.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        let path = file.path();
        if name.starts_with("rustcord-uninstall-") && name.ends_with(".exe") && me.as_deref().is_none_or(|me| !same_path(me, &path)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Let the user pick a folder, starting at `start` (or the nearest folder
/// above it that exists).
pub fn pick_folder(owner: HWND, start: &Path) -> Option<PathBuf> {
    // SAFETY: plain COM calls; the returned string is copied, then freed.
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(tr("Where should QuizCord be installed?")));
        if let Some(existing) = start.ancestors().find(|p| p.is_dir()) {
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(existing.as_os_str()), None) {
                let _ = dialog.SetFolder(&item);
            }
        }
        dialog.Show(owner).ok()?;
        let name = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_pre_releases_are_ordered() {
        assert!(older("0.9.2", "0.10") && older("0.4.49", "0.4.50"));
        assert!(older("0.4.49", "0.4.50-beta.1") && older("0.4.50-beta.1", "0.4.50"));
        assert!(older("0.4.50-beta.9", "0.4.50-beta.10") && older("0.4.50-alpha", "0.4.50-beta"));
        assert!(!older("0.4.50-beta.1", "0.4.50-beta.1") && !older("0.4.50", "0.4.50-beta.1"));
    }

    #[test]
    fn saved_logins_are_found_by_their_accounts() {
        let list = r#"{"list":[{"id":"123456789012345678","username":"a","global_name":null,"avatar":"a_0f3e"},{"id":98765432109876543,"username":"b2024"}],"active":"123456789012345678"}"#;
        let mut ids: Vec<u64> = account_ids(list).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids, [98765432109876543, 123456789012345678]);
        assert_eq!(login_name(ids[0]), "discord-token:98765432109876543.RustCord");
    }

    #[test]
    fn the_sign_in_entry_is_matched_to_its_install() {
        let dir = Path::new(r"C:\Users\A B\AppData\Local\Programs\RustCord");
        let exe = started_program(r#""C:\Users\A B\AppData\Local\Programs\RustCord\rustcord.exe" --start-minimized"#).unwrap();
        assert!(same_path(&exe, &dir.join(EXE)));
        let other = started_program(r"D:\RustCord\rustcord.exe").unwrap();
        assert!(!same_path(&other, &dir.join(EXE)));
        assert_eq!(started_program(r#""C:\RustCord"#), None);
    }

    #[test]
    fn a_running_rustcord_is_found_and_closed() {
        // Any program will do as "rustcord.exe": this one waits 30 seconds
        // and has no window, so closing it comes down to ending it.
        let dir = std::env::temp_dir().join(format!("rustcord-setup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let system = known_folder(&windows::Win32::UI::Shell::FOLDERID_System).unwrap();
        std::fs::copy(system.join("PING.EXE"), dir.join(EXE)).unwrap();
        assert!(running_from(&dir).is_empty());
        let mut child = std::process::Command::new(dir.join(EXE)).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(running_from(&dir), [child.id()]);
        assert!(close_running(&dir));
        assert!(child.try_wait().unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
