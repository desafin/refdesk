//! The Windows side of [`crate::platform`].
//!
//! Filled in by WP-100: the data folders (PORT-3), the single-instance pipe (PORT-4, §4.11),
//! documents read into memory (PORT-6), `mtime`, `file:` URI bytes and replacing files. The
//! other functions are safe placeholders that later work packages replace (marked `WP-10x`).

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs::Metadata;
use std::io::{self, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING,
    ERROR_LOCK_VIOLATION, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
    ERROR_SHARING_VIOLATION, ERROR_SUCCESS, FALSE, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree, TRUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentProcessId, INFINITE, OpenProcessToken,
    WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::AssocIsDangerous;
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use super::DocumentSource;
use crate::store::Paths;

/// Where every single-instance pipe lives.
const PIPE_PREFIX: &str = r"\\.\pipe\";

/// How often [`replace_file`] tries, and how long it waits in between.
const REPLACE_TRIES: u32 = 20;
const REPLACE_PAUSE: Duration = Duration::from_millis(50);

/// The pipe's buffer sizes; a request is one short line.
const PIPE_BUFFER: u32 = 64 * 1024;

/// How long a server waits, per read, for the client to read its answer and close its end
/// before disconnecting. A client reads its answer at once; this only bounds a misbehaving one,
/// which holds the single pipe instance meanwhile.
const LINGER: Duration = Duration::from_millis(250);

pub(super) fn default_paths() -> Paths {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = || directories::BaseDirs::new();
    let user = directories::UserDirs::new();
    let app_data = var("APPDATA").or_else(|| base().map(|b| b.config_dir().to_path_buf()));
    let local_app_data =
        var("LOCALAPPDATA").or_else(|| base().map(|b| b.data_local_dir().to_path_buf()));
    let pictures = user
        .as_ref()
        .and_then(|u| u.picture_dir().map(Path::to_path_buf));
    let documents = user
        .as_ref()
        .and_then(|u| u.document_dir().map(Path::to_path_buf));
    let pipe = pipe_name().unwrap_or_else(|err| {
        // Still private (the pipe's ACL names this user), just not unique per user.
        log::warn!("cannot read this user's SID or session: {err}");
        PathBuf::from(format!("{PIPE_PREFIX}refdesk-unknown-user"))
    });
    Paths::from_windows_values(
        app_data,
        local_app_data,
        pictures,
        documents,
        pipe,
        &std::env::temp_dir(),
    )
}

pub(super) fn mtime_secs(meta: &Metadata) -> i64 {
    let Ok(modified) = meta.modified() else {
        return 0;
    };
    let secs = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
    match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => secs(after),
        // Before 1970: round down, as `st_mtime` does.
        Err(before) => {
            let d = before.duration();
            -secs(d) - i64::from(d.subsec_nanos() > 0)
        }
    }
}

pub(super) fn os_string_from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    String::from_utf8(bytes).ok().map(OsString::from)
}

pub(super) fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

pub(super) fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 1;
    loop {
        match std::fs::rename(from, to) {
            Err(err) if tries < REPLACE_TRIES && held_open(&err) => {
                tries += 1;
                std::thread::sleep(REPLACE_PAUSE);
            }
            result => return result,
        }
    }
}

/// Whether a rename failed because another program has the target open.
fn held_open(err: &io::Error) -> bool {
    [
        ERROR_SHARING_VIOLATION,
        ERROR_ACCESS_DENIED,
        ERROR_LOCK_VIOLATION,
    ]
    .iter()
    .any(|&code| is_os_error(err, code))
}

pub(super) fn read_document(path: &Path) -> io::Result<DocumentSource> {
    std::fs::read(path).map(DocumentSource::Bytes)
}

pub(super) fn is_executable(_meta: &Metadata) -> bool {
    // No execute permission here: the type decides (`is_dangerous_to_open`).
    false
}

pub(super) fn is_dangerous_to_open(path: &Path, _meta: &Metadata) -> bool {
    if is_remote(path) {
        return true;
    }
    let pathext = std::env::var("PATHEXT").ok();
    // The name as written, and the one the file system holds: a short 8.3 name such as
    // `EVIL~1.APP` stands for `evil.appref-ms`, and the shell may go by either.
    let real = std::fs::canonicalize(path).ok();
    [path.file_name(), real.as_deref().and_then(Path::file_name)]
        .into_iter()
        .flatten()
        .any(|name| match name.to_str() {
            Some(name) => {
                super::is_dangerous_windows_name(name, pathext.as_deref())
                    || super::windows_type(name).is_some_and(|ty| assoc_is_dangerous(&ty))
            }
            // Not valid Unicode (a lone surrogate): nothing to judge it by.
            None => true,
        })
}

/// What the shell says of a file type (`exe`, without the dot): `AssocIsDangerous`, which
/// knows the system's own list and the types marked "always unsafe" in the registry.
fn assoc_is_dangerous(ty: &str) -> bool {
    let assoc = wide(OsStr::new(&format!(".{ty}")));
    // SAFETY: `assoc` is a NUL-terminated UTF-16 string that lives across the call.
    unsafe { AssocIsDangerous(assoc.as_ptr()) != 0 }
}

pub(super) fn is_remote(path: &Path) -> bool {
    super::is_remote_name(&path.to_string_lossy(), PATH_STYLE)
}

pub(super) const PATH_STYLE: super::PathStyle = super::PathStyle::Windows;

pub(super) fn on_battery() -> Option<bool> {
    let mut status = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 0,
        BatteryLifePercent: 0,
        SystemStatusFlag: 0,
        BatteryLifeTime: 0,
        BatteryFullLifeTime: 0,
    };
    // SAFETY: `status` is a valid, writable SYSTEM_POWER_STATUS.
    if unsafe { GetSystemPowerStatus(&mut status) } == FALSE {
        return None;
    }
    super::power_status_on_battery(status.ACLineStatus, status.BatteryFlag)
}

pub(super) fn ui_language() -> Option<String> {
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: a null buffer with length 0 asks for the length needed.
    let sized = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, ptr::null_mut(), &mut len)
    };
    if sized == FALSE || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` holds `len` UTF-16 units, as the call above asked for.
    let filled = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len)
    };
    if filled == FALSE {
        return None;
    }
    super::first_of_multi_string(&buf)
}

// ------------------------------------------------------------------------------------------------
// Paths and names (WP-101)
// ------------------------------------------------------------------------------------------------

pub(super) const NAME_RULES: super::NameRules = super::NameRules::Windows;

pub(super) fn canonical(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path).map(|real| plain_path(&real))
}

pub(super) fn plain_path(path: &Path) -> PathBuf {
    match path.to_str().and_then(super::plain_windows_path) {
        Some(plain) => PathBuf::from(plain),
        None => path.to_path_buf(),
    }
}

pub(super) fn path_key(path: &Path) -> PathBuf {
    PathBuf::from(super::windows_path_key(&path.to_string_lossy()))
}

pub(super) fn same_entry(a: &Path, b: &Path) -> io::Result<bool> {
    Ok(file_id(a)? == file_id(b)?)
}

/// The volume serial number and the file index of the entry at `path` (a link is not followed).
fn file_id(path: &Path) -> io::Result<(u32, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        GetFileInformationByHandle,
    };
    // No access is asked for: the identity needs none, so a file another program holds opens.
    // Backup semantics open folders too.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    // SAFETY: a plain C struct; all zeros is a valid value of it.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` stays open during the call and `info` is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok((info.dwVolumeSerialNumber, index))
}

pub(super) fn has_hidden_attribute(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    super::attributes_are_hidden(meta.file_attributes())
}

pub(super) fn entry_has_hidden_attribute(entry: &std::fs::DirEntry) -> bool {
    // The listing brought the attributes along: no system call.
    entry.metadata().is_ok_and(|m| has_hidden_attribute(&m))
}

pub(super) fn path_has_hidden_attribute(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| has_hidden_attribute(&m))
}

pub(super) fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (from, to) = (long_wide(from)?, long_wide(to)?);
    let mut tries = 1;
    loop {
        // No MOVEFILE_REPLACE_EXISTING: an entry at `to` makes the move fail.
        // SAFETY: both are NUL-terminated UTF-16 strings that outlive the call.
        let result = if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == FALSE {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        match result {
            Err(err) if tries < REPLACE_TRIES && held_open(&err) => {
                tries += 1;
                std::thread::sleep(REPLACE_PAUSE);
            }
            result => return result,
        }
    }
}

/// `path` as a NUL-terminated UTF-16 string that Win32 functions take even when it is longer
/// than 260 characters: absolute, and in the `\\?\` form when it is long (as `std` does for
/// its own calls).
fn long_wide(path: &Path) -> io::Result<Vec<u16>> {
    /// Below this length the ordinary form works (MAX_PATH less room for a short 8.3 name).
    const SHORT: usize = 248;
    let full = std::path::absolute(path)?;
    let units: Vec<u16> = full.as_os_str().encode_wide().collect();
    let unit = |c: u8| u16::from(c);
    let (sep, dot, question) = (unit(b'\\'), unit(b'.'), unit(b'?'));
    let prefixed =
        units.starts_with(&[sep, sep, question, sep]) || units.starts_with(&[sep, sep, dot, sep]);
    let mut out: Vec<u16> = if units.len() < SHORT || prefixed {
        units
    } else if units.starts_with(&[sep, sep]) {
        // `\\server\share\…` → `\\?\UNC\server\share\…`
        OsStr::new(r"\\?\UNC")
            .encode_wide()
            .chain(units[1..].iter().copied())
            .collect()
    } else {
        OsStr::new(r"\\?\").encode_wide().chain(units).collect()
    };
    out.push(0);
    Ok(out)
}

// ------------------------------------------------------------------------------------------------
// Win32 helpers
// ------------------------------------------------------------------------------------------------

fn is_os_error(err: &io::Error, code: u32) -> bool {
    err.raw_os_error() == i32::try_from(code).ok()
}

/// `text` as a NUL-terminated UTF-16 string.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// Memory the system allocated with `LocalAlloc`, freed on drop.
struct LocalMemory(*mut core::ffi::c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a function documented to allocate with LocalAlloc,
            // and nothing else frees it.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Calls `f` with the SID of the user this process runs as.
fn with_user_sid<T>(f: impl FnOnce(PSID) -> io::Result<T>) -> io::Result<T> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo handle of this process needs no closing; `token` receives a new handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `token` is a handle this function owns from here on.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut len = 0u32;
    // SAFETY: asks for the size only (no buffer); fails with ERROR_INSUFFICIENT_BUFFER.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            ptr::null_mut(),
            0,
            &mut len,
        )
    };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    // u64 elements: TOKEN_USER holds pointers, so the buffer must be aligned for them.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` has room for `len` bytes.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call filled `buf` with a TOKEN_USER whose SID points into `buf`, which lives
    // until `f` returns.
    let user = unsafe { &*buf.as_ptr().cast::<TOKEN_USER>() };
    f(user.User.Sid)
}

/// `S-1-5-21-…`.
fn sid_string(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = ptr::null_mut();
    // SAFETY: `sid` is a valid SID; `text` receives a LocalAlloc'ed string.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    let _free = LocalMemory(text.cast());
    // SAFETY: the string is NUL-terminated and stays allocated until `_free` drops.
    let units = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        std::slice::from_raw_parts(text, len)
    };
    Ok(String::from_utf16_lossy(units))
}

/// `\\.\pipe\refdesk-<user SID>-<session ID>`: one per user and logon session (PORT-4).
fn pipe_name() -> io::Result<PathBuf> {
    let sid = with_user_sid(sid_string)?;
    let mut session = 0u32;
    // SAFETY: plain call with a valid out pointer.
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(format!(
        "{PIPE_PREFIX}refdesk-{sid}-{session}"
    )))
}

fn is_pipe_name(endpoint: &Path) -> bool {
    endpoint
        .to_str()
        .and_then(|s| s.get(..PIPE_PREFIX.len()))
        .is_some_and(|p| p.eq_ignore_ascii_case(PIPE_PREFIX))
}

fn not_a_pipe(endpoint: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{} is not a pipe name", endpoint.display()),
    )
}

/// A security descriptor owned by this user whose only entry gives this user full access.
fn owner_only_descriptor() -> io::Result<LocalMemory> {
    let sid = with_user_sid(sid_string)?;
    let sddl = wide(OsStr::new(&format!("O:{sid}D:P(A;;GA;;;{sid})")));
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated; `descriptor` receives a LocalAlloc'ed descriptor.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(LocalMemory(descriptor))
}

/// Fails unless this user owns the pipe at the other end of `pipe`: a pipe of our name made
/// by someone else (before refdesk started) must not receive our file names.
fn check_owner(pipe: &OwnedHandle, endpoint: &Path) -> io::Result<()> {
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: valid handle and out pointers; the owner points into `descriptor`.
    let status = unsafe {
        GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let _free = LocalMemory(descriptor);
    // SAFETY: both are valid SIDs while `_free` and the token buffer live.
    let ours = with_user_sid(|me| Ok(unsafe { EqualSid(me, owner) } != FALSE))?;
    if ours {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} belongs to another user", endpoint.display()),
        ))
    }
}

fn timeout_ms(timeout: Option<Duration>) -> u32 {
    match timeout {
        None => INFINITE,
        Some(t) => u32::try_from(t.as_millis()).map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1)),
    }
}

/// Starts one overlapped operation on `handle` with `start` and waits for it, at most
/// `timeout`. Returns the number of bytes transferred. On a timeout the operation is cancelled
/// and waited for, so the buffers it uses are free again when this returns.
fn overlapped(
    handle: HANDLE,
    timeout: Option<Duration>,
    start: impl FnOnce(*mut OVERLAPPED) -> windows_sys::core::BOOL,
) -> io::Result<u32> {
    // SAFETY: plain call; no name, no security attributes. Manual reset, not signalled.
    let event = unsafe { CreateEventW(ptr::null(), TRUE, FALSE, ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle that nothing else owns.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    let mut ov = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..OVERLAPPED::default()
    };
    if start(&mut ov) == FALSE {
        let err = io::Error::last_os_error();
        if !is_os_error(&err, ERROR_IO_PENDING) {
            return Err(err);
        }
        // SAFETY: `ov.hEvent` is the event above.
        let waited = unsafe { WaitForSingleObject(ov.hEvent, timeout_ms(timeout)) };
        if waited != WAIT_OBJECT_0 {
            let mut done = 0u32;
            // SAFETY: cancels this one operation, then waits for it to finish so that `ov`
            // and the caller's buffer are no longer in use.
            let finished = unsafe {
                CancelIoEx(handle, &ov);
                GetOverlappedResult(handle, &ov, &mut done, TRUE)
            };
            if finished != FALSE {
                // It completed just before the cancellation.
                return Ok(done);
            }
            return Err(if waited == WAIT_TIMEOUT {
                io::Error::new(io::ErrorKind::TimedOut, "the pipe did not answer in time")
            } else {
                io::Error::last_os_error()
            });
        }
    }
    let mut done = 0u32;
    // SAFETY: the operation has completed; this only reads its result.
    if unsafe { GetOverlappedResult(handle, &ov, &mut done, FALSE) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(done)
}

// ------------------------------------------------------------------------------------------------
// Single instance: a named pipe (docs/ARCHITECTURE.md §4.11)
// ------------------------------------------------------------------------------------------------

/// One connection of the single-instance pipe.
pub(crate) struct IpcStream {
    pipe: Arc<OwnedHandle>,
    /// The server's end of the one pipe instance (disconnected on drop) or a client's handle.
    server: bool,
    timeout: Cell<Option<Duration>>,
    /// The server wrote something the client may not have read yet.
    answered: Cell<bool>,
}

impl IpcStream {
    fn new(pipe: Arc<OwnedHandle>, server: bool) -> IpcStream {
        IpcStream {
            pipe,
            server,
            timeout: Cell::new(None),
            answered: Cell::new(false),
        }
    }

    /// Limits every later read and write to `timeout`.
    pub(crate) fn set_timeout(&self, timeout: Duration) -> io::Result<()> {
        self.timeout.set(Some(timeout));
        Ok(())
    }

    fn handle(&self) -> HANDLE {
        self.pipe.as_raw_handle()
    }
}

impl Read for &IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let handle = self.handle();
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let data = buf.as_mut_ptr();
        // SAFETY: `buf` outlives the operation (`overlapped` waits for it); no byte count
        // pointer with an OVERLAPPED, as documented.
        let read = overlapped(handle, self.timeout.get(), |ov| unsafe {
            ReadFile(handle, data, len, ptr::null_mut(), ov)
        });
        match read {
            Ok(n) => Ok(n as usize),
            // The other end closed: the end of the stream.
            Err(err)
                if is_os_error(&err, ERROR_BROKEN_PIPE)
                    || is_os_error(&err, ERROR_PIPE_NOT_CONNECTED) =>
            {
                Ok(0)
            }
            Err(err) => Err(err),
        }
    }
}

impl Write for &IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let handle = self.handle();
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let data = buf.as_ptr();
        // SAFETY: as in `read`.
        let written = overlapped(handle, self.timeout.get(), |ov| unsafe {
            WriteFile(handle, data, len, ptr::null_mut(), ov)
        })?;
        if self.server {
            self.answered.set(true);
        }
        Ok(written as usize)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for IpcStream {
    fn drop(&mut self) {
        if !self.server {
            return;
        }
        if self.answered.get() {
            // Disconnecting throws away what the client has not read yet, so wait (briefly)
            // until it has read the answer and closed its end.
            let me: &IpcStream = self;
            me.timeout.set(Some(LINGER));
            let mut rest = [0u8; 256];
            for _ in 0..4 {
                match (&*me).read(&mut rest) {
                    Ok(n) if n > 0 => {}
                    _ => break,
                }
            }
        }
        // SAFETY: the server's handle of the pipe; makes the instance ready for the next client.
        unsafe { DisconnectNamedPipe(self.handle()) };
    }
}

/// The server's end of the single-instance pipe: one pipe instance that serves one client
/// after the other, so the name never disappears while refdesk runs.
pub(crate) struct IpcServer {
    pipe: Arc<OwnedHandle>,
}

impl IpcServer {
    /// Creates the pipe `endpoint` (`\\.\pipe\…`): only this user may open it (its ACL names
    /// only this user, who also owns it), clients on other computers are refused, and if a pipe
    /// of that name already exists — another instance, or someone trying to take the name — it
    /// fails with [`io::ErrorKind::AddrInUse`] instead of joining it.
    pub(crate) fn bind(endpoint: &Path) -> io::Result<IpcServer> {
        if !is_pipe_name(endpoint) {
            return Err(not_a_pipe(endpoint));
        }
        let name = wide(endpoint.as_os_str());
        let descriptor = owner_only_descriptor()?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: FALSE,
        };
        // SAFETY: `name` is NUL-terminated; `attributes` and its descriptor live across the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER,
                PIPE_BUFFER,
                0,
                &attributes,
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            let err = io::Error::last_os_error();
            if is_os_error(&err, ERROR_ACCESS_DENIED) || is_os_error(&err, ERROR_PIPE_BUSY) {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    format!("another instance is listening on {}", endpoint.display()),
                ));
            }
            return Err(err);
        }
        // SAFETY: a new handle that nothing else owns.
        let pipe = unsafe { OwnedHandle::from_raw_handle(pipe) };
        Ok(IpcServer {
            pipe: Arc::new(pipe),
        })
    }

    /// Waits for the next client. The previous connection must have been dropped.
    pub(crate) fn accept(&self) -> io::Result<IpcStream> {
        let handle = self.pipe.as_raw_handle();
        // SAFETY: the server handle; `overlapped` waits for the operation to finish.
        let connected = overlapped(handle, None, |ov| unsafe { ConnectNamedPipe(handle, ov) });
        match connected {
            Ok(_) => {}
            // A client came between the last disconnect and this call: connected already.
            Err(err) if is_os_error(&err, ERROR_PIPE_CONNECTED) => {}
            Err(err) => {
                // For example a client that left before we got to it (ERROR_NO_DATA): free the
                // instance for the next one.
                // SAFETY: the server handle.
                unsafe { DisconnectNamedPipe(handle) };
                return Err(err);
            }
        }
        Ok(IpcStream::new(Arc::clone(&self.pipe), true))
    }
}

pub(super) fn ipc_connect(endpoint: &Path, wait: Duration) -> io::Result<Option<IpcStream>> {
    if !is_pipe_name(endpoint) {
        return Err(not_a_pipe(endpoint));
    }
    let name = wide(endpoint.as_os_str());
    let mut waited = false;
    loop {
        // SAFETY: `name` is NUL-terminated. The identification level keeps the server from
        // acting as this user.
        let pipe = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_NONE,
                ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                ptr::null_mut(),
            )
        };
        if pipe != INVALID_HANDLE_VALUE {
            // SAFETY: a new handle that nothing else owns.
            let pipe = unsafe { OwnedHandle::from_raw_handle(pipe) };
            check_owner(&pipe, endpoint)?;
            // Lets the running instance bring its window forward when it gets the request
            // (PORT-4). A failure only means its window may flash instead.
            // SAFETY: plain call.
            unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            return Ok(Some(IpcStream::new(Arc::new(pipe), false)));
        }
        let err = io::Error::last_os_error();
        if is_os_error(&err, ERROR_FILE_NOT_FOUND) {
            return Ok(None);
        }
        if !is_os_error(&err, ERROR_PIPE_BUSY) {
            return Err(err);
        }
        if waited {
            // Still serving someone else after `wait`: like a peer that does not answer.
            return Ok(None);
        }
        waited = true;
        // SAFETY: `name` is NUL-terminated. Returns when the instance is free or on timeout;
        // either way the open is tried once more.
        unsafe { WaitNamedPipeW(name.as_ptr(), timeout_ms(Some(wait))) };
    }
}

pub(super) fn ipc_remove_endpoint(_endpoint: &Path) {
    // A pipe goes away with its last handle.
}

// ------------------------------------------------------------------------------------------------
// The embedded translation engine (WP-104)
// ------------------------------------------------------------------------------------------------

#[cfg(feature = "embedded-vulkan")]
pub(super) fn prepare_gpu_library() -> Option<&'static str> {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

    unsafe extern "C" {
        /// The C runtime's `_putenv_s` (UCRT). ggml reads its switches with `getenv`, which sees
        /// the C runtime's copy of the environment; `SetEnvironmentVariableW` (and so
        /// `std::env::set_var`) does not change that copy, `_putenv_s` changes both.
        fn _putenv_s(name: *const core::ffi::c_char, value: *const core::ffi::c_char) -> i32;
    }

    let name = wide(OsStr::new("vulkan-1.dll"));
    // SAFETY: `name` is NUL-terminated; no file handle. The module stays loaded for the life of
    // the process, which is what the delayed import of refdesk.exe then finds by name.
    let module =
        unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if !module.is_null() {
        return None;
    }
    // SAFETY: both strings are NUL-terminated literals. Called once, on the engine thread,
    // before llama.cpp starts; the C runtime locks its environment itself.
    let set = unsafe { _putenv_s(c"GGML_DISABLE_VULKAN".as_ptr(), c"1".as_ptr()) };
    if set != 0 {
        log::warn!("translate: could not set GGML_DISABLE_VULKAN ({set})");
    }
    Some("no vulkan-1.dll in System32 (no Vulkan driver): the engine runs on the CPU")
}

#[cfg(not(feature = "embedded-vulkan"))]
pub(super) fn prepare_gpu_library() -> Option<&'static str> {
    None
}

pub(super) fn free_space(dir: &Path) -> io::Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide_dir = long_wide(dir)?;
    let mut available = 0u64;
    // SAFETY: `wide_dir` is NUL-terminated and outlives the call; the two other results are not
    // asked for (null is allowed).
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide_dir.as_ptr(),
            &mut available,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if ok == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;

    #[test]
    fn the_pipe_name_carries_the_user_and_the_session() {
        let name = pipe_name().unwrap();
        let name = name.to_str().unwrap();
        assert!(name.starts_with(r"\\.\pipe\refdesk-S-1-5-"), "{name}");
        assert!(is_pipe_name(Path::new(name)));
        assert_eq!(Paths::from_env().socket_path, PathBuf::from(name));
    }

    #[test]
    fn a_pipe_is_owned_by_this_user_and_refuses_a_second_server() {
        let name = PathBuf::from(format!(
            r"\\.\pipe\refdesk-test-owner-{}",
            std::process::id()
        ));
        let _server = IpcServer::bind(&name).unwrap();
        let client = ipc_connect(&name, Duration::from_secs(1)).unwrap();
        assert!(client.is_some(), "check_owner accepted our own pipe");
        let err = IpcServer::bind(&name).err().unwrap();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn a_path_that_is_not_a_pipe_name_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("r.sock");
        assert_eq!(
            IpcServer::bind(&file).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(ipc_connect(&file, Duration::ZERO).is_err());
    }

    #[test]
    fn a_missing_pipe_is_nobody() {
        let name = PathBuf::from(format!(
            r"\\.\pipe\refdesk-test-missing-{}",
            std::process::id()
        ));
        assert!(ipc_connect(&name, Duration::ZERO).unwrap().is_none());
    }

    #[test]
    fn mtime_before_1970_rounds_down() {
        // Only the arithmetic: Windows file times can predate 1970.
        let d = Duration::from_millis(1500);
        let secs = |d: Duration| i64::try_from(d.as_secs()).unwrap();
        assert_eq!(-secs(d) - i64::from(d.subsec_nanos() > 0), -2);
    }

    #[test]
    fn non_utf8_uri_bytes_are_refused() {
        assert_eq!(os_string_from_bytes(vec![b'a', 0xff]), None);
    }

    #[test]
    fn data_folders_follow_appdata_and_localappdata() {
        // Reads the variables of this test process only; nothing is created.
        let paths = default_paths();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            assert_eq!(paths.state_dir, PathBuf::from(local).join("refdesk"));
        }
        if let Some(roaming) = std::env::var_os("APPDATA") {
            assert_eq!(paths.config_dir, PathBuf::from(roaming).join("refdesk"));
        }
    }

    #[test]
    fn the_shell_and_pathext_mark_programs_as_dangerous() {
        // What Windows itself says, before refdesk's own list.
        assert!(assoc_is_dangerous("exe"));
        assert!(assoc_is_dangerous("lnk"));
        assert!(!assoc_is_dangerous("pdf"));
        assert!(!assoc_is_dangerous("txt"));
        let pathext = std::env::var("PATHEXT").unwrap();
        assert!(super::super::is_dangerous_windows_name(
            "a.exe",
            Some(&pathext)
        ));
        assert!(!super::super::is_dangerous_windows_name(
            "a.txt",
            Some(&pathext)
        ));
    }

    /// The short 8.3 name of `path`, when the volume makes them.
    fn short_name(path: &Path) -> Option<PathBuf> {
        let long = wide(path.as_os_str());
        let mut buf = vec![0u16; 1024];
        // SAFETY: both buffers live across the call; the length is that of `buf`.
        let n = unsafe { GetShortPathNameW(long.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
        let n = usize::try_from(n)
            .ok()
            .filter(|&n| n > 0 && n < buf.len())?;
        let short = PathBuf::from(OsString::from_wide(&buf[..n]));
        (short != path).then_some(short)
    }

    #[test]
    fn real_files_are_judged_by_type_and_by_the_name_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, b"x").unwrap();
            let meta = std::fs::metadata(&path).unwrap();
            (path, meta)
        };
        for name in ["tool.exe", "link.lnk", "Setup.MSI", "run.appref-ms"] {
            let (path, meta) = file(name);
            assert!(is_dangerous_to_open(&path, &meta), "{name}");
        }
        for name in ["a.pdf", "notes.txt", "README"] {
            let (path, meta) = file(name);
            assert!(!is_dangerous_to_open(&path, &meta), "{name}");
        }
        // A trailing dot names the same file; it is still a program.
        let (exe, meta) = file("tool2.exe");
        let dotted = PathBuf::from(format!("{}.", exe.display()));
        assert!(is_dangerous_to_open(&dotted, &meta));
        // An alternate data stream of a document.
        let (pdf, meta) = file("doc.pdf");
        let stream = PathBuf::from(format!("{}:evil.exe", pdf.display()));
        assert!(is_dangerous_to_open(&stream, &meta));
        // A short name hides the real type (`.appref-ms` shows as `.APP`).
        let (long, meta) = file("averylongname.appref-ms");
        if let Some(short) = short_name(&long) {
            assert!(is_dangerous_to_open(&short, &meta), "{}", short.display());
        }
        // Folders are not judged by type (the link code refuses them anyway).
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        assert!(!is_dangerous_to_open(
            &folder,
            &std::fs::metadata(&folder).unwrap()
        ));
        // A path on another computer is refused without being touched.
        assert!(is_dangerous_to_open(
            Path::new(r"\\server\share\a.pdf"),
            &meta
        ));
        assert!(is_remote(Path::new(r"\\server\share\a.pdf")));
        assert!(is_remote(Path::new(r"C:\docs\NUL")));
        assert!(!is_remote(&pdf));
    }
}
