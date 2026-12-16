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
/// * Windows: `None` for now (WP-103 asks `GetSystemPowerStatus`).
pub fn on_battery() -> Option<bool> {
    os::on_battery()
}

/// The user's interface language as a locale name (`ko_KR.UTF-8`, `en-US`); `None` when unknown.
///
/// * Linux: `LANG`.
/// * Windows: `None` for now (WP-103 asks for the user's display language).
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

// --- The embedded translation engine (WP-104) ------------------------------------------------

/// Whether the `model` setting of the embedded engine may be looked up as a file in the models
/// folder (`translate::embedded::resolve_model`): [`model_name_fits_file_names`] with this
/// system's rules.
///
/// * Linux: always.
/// * Windows: not when it has a `:` (the default `translategemma:4b` is an Ollama name), or a
///   character no Windows file name has.
pub fn model_name_is_a_file_name(model: &str) -> bool {
    model_name_fits_file_names(model, cfg!(windows))
}

/// Whether the model name `model` can be joined to a folder as a file name (or a relative path)
/// under Linux rules or, with `windows`, Windows rules. Pure, so that both systems test both.
///
/// * Linux: any name; the file may simply not exist.
/// * Windows: no `:` — on NTFS `a:b` names the stream `b` of the file `a`, and `C:x` a path
///   relative to the current folder of drive C, so joining either would open something other
///   than a file in the folder — and none of `* ? " < > |` or control characters, which no
///   Windows file name has. `\` and `/` are fine (a subfolder).
pub fn model_name_fits_file_names(model: &str, windows: bool) -> bool {
    !windows
        || !model
            .chars()
            .any(|c| matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
}

/// How the default translation model is installed on this system; the app names it when the
/// embedded engine finds no model file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelInstaller {
    /// `refdesk-install-model` (the .deb) or `./install-model.sh` (the release tarball).
    Shell,
    /// `install-model.ps1` in the refdesk folder (the zip and the installer).
    PowerShell,
}

/// The [`ModelInstaller`] of this system.
///
/// * Linux: [`ModelInstaller::Shell`].
/// * Windows: [`ModelInstaller::PowerShell`].
pub fn model_installer() -> ModelInstaller {
    if cfg!(windows) {
        ModelInstaller::PowerShell
    } else {
        ModelInstaller::Shell
    }
}

/// Readies the GPU library the embedded engine was built with. `translate::embedded` calls it
/// once, before llama.cpp starts; the text it returns goes to the log.
///
/// * Linux: nothing (`None`); `libvulkan` is an ordinary dependency there.
/// * Windows, built with `embedded-vulkan`: `refdesk.exe` loads `vulkan-1.dll` only when the
///   engine first uses it (`/DELAYLOAD`, `crates/app/build.rs`), so that it starts on a PC
///   without Vulkan. This loads it now from System32, where GPU drivers install it (never from
///   the program's or the current folder). When it is not there, ggml is told to leave Vulkan
///   alone (`GGML_DISABLE_VULKAN`): a delayed load that fails would end the process. The engine
///   then runs on the CPU. Without `embedded-vulkan`: nothing.
pub fn prepare_gpu_library() -> Option<&'static str> {
    os::prepare_gpu_library()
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

    #[test]
    fn model_names_with_a_colon_are_not_file_names_on_windows() {
        for name in [
            "translategemma-4b-it.Q4_K_M.gguf",
            "translategemma-4b-it.Q4_K_M",
            "모델.gguf",
            r"sub\m.gguf",
            "sub/m.gguf",
            "a b.gguf",
        ] {
            assert!(model_name_fits_file_names(name, false), "{name}");
            assert!(model_name_fits_file_names(name, true), "{name}");
        }
        for name in [
            "translategemma:4b",
            "llama3:latest",
            "C:m.gguf",
            "m.gguf:stream",
            "m?.gguf",
            "m*.gguf",
            "m|x",
            "m\"x",
            "<m>",
            "m\u{1}.gguf",
        ] {
            assert!(model_name_fits_file_names(name, false), "{name}");
            assert!(!model_name_fits_file_names(name, true), "{name}");
        }
        assert_eq!(
            model_name_is_a_file_name("translategemma:4b"),
            !cfg!(windows)
        );
        assert!(model_name_is_a_file_name("m.gguf"));
    }

    #[test]
    fn the_model_installer_matches_the_system() {
        let want = if cfg!(windows) {
            ModelInstaller::PowerShell
        } else {
            ModelInstaller::Shell
        };
        assert_eq!(model_installer(), want);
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
        assert_eq!(on_battery(), None);
        assert_eq!(ui_language(), None);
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
