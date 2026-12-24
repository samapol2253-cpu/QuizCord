//! Running game detection (Settings → Experimental, off by default), as in
//! Discord's desktop app: the programs running on this computer are matched
//! against Discord's list of detectable games and the games added in
//! Settings → Registered Games, and the game found shows as "Playing …" in
//! your presence (when Share my activity is on).
//!
//! Discord's list is the one its apps download (Discord web as well, though
//! a browser can't see programs): `detectables/games-v1.json` from Discord's
//! CDN, asked for again at most once a day, with its ETag. Discord web never
//! asks the API for `/applications/detectable`, and neither does RustCord.
//! RustCord keeps only this system's executables from the list, in a small
//! file in the cache folder, and looks at the running programs every
//! [`SCAN_EVERY`] on a thread of its own. While the experiment is off there
//! is no thread, no download and no file written.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Where Discord's apps download the list from.
pub const LIST_URL: &str = "https://cdn.discordapp.com/detectables/games-v1.json";
/// The most of it that is read (it is a few megabytes).
pub const LIST_MAX_BYTES: usize = 64 << 20;
/// How long a downloaded list is used before it's asked for again (Discord's
/// `detectableGamesTtl`).
const LIST_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// A download that didn't arrive is asked for again after this long.
const LIST_RETRY: Duration = Duration::from_secs(60 * 60);
/// How often the running programs are looked at.
const SCAN_EVERY: Duration = Duration::from_secs(15);
/// The cache folder's copy of the list (this system's executables only).
const LIST_FILE: &str = "detectable-games.tsv";
/// The config folder's Registered Games.
const GAMES_FILE: &str = "games.json";
/// The list file's first line starts with this.
const LIST_HEADER: &str = "RustCord detectable games";

/// Discord's name for this system in the list's executables.
const OS: &str = if cfg!(windows) {
    "win32"
} else if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};

/// The game being played now.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub name: String,
    /// Discord's ID for the game, when it's in Discord's list.
    pub application_id: Option<String>,
    /// The program's file name, lowercase.
    pub exe: String,
    /// When RustCord first saw it running (Unix milliseconds).
    pub since_ms: u64,
}

impl Playing {
    /// The game as a presence activity, as Discord's desktop app sends a
    /// detected game: "Playing <name>", since when, and its application.
    pub fn activity(&self) -> serde_json::Value {
        let mut a = serde_json::json!({ "type": 0, "name": self.name, "timestamps": { "start": self.since_ms } });
        if let Some(id) = &self.application_id {
            a["application_id"] = id.clone().into();
        }
        a
    }
}

/// A game in Registered Games: added by hand ("Add it!"), or one of
/// Discord's list that was detected here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registered {
    /// The program's file name, lowercase ("mygame.exe").
    pub exe: String,
    /// The name it shows as ("Playing My Game").
    pub name: String,
    /// Discord's ID for it, when it's in Discord's list (such a game is
    /// matched by the list, and this entry only holds its switch).
    pub application_id: Option<String>,
    /// Not detected (its switch in Registered Games is off).
    pub off: bool,
}

/// The Registered Games, from the config folder (none when there's no file).
fn load_registered() -> Vec<Registered> {
    let Some(path) = crate::paths::config_dir().map(|d| d.join(GAMES_FILE)) else { return Vec::new() };
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Save the Registered Games (after a change).
fn save_registered(games: &[Registered]) {
    let Some(dir) = crate::paths::config_dir() else { return };
    if let Ok(json) = serde_json::to_vec_pretty(games) {
        let _ = write_replacing(&dir.join(GAMES_FILE), &json);
    }
}

/// Write a file whole, through a temporary one, so a crash never leaves half of it.
fn write_replacing(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let partial = path.with_extension("partial");
    let written = std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, path));
    if let Err(e) = &written {
        let _ = std::fs::remove_file(&partial);
        log::warn!("games: couldn't write {} ({e})", path.display());
    }
    written
}

fn unix_now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

// ---- Discord's list ---------------------------------------------------------

/// Discord's list, as RustCord keeps it: this system's games in one text, a
/// line each ("id\tname\texecutable\t…", the executables lowercase with `/`
/// between folders), and the executables sorted by file name.
#[derive(Debug, Default)]
struct Catalog {
    text: String,
    exes: Vec<Exe>,
    games: usize,
}

/// An executable in [`Catalog::text`]: where it is, and where its game's line starts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Exe {
    at: u32,
    len: u32,
    line: u32,
}

/// The part of a list entry RustCord reads (the rest is skipped unread).
#[derive(Deserialize)]
struct Detectable {
    id: String,
    name: String,
    #[serde(default)]
    executables: Vec<Executable>,
}

#[derive(Deserialize)]
struct Executable {
    #[serde(default)]
    os: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    is_launcher: bool,
    /// Needed on the program's command line, which RustCord doesn't read:
    /// such an executable is left out rather than matched too often.
    #[serde(default)]
    arguments: Option<String>,
}

/// An executable's file name (after its last `/`).
fn file_name(exe: &str) -> &str {
    exe.rsplit('/').next().unwrap_or(exe)
}

/// A program's path in the list's form: lowercase, `/` between folders.
fn list_form(path: &str) -> String {
    path.to_lowercase().replace('\\', "/")
}

/// Whether `path` (in the list's form) is `exe`: it ends with it, at a folder boundary.
fn path_is(path: &str, exe: &str) -> bool {
    path.len() >= exe.len() && path.ends_with(exe) && (path.len() == exe.len() || path.as_bytes()[path.len() - exe.len() - 1] == b'/')
}

/// Names and executables become one line of the list file: no tabs or line breaks in them.
fn tsv_field(s: &str) -> String {
    s.replace(['\t', '\r', '\n'], " ")
}

impl Catalog {
    /// Discord's list (its JSON), keeping this system's games: entries are
    /// read one at a time, so the whole list is never held parsed.
    fn from_discord(json: &[u8]) -> serde_json::Result<Self> {
        struct Entries<'a>(&'a mut Catalog);
        impl<'de> serde::de::Visitor<'de> for Entries<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("Discord's list of detectable games")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(game) = seq.next_element::<Detectable>()? {
                    self.0.add(game);
                }
                Ok(())
            }
        }
        let mut catalog = Catalog::default();
        let mut de = serde_json::Deserializer::from_slice(json);
        serde::Deserializer::deserialize_seq(&mut de, Entries(&mut catalog))?;
        de.end()?;
        catalog.text.shrink_to_fit();
        catalog.sort();
        Ok(catalog)
    }

    fn add(&mut self, game: Detectable) {
        let line = self.text.len() as u32;
        let mut kept = false;
        for e in game.executables.iter().filter(|e| e.os == OS && !e.is_launcher && e.arguments.is_none() && !e.name.is_empty()) {
            if !kept {
                self.text.push_str(&tsv_field(&game.id));
                self.text.push('\t');
                self.text.push_str(&tsv_field(&game.name));
                kept = true;
            }
            self.text.push('\t');
            let at = self.text.len();
            self.text.push_str(&tsv_field(&list_form(&e.name)));
            self.exes.push(Exe { at: at as u32, len: (self.text.len() - at) as u32, line });
        }
        if kept {
            self.text.push('\n');
            self.games += 1;
        }
    }

    fn exe(&self, e: &Exe) -> &str {
        &self.text[e.at as usize..(e.at + e.len) as usize]
    }

    fn sort(&mut self) {
        let mut exes = std::mem::take(&mut self.exes);
        exes.sort_by(|a, b| file_name(self.exe(a)).cmp(file_name(self.exe(b))));
        exes.shrink_to_fit();
        self.exes = exes;
    }

    /// The list file: a first line (header, ETag, when it was downloaded), then the games.
    fn to_tsv(&self, etag: Option<&str>, fetched: u64) -> String {
        format!("{LIST_HEADER}\t{}\t{fetched}\n{}", tsv_field(etag.unwrap_or("")), self.text)
    }

    /// The list file back: the list, its ETag, and when it was downloaded (Unix seconds).
    fn from_tsv(mut file: String) -> Option<(Self, Option<String>, u64)> {
        let head_len = file.find('\n')? + 1;
        let head: String = file.drain(..head_len).collect();
        let mut head = head.trim_end().split('\t');
        if head.next()? != LIST_HEADER {
            return None;
        }
        let etag = head.next().filter(|e| !e.is_empty()).map(String::from);
        let fetched = head.next()?.parse().ok()?;
        let mut catalog = Catalog { text: file, ..Default::default() };
        let mut line = 0;
        for l in catalog.text.split_inclusive('\n') {
            let mut at = line;
            let before = catalog.exes.len();
            for (i, field) in l.trim_end_matches('\n').split('\t').enumerate() {
                if i >= 2 && !field.is_empty() {
                    catalog.exes.push(Exe { at: at as u32, len: field.len() as u32, line: line as u32 });
                }
                at += field.len() + 1;
            }
            catalog.games += usize::from(catalog.exes.len() > before);
            line += l.len();
        }
        catalog.sort();
        Some((catalog, etag, fetched))
    }

    fn len(&self) -> usize {
        self.games
    }

    /// The game a running program is, (Discord's ID, name): by its file name
    /// (lowercase), asking for its whole path (in the list's form) only when
    /// an executable of that name names folders too.
    fn find(&self, name: &str, path: &mut impl FnMut() -> Option<String>) -> Option<(&str, &str)> {
        let from = self.exes.partition_point(|e| file_name(self.exe(e)) < name);
        let mut full: Option<Option<String>> = None;
        for e in self.exes[from..].iter().take_while(|e| file_name(self.exe(e)) == name) {
            let exe = self.exe(e);
            if exe.len() == name.len() || full.get_or_insert_with(&mut *path).as_deref().is_some_and(|p| path_is(p, exe)) {
                let mut fields = self.text[e.line as usize..].splitn(3, '\t');
                return Some((fields.next()?, fields.next()?));
            }
        }
        None
    }
}

/// The cache folder's copy of the list.
fn list_path() -> Option<PathBuf> {
    crate::paths::cache_dir().map(|d| d.join(LIST_FILE))
}

/// The saved list, its ETag and when it was downloaded (nothing saved: an empty list, never).
fn load_list() -> (Catalog, Option<String>, u64) {
    let file = list_path().and_then(|p| std::fs::read_to_string(p).ok());
    file.and_then(Catalog::from_tsv).unwrap_or_default()
}

/// Discord's answer to the list request: the new list (saved in the cache
/// folder) or, when it hasn't changed (304), the saved one kept another day.
/// Runs on a blocking thread: the list is several megabytes of JSON.
pub fn save_list(answer: Option<(&[u8], Option<&str>)>) -> Result<usize, String> {
    let path = list_path().ok_or("no cache folder")?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let fetched = unix_now().as_secs();
    let (catalog, etag) = match answer {
        Some((json, etag)) => (Catalog::from_discord(json).map_err(|e| format!("Discord's list didn't read: {e}"))?, etag.map(String::from)),
        // (Not changed, but the saved list is gone, say the cache folder was
        // cleared: nothing to keep. The next try asks without the ETag.)
        None => {
            let (catalog, etag, _) = std::fs::read_to_string(&path).ok().and_then(Catalog::from_tsv).ok_or("the saved list is gone")?;
            (catalog, etag)
        }
    };
    // (A list that couldn't be saved is a failed try: asked for again an
    // hour later, not at once.)
    write_replacing(&path, catalog.to_tsv(etag.as_deref(), fetched).as_bytes()).map_err(|e| format!("couldn't save the list: {e}"))?;
    let games = catalog.len();
    drop(catalog);
    crate::diagnostics::release_this_threads_memory();
    Ok(games)
}

// ---- The running programs -----------------------------------------------------

/// A running program.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Program {
    /// Its file name as it is, without the extension (a name to start from).
    pub title: String,
    /// Its file name, lowercase.
    pub exe: String,
}

/// One running process: its file name (lowercase), and how to get its path.
struct Process {
    name: String,
    /// The path, when listing the processes gave it.
    path: Option<String>,
    pid: u32,
}

/// Whether the game was switched off in Registered Games.
fn switched_off(games: &[Registered], exe: &str, application_id: Option<&str>) -> bool {
    games.iter().any(|g| g.off && if g.application_id.is_some() { g.application_id.as_deref() == application_id } else { g.exe == exe })
}

/// The game running now: the one already playing while it runs, else the
/// first program that is a game added by hand or one in Discord's list.
fn scan(catalog: &Catalog, games: &[Registered], before: Option<&Playing>) -> Option<Playing> {
    let processes = os::processes();
    let still = |b: &&Playing| processes.iter().any(|p| p.name == b.exe) && !switched_off(games, &b.exe, b.application_id.as_deref());
    if let Some(b) = before.filter(still) {
        return Some(b.clone());
    }
    let since_ms = unix_now().as_millis() as u64;
    for p in &processes {
        if let Some(g) = games.iter().find(|g| g.application_id.is_none() && g.exe == p.name) {
            if g.off {
                continue;
            }
            return Some(Playing { name: g.name.clone(), application_id: None, exe: p.name.clone(), since_ms });
        }
        let mut path = || p.path.as_deref().map(list_form).or_else(|| os::path(p.pid).map(|s| list_form(&s)));
        if let Some((id, name)) = catalog.find(&p.name, &mut path) {
            if switched_off(games, &p.name, Some(id)) {
                continue;
            }
            return Some(Playing { name: name.to_string(), application_id: Some(id.to_string()), exe: p.name.clone(), since_ms });
        }
    }
    None
}

/// Folders whose programs are the system's own, never games (in the list's form).
fn system_folders() -> Vec<String> {
    if cfg!(windows) {
        std::env::var("SystemRoot").map(|root| vec![format!("{}/", list_form(&root))]).unwrap_or_default()
    } else if cfg!(target_os = "macos") {
        ["/system/", "/usr/libexec/", "/usr/sbin/", "/sbin/"].map(String::from).to_vec()
    } else {
        ["/usr/sbin/", "/sbin/", "/usr/libexec/", "/usr/lib/systemd/", "/lib/systemd/"].map(String::from).to_vec()
    }
}

/// The running programs, each once, by name (for "Add it!"): the system's
/// own and the ones whose path can't be read (protected ones) left out.
fn programs() -> Vec<Program> {
    let system = system_folders();
    let mut out: Vec<Program> = os::processes()
        .into_iter()
        .filter_map(|p| {
            let path = p.path.or_else(|| os::path(p.pid))?;
            let form = list_form(&path);
            if p.name.is_empty() || system.iter().any(|s| form.starts_with(s.as_str())) {
                return None;
            }
            // (The file name as it is, for a name to start from.)
            let shown = file_name(&path.replace('\\', "/")).to_string();
            let title = shown.rsplit_once('.').map_or(shown.as_str(), |(stem, _)| stem).to_string();
            Some(Program { title, exe: p.name })
        })
        .collect();
    out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then_with(|| a.exe.cmp(&b.exe)));
    out.dedup_by(|a, b| a.exe == b.exe);
    out
}

#[cfg(windows)]
mod os {
    use super::Process;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};

    /// The running processes by file name (Windows gives no paths here).
    pub fn processes() -> Vec<Process> {
        let me = std::process::id();
        let mut out = Vec::new();
        // SAFETY: a process snapshot (TH32CS_SNAPPROCESS) walked with a
        // correctly sized entry, then closed.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return out;
            }
            let mut e: PROCESSENTRY32W = std::mem::zeroed();
            e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut more = Process32FirstW(snap, &mut e);
            while more != 0 {
                if e.th32ProcessID != 0 && e.th32ProcessID != me {
                    let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                    out.push(Process { name: String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase(), path: None, pid: e.th32ProcessID });
                }
                more = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        out
    }

    /// A process's whole path (asked for only when a game's executable
    /// names folders, and for "Add it!").
    pub fn path(pid: u32) -> Option<String> {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: the handle is checked, used for this query only, and
        // closed; Windows is told the buffer's size and writes `len` back.
        let ok = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
            CloseHandle(h);
            ok
        };
        ok.then(|| String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::Process;

    /// The running processes this user may look at, with their paths (`/proc/<pid>/exe`).
    pub fn processes() -> Vec<Process> {
        let me = std::process::id();
        let Ok(dir) = std::fs::read_dir("/proc") else { return Vec::new() };
        dir.flatten()
            .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
            .filter(|&pid| pid != me)
            .filter_map(|pid| {
                let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?.to_string_lossy().into_owned();
                // (A program replaced while running reads "… (deleted)".)
                let path = path.strip_suffix(" (deleted)").unwrap_or(&path).to_string();
                Some(Process { name: super::file_name(&path).to_lowercase(), path: Some(path), pid })
            })
            .collect()
    }

    pub fn path(_pid: u32) -> Option<String> {
        None
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Process;

    /// The running processes this user may look at, with their paths
    /// (libproc: no program is started for it).
    pub fn processes() -> Vec<Process> {
        let me = std::process::id();
        // SAFETY: a null buffer asks for the count only.
        let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Vec::new();
        }
        // Room for processes started in between.
        let mut pids = vec![0 as libc::pid_t; count as usize + 64];
        let bytes = (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int;
        // SAFETY: the buffer is `bytes` long and libproc is told so.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        pids.truncate(n.max(0) as usize);
        let mut out = Vec::new();
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        for pid in pids.into_iter().filter(|&p| p > 0 && p as u32 != me) {
            // SAFETY: the buffer is PROC_PIDPATHINFO_MAXSIZE bytes and libproc is told so.
            let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
            if len > 0 {
                let path = String::from_utf8_lossy(&buf[..(len as usize).min(buf.len())]).into_owned();
                out.push(Process { name: super::file_name(&path).to_lowercase(), path: Some(path), pid: pid as u32 });
            }
        }
        out
    }

    pub fn path(_pid: u32) -> Option<String> {
        None
    }
}

/// Elsewhere: no programs are seen.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod os {
    use super::Process;

    pub fn processes() -> Vec<Process> {
        Vec::new()
    }

    pub fn path(_pid: u32) -> Option<String> {
        None
    }
}

// ---- The detection thread ---------------------------------------------------------

/// What RustCord asks the detection thread.
enum Ask {
    /// The Registered Games changed.
    Games(Vec<Registered>),
    /// Discord's list was downloaded again (or found unchanged): read it.
    Reload,
    /// List the running programs (for "Add it!").
    Programs,
}

/// What the detection thread tells RustCord.
enum Report {
    /// The game being played now changed (None: none).
    Playing(Option<Playing>),
    /// Discord's list is missing or a day old: download it (sending this ETag).
    ListDue(Option<String>),
    /// The running programs.
    Programs(Vec<Program>),
}

/// The detection thread, while the experiment is on. Dropping it ends the thread.
struct Detector {
    asks: mpsc::Sender<Ask>,
    reports: mpsc::Receiver<Report>,
}

impl Detector {
    fn start(games: Vec<Registered>, ctx: eframe::egui::Context) -> Option<Self> {
        let (asks, asked) = mpsc::channel();
        let (report, reports) = mpsc::channel();
        let tell = move |r: Report| {
            let _ = report.send(r);
            ctx.request_repaint();
        };
        std::thread::Builder::new().name("game detection".into()).spawn(move || run(&asked, tell, games)).ok()?;
        Some(Self { asks, reports })
    }

    fn ask(&self, ask: Ask) {
        let _ = self.asks.send(ask);
    }
}

fn run(asked: &mpsc::Receiver<Ask>, tell: impl Fn(Report), mut games: Vec<Registered>) {
    let (mut catalog, mut etag, mut fetched) = load_list();
    let can_save = list_path().is_some();
    let mut asked_for_list: Option<Instant> = None;
    let mut playing: Option<Playing> = None;
    loop {
        // Discord's list, once a day (a download that didn't come is asked
        // for again an hour later).
        let old = unix_now().saturating_sub(Duration::from_secs(fetched)) >= LIST_TTL;
        if can_save && old && asked_for_list.is_none_or(|at| at.elapsed() >= LIST_RETRY) {
            asked_for_list = Some(Instant::now());
            // (The ETag only with the list still saved: the cache folder may
            // have been cleared since, and "not changed" would leave nothing.)
            let saved = list_path().is_some_and(|p| p.is_file());
            tell(Report::ListDue(etag.clone().filter(|_| saved)));
        }
        let now = scan(&catalog, &games, playing.as_ref());
        if now != playing {
            playing = now;
            tell(Report::Playing(playing.clone()));
        }
        match asked.recv_timeout(SCAN_EVERY) {
            Ok(Ask::Games(g)) => games = g,
            Ok(Ask::Reload) => {
                (catalog, etag, fetched) = load_list();
                asked_for_list = None;
                crate::diagnostics::release_this_threads_memory();
            }
            Ok(Ask::Programs) => tell(Report::Programs(programs())),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

// ---- In the app -------------------------------------------------------------------

/// Game detection's side in the app: the thread while the experiment is
/// on, and what it found.
#[derive(Default)]
pub struct Games {
    detector: Option<Detector>,
    /// Detection was started (the experiment is on).
    pub on: bool,
    pub registered: Vec<Registered>,
    pub playing: Option<Playing>,
    /// The running programs for "Add it!" (None until the thread answers).
    pub programs: Option<Vec<Program>>,
    /// "Add it!" is open: the program picked, and the name typed.
    pub adding: Option<(Option<String>, String)>,
    /// The detected game last put in your presence (None: nothing yet this session).
    pub sent: Option<Option<serde_json::Value>>,
}

/// What [`Games::poll`] found.
#[derive(Default)]
pub struct Polled {
    /// The game being played changed.
    pub playing: bool,
    /// Discord's list is due: download it, sending this ETag.
    pub list_due: Option<Option<String>>,
}

impl Games {
    pub fn start(&mut self, ctx: &eframe::egui::Context) {
        self.on = true;
        self.registered = load_registered();
        self.detector = Detector::start(self.registered.clone(), ctx.clone());
    }

    /// Switched off: the thread ends, and the game it found is forgotten
    /// (what went into your presence is kept, to be cleared).
    pub fn stop(&mut self) {
        *self = Self { sent: self.sent.take(), ..Self::default() };
    }

    /// What the thread said since the last look.
    pub fn poll(&mut self) -> Polled {
        let mut out = Polled::default();
        let Some(d) = &self.detector else { return out };
        for r in d.reports.try_iter() {
            match r {
                Report::Playing(p) => {
                    self.playing = p;
                    out.playing = true;
                }
                Report::ListDue(etag) => out.list_due = Some(etag),
                Report::Programs(p) => self.programs = Some(p),
            }
        }
        // A game of Discord's list played here for the first time joins
        // Registered Games, where it can be switched off (as in Discord's app).
        if let Some(p) = self.playing.as_ref().filter(|_| out.playing) {
            if p.application_id.is_some() && !self.registered.iter().any(|g| g.application_id == p.application_id) {
                self.registered.insert(0, Registered { exe: p.exe.clone(), name: p.name.clone(), application_id: p.application_id.clone(), off: false });
                self.changed();
            }
        }
        out
    }

    /// The Registered Games changed: saved, and the thread told.
    pub fn changed(&mut self) {
        save_registered(&self.registered);
        if let Some(d) = &self.detector {
            d.ask(Ask::Games(self.registered.clone()));
        }
    }

    /// Discord's list was saved again: the thread reads it.
    pub fn list_saved(&self) {
        if let Some(d) = &self.detector {
            d.ask(Ask::Reload);
        }
    }

    /// "Add it!": the running programs are listed.
    pub fn ask_programs(&mut self) {
        self.programs = None;
        if let Some(d) = &self.detector {
            d.ask(Ask::Programs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
        {"id": "1", "name": "Solo Game", "aliases": ["Solo"], "executables": [
            {"os": "win32", "name": "solo.exe", "is_launcher": false},
            {"os": "linux", "name": "solo", "is_launcher": false},
            {"os": "darwin", "name": "solo.app/contents/macos/solo", "is_launcher": false}]},
        {"id": "2", "name": "Deep Game", "executables": [
            {"os": "win32", "name": "deep/bin/game.exe", "is_launcher": false},
            {"os": "linux", "name": "deep/bin/game", "is_launcher": false},
            {"os": "darwin", "name": "deep/bin/game", "is_launcher": false}]},
        {"id": "3", "name": "A Launcher", "executables": [
            {"os": "win32", "name": "launcher.exe", "is_launcher": true},
            {"os": "linux", "name": "launcher", "is_launcher": true},
            {"os": "darwin", "name": "launcher", "is_launcher": true}]},
        {"id": "4", "name": "Picky Game", "executables": [
            {"os": "win32", "name": "game.exe", "is_launcher": false, "arguments": "--picky"},
            {"os": "linux", "name": "game", "is_launcher": false, "arguments": "--picky"},
            {"os": "darwin", "name": "game", "is_launcher": false, "arguments": "--picky"}]},
        {"id": "5", "name": "Elsewhere", "executables": [{"os": "nintendo", "name": "x.exe"}]}
    ]"#;

    fn exe(name: &str) -> String {
        if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_string()
        }
    }

    /// The list keeps this system's games, launchers and argument-only
    /// executables left out, and matches by file name, a folder-naming
    /// executable by its path's end only.
    #[test]
    fn the_list_matches_programs() {
        let catalog = Catalog::from_discord(LIST.as_bytes()).unwrap();
        assert_eq!(catalog.len(), 2, "{catalog:?}");
        let no_path = &mut || None;
        if cfg!(target_os = "macos") {
            let mut solo = || Some("/applications/solo.app/contents/macos/solo".to_string());
            assert_eq!(catalog.find("solo", &mut solo), Some(("1", "Solo Game")));
        } else {
            assert_eq!(catalog.find(&exe("solo"), no_path), Some(("1", "Solo Game")));
        }
        assert_eq!(catalog.find(&exe("launcher"), no_path), None);
        // "game" names folders: the path decides.
        assert_eq!(catalog.find(&exe("game"), no_path), None);
        let mut deep = || Some(format!("c:/games/deep/bin/{}", exe("game")));
        assert_eq!(catalog.find(&exe("game"), &mut deep), Some(("2", "Deep Game")));
        let mut elsewhere = || Some(format!("c:/games/notdeep/bin/{}", exe("game")));
        assert_eq!(catalog.find(&exe("game"), &mut elsewhere), None);
        assert!(path_is("c:/x/deep/bin/game.exe", "deep/bin/game.exe"));
        assert!(!path_is("c:/x/undeep/bin/game.exe", "deep/bin/game.exe"));
        assert_eq!(list_form(r"C:\Games\Deep\Bin\Game.exe"), "c:/games/deep/bin/game.exe");
    }

    /// The list file reads back as it was written, ETag and age included,
    /// and a file that isn't one reads as nothing.
    #[test]
    fn the_list_file_reads_back() {
        let catalog = Catalog::from_discord(LIST.as_bytes()).unwrap();
        let tsv = catalog.to_tsv(Some("\"abc\""), 1_700_000_000);
        let (back, etag, fetched) = Catalog::from_tsv(tsv).expect("a list file");
        assert_eq!((&back.text, &back.exes, back.games, etag.as_deref(), fetched), (&catalog.text, &catalog.exes, 2, Some("\"abc\""), 1_700_000_000));
        assert!(Catalog::from_tsv("something else\t1\t2\n".into()).is_none());
        assert!(Catalog::from_discord(b"{\"not\": \"a list\"}").is_err());
    }

    /// A game switched off stays undetected: one added by hand by its
    /// program, one of Discord's list by its ID.
    #[test]
    fn switched_off_games_are_skipped() {
        let by_hand = Registered { exe: "mine.exe".into(), name: "Mine".into(), application_id: None, off: true };
        let listed = Registered { exe: "game.exe".into(), name: "Deep Game".into(), application_id: Some("2".into()), off: true };
        let games = [by_hand, listed];
        assert!(switched_off(&games, "mine.exe", None));
        assert!(switched_off(&games, "other.exe", Some("2")));
        assert!(!switched_off(&games, "game.exe", Some("3")), "another game with the same program name");
        assert!(!switched_off(&games, "solo.exe", None));
    }

    /// A detected game goes out as Discord's desktop app sends one.
    #[test]
    fn a_game_is_an_activity() {
        let p = Playing { name: "Deep Game".into(), application_id: Some("2".into()), exe: "game.exe".into(), since_ms: 5 };
        assert_eq!(p.activity(), serde_json::json!({ "type": 0, "name": "Deep Game", "application_id": "2", "timestamps": { "start": 5 } }));
        let own = Playing { application_id: None, ..p };
        assert!(own.activity().get("application_id").is_none());
    }
}
