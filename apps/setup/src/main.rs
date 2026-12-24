//! RustCordSetup.exe: installs RustCord for the current user.
//!
//! Double-click it for a window that asks where to install, whether to add a
//! desktop shortcut and whether RustCord should keep itself up to date, shows
//! its progress and offers to start it; or run it from a script:
//!   RustCordSetup.exe /S [--dir <folder>] [--no-desktop] [--no-launch]
//!                        [--auto-update | --no-auto-update]
//! Running it again over an existing install updates it. The window closes a
//! running RustCord first; a silent update leaves it open, and the new
//! version starts the next time RustCord does.
//!
//! The programs it installs are in a ZIP archive appended to this file by
//! rustcord-pack (build-installer.cmd runs it), as in a self-extracting ZIP:
//! any ZIP tool opens the installer and shows what it would install.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("QuizCord's installer is for Windows.");
}

#[cfg(windows)]
mod setup {
    use rustcord_setup::*;
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};

    /// The programs to install, in the archive at the end of this file.
    #[derive(Clone)]
    struct Payload {
        file: PathBuf,
        rustcord: archive::Entry,
        uninstaller: archive::Entry,
        /// ANGLE DLLs (OpenGL ES over Direct3D 11 / WARP), when packed.
        angle: Vec<archive::Entry>,
        /// RustCord's font for this window, when it was packed too.
        fonts: Vec<archive::Entry>,
    }

    impl Payload {
        fn open() -> Result<Self, String> {
            let file = std::env::current_exe().map_err(|e| e.to_string())?;
            let entries = archive::entries(&file).map_err(|e| trf("This installer couldn't read itself ({e}). Download it again.", &[("e", &e.to_string())]))?;
            let find = |name: &str| entries.iter().find(|e| e.name == name).cloned();
            let (Some(rustcord), Some(uninstaller)) = (find(EXE), find(UNINSTALLER)) else {
                return Err(tr("This installer has no QuizCord inside it. Build it with build-installer.cmd, which packs QuizCord and the uninstaller into it.").into());
            };
            let angle = ANGLE_FILES.iter().filter_map(|f| find(f)).collect();
            let fonts = FONT_FILES.iter().filter_map(|f| find(&format!("fonts/{f}"))).collect();
            Ok(Self { file, rustcord, uninstaller, angle, fonts })
        }

        /// The packed fonts' files (none if any is missing or damaged).
        fn font_files(&self) -> Vec<Vec<u8>> {
            let read = |entry: &archive::Entry| {
                let mut data = Vec::with_capacity(entry.size.min(4 << 20) as usize);
                archive::Reader::open(&self.file, entry).and_then(|mut r| r.read_to_end(&mut data)).ok().map(|_| data)
            };
            self.fonts.iter().map(read).collect::<Option<Vec<_>>>().unwrap_or_default()
        }

        /// The programs' size once installed, in bytes.
        fn size(&self) -> u64 {
            self.rustcord.size + self.uninstaller.size + self.angle.iter().map(|e| e.size).sum::<u64>()
        }
    }

    enum Failure {
        Cancelled,
        Error(String),
    }

    /// An install in progress, shared between the thread doing it and the window.
    #[derive(Default)]
    struct Job {
        /// 0 to 1000.
        progress: AtomicU32,
        cancel: AtomicBool,
        result: Mutex<Option<Result<(), Failure>>>,
    }

    /// Unpack `entry` of the archive in `archive` to `path`, moving the job's
    /// progress from `from` to `to`.
    /// The file is written next to `path` first and swapped in when complete,
    /// so a failure leaves the installed one as it was. A file that is in use
    /// (RustCord is running) can't be replaced but can be renamed: it is moved
    /// aside as `.old` (`.old2` if that one is in use too) and cleaned up by a
    /// later install; one that can't be moved in puts the old one back.
    fn unpack(archive: &Path, entry: &archive::Entry, path: &Path, job: &Job, (from, to): (u32, u32), cancellable: bool) -> Result<(), Failure> {
        let failed = |e: std::io::Error| Failure::Error(trf("Couldn't write {path}: {e}", &[("path", &path.display().to_string()), ("e", &e.to_string())]));
        let damaged = |e: std::io::Error| Failure::Error(trf("This installer is damaged ({e}). Download it again.", &[("e", &e.to_string())]));
        let new = path.with_extension("new");
        let write = || -> Result<(), Failure> {
            let total = entry.size.max(1);
            let mut source = archive::Reader::open(archive, entry).map_err(damaged)?;
            let mut file = std::fs::File::create(&new).map_err(failed)?;
            let mut buf = vec![0u8; 256 * 1024];
            let mut done = 0u64;
            loop {
                if cancellable && job.cancel.load(Ordering::Relaxed) {
                    return Err(Failure::Cancelled);
                }
                // (A damaged installer shows up here: the archive carries a checksum.)
                let n = source.read(&mut buf).map_err(damaged)?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n]).map_err(failed)?;
                done += n as u64;
                job.progress.store(from + ((to - from) as u64 * done.min(total) / total) as u32, Ordering::Relaxed);
            }
            file.flush().map_err(failed)
        };
        // The installed file is moved aside rather than deleted, so it can go
        // back if the new one can't be moved in (an antivirus holding it):
        // never no program at all.
        let swap = || -> std::io::Result<()> {
            // `.old2` for when `.old` is still in use itself (by a RustCord
            // updated earlier and not restarted since).
            let asides = [path.with_extension("old"), path.with_extension("old2")];
            for old in &asides {
                let _ = std::fs::remove_file(old);
            }
            let mut aside = None;
            if path.exists() {
                for old in &asides {
                    if std::fs::rename(path, old).is_ok() {
                        aside = Some(old);
                        break;
                    }
                }
                if aside.is_none() {
                    return Err(std::io::Error::other(tr("the installed program couldn't be moved aside")));
                }
            }
            match std::fs::rename(&new, path) {
                Ok(()) => {
                    // (Still running, it stays until a later install or start.)
                    if let Some(old) = aside {
                        let _ = std::fs::remove_file(old);
                    }
                    Ok(())
                }
                Err(e) => {
                    if let Some(old) = aside {
                        if let Err(back) = std::fs::rename(old, path) {
                            let (e, path, back) = (e.to_string(), old.display().to_string(), back.to_string());
                            return Err(std::io::Error::other(trf("{e}; the installed program stays as {path} ({back})", &[("e", &e), ("path", &path), ("back", &back)])));
                        }
                    }
                    Err(e)
                }
            }
        };
        let result = write().and_then(|()| swap().map_err(failed));
        if result.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        result
    }

    fn install(payload: &Payload, dir: &Path, desktop: bool, close_rustcord: bool, job: &Job) -> Result<(), Failure> {
        let updating = dir.join(EXE).exists();
        let result = (|| {
            std::fs::create_dir_all(dir).map_err(|e| Failure::Error(trf("Couldn't create {path}: {e}", &[("path", &dir.display().to_string()), ("e", &e.to_string())])))?;
            if close_rustcord {
                // (If it won't close, its file is moved aside instead.)
                close_running(dir);
            }
            let exe = dir.join(EXE);
            unpack(&payload.file, &payload.rustcord, &exe, job, (0, 900), true)?;
            unpack(&payload.file, &payload.uninstaller, &dir.join(UNINSTALLER), job, (900, 930), false)?;
            let count = payload.angle.len() as u32;
            for (i, entry) in payload.angle.iter().enumerate() {
                let from = 930 + (50 * i as u32) / count.max(1);
                let to = 930 + (50 * (i as u32 + 1)) / count.max(1);
                unpack(&payload.file, entry, &dir.join(&entry.name), job, (from, to), false)?;
            }

            let start = start_menu_link().ok_or(Failure::Error(tr("Couldn't find the Start menu folder.").into()))?;
            create_shortcut(&start, &exe).map_err(|e| Failure::Error(trf("Couldn't create the Start menu shortcut: {e}", &[("e", &e.to_string())])))?;
            if desktop {
                // An extra, not part of the install: a desktop that can't be
                // written to (Controlled Folder Access blocks unsigned
                // programs) mustn't undo the rest.
                if let Some(link) = desktop_link() {
                    let _ = create_shortcut(&link, &exe);
                }
            }
            let size_kb = (payload.size() / 1024) as u32;
            register_uninstaller(dir, size_kb).map_err(|e| Failure::Error(trf("Couldn't add QuizCord to Installed apps: {e}", &[("e", &e.to_string())])))?;
            refresh_icons();
            job.progress.store(1000, Ordering::Relaxed);
            Ok(())
        })();
        if result.is_err() && !updating {
            // A first install that didn't finish leaves nothing behind (the
            // folder itself only if it holds nothing else).
            for name in [EXE, UNINSTALLER].into_iter().chain(ANGLE_FILES) {
                let _ = std::fs::remove_file(dir.join(name));
            }
            if let Some(link) = start_menu_link() {
                let _ = std::fs::remove_file(link);
            }
            let _ = std::fs::remove_dir(dir);
        }
        result
    }

    const INSTALL: i32 = 100;
    const BROWSE: i32 = 101;
    const FINISH: i32 = 102;
    const CLOSE: i32 = 103;
    const LAUNCH: i32 = 104;
    const DESKTOP: i32 = 110;
    const AUTO_UPDATE: i32 = 111;

    enum Stage {
        Asking,
        Installing(Arc<Job>),
        Done,
        Failed,
    }

    struct Wizard {
        /// None only in a debug build's preview (`RUSTCORD_SETUP_PREVIEW`),
        /// which goes through the pages without installing anything.
        payload: Option<Payload>,
        dir: PathBuf,
        updating: bool,
        desktop: bool,
        /// RustCord updates itself.
        auto_update: bool,
        /// Offer to start RustCord at the end.
        offer_launch: bool,
        stage: Stage,
    }

    impl Wizard {
        fn asking(&self) -> Page {
            let (heading, text, go) = if self.updating {
                let kept = tr("Your settings and login are kept.");
                let version = ("version", VERSION);
                // What is there now decides what this is: an update, the same
                // version again, or (worth a warning) a step back.
                let (heading, about, go) = match installed_version(&self.dir) {
                    Some(old) if older(&old, VERSION) => {
                        (trf("Update QuizCord to {version}", &[version]), trf("Version {old} is installed. {kept}", &[("old", &old), ("kept", kept)]), tr("Update"))
                    }
                    Some(old) if older(VERSION, &old) => (
                        trf("Go back to QuizCord {version}?", &[version]),
                        trf("A newer version, {old}, is installed. This replaces it with the older {version}. {kept}", &[("old", &old), version, ("kept", kept)]),
                        tr("Replace"),
                    ),
                    Some(_) => (trf("Reinstall QuizCord {version}", &[version]), trf("This version is already installed; its files are replaced. {kept}", &[("kept", kept)]), tr("Reinstall")),
                    None => (trf("Update QuizCord to {version}", &[version]), trf("QuizCord is already installed here. {kept}", &[("kept", kept)]), tr("Update")),
                };
                let running = if running_from(&self.dir).is_empty() { String::new() } else { format!("\n\n{}", tr("QuizCord is open and will be closed first.")) };
                (heading, format!("{about}{running}"), go)
            } else {
                (tr("Install QuizCord").to_string(), tr("QuizCord installs for your Windows account only, so it doesn't need administrator rights.").to_string(), tr("Install"))
            };
            let size = self.payload.as_ref().map_or(0, Payload::size);
            let mut note = trf("Needs {size}", &[("size", &amount(size.max(1024 * 1024)))]);
            if let Some((free, drive)) = free_space(&self.dir) {
                note += " · ";
                note += &trf("{free} free on {drive}", &[("free", &amount(free)), ("drive", &drive)]);
            }
            Page::new(Icon::App, heading, text)
                .step(0)
                .folder(self.dir.display().to_string(), note, BROWSE)
                .toggle(DESKTOP, tr("Desktop shortcut"), tr("Put QuizCord on your desktop"), self.desktop)
                .toggle(AUTO_UPDATE, tr("Automatic updates"), tr("Get new versions of QuizCord as they come out"), self.auto_update)
                .button(INSTALL, go)
                .button(CANCEL, tr("Cancel"))
        }

        fn finished(&self) -> Page {
            let heading = if self.updating { tr("QuizCord is up to date") } else { tr("QuizCord is installed") };
            let text = if self.desktop { tr("You'll find it in the Start menu and on your desktop.") } else { tr("You'll find it in the Start menu.") };
            let page = Page::new(Icon::Done, heading, text).step(2);
            if self.offer_launch {
                page.button(LAUNCH, tr("Start QuizCord")).button(FINISH, tr("Close"))
            } else {
                page.button(FINISH, tr("Finish"))
            }
        }
    }

    impl Handler for Wizard {
        fn clicked(&mut self, ui: &Ui, button: i32) -> bool {
            match (&self.stage, button) {
                (Stage::Asking, INSTALL) => {
                    let job = Arc::new(Job::default());
                    let (payload, dir, desktop, worker) = (self.payload.clone(), self.dir.clone(), self.desktop, job.clone());
                    std::thread::spawn(move || {
                        init_com();
                        let result = match payload {
                            Some(payload) => install(&payload, &dir, desktop, true, &worker),
                            None => pretend(&worker),
                        };
                        *worker.result.lock().unwrap() = Some(result);
                    });
                    self.stage = Stage::Installing(job);
                    let heading = if self.updating { tr("Updating QuizCord…") } else { tr("Installing QuizCord…") };
                    let text = trf("Copying files to {path}", &[("path", &short_path(&self.dir))]);
                    ui.navigate(Page::new(Icon::App, heading, text).step(1).progress().button(CANCEL, tr("Cancel")));
                    false
                }
                (Stage::Asking, BROWSE) => {
                    if let Some(mut picked) = pick_folder(ui.hwnd(), &self.dir) {
                        // RustCord gets a folder of its own, not a place among
                        // other files (unless that is where it already is).
                        let own = picked.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(APP));
                        if !own && !picked.join(EXE).exists() {
                            picked.push(APP);
                        }
                        self.dir = picked;
                        self.updating = self.dir.join(EXE).exists();
                        ui.navigate(self.asking());
                    }
                    false
                }
                (Stage::Installing(job), CANCEL) => {
                    // The install thread stops at its next step; `tick` sees the result.
                    job.cancel.store(true, Ordering::Relaxed);
                    ui.enable(CANCEL, false);
                    false
                }
                _ => true,
            }
        }

        fn toggled(&mut self, id: i32, on: bool) {
            match id {
                DESKTOP => self.desktop = on,
                AUTO_UPDATE => self.auto_update = on,
                _ => {}
            }
        }

        fn tick(&mut self, ui: &Ui) {
            let Stage::Installing(job) = &self.stage else {
                return;
            };
            ui.set_progress(job.progress.load(Ordering::Relaxed));
            let Some(result) = job.result.lock().unwrap().take() else {
                return;
            };
            let not_done = if self.updating { tr("QuizCord wasn't updated") } else { tr("QuizCord wasn't installed") };
            match result {
                Ok(()) => {
                    self.stage = Stage::Done;
                    ui.navigate(self.finished());
                }
                Err(Failure::Cancelled) => {
                    self.stage = Stage::Failed;
                    let text = if self.updating { tr("Setup was cancelled. The installed version is unchanged.") } else { tr("Setup was cancelled. Nothing was installed.") };
                    ui.navigate(Page::new(Icon::Info, not_done, text).button(CLOSE, tr("Close")));
                }
                Err(Failure::Error(e)) => {
                    self.stage = Stage::Failed;
                    ui.navigate(Page::new(Icon::Error, not_done, e).button(CLOSE, tr("Close")));
                }
            }
        }
    }

    /// The preview's install: progress over two seconds, nothing written.
    fn pretend(job: &Job) -> Result<(), Failure> {
        for i in 0..=40 {
            if job.cancel.load(Ordering::Relaxed) {
                return Err(Failure::Cancelled);
            }
            job.progress.store(i * 25, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(())
    }

    /// A long folder path with its middle left out: "C:\…\Programs\QuizCord".
    fn short_path(dir: &Path) -> String {
        let full = dir.display().to_string();
        let parts: Vec<&str> = full.split('\\').collect();
        if full.chars().count() <= 48 || parts.len() <= 3 {
            return full;
        }
        format!("{}\\…\\{}", parts[0], parts[parts.len() - 2..].join("\\"))
    }

    /// "41 MB", "812 GB", "1.8 TB".
    fn amount(bytes: u64) -> String {
        let mb = bytes as f64 / (1024.0 * 1024.0);
        match mb {
            mb if mb < 1024.0 => format!("{} MB", mb.ceil() as u64),
            mb if mb < 1024.0 * 1024.0 => format!("{} GB", (mb / 1024.0).floor() as u64),
            mb => format!("{:.1} TB", mb / (1024.0 * 1024.0)),
        }
    }

    /// The space free on the drive `dir` is on, and the drive's name ("C:").
    fn free_space(dir: &Path) -> Option<(u64, String)> {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let existing = dir.ancestors().find(|p| p.is_dir())?;
        let mut free = 0u64;
        // SAFETY: a plain call with a path string and an out value.
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(existing.as_os_str()), Some(&mut free), None, None).ok()? };
        let drive = match existing.components().next() {
            Some(std::path::Component::Prefix(prefix)) => prefix.as_os_str().to_string_lossy().trim_start_matches(r"\\?\").to_string(),
            _ => existing.display().to_string(),
        };
        Some((free, drive))
    }

    pub fn main() {
        system_dlls_only();
        let opts = Options::from_args();
        init_com();
        // A debug build can show its pages without anything packed into it.
        let preview = cfg!(debug_assertions) && std::env::var_os("RUSTCORD_SETUP_PREVIEW").is_some();
        // The words in Windows' language (a script's silent install shows none).
        if !opts.silent {
            if let Ok(me) = std::env::current_exe() {
                i18n::load(&me);
            }
            #[cfg(debug_assertions)]
            if preview {
                i18n::load_from_checkout();
            }
        }
        set_header(&trf("Setup · Version {version}", &[("version", VERSION)]), &[tr("Options"), tr("Install"), tr("Done")]);
        if !preview {
            remove_old_uninstallers();
        }
        let payload = match Payload::open() {
            Ok(payload) => Some(payload),
            Err(_) if preview => None,
            Err(e) => {
                if !opts.silent {
                    error(tr("QuizCord can't be installed"), &e);
                }
                std::process::exit(2);
            }
        };
        // Where it goes: where the script says, else where it already is, else the usual place.
        let installed = registered_dir().filter(|d| d.join(EXE).exists());
        let Some(dir) = opts.dir.clone().or(installed).or_else(default_dir) else {
            if !opts.silent {
                error(tr("QuizCord can't be installed"), tr("Couldn't find your local Programs folder."));
            }
            std::process::exit(1);
        };
        let updating = dir.join(EXE).exists();
        // An update doesn't bring back a desktop shortcut that was deleted.
        let desktop = !opts.no_desktop && (!updating || desktop_link().is_some_and(|l| l.exists()));
        if opts.silent {
            let Some(payload) = payload else { std::process::exit(2) };
            // (RustCord's own updates come this way: what was chosen before is kept.)
            let installed = install(&payload, &dir, desktop, false, &Job::default());
            if let (Ok(()), Some(on)) = (&installed, opts.auto_update) {
                let _ = set_auto_update(on);
            }
            std::process::exit(if installed.is_ok() { 0 } else { 1 });
        }
        if let Some(payload) = &payload {
            set_fonts(payload.font_files());
        }
        let auto_update = opts.auto_update.unwrap_or_else(auto_update);
        let mut wizard = Wizard { payload, dir, updating, desktop, auto_update, offer_launch: !opts.no_launch, stage: Stage::Asking };
        let first = wizard.asking();
        let (button, _) = run(first, &mut wizard);
        match wizard.stage {
            Stage::Done if !preview => {
                // Saved before RustCord starts: it reads this as it opens.
                let _ = set_auto_update(wizard.auto_update);
                if button == LAUNCH {
                    let _ = std::process::Command::new(wizard.dir.join(EXE)).current_dir(&wizard.dir).spawn();
                }
            }
            Stage::Failed => std::process::exit(1),
            _ => {}
        }
    }
}

#[cfg(windows)]
fn main() {
    setup::main();
}
