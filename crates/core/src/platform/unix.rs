//! The Linux side of [`crate::platform`]. Moved here unchanged from the modules that used it.

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::DocumentSource;
use crate::store::Paths;

/// Where Linux describes its power supplies.
const POWER_SUPPLY_DIR: &str = "/sys/class/power_supply";

pub(super) fn default_paths() -> Paths {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    Paths::from_values(
        var("XDG_STATE_HOME"),
        var("XDG_CONFIG_HOME"),
        var("XDG_RUNTIME_DIR"),
        var("HOME"),
    )
    .with_data_home(var("XDG_DATA_HOME"))
    .with_documents_dir(
        directories::UserDirs::new().and_then(|u| u.document_dir().map(Path::to_path_buf)),
    )
}

pub(super) fn mtime_secs(meta: &Metadata) -> i64 {
    meta.mtime()
}

pub(super) fn os_string_from_bytes(bytes: Vec<u8>) -> Option<OsString> {
    Some(OsString::from_vec(bytes))
}

pub(super) fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir).and_then(|d| d.sync_all())
}

pub(super) fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

pub(super) fn read_document(path: &Path) -> io::Result<DocumentSource> {
    match path.to_str() {
        Some(text) => {
            // MuPDF opens the file itself; fail the same way std would for a missing one.
            std::fs::metadata(path)?;
            Ok(DocumentSource::Path(text.to_owned()))
        }
        None => std::fs::read(path).map(DocumentSource::Bytes),
    }
}

pub(super) fn is_executable(meta: &Metadata) -> bool {
    meta.permissions().mode() & 0o111 != 0
}

pub(super) fn is_dangerous_to_open(path: &Path, meta: &Metadata) -> bool {
    let launcher = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("desktop"));
    is_executable(meta) || launcher
}

pub(super) fn is_remote(_path: &Path) -> bool {
    false
}

pub(super) const PATH_STYLE: super::PathStyle = super::PathStyle::Unix;

pub(super) fn on_battery() -> Option<bool> {
    Some(super::power_supply_on_battery(Path::new(POWER_SUPPLY_DIR)))
}

pub(super) fn ui_language() -> Option<String> {
    std::env::var("LANG").ok()
}

// ------------------------------------------------------------------------------------------------
// Single instance: a Unix socket
// ------------------------------------------------------------------------------------------------

/// One connection of the single-instance socket.
pub(crate) struct IpcStream(UnixStream);

impl IpcStream {
    /// Limits every later read and write to `timeout`.
    pub(crate) fn set_timeout(&self, timeout: Duration) -> io::Result<()> {
        self.0.set_read_timeout(Some(timeout))?;
        self.0.set_write_timeout(Some(timeout))
    }
}

impl Read for &IpcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&self.0).read(buf)
    }
}

impl Write for &IpcStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.0).flush()
    }
}

/// The listening socket.
pub(crate) struct IpcServer(UnixListener);

impl IpcServer {
    /// Listens on the socket file `endpoint`.
    ///
    /// A socket file that already exists is probed first: if something accepts the connection,
    /// another instance is alive and this fails with [`io::ErrorKind::AddrInUse`]; if the
    /// connection is refused the file is a leftover and is replaced. Something at that path that
    /// is not a socket is never touched ([`io::ErrorKind::AlreadyExists`]). A missing directory
    /// is created. The socket file is readable and writable by its owner only (0600).
    pub(crate) fn bind(endpoint: &Path) -> io::Result<IpcServer> {
        match std::fs::symlink_metadata(endpoint) {
            Ok(meta) if meta.file_type().is_socket() => match UnixStream::connect(endpoint) {
                Ok(_) => {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        format!("another instance is listening on {}", endpoint.display()),
                    ));
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    std::fs::remove_file(endpoint)?;
                }
                Err(err) => return Err(err),
            },
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a socket", endpoint.display()),
                ));
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if let Some(dir) = endpoint.parent() {
                    std::fs::create_dir_all(dir)?;
                }
            }
            Err(err) => return Err(err),
        }

        let listener = UnixListener::bind(endpoint)?;
        if let Err(err) = std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))
        {
            let _ = std::fs::remove_file(endpoint);
            return Err(err);
        }
        Ok(IpcServer(listener))
    }

    /// Waits for the next connection.
    pub(crate) fn accept(&self) -> io::Result<IpcStream> {
        self.0.accept().map(|(stream, _)| IpcStream(stream))
    }
}

pub(super) fn ipc_connect(endpoint: &Path, _wait: Duration) -> io::Result<Option<IpcStream>> {
    match UnixStream::connect(endpoint) {
        Ok(stream) => Ok(Some(IpcStream(stream))),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

pub(super) fn ipc_remove_endpoint(endpoint: &Path) {
    if let Err(err) = std::fs::remove_file(endpoint)
        && err.kind() != io::ErrorKind::NotFound
    {
        log::warn!("could not remove {}: {err}", endpoint.display());
    }
}

// ------------------------------------------------------------------------------------------------
// Paths and names (WP-101)
// ------------------------------------------------------------------------------------------------

pub(super) const NAME_RULES: super::NameRules = super::NameRules::Linux;

pub(super) fn canonical(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

pub(super) fn plain_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub(super) fn path_key(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub(super) fn same_entry(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (std::fs::symlink_metadata(a)?, std::fs::symlink_metadata(b)?);
    Ok(a.dev() == b.dev() && a.ino() == b.ino())
}

pub(super) fn has_hidden_attribute(_meta: &Metadata) -> bool {
    false
}

pub(super) fn entry_has_hidden_attribute(_entry: &std::fs::DirEntry) -> bool {
    false
}

pub(super) fn path_has_hidden_attribute(_path: &Path) -> bool {
    false
}

pub(super) fn move_entry(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

pub(super) fn prepare_gpu_library() -> Option<&'static str> {
    None
}

pub(super) fn free_space(dir: &Path) -> io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(dir.as_os_str().as_bytes())
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    // SAFETY: `statvfs` only writes the struct it is given; all-zero is a valid value of it.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is a NUL-terminated string that lives over the call, `stat` a valid struct.
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // Both are 64-bit on x86_64 Linux, the only Linux target (`fsblkcnt_t`, `c_ulong`).
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}
