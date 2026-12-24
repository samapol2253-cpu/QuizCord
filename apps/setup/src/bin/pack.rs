//! rustcord-pack.exe: a build step, not something to ship. It makes the
//! installer: a copy of the setup program with the release rustcord.exe and
//! the uninstaller (from the setup program's folder, target\release)
//! appended as a ZIP archive, which the setup program unpacks (see
//! rustcord_setup::archive). They are stored, not compressed: see archive.rs.
//! With them goes RustCord's font for the installer's window, when the
//! checkout has it (apps\rustcord\fonts\rrsans, from the repository root,
//! where build-installer.cmd runs this), and the windows' words in Discord's
//! languages (apps\setup\i18n): in the installer's archive, and in one of
//! their own appended to the uninstaller it carries.
//! build-installer.cmd runs it:
//!   rustcord-pack.exe <setup program> <installer to write>

#[cfg(not(windows))]
fn main() {
    eprintln!("RustCord's installer is for Windows.");
}

#[cfg(windows)]
fn main() {
    use rustcord_setup::{archive, i18n, ANGLE_FILES, EXE, FONT_FILES, UNINSTALLER};
    use std::path::{Path, PathBuf};
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [setup, out] = &args[..] else {
        eprintln!("usage: rustcord-pack <setup program> <installer to write>");
        std::process::exit(2);
    };
    let read = |p: &Path| std::fs::read(p).unwrap_or_else(|e| panic!("can't read {}: {e}", p.display()));
    let dir = setup.parent().unwrap_or(Path::new("."));
    let words_dir = Path::new("apps/setup/i18n");
    let mut words: Vec<(String, Vec<u8>)> = std::fs::read_dir(words_dir)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect::<Vec<_>>())
        .unwrap_or_default()
        .iter()
        .map(|p| (format!("{}{}", i18n::FOLDER, p.file_name().unwrap_or_default().to_string_lossy()), read(p)))
        .collect();
    words.sort();
    for (name, bytes) in &words {
        assert!(std::str::from_utf8(bytes).ok().and_then(i18n::parse).is_some(), "{name} isn't a translation file");
    }
    if words.is_empty() {
        println!("No translations in {}: the installer's windows are in English.", words_dir.display());
    }
    let words_ref: Vec<(&str, &[u8])> = words.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
    let programs = [EXE, UNINSTALLER].map(|name| {
        let mut bytes = read(&dir.join(name));
        if name == UNINSTALLER && !words_ref.is_empty() {
            archive::append(&mut bytes, &words_ref).expect("packing the uninstaller's words");
        }
        (name, bytes)
    });
    let mut files: Vec<(String, Vec<u8>)> = programs.iter().map(|(name, bytes)| (name.to_string(), bytes.clone())).collect();
    let fonts_dir = Path::new("apps/rustcord/fonts/rrsans");
    if FONT_FILES.iter().all(|f| fonts_dir.join(f).is_file()) {
        files.extend(FONT_FILES.iter().map(|f| (format!("fonts/{f}"), read(&fonts_dir.join(f)))));
    } else {
        println!("No fonts in {}: the installer's window uses Segoe UI.", fonts_dir.display());
    }
    let angle_dir = Path::new("apps/rustcord/angle");
    if ANGLE_FILES.iter().all(|f| angle_dir.join(f).is_file()) {
        files.extend(ANGLE_FILES.iter().map(|f| (f.to_string(), read(&angle_dir.join(f)))));
    } else {
        println!("No ANGLE DLLs in {}: software/Direct3D OpenGL fallback omitted.", angle_dir.display());
    }
    files.extend(words.iter().cloned());
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())).collect();
    let mut installer = read(setup);
    let setup_len = installer.len();
    archive::append(&mut installer, &files).expect("packing");
    std::fs::write(out, &installer).unwrap_or_else(|e| panic!("can't write {}: {e}", out.display()));
    let mb = |n: usize| n as f64 / 1048576.0;
    let unpacked: usize = programs.iter().map(|(_, bytes)| bytes.len()).sum();
    println!("{}: setup {:.1} MB + programs {:.1} MB packed into {:.1} MB", out.display(), mb(setup_len), mb(unpacked), mb(installer.len() - setup_len));
}
