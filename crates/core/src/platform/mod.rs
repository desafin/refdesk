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

use std::ffi::{OsStr, OsString};
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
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

// ------------------------------------------------------------------------------------------------
// Paths and names (WP-101, PORT-5, PORT-8)
// ------------------------------------------------------------------------------------------------

/// The real path of `path`: absolute, with links, `.` and `..` resolved, so that two spellings
/// of one existing file give the same path.
///
/// * Linux: [`std::fs::canonicalize`].
/// * Windows: the same, written back in the ordinary form (`C:\…`, `\\server\share\…`) instead
///   of the `\\?\` form the system gives (PORT-5), unless a name in it cannot be written the
///   ordinary way (see [`plain_windows_path`]). A path longer than 260 characters stays
///   ordinary too: `std` adds the prefix itself whenever it hands a path to the system.
///
/// # Errors
///
/// As [`std::fs::canonicalize`]: the path does not exist or cannot be read.
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    os::canonical(path)
}

/// `path` in the form shown and stored.
///
/// * Linux: unchanged.
/// * Windows: a `\\?\` path in the ordinary form when it can be written that way
///   ([`plain_windows_path`]); anything else unchanged.
pub fn plain_path(path: &Path) -> PathBuf {
    os::plain_path(path)
}

/// What identifies a path when paths are compared or used as keys of a map (never stored or
/// shown: files keep the path as it is, [`path_key`] is computed again when needed).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathKey(PathBuf);

impl PathKey {
    /// Whether this path is `base` or below it, compared by keys.
    pub fn starts_with(&self, base: &PathKey) -> bool {
        self.0.starts_with(&base.0)
    }

    /// The key as a path (for `strip_prefix` and the like; not for showing).
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// The key of `path` for comparisons and map lookups.
///
/// * Linux: the path as it is (file names are case sensitive).
/// * Windows: [`windows_path_key`]: `/` as `\`, the `\\?\` form as the ordinary one, letters
///   in one case, because the system takes all of those as the same file.
pub fn path_key(path: &Path) -> PathKey {
    PathKey(os::path_key(path))
}

/// Whether `a` and `b` are the same path by [`path_key`].
pub fn same_path(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// Whether the paths `a` and `b` name the same entry on disk. Links are not followed: a link
/// and its target are two entries. Used to tell a rename that only changes the case of a name
/// (`a.pdf` → `A.pdf`) from a rename onto another file.
///
/// * Linux: the same device and inode.
/// * Windows: the same volume serial number and file index (`GetFileInformationByHandle`).
///
/// # Errors
///
/// Either path cannot be read (for example, it does not exist).
pub fn same_entry(a: &Path, b: &Path) -> io::Result<bool> {
    os::same_entry(a, b)
}

/// Whether the file or folder at `path`, with the metadata `meta`, is hidden.
///
/// * Linux: its name starts with `.`.
/// * Windows: that, or it has the hidden attribute (PORT-8). The system attribute alone does
///   not hide anything, as in File Explorer.
pub fn is_hidden(path: &Path, meta: &Metadata) -> bool {
    is_hidden_name(path) || os::has_hidden_attribute(meta)
}

/// [`is_hidden`] for an entry of a folder listing. Costs nothing more than the listing on
/// either system (Linux looks at the name only; Windows has the attributes from the listing).
pub fn is_hidden_entry(entry: &std::fs::DirEntry) -> bool {
    is_hidden_name(&entry.path()) || os::entry_has_hidden_attribute(entry)
}

/// [`is_hidden`] for a path whose metadata is not at hand, or which may be gone (a change the
/// folder watcher reports). Links are not followed.
///
/// * Linux: the name only (no system call).
/// * Windows: the name, and the attributes when the entry can still be read.
pub fn is_hidden_path(path: &Path) -> bool {
    is_hidden_name(path) || os::path_has_hidden_attribute(path)
}

fn is_hidden_name(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| n.as_encoded_bytes().first() == Some(&b'.'))
}

/// Whether the attributes of a Windows file (`FILE_ATTRIBUTE_*`) make it hidden: the hidden
/// attribute, with or without the system one. File Explorer shows an entry that has only the
/// system attribute, so refdesk does too. Pure, so that both systems test it.
pub fn attributes_are_hidden(attributes: u32) -> bool {
    /// `FILE_ATTRIBUTE_HIDDEN`.
    const HIDDEN: u32 = 0x2;
    attributes & HIDDEN != 0
}

/// Renames or moves the file or folder `from` to `to`, which must not exist.
///
/// * Linux: `rename`, as before (callers look whether `to` exists first).
/// * Windows: `MoveFileExW` without replacing: a file at `to` is never overwritten (the move
///   fails with [`io::ErrorKind::AlreadyExists`]), except `from` itself in another case
///   (`a.pdf` → `A.pdf`). Tried again for a short while, like [`replace_file`], when another
///   program (a virus scanner, the search indexer) holds the file or something in the folder.
///   Paths longer than 260 characters work.
pub fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    os::move_entry(from, to)
}

/// Whose rules a file name must follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameRules {
    /// Anything but `/` and control characters.
    Linux,
    /// Not `\ / : * ? " < > |` or control characters, no dot or space at the end, not a device
    /// name (`CON`, `PRN`, `AUX`, `NUL`, `COM0`–`COM9`, `LPT0`–`LPT9`, `COM¹` …, `CONIN$`,
    /// `CONOUT$`, also with an extension: `nul.txt`), at most 255 UTF-16 units. Names that
    /// differ only in case, or in dots and spaces at the end, are the same name.
    Windows,
}

/// Why a name cannot be a file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    /// Nothing at all.
    Empty,
    /// A character the system does not take in a name: the separator, a control character,
    /// on Windows also `\ : * ? " < > |`.
    BadChar(char),
    /// A dot or a space at the end (Windows drops them).
    TrailingDotOrSpace,
    /// `.`, `..`, or a Windows device name.
    Reserved,
    /// Longer than the system allows (Windows: 255 UTF-16 units).
    TooLong,
}

/// The longest file name Windows takes, in UTF-16 units.
const WINDOWS_MAX_NAME_UNITS: usize = 255;

/// Device names of Windows, which no file can have even with an extension.
const WINDOWS_DEVICE_NAMES: [&str; 32] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

impl NameRules {
    /// The rules of the system this runs on.
    pub const CURRENT: NameRules = os::NAME_RULES;

    /// Whether `c` may be in a name.
    pub fn allows_char(self, c: char) -> bool {
        match self {
            NameRules::Linux => c != '/' && !c.is_control(),
            NameRules::Windows => {
                !c.is_control()
                    && !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            }
        }
    }

    /// Whether `name` can be the name of a file or folder.
    ///
    /// # Errors
    ///
    /// The first problem found, in the order of [`NameProblem`].
    pub fn check(self, name: &str) -> Result<(), NameProblem> {
        if name.is_empty() {
            return Err(NameProblem::Empty);
        }
        if let Some(c) = name.chars().find(|c| !self.allows_char(*c)) {
            return Err(NameProblem::BadChar(c));
        }
        if name == "." || name == ".." {
            return Err(NameProblem::Reserved);
        }
        if self == NameRules::Windows {
            if name.ends_with(['.', ' ']) {
                return Err(NameProblem::TrailingDotOrSpace);
            }
            if is_windows_device_name(name) {
                return Err(NameProblem::Reserved);
            }
            if name.encode_utf16().count() > WINDOWS_MAX_NAME_UNITS {
                return Err(NameProblem::TooLong);
            }
        }
        Ok(())
    }

    /// `name` made into one that [`NameRules::check`] takes, or empty when nothing usable is
    /// left: characters it does not allow become `_`; a name of dots only becomes empty. On
    /// Windows also: dots and spaces at the end are taken off, a device name gets `_` after its
    /// base (`CON` → `CON_`, `nul.txt` → `nul_.txt`), and a long name is cut.
    pub fn sanitize(self, name: &str) -> String {
        let mut out: String = name
            .chars()
            .map(|c| if self.allows_char(c) { c } else { '_' })
            .collect();
        if self == NameRules::Windows {
            out = cut_utf16(&out, WINDOWS_MAX_NAME_UNITS);
            out.truncate(out.trim_end_matches(['.', ' ']).len());
            if is_windows_device_name(&out) {
                let base = out.find('.').unwrap_or(out.len());
                out.insert(base, '_');
                out = cut_utf16(&out, WINDOWS_MAX_NAME_UNITS);
                out.truncate(out.trim_end_matches(['.', ' ']).len());
            }
        }
        if out.chars().all(|c| c == '.') {
            out.clear();
        }
        out
    }

    /// What a name is compared by: two names with the same key name the same entry of a
    /// folder.
    ///
    /// * Linux: the name.
    /// * Windows: without an alternate data stream (`name:stream`), without dots and spaces at
    ///   the end, in one case.
    pub fn name_key(self, name: &str) -> String {
        match self {
            NameRules::Linux => name.to_owned(),
            NameRules::Windows => {
                let name = name.split(':').next().unwrap_or(name);
                fold_case(name.trim_end_matches(['.', ' ']))
            }
        }
    }
}

/// [`NameRules::check`] with the rules of this system.
///
/// # Errors
///
/// As [`NameRules::check`].
pub fn check_file_name(name: &str) -> Result<(), NameProblem> {
    NameRules::CURRENT.check(name)
}

/// [`NameRules::sanitize`] with the rules of this system.
pub fn sanitize_file_name(name: &str) -> String {
    NameRules::CURRENT.sanitize(name)
}

/// Whether `a` and `b` name the same entry of a folder under the rules of this system
/// ([`NameRules::name_key`]).
pub fn same_file_name(a: &OsStr, b: &OsStr) -> bool {
    let rules = NameRules::CURRENT;
    match rules {
        NameRules::Linux => a == b,
        NameRules::Windows => {
            rules.name_key(&a.to_string_lossy()) == rules.name_key(&b.to_string_lossy())
        }
    }
}

/// Whether `name` is a Windows device name, with or without an extension (`NUL`, `com1.txt`,
/// `LPT¹`). Spaces before the extension do not count (`CON .txt`).
fn is_windows_device_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    WINDOWS_DEVICE_NAMES
        .iter()
        .any(|d| d.eq_ignore_ascii_case(base))
}

/// `text` cut to at most `units` UTF-16 units, at a character boundary.
fn cut_utf16(text: &str, units: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= units
        })
        .collect()
}

/// Letters in one case, one character for one (as NTFS compares names): a letter whose upper
/// case is more than one character stays as it is.
fn fold_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// A Windows path in the `\\?\` form written the ordinary way: `\\?\C:\a` → `C:\a`,
/// `\\?\UNC\server\share\a` → `\\server\share\a`. `None` when `text` is not in that form, or a
/// name in it would mean something else written the ordinary way (a dot or a space at the end,
/// a device name, `.`, `..`, `/`), or it is another kind of `\\?\` path (a volume GUID). Pure,
/// so that both systems test it.
pub fn plain_windows_path(text: &str) -> Option<String> {
    let rest = text.strip_prefix(r"\\?\")?;
    let (head, names) = match rest.get(..4) {
        Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => (r"\\".to_owned(), &rest[4..]),
        _ => {
            let mut chars = rest.chars();
            let (drive, colon) = (chars.next()?, chars.next()?);
            if !drive.is_ascii_alphabetic() || colon != ':' {
                return None;
            }
            match rest.get(2..3) {
                // `C:` alone means the current folder of that drive.
                None => return None,
                Some("\\") => (format!("{drive}:\\"), &rest[3..]),
                Some(_) => return None,
            }
        }
    };
    let parts: Vec<&str> = names.split('\\').collect();
    let last = parts.len().saturating_sub(1);
    for (i, name) in parts.iter().enumerate() {
        if name.is_empty() {
            if i == last {
                continue;
            }
            return None;
        }
        match NameRules::Windows.check(name) {
            // A long name is fine: the length limit is for making names, not for reading them.
            Ok(()) | Err(NameProblem::TooLong) => {}
            Err(_) => return None,
        }
    }
    Some(format!("{head}{names}"))
}

/// The key of a Windows path for comparisons ([`path_key`] on Windows): `/` as `\`, the `\\?\`
/// form as the ordinary one where it can be ([`plain_windows_path`]), letters in one case.
/// Pure, so that both systems test it.
pub fn windows_path_key(text: &str) -> String {
    let text = text.replace('/', "\\");
    let plain = plain_windows_path(&text).unwrap_or(text);
    fold_case(&plain)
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

/// The bytes this user may still write in the volume that holds `dir` (WP-107: a model download
/// checks it before it starts). `dir` need not exist yet: the nearest folder above it that exists
/// is asked.
///
/// * Linux: `statvfs`, `f_bavail × f_frsize` (the blocks free to users who are not root).
/// * Windows: `GetDiskFreeSpaceExW`, the bytes free to the caller (with disk quotas applied).
pub fn free_space(dir: &Path) -> io::Result<u64> {
    let existing = dir
        .ancestors()
        .find(|d| !d.as_os_str().is_empty() && d.is_dir())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("no folder of {} exists", dir.display()),
            )
        })?;
    os::free_space(existing)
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
    // The same list as the name rules (WP-101); a colon also ends the name here (`NUL:`).
    is_windows_device_name(part.split(':').next().unwrap_or(""))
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
    fn free_space_is_read_for_a_folder_that_does_not_exist_yet() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let here = free_space(tmp.path()).expect("free space");
        assert!(here > 0, "a test machine has some room");
        let below = free_space(&tmp.path().join("a").join("b")).expect("free space");
        // The same volume; other processes may write in between.
        let diff = here.abs_diff(below);
        assert!(diff < 512 * 1024 * 1024, "{here} vs {below}");
        assert!(!tmp.path().join("a").exists(), "nothing is created");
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

    // --- Paths and names (WP-101) ---

    #[test]
    fn linux_names_refuse_only_the_separator_and_control_characters() {
        let rules = NameRules::Linux;
        for ok in [
            "a.pdf", "a:b", "a\\b", "CON", "nul.txt", "a.", "a ", "?*<>|\"", "한글", ".hidden",
        ] {
            assert_eq!(rules.check(ok), Ok(()), "{ok}");
        }
        assert_eq!(rules.check(""), Err(NameProblem::Empty));
        assert_eq!(rules.check("a/b"), Err(NameProblem::BadChar('/')));
        assert_eq!(rules.check("a\tb"), Err(NameProblem::BadChar('\t')));
        assert_eq!(rules.check("."), Err(NameProblem::Reserved));
        assert_eq!(rules.check(".."), Err(NameProblem::Reserved));
        assert_eq!(rules.check(&"x".repeat(300)), Ok(()));
    }

    #[test]
    fn windows_names_refuse_its_characters_ends_device_names_and_length() {
        let rules = NameRules::Windows;
        for ok in [
            "a.pdf",
            "한글 문서 (v2).pdf",
            ".hidden",
            "CONSOLE",
            "COM10",
            "LPT",
            "a.con",
            "nul_.txt",
            "x.NUL",
            "a . b",
        ] {
            assert_eq!(rules.check(ok), Ok(()), "{ok}");
        }
        for c in ['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\n', '\u{1}'] {
            assert_eq!(
                rules.check(&format!("a{c}b")),
                Err(NameProblem::BadChar(c)),
                "{c:?}"
            );
        }
        for end in ["a.", "a ", "a. ", "a.pdf."] {
            assert_eq!(
                rules.check(end),
                Err(NameProblem::TrailingDotOrSpace),
                "{end}"
            );
        }
        for device in [
            "CON",
            "con",
            "Prn",
            "AUX",
            "NUL",
            "nul.txt",
            "NUL.tar.gz",
            "COM1",
            "com9.pdf",
            "COM0",
            "LPT1",
            "lpt9",
            "COM\u{b9}",
            "com\u{b2}.txt",
            "LPT\u{b3}",
            "CONIN$",
            "conout$",
            "CON .txt",
        ] {
            assert_eq!(rules.check(device), Err(NameProblem::Reserved), "{device}");
        }
        assert_eq!(rules.check(".."), Err(NameProblem::Reserved));
        assert_eq!(rules.check(&"x".repeat(255)), Ok(()));
        assert_eq!(rules.check(&"x".repeat(256)), Err(NameProblem::TooLong));
        // UTF-16 units count: 127 characters outside the BMP are 254 units, one more is 256.
        assert_eq!(rules.check(&"😀".repeat(127)), Ok(()));
        assert_eq!(rules.check(&"😀".repeat(128)), Err(NameProblem::TooLong));
    }

    #[test]
    fn sanitized_names_pass_the_check_of_their_rules() {
        let linux = NameRules::Linux;
        assert_eq!(linux.sanitize("a/b\tc"), "a_b_c");
        assert_eq!(linux.sanitize("a:b*?.  "), "a:b*?.  ");
        assert_eq!(linux.sanitize("CON"), "CON");
        assert_eq!(linux.sanitize(".."), "");
        assert_eq!(linux.sanitize(""), "");

        let windows = NameRules::Windows;
        assert_eq!(
            windows.sanitize("a/b\\c:d*e?f\"g<h>i|j"),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert_eq!(windows.sanitize("report. . "), "report");
        assert_eq!(windows.sanitize("CON"), "CON_");
        assert_eq!(windows.sanitize("nul.txt"), "nul_.txt");
        assert_eq!(windows.sanitize("com\u{b9}"), "com\u{b9}_");
        assert_eq!(windows.sanitize("..."), "");
        assert_eq!(windows.sanitize(" . "), "");
        let long = windows.sanitize(&"x".repeat(300));
        assert_eq!(long.encode_utf16().count(), 255);
        let device_long = format!("CON.{}", "x".repeat(251));
        assert_eq!(windows.check(&windows.sanitize(&device_long)), Ok(()));
        for name in [
            "a/b",
            "CON",
            "a.",
            "x".repeat(400).as_str(),
            "LPT1. ",
            "한글?",
            "😀".repeat(200).as_str(),
        ] {
            for rules in [linux, windows] {
                let clean = rules.sanitize(name);
                assert!(
                    clean.is_empty() || rules.check(&clean).is_ok(),
                    "{rules:?} {name}"
                );
            }
        }
    }

    #[test]
    fn windows_name_keys_ignore_case_trailing_dots_spaces_and_streams() {
        let windows = NameRules::Windows;
        let key = windows.name_key(".refdesk");
        for same in [
            ".REFDESK",
            ".refdesk.",
            ".refdesk ",
            ".ReFdEsK. .",
            ".refdesk:x",
            ".refdesk::$DATA",
        ] {
            assert_eq!(windows.name_key(same), key, "{same}");
        }
        assert_ne!(windows.name_key(".refdesk2"), key);
        assert_ne!(windows.name_key("refdesk"), key);
        assert_eq!(windows.name_key("Ä.pdf"), windows.name_key("ä.PDF"));

        let linux = NameRules::Linux;
        assert_ne!(linux.name_key(".REFDESK"), linux.name_key(".refdesk"));
        assert_ne!(linux.name_key(".refdesk."), linux.name_key(".refdesk"));
    }

    #[test]
    fn same_file_name_follows_the_rules_of_this_system() {
        let (a, b) = (OsStr::new(".refdesk"), OsStr::new(".REFDESK"));
        assert!(same_file_name(a, a));
        assert_eq!(
            same_file_name(a, b),
            NameRules::CURRENT == NameRules::Windows
        );
    }

    #[test]
    fn verbatim_windows_paths_are_written_the_ordinary_way_when_they_can_be() {
        let plain = |t: &str| plain_windows_path(t);
        assert_eq!(
            plain(r"\\?\C:\docs\a.pdf").as_deref(),
            Some(r"C:\docs\a.pdf")
        );
        assert_eq!(plain(r"\\?\c:\").as_deref(), Some(r"c:\"));
        assert_eq!(
            plain(r"\\?\UNC\server\share\a.pdf").as_deref(),
            Some(r"\\server\share\a.pdf")
        );
        assert_eq!(
            plain(r"\\?\unc\server\share").as_deref(),
            Some(r"\\server\share")
        );
        let long = format!(r"\\?\C:\{}\a.pdf", "d".repeat(300));
        assert_eq!(plain(&long), Some(long[4..].to_owned()));
        for kept in [
            r"\\?\C:\docs\a.",
            r"\\?\C:\docs \a.pdf",
            r"\\?\C:\NUL",
            r"\\?\C:\x\com1.txt",
            r"\\?\C:\a\..\b",
            r"\\?\C:\a\.\b",
            r"\\?\C:\a/b",
            r"\\?\C:\a\\b",
            r"\\?\C:",
            r"\\?\C:a",
            r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}\a.pdf",
            r"\\?\UNC\server\share\x.",
        ] {
            assert_eq!(plain(kept), None, "{kept}");
        }
        for not_verbatim in [r"C:\a.pdf", r"\\server\share", "/home/u/a.pdf", r"\\.\C:\a"] {
            assert_eq!(plain(not_verbatim), None, "{not_verbatim}");
        }
    }

    #[test]
    fn windows_path_keys_ignore_case_separators_and_the_verbatim_prefix() {
        let key = windows_path_key(r"C:\X\A.pdf");
        for same in [
            r"c:/x/a.PDF",
            r"\\?\C:\X\A.pdf",
            r"\\?\c:\x\a.pdf",
            "C:/X\\a.pdf",
        ] {
            assert_eq!(windows_path_key(same), key, "{same}");
        }
        assert_ne!(windows_path_key(r"C:\X\B.pdf"), key);
        assert_eq!(
            windows_path_key(r"\\?\UNC\Server\Share\a.pdf"),
            windows_path_key(r"\\server\share\A.PDF")
        );
        assert_eq!(windows_path_key("한글/문서.pdf"), r"한글\문서.PDF");
    }

    #[test]
    fn the_hidden_and_system_attributes_hide() {
        assert!(!attributes_are_hidden(0));
        assert!(!attributes_are_hidden(0x10 | 0x20 | 0x1)); // directory, archive, read-only
        assert!(attributes_are_hidden(0x2));
        assert!(!attributes_are_hidden(0x4)); // system only: shown, as in File Explorer
        assert!(attributes_are_hidden(0x2 | 0x4 | 0x20));
    }

    #[test]
    fn canonical_paths_are_plain_and_keys_match_two_spellings() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Doc.pdf");
        std::fs::write(&file, b"%PDF").unwrap();
        let real = canonical(&file).unwrap();
        assert!(real.is_absolute());
        assert!(
            !real.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            real.display()
        );
        assert_eq!(
            canonical(&dir.path().join(".").join("Doc.pdf")).unwrap(),
            real
        );
        assert_eq!(plain_path(&real), real);
        assert!(same_path(&real, &real));
        assert!(path_key(&real).starts_with(&path_key(real.parent().unwrap())));
        assert!(canonical(&dir.path().join("missing.pdf")).is_err());
    }

    #[test]
    fn same_entry_tells_one_entry_from_two() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
        std::fs::write(&a, b"1").unwrap();
        std::fs::write(&b, b"1").unwrap();
        assert!(same_entry(&a, &a).unwrap());
        assert!(same_entry(&a, &dir.path().join(".").join("a.pdf")).unwrap());
        assert!(!same_entry(&a, &b).unwrap());
        assert!(same_entry(dir.path(), dir.path()).unwrap());
        assert!(!same_entry(dir.path(), &a).unwrap());
        assert!(same_entry(&a, &dir.path().join("missing")).is_err());
    }

    #[test]
    fn dot_names_are_hidden_on_both_systems() {
        let dir = tempfile::tempdir().unwrap();
        let (shown, hidden) = (dir.path().join("a.pdf"), dir.path().join(".a.pdf"));
        std::fs::write(&shown, b"").unwrap();
        std::fs::write(&hidden, b"").unwrap();
        let meta = |p: &Path| std::fs::symlink_metadata(p).unwrap();
        assert!(!is_hidden(&shown, &meta(&shown)));
        assert!(is_hidden(&hidden, &meta(&hidden)));
        assert!(!is_hidden_path(&shown));
        assert!(is_hidden_path(&hidden));
        assert!(is_hidden_path(&dir.path().join(".gone")));
        let listed: Vec<(String, bool)> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    is_hidden_entry(&e),
                )
            })
            .collect();
        assert!(listed.contains(&("a.pdf".to_owned(), false)));
        assert!(listed.contains(&(".a.pdf".to_owned(), true)));
    }

    #[test]
    fn move_entry_moves_files_and_folders() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.pdf"), dir.path().join("b.pdf"));
        std::fs::write(&a, b"a").unwrap();
        move_entry(&a, &b).unwrap();
        assert!(!a.exists());
        assert_eq!(std::fs::read(&b).unwrap(), b"a");
        let (d, e) = (dir.path().join("d"), dir.path().join("e"));
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("x.pdf"), b"x").unwrap();
        move_entry(&d, &e).unwrap();
        assert!(e.join("x.pdf").is_file());
        assert!(move_entry(&dir.path().join("missing"), &dir.path().join("m2")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_paths_and_names_follow_its_rules() {
        let dir = tempfile::tempdir().unwrap();
        // The folder by its long names: the temporary folder may come with a short 8.3 name
        // (`C:\Users\RUNNER~1\…` on the CI runner), which `canonical` makes long and `path_key`
        // does not.
        let file = canonical(dir.path()).unwrap().join("Doc.pdf");
        std::fs::write(&file, b"%PDF").unwrap();
        let real = canonical(&file).unwrap();
        // Another case and the `\\?\` form give the same real path, in the ordinary form.
        let upper = PathBuf::from(file.to_string_lossy().to_uppercase());
        assert_eq!(canonical(&upper).unwrap(), real);
        let verbatim = std::fs::canonicalize(&file).unwrap();
        assert!(verbatim.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(canonical(&verbatim).unwrap(), real);
        assert_eq!(plain_path(&verbatim), real);
        assert!(same_path(&upper, &real));
        assert!(same_path(&verbatim, &real));
        assert!(same_entry(&upper, &file).unwrap());
        assert_eq!(NameRules::CURRENT, NameRules::Windows);

        // A case-only rename works and does not count as "already there".
        let renamed = dir.path().join("DOC.PDF");
        move_entry(&file, &renamed).unwrap();
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["DOC.PDF"]);

        // A move never replaces another file.
        let other = dir.path().join("other.pdf");
        std::fs::write(&other, b"other").unwrap();
        let err = move_entry(&renamed, &other).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&other).unwrap(), b"other");

        // Long paths.
        let mut deep = dir.path().to_path_buf();
        for i in 0..6 {
            deep.push(format!("{i}-{}", "d".repeat(50)));
        }
        std::fs::create_dir_all(&deep).unwrap();
        let long = deep.join("a.pdf");
        assert!(long.as_os_str().len() > 300);
        std::fs::write(&long, b"%PDF").unwrap();
        let real_long = canonical(&long).unwrap();
        assert!(!real_long.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(std::fs::read(&real_long).unwrap(), b"%PDF");
        let moved_long = deep.join("b.pdf");
        move_entry(&real_long, &moved_long).unwrap();
        assert!(moved_long.is_file());

        // The hidden attribute hides.
        let secret = dir.path().join("secret.pdf");
        std::fs::write(&secret, b"").unwrap();
        assert!(!is_hidden_path(&secret));
        set_hidden(&secret);
        assert!(is_hidden_path(&secret));
        assert!(is_hidden(
            &secret,
            &std::fs::symlink_metadata(&secret).unwrap()
        ));
    }

    /// Sets the hidden attribute (test only; the app never sets attributes).
    #[cfg(windows)]
    fn set_hidden(path: &Path) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_HIDDEN, GetFileAttributesW, SetFileAttributesW,
        };
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a NUL-terminated path.
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        // SAFETY: as above.
        assert_ne!(
            unsafe { SetFileAttributesW(wide.as_ptr(), attrs | FILE_ATTRIBUTE_HIDDEN) },
            0
        );
    }
}
