//! Everything that differs between operating systems (rule R-11, `docs/ARCHITECTURE.md` §4.18).
//!
//! Code outside `platform` modules never uses `#[cfg(unix)]`, `#[cfg(windows)]`, `std::os::*` or
//! `windows-sys`; it calls the functions here. Each function documents what it does on Linux and
//! on Windows. Decisions that can be made without the operating system (which paths are on
//! another computer, how a Linux power supply folder reads) are plain functions in this file so
//! that their tests run on both systems.
//!
//! `unix.rs` holds the Linux implementation (moved here from the modules that used it);
//! `windows.rs` the Windows one. Parts of the Windows side are safe placeholders until a later
//! work package fills them in; those are marked `WP-10x` where they are.

use std::ffi::OsString;
use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::Duration;

use crate::store::Paths;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

pub mod fonts;

pub(crate) use os::{IpcServer, IpcStream};

/// The directories and the single-instance endpoint of this user, read from the environment.
///
/// * Linux: `XDG_STATE_HOME`, `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR`, `XDG_DATA_HOME`, `HOME` and
///   the XDG documents folder ([`Paths::from_values`]).
/// * Windows: `%LOCALAPPDATA%\refdesk` (state, models), `%APPDATA%\refdesk` (settings), the
///   Pictures and Documents folders, the named pipe `\\.\pipe\refdesk-<user SID>-<session>`
///   ([`Paths::from_windows_values`]). The environment variables `APPDATA` and `LOCALAPPDATA`
///   are read first, so a test run can point them elsewhere; the known folders are asked only
///   when they are not set (PORT-3).
pub fn default_paths() -> Paths {
    os::default_paths()
}

/// The modification time of a file in whole Unix seconds (rounded down, as `st_mtime`).
///
/// * Linux: `st_mtime`.
/// * Windows: [`Metadata::modified`] converted to Unix seconds; 0 when it is not available.
pub fn mtime_secs(meta: &Metadata) -> i64 {
    os::mtime_secs(meta)
}

/// Turns the bytes of a decoded `file:` URI path into an [`OsString`].
///
/// * Linux: any bytes (file names are bytes).
/// * Windows: `None` unless the bytes are UTF-8 (file names are UTF-16 there; URIs carry UTF-8).
pub fn os_string_from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    os::os_string_from_bytes(bytes)
}

/// Makes a rename inside `dir` durable.
///
/// * Linux: fsyncs the directory.
/// * Windows: nothing; NTFS logs the rename itself, and a directory cannot be opened like a file.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    os::sync_dir(dir)
}

/// Renames `from` over `to`, replacing it.
///
/// * Linux: `rename`.
/// * Windows: `rename`, tried again for a short while (about a second in all) when the target is
///   held open by another program without delete sharing (a virus scanner, the search indexer).
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    os::replace_file(from, to)
}

/// How MuPDF should get a document's bytes (PORT-6). `engine/backend.rs` turns it into a
/// `mupdf::Document` (rule R-2 keeps `mupdf` out of here).
#[derive(Debug)]
pub enum DocumentSource {
    /// Open the file at this path; MuPDF reads it while the document is open. The path is
    /// UTF-8 because that is what MuPDF takes on every system.
    Path(String),
    /// The whole file, already read.
    Bytes(Vec<u8>),
}

/// How to open the document at `path`.
///
/// * Linux: by path, as before ([`DocumentSource::Path`]). A path that is not UTF-8 is read into
///   memory instead.
/// * Windows: always read into memory ([`DocumentSource::Bytes`]). MuPDF opens files without
///   delete sharing, so a document open in refdesk could not be replaced, renamed or deleted
///   by anyone (PORT-6). Reading through `std` shares all three.
pub fn read_document(path: &Path) -> io::Result<DocumentSource> {
    os::read_document(path)
}

/// Whether someone may execute the file.
///
/// * Linux: any execute bit is set.
/// * Windows: `false` for now (WP-102 decides by type).
pub fn is_executable(meta: &Metadata) -> bool {
    os::is_executable(meta)
}

/// Whether handing `path` to its default program could run something instead of showing it
/// (PORT-7, MD-6). `meta` is the file's metadata (links followed).
///
/// * Linux: an execute bit is set, or it is a desktop launcher (`.desktop`).
/// * Windows: anything that is not a document refdesk itself reads (`.pdf`, `.md`,
///   `.markdown`). A safe placeholder: WP-102 replaces it with the list of dangerous types.
pub fn is_dangerous_to_open(path: &Path, meta: &Metadata) -> bool {
    os::is_dangerous_to_open(path, meta)
}

/// Whether `path` names a place on another computer, which must not be touched because merely
/// opening it can send the user's credentials there (PORT-7).
///
/// * Linux: never (a network mount looks like any folder).
/// * Windows: a UNC path (`\\server\share`, `\\?\UNC\…`, also the `\\.\` device namespace).
///   WP-102 refines it.
pub fn is_remote(path: &Path) -> bool {
    os::is_remote(path)
}

/// Whether the machine runs on battery (TR-18); `None` when it cannot be told.
///
/// * Linux: [`power_supply_on_battery`] of `/sys/class/power_supply`.
/// * Windows: `GetSystemPowerStatus` read by [`power_status_on_battery`].
pub fn on_battery() -> Option<bool> {
    os::on_battery()
}

/// The user's interface language as a locale name (`ko_KR.UTF-8`, `ko-KR`); `None` when unknown.
///
/// * Linux: `LANG`.
/// * Windows: the first of the user's display languages (`GetUserPreferredUILanguages`, the
///   language Windows shows its own menus in), as a BCP 47 name such as `ko-KR`.
pub fn ui_language() -> Option<String> {
    os::ui_language()
}

/// Whether a Linux power supply folder (`/sys/class/power_supply` or a copy of its layout) says
/// the machine runs on battery: there are mains supplies (`type` is `Mains`) and none is
/// `online`. A machine without one (a desktop) is on mains. Missing files count as absent.
pub fn power_supply_on_battery(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut mains = 0;
    let mut online = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Mains" {
            continue;
        }
        mains += 1;
        let state = std::fs::read_to_string(path.join("online")).unwrap_or_default();
        if state.trim() == "1" {
            online += 1;
        }
    }
    mains > 0 && online == 0
}

/// Whether `name` (a whole path as text) is a Windows UNC or device path: it starts with two
/// separators (`\\server\share`, `//server/share`, `\\?\…`, `\\.\…`), except the local
/// long-path form `\\?\C:\…`. Pure, so that both systems test it; [`is_remote`] uses it on
/// Windows.
pub fn is_unc_or_device_path(name: &str) -> bool {
    let is_sep = |c: char| c == '\\' || c == '/';
    let mut chars = name.chars();
    if !(chars.next().is_some_and(is_sep) && chars.next().is_some_and(is_sep)) {
        return false;
    }
    // `\\?\C:\…` is a local path written in the long form.
    let rest: Vec<char> = name.chars().skip(2).take(4).collect();
    let local_long =
        matches!(rest.as_slice(), ['?', s, d, ':', ..] if is_sep(*s) && d.is_ascii_alphabetic());
    !local_long
}

/// Whether `path` is a document refdesk opens itself (PDF or Markdown, by extension).
pub fn is_document_name(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["pdf", "md", "markdown"]
            .iter()
            .any(|d| e.eq_ignore_ascii_case(d))
    })
}

/// Reads the two fields of a Windows `SYSTEM_POWER_STATUS` that tell the power source:
/// `Some(false)` when the machine has no battery (`BatteryFlag` 128) or runs on mains
/// (`ACLineStatus` 1), `Some(true)` when it does not (`ACLineStatus` 0), `None` when Windows does
/// not know (255, or anything else).
pub fn power_status_on_battery(ac_line_status: u8, battery_flag: u8) -> Option<bool> {
    const NO_SYSTEM_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    if battery_flag != UNKNOWN && battery_flag & NO_SYSTEM_BATTERY != 0 {
        return Some(false);
    }
    match ac_line_status {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// The first string of a Windows multi-string (UTF-16 strings each ended by a NUL, the list by
/// an empty one), such as the language list `GetUserPreferredUILanguages` fills in. `None` when
/// the list is empty or the first string is not valid UTF-16.
pub fn first_of_multi_string(units: &[u16]) -> Option<String> {
    let first = units.split(|&u| u == 0).next()?;
    if first.is_empty() {
        return None;
    }
    String::from_utf16(first).ok()
}

/// Connects to the single-instance endpoint (`docs/ARCHITECTURE.md` §4.11).
///
/// `Ok(None)` when nobody listens there: no socket file or a stale one (Linux), no pipe of that
/// name or a pipe that stays busy for `wait` (Windows). Other failures are errors, for example a
/// pipe of that name owned by another user.
///
/// * Linux: a Unix socket.
/// * Windows: a named pipe, opened at the identification impersonation level, after
///   `AllowSetForegroundWindow(ASFW_ANY)` so that the receiving instance may bring its window
///   forward (PORT-4).
pub(crate) fn ipc_connect(endpoint: &Path, wait: Duration) -> io::Result<Option<IpcStream>> {
    os::ipc_connect(endpoint, wait)
}

/// Removes what [`IpcServer::bind`] left behind once the server is gone: the socket file on
/// Linux (a missing file is fine), nothing on Windows (a pipe disappears with its last handle).
pub(crate) fn ipc_remove_endpoint(endpoint: &Path) {
    os::ipc_remove_endpoint(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_and_device_paths_are_told_from_local_ones() {
        for remote in [
            r"\\server\share\a.pdf",
            "//server/share/a.pdf",
            r"\\?\UNC\server\share\a.pdf",
            r"\\.\pipe\x",
            r"\\.\C:\a.pdf",
            r"\/server/x",
        ] {
            assert!(is_unc_or_device_path(remote), "{remote}");
        }
        for local in [
            r"C:\docs\a.pdf",
            "C:/docs/a.pdf",
            r"\\?\C:\docs\a.pdf",
            r"\\?\c:/docs/a.pdf",
            "/home/u/a.pdf",
            r"\docs\a.pdf",
            "a.pdf",
            "",
            r"\",
        ] {
            assert!(!is_unc_or_device_path(local), "{local}");
        }
    }

    #[test]
    fn documents_are_named_by_extension() {
        for doc in ["a.pdf", "A.PDF", "notes.md", "x/y.Markdown"] {
            assert!(is_document_name(Path::new(doc)), "{doc}");
        }
        for other in ["a.exe", "a.pdf.exe", "pdf", "a.mdx", "a", "a.desktop"] {
            assert!(!is_document_name(Path::new(other)), "{other}");
        }
    }

    fn supply(dir: &Path, name: &str, kind: &str, online: Option<&str>) {
        let d = dir.join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("type"), format!("{kind}\n")).unwrap();
        if let Some(o) = online {
            std::fs::write(d.join("online"), format!("{o}\n")).unwrap();
        }
    }

    #[test]
    fn battery_is_read_from_the_mains_supplies() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("power_supply");
        // No folder, no supplies: a desktop on mains.
        assert!(!power_supply_on_battery(&root));
        std::fs::create_dir_all(&root).unwrap();
        assert!(!power_supply_on_battery(&root));
        // A battery alone says nothing about the mains.
        supply(&root, "BAT1", "Battery", None);
        assert!(!power_supply_on_battery(&root));
        supply(&root, "ADP1", "Mains", Some("0"));
        assert!(power_supply_on_battery(&root));
        supply(&root, "ADP1", "Mains", Some("1"));
        assert!(!power_supply_on_battery(&root));
        // Two mains supplies: one online is enough.
        supply(&root, "USB0", "Mains", Some("0"));
        assert!(!power_supply_on_battery(&root));
        supply(&root, "ADP1", "Mains", Some("0"));
        assert!(power_supply_on_battery(&root));
    }

    #[test]
    fn the_windows_power_status_is_read() {
        // On mains, with and without a battery.
        assert_eq!(power_status_on_battery(1, 0), Some(false));
        assert_eq!(power_status_on_battery(1, 8), Some(false));
        // On battery: high, low, critical.
        assert_eq!(power_status_on_battery(0, 1), Some(true));
        assert_eq!(power_status_on_battery(0, 4), Some(true));
        // No battery at all: a desktop, whatever the line says.
        assert_eq!(power_status_on_battery(255, 128), Some(false));
        assert_eq!(power_status_on_battery(0, 128), Some(false));
        // Unknown.
        assert_eq!(power_status_on_battery(255, 255), None);
        assert_eq!(power_status_on_battery(255, 1), None);
        assert_eq!(power_status_on_battery(0, 255), Some(true));
    }

    #[test]
    fn the_first_display_language_is_taken() {
        let multi = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(
            first_of_multi_string(&multi("ko-KR\0en-US\0\0")),
            Some("ko-KR".to_string())
        );
        assert_eq!(
            first_of_multi_string(&multi("en-US\0\0")),
            Some("en-US".to_string())
        );
        assert_eq!(first_of_multi_string(&multi("\0\0")), None);
        assert_eq!(first_of_multi_string(&[]), None);
        assert_eq!(first_of_multi_string(&[0xD800, 0]), None);
    }

    #[test]
    fn mtime_secs_matches_the_modified_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        std::fs::write(&file, b"x").unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        let modified = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert_eq!(mtime_secs(&meta), i64::try_from(modified).unwrap());
    }

    #[test]
    fn utf8_bytes_become_an_os_string() {
        assert_eq!(
            os_string_from_bytes("한글 a.pdf".as_bytes().to_vec()),
            Some(OsString::from("한글 a.pdf"))
        );
    }

    #[test]
    fn replace_file_replaces_the_target() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("new"), dir.path().join("old"));
        std::fs::write(&from, b"new").unwrap();
        std::fs::write(&to, b"old").unwrap();
        replace_file(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"new");
        assert!(!from.exists());
        sync_dir(dir.path()).unwrap();
    }

    #[test]
    fn read_document_gives_the_file_or_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.pdf");
        std::fs::write(&file, b"%PDF-1.7").unwrap();
        match read_document(&file).unwrap() {
            DocumentSource::Path(p) => assert_eq!(Path::new(&p), file),
            DocumentSource::Bytes(b) => assert_eq!(b, b"%PDF-1.7"),
        }
        assert!(read_document(&dir.path().join("missing.pdf")).is_err());
    }

    #[test]
    fn dangerous_files_are_refused_on_both_systems() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("a.pdf");
        let launcher = dir.path().join("evil.desktop");
        std::fs::write(&pdf, b"%PDF").unwrap();
        std::fs::write(&launcher, b"[Desktop Entry]").unwrap();
        let meta = |p: &Path| std::fs::metadata(p).unwrap();
        assert!(!is_dangerous_to_open(&pdf, &meta(&pdf)));
        assert!(is_dangerous_to_open(&launcher, &meta(&launcher)));
    }

    #[cfg(unix)]
    #[test]
    fn on_unix_the_execute_bit_decides() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tool.txt");
        std::fs::write(&file, b"#!/bin/sh").unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        assert!(!is_executable(&meta));
        assert!(!is_dangerous_to_open(&file, &meta));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o744)).unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        assert!(is_executable(&meta));
        assert!(is_dangerous_to_open(&file, &meta));
        assert!(!is_remote(Path::new("//server/share")));
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_only_documents_are_safe_and_unc_paths_are_remote() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        let meta = std::fs::metadata(&text).unwrap();
        assert!(is_dangerous_to_open(&text, &meta));
        assert!(!is_executable(&meta));
        assert!(is_remote(Path::new(r"\\server\share\a.pdf")));
        assert!(!is_remote(&text));
    }

    #[cfg(windows)]
    #[test]
    fn windows_tells_the_display_language_and_answers_about_the_battery() {
        let lang = ui_language().expect("a display language");
        assert!(lang.len() >= 2 && lang.is_ascii(), "{lang}");
        // Any answer will do (the test machine may be a laptop); it must not fail.
        let _ = on_battery();
    }

    #[cfg(windows)]
    #[test]
    fn an_open_document_can_be_replaced_renamed_and_deleted() {
        // What MuPDF gets on Windows holds no handle on the file (PORT-6).
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.pdf");
        std::fs::write(&file, b"%PDF-1.7 one").unwrap();
        let source = read_document(&file).unwrap();
        assert!(matches!(source, DocumentSource::Bytes(_)));
        let other = dir.path().join("b.pdf");
        std::fs::write(&other, b"%PDF-1.7 two").unwrap();
        replace_file(&other, &file).unwrap();
        let renamed = dir.path().join("c.pdf");
        std::fs::rename(&file, &renamed).unwrap();
        std::fs::remove_file(&renamed).unwrap();
        drop(source);
    }
}
