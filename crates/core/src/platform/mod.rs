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

/// Whether the file's permissions let someone execute it.
///
/// * Linux: any execute bit is set.
/// * Windows: always `false`. Windows has no execute permission: what runs is decided by the
///   file's type, which needs its name, so links ask [`is_dangerous_to_open`] instead. The one
///   other caller, the `wl-copy` lookup of screen capture, never runs on Windows.
pub fn is_executable(meta: &Metadata) -> bool {
    os::is_executable(meta)
}

/// Whether handing `path` to its default program could run something instead of showing it
/// (PORT-7, MD-6). `meta` is the file's metadata (links followed).
///
/// * Linux: an execute bit is set, or it is a desktop launcher (`.desktop`).
/// * Windows: its type runs, installs, mounts or connects to something rather than being
///   shown ([`is_dangerous_windows_name`]: [`WINDOWS_DANGEROUS_TYPES`], the types in `PATHEXT`,
///   a name with an alternate data stream), or the shell's `AssocIsDangerous` says so. Both the
///   name in `path` and the name the file system holds (a short 8.3 name resolves to its long
///   one, a symbolic link to its target) are checked. A path on another computer
///   ([`is_remote`]) is always dangerous. A file without a type is not: like on Linux the user
///   is asked first.
pub fn is_dangerous_to_open(path: &Path, meta: &Metadata) -> bool {
    os::is_dangerous_to_open(path, meta)
}

/// Whether `path` names a place on another computer, which must not be touched because merely
/// opening it can send the user's credentials there (PORT-7).
///
/// * Linux: never (a network mount looks like any folder).
/// * Windows: [`is_remote_name`] with [`PathStyle::Windows`]: a UNC path (`\\server\share`,
///   `\\?\UNC\…`), the device namespaces (`\\.\`, `\??\`), a reserved device name (`CON`,
///   `NUL`, `COM1` …) or a `file:` URI with a host. Decided from the name alone; nothing is
///   touched. A mapped network drive (`Z:\`) is not remote: the user connected it, so Windows
///   reuses that connection and sends nothing new, and a document can only name the letter,
///   not a server of its choosing (as on Linux, where a network mount is a folder).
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

// ------------------------------------------------------------------------------------------------
// Links: which files are on another computer, which types run (WP-102, PORT-7)
// ------------------------------------------------------------------------------------------------

/// How an operating system writes paths. The decisions about link addresses take it as an
/// argument so that the rules of both systems are tested on either (R-10); everything else
/// uses [`PathStyle::CURRENT`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStyle {
    /// Linux: `/` separates, there are no drive letters, and no path names another computer.
    Unix,
    /// Windows: drive letters (`C:\`), `\` and `/` both separate, UNC paths (`\\server\share`).
    Windows,
}

impl PathStyle {
    /// The rules of the system this runs on.
    pub const CURRENT: PathStyle = os::PATH_STYLE;
}

/// Whether `name` (a whole path as text, or a `file:` URI) names something other than a file
/// on this computer, under `style`'s rules (PORT-7). Pure; [`is_remote`] is this on the
/// current system.
///
/// * Under [`PathStyle::Unix`]: never.
/// * Under [`PathStyle::Windows`]: a UNC or device path ([`is_unc_or_device_path`]: `\\server\…`,
///   `//server/…`, `\\?\UNC\…`, `\\.\…`), an NT object path (`\??\…`, which Windows passes on
///   as it is, `\??\UNC\server\…` included), a `file:` URI with a host other than `localhost`
///   (`file://server/share/…`), or a path with a reserved device name in it (`CON`, `NUL`,
///   `COM1`, `nul.txt` …).
pub fn is_remote_name(name: &str, style: PathStyle) -> bool {
    if style == PathStyle::Unix {
        return false;
    }
    if name
        .get(..5)
        .is_some_and(|h| h.eq_ignore_ascii_case("file:"))
    {
        // `file://server/x` comes back as `\\server\x`.
        let path = crate::link::file_path_of(name, PathStyle::Windows).unwrap_or_default();
        return is_remote_name(&String::from_utf8_lossy(&path), style);
    }
    let is_sep = |c: char| c == '\\' || c == '/';
    let mut chars = name.chars();
    let nt_path = chars.next().is_some_and(is_sep)
        && chars.next() == Some('?')
        && chars.next() == Some('?')
        && chars.next().is_some_and(is_sep);
    is_unc_or_device_path(name) || nt_path || name.split(is_sep).any(is_reserved_device_part)
}

/// Whether one part of a Windows path names a device instead of a file: what comes before its
/// first dot or colon, without trailing spaces, is a reserved name in any case — `CON`, `PRN`,
/// `AUX`, `NUL`, `CONIN$`, `CONOUT$`, `COM0` … `COM9`, `LPT0` … `LPT9`, and `COM`/`LPT` with a
/// superscript `¹ ² ³`. Source: Microsoft Learn, "Naming Files, Paths, and Namespaces".
fn is_reserved_device_part(part: &str) -> bool {
    let stem = part
        .split(['.', ':'])
        .next()
        .unwrap_or("")
        .trim_end_matches(' ');
    let upper = stem.to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&upper.as_str()) {
        return true;
    }
    let Some(number) = upper
        .strip_prefix("COM")
        .or_else(|| upper.strip_prefix("LPT"))
    else {
        return false;
    };
    let mut digits = number.chars();
    matches!(
        (digits.next(), digits.next()),
        (Some('0'..='9' | '¹' | '²' | '³'), None)
    )
}

/// File types that Windows runs, installs, mounts, imports or connects with when a program
/// "opens" them, rather than showing them (PORT-7). Lower case, without the dot.
///
/// The union of two lists (read 2026-12-15):
/// * Microsoft Support, "Blocked attachments in Outlook" — the Level 1 file types, which
///   Outlook will not let the user open at all;
/// * Chromium, `components/safe_browsing/content/resources/download_file_types/`
///   `download_file_types.asciipb` (commit `e0ebad88`) — the types whose Windows setting is
///   `DISALLOW_AUTO_OPEN` or `DANGEROUS`;
///
/// without the text formats Chromium lists only because of where a download lands (`.local`
/// and `.manifest` change the DLL search of a program beside them; `.cfg`, `.ini`, `.rels`,
/// `.xml`, `.xsd`, `.xsl`) and Outlook's `.tmp`: their default programs show them. Added:
/// `.rdp` and `.ica` (they connect to a server and send the user's credentials),
/// `.appinstaller`, `.searchconnector-ms`, `.themepack` and `.deskthemepack` (they install or
/// reach out like their listed relatives `.appx`, `.search-ms` and `.theme`). Whatever else
/// the system itself marks as dangerous is caught by `AssocIsDangerous` at run time.
#[rustfmt::skip]
pub const WINDOWS_DANGEROUS_TYPES: &[&str] = &[
    "ade", "adp", "apk", "app", "appcontent-ms", "appinstaller", "application", "appref-ms",
    "appx", "appxbundle", "asp", "aspx", "asx", "bas", "bat", "bgi", "cab", "cdxml", "cer", "chm",
    "class", "cmd", "cnt", "com", "cpi", "cpl", "crt", "csh", "der", "deskthemepack", "diagcab",
    "diagcfg", "diagpkg", "dll", "drv", "efi", "exe", "fon", "fxp", "gadget", "grp", "hlp", "hpj",
    "hta", "htc", "htt", "ica", "img", "inf", "ins", "inx", "iqy", "iso", "isp", "isu", "its",
    "jar", "jnlp", "job", "js", "jse", "ksh", "library-ms", "lnk", "mad", "maf", "mag", "mam",
    "maq", "mar", "mas", "mat", "mau", "mav", "maw", "mcf", "mda", "mdb", "mde", "mdt", "mdw",
    "mdz", "mht", "mhtml", "msc", "msh", "msh1", "msh1xml", "msh2", "msh2xml", "mshxml", "msi",
    "msix", "msixbundle", "msp", "mst", "msu", "ocx", "ops", "osd", "oxt", "paf", "partial", "pcd",
    "pif", "pl", "plg", "prf", "prg", "printerexport", "ps1", "ps1xml", "ps2", "ps2xml", "psc1",
    "psc2", "psd1", "psdm1", "psm1", "pssc", "pst", "py", "pyc", "pyd", "pyo", "pyw", "pyz",
    "pyzw", "rb", "rdp", "reg", "rgs", "scf", "scr", "sct", "search-ms", "searchconnector-ms",
    "settingcontent-ms", "shb", "shs", "spl", "swf", "sys", "theme", "themepack", "u3p", "udl",
    "url", "vb", "vbe", "vbp", "vbs", "vbscript", "vhd", "vhdx", "vsmacros", "vsw", "webpnp",
    "website", "ws", "wsb", "wsc", "wsf", "wsh", "xbap", "xll", "xnk", "xrm-ms",
];

/// The type Windows gives a file called `name` (the last part of a path): what follows its
/// last dot once the trailing dots and spaces Windows drops are gone (`a.EXE. .` is `exe`),
/// in lower case. `None` without one (`README`, `a.`). A leading dot counts (`.exe` is `exe`).
fn windows_type(name: &str) -> Option<String> {
    let name = name.trim_end_matches(['.', ' ']);
    let (_, ext) = name.rsplit_once('.')?;
    (!ext.is_empty()).then(|| ext.to_lowercase())
}

/// Whether handing a file called `name` (the last part of its path) to the Windows shell could
/// run something instead of showing it (PORT-7). Pure; [`is_dangerous_to_open`] uses it on
/// Windows, together with the shell's own judgement.
///
/// Dangerous are: a name with a colon (an alternate data stream, `a.pdf:evil.exe`, never a
/// plain file), and a name whose type ([`windows_type`]: case ignored, trailing dots and
/// spaces dropped) is in [`WINDOWS_DANGEROUS_TYPES`] or in `pathext`, the value of the
/// `PATHEXT` environment variable (`.COM;.EXE;.BAT;…`, the types the command line runs).
pub fn is_dangerous_windows_name(name: &str, pathext: Option<&str>) -> bool {
    if name.contains(':') {
        return true;
    }
    let Some(ty) = windows_type(name) else {
        return false;
    };
    let listed = WINDOWS_DANGEROUS_TYPES.contains(&ty.as_str());
    let in_pathext = pathext.is_some_and(|value| {
        value
            .split(';')
            .map(|e| e.trim().trim_start_matches('.'))
            .any(|e| e.eq_ignore_ascii_case(&ty))
    });
    listed || in_pathext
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
    fn documents_are_safe_on_both_systems() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("a.pdf");
        std::fs::write(&pdf, b"%PDF").unwrap();
        assert!(!is_dangerous_to_open(
            &pdf,
            &std::fs::metadata(&pdf).unwrap()
        ));
    }

    #[cfg(unix)]
    #[test]
    fn on_unix_a_desktop_launcher_is_dangerous() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join("evil.desktop");
        std::fs::write(&launcher, b"[Desktop Entry]").unwrap();
        let meta = std::fs::metadata(&launcher).unwrap();
        assert!(is_dangerous_to_open(&launcher, &meta));
    }

    #[test]
    fn windows_types_that_run_are_dangerous() {
        let d = |name: &str| is_dangerous_windows_name(name, None);
        for name in [
            "a.exe",
            "a.bat",
            "a.cmd",
            "a.ps1",
            "a.lnk",
            "a.msi",
            "a.js",
            "a.vbs",
            "a.hta",
            "a.scr",
            "a.reg",
            "a.url",
            "a.appref-ms",
            "a.application",
            "a.settingcontent-ms",
            "a.library-ms",
            "a.search-ms",
            "a.cpl",
            "a.msc",
            "a.jar",
            "a.wsf",
            "a.psm1",
            "a.com",
            "a.pif",
            "a.rdp",
            "a.iso",
            "a.chm",
            "a.pdf.exe",
            ".exe",
        ] {
            assert!(d(name), "{name}");
        }
        // Case, and the trailing dots and spaces Windows drops.
        for name in ["A.EXE", "a.Lnk", "a.exe.", "a.exe . .", "a.EXE  "] {
            assert!(d(name), "{name}");
        }
        // An alternate data stream is never opened, whatever its name.
        for name in [
            "a.pdf:evil.exe",
            "a.pdf:x",
            "a.exe::$DATA",
            "a.txt:Zone.Identifier",
        ] {
            assert!(d(name), "{name}");
        }
        // Documents, plain files and files without a type are asked about, as on Linux.
        for name in [
            "a.pdf",
            "a.md",
            "a.txt",
            "a.png",
            "a.docx",
            "a.xml",
            "a.ini",
            "README",
            "a.",
            "a. ",
            "Makefile",
            "a.exe.txt",
            "a.desktop",
        ] {
            assert!(!d(name), "{name}");
        }
        // PATHEXT adds its types, written in any case, with or without the dot.
        let pathext = Some(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSF;.MSC;.FOO; bar ;");
        for name in ["a.foo", "a.FOO", "a.bar"] {
            assert!(!d(name), "{name}");
            assert!(is_dangerous_windows_name(name, pathext), "{name}");
        }
        assert!(!is_dangerous_windows_name("a.txt", pathext));
        assert!(!is_dangerous_windows_name("README", Some("")));
        // The list is kept sorted and in lower case without dots, so that it reads like the
        // sources it comes from.
        assert!(WINDOWS_DANGEROUS_TYPES.windows(2).all(|w| w[0] < w[1]));
        assert!(
            WINDOWS_DANGEROUS_TYPES
                .iter()
                .all(|t| !t.contains('.') && t.to_lowercase() == *t)
        );
    }

    #[test]
    fn windows_remote_and_device_names_are_told_from_local_ones() {
        let r = |name: &str| is_remote_name(name, PathStyle::Windows);
        for remote in [
            r"\\server\share\a.pdf",
            "//server/share/a.pdf",
            r"\\?\UNC\server\share\a.pdf",
            r"\\.\COM1",
            r"\??\UNC\server\share\a.pdf",
            r"\??\C:\a.pdf",
            "file://server/share/a.pdf",
            "FILE://Server/share",
            "file:////server/share/a.pdf",
            r"C:\docs\CON",
            r"C:\docs\nul.txt",
            r"C:\docs\Com1.pdf",
            r"C:\docs\LPT9",
            r"C:\docs\com¹",
            r"C:\docs\AUX .pdf",
            r"C:\docs\conout$",
            "NUL",
            r"C:\con\a.pdf",
        ] {
            assert!(r(remote), "{remote}");
        }
        for local in [
            r"C:\docs\a.pdf",
            "C:/docs/a.pdf",
            r"\\?\C:\docs\a.pdf",
            "file:///C:/docs/a.pdf",
            "file://localhost/C:/docs/a.pdf",
            r"Z:\mapped\a.pdf",
            r"C:\docs\console.pdf",
            r"C:\docs\COM10",
            r"C:\docs\LPT",
            r"C:\docs\nullable.txt",
            r"sub\a.pdf",
            "a.pdf",
            "",
        ] {
            assert!(!r(local), "{local}");
        }
        // Linux has none of this.
        for name in [r"\\server\share", "file://server/share", "/dev/null", "CON"] {
            assert!(!is_remote_name(name, PathStyle::Unix), "{name}");
        }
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
    fn on_windows_text_is_safe_and_unc_paths_are_remote() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        let meta = std::fs::metadata(&text).unwrap();
        assert!(!is_dangerous_to_open(&text, &meta));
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
