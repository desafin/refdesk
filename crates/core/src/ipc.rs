//! Single-instance support: a second `refdesk` process hands its request to the running one over
//! a Unix socket, or a named pipe on Windows (`docs/ARCHITECTURE.md` §4.11). The transport is in
//! [`crate::platform`]; the protocol is here.
//!
//! One request is one line of JSON; the answer is one line, `ok` or `error: <reason>`. This
//! module never reads the environment: the socket path is an argument (see
//! [`crate::store::Paths::socket_path`]).
//!
//! Paths in a request are made absolute by the *sender* (see [`IpcRequest::with_absolute_paths`]),
//! because the receiving process has a different current directory.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::platform::{self, IpcServer, IpcStream};

/// How long a read or write on a connection may take, on both sides.
const IO_TIMEOUT: Duration = Duration::from_secs(1);

/// The longest request line the listener accepts, in bytes.
const MAX_REQUEST_BYTES: u64 = 1024 * 1024;

/// The longest answer line the sender reads, in bytes.
const MAX_RESPONSE_BYTES: u64 = 4096;

/// The marker that starts a page request in a command-line argument.
const PAGE_MARKER: &str = "#page=";

/// A file to open, optionally at a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenTarget {
    /// The file. Absolute when it travels between processes; the app also accepts a relative path
    /// and normalizes it when opening.
    pub path: PathBuf,
    /// Zero-based page to show first.
    pub page: Option<u32>,
}

impl OpenTarget {
    /// Parses a command-line argument: `a.pdf` or `a.pdf#page=12`.
    ///
    /// The page number is 1-based for people and becomes 0-based here. A fragment that is not a
    /// positive number is dropped (and logged) so the file still opens, at its first page.
    /// Only the exact marker `#page=` counts, so a file name that contains `#` is taken whole.
    pub fn parse(arg: &str) -> OpenTarget {
        if let Some(at) = arg.rfind(PAGE_MARKER) {
            let (path, rest) = (&arg[..at], &arg[at + PAGE_MARKER.len()..]);
            if !path.is_empty() {
                let page = match rest.parse::<u32>() {
                    Ok(n) if n >= 1 => Some(n - 1),
                    _ => {
                        log::warn!("ignoring invalid page number in argument {arg:?}");
                        None
                    }
                };
                return OpenTarget {
                    path: PathBuf::from(path),
                    page,
                };
            }
        }
        OpenTarget {
            path: PathBuf::from(arg),
            page: None,
        }
    }
}

/// What one process asks another to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcRequest {
    /// Open these files. An empty list only asks the window to come forward.
    Open {
        /// The files, in the order they were given.
        targets: Vec<OpenTarget>,
        /// Search every open document for this text once the files are open (`--find`,
        /// FIND-12). Left out of the JSON when there is none, so older senders and receivers
        /// still understand each other.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        find: Option<String>,
    },
    /// Compare two documents.
    Diff {
        /// The older document.
        left: PathBuf,
        /// The newer document.
        right: PathBuf,
    },
    /// Open the dialog that downloads the translation model (`--install-model`, WP-107, TR-23).
    /// An instance older than this request answers `error: unknown variant …`, so [`send`]
    /// gives `false` and the sender starts on its own.
    InstallModel,
}

/// Makes `path` absolute by putting it under `base`. An absolute path is returned unchanged.
/// Nothing is resolved or cleaned: `..` and symlinks stay as written.
pub fn absolute_path(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

impl IpcRequest {
    /// The same request with every relative path put under `base` (the sender's current
    /// directory). Pages and the order of files are kept.
    pub fn with_absolute_paths(self, base: &Path) -> IpcRequest {
        match self {
            IpcRequest::Open { targets, find } => IpcRequest::Open {
                targets: targets
                    .into_iter()
                    .map(|t| OpenTarget {
                        path: absolute_path(&t.path, base),
                        page: t.page,
                    })
                    .collect(),
                find,
            },
            IpcRequest::Diff { left, right } => IpcRequest::Diff {
                left: absolute_path(&left, base),
                right: absolute_path(&right, base),
            },
            IpcRequest::InstallModel => IpcRequest::InstallModel,
        }
    }
}

fn invalid_data(err: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err.to_string())
}

/// Sends `req` to the instance listening on `socket`.
///
/// * `Ok(true)`: an instance took the request and answered `ok`.
/// * `Ok(false)`: nobody is there to take it — the socket file is missing, the connection is
///   refused (a stale file), the pipe does not exist or stays busy (Windows), the peer does not
///   answer within one second, or it answered something else. The caller should start a new
///   instance.
/// * `Err`: the request could not be encoded (a path that is not UTF-8) or the endpoint cannot be
///   used for another reason (for example, permission denied, or a pipe of another user).
pub fn send(socket: &Path, req: &IpcRequest) -> io::Result<bool> {
    let mut line = serde_json::to_string(req).map_err(invalid_data)?;
    line.push('\n');

    let Some(stream) = platform::ipc_connect(socket, IO_TIMEOUT)? else {
        return Ok(false);
    };
    stream.set_timeout(IO_TIMEOUT)?;

    // From here on a failure means the peer is not a healthy refdesk: treat it as absent.
    let answered = (|| -> io::Result<String> {
        (&stream).write_all(line.as_bytes())?;
        let mut response = String::new();
        BufReader::new((&stream).take(MAX_RESPONSE_BYTES)).read_line(&mut response)?;
        Ok(response)
    })();
    match answered {
        Ok(response) => Ok(response.trim_end() == "ok"),
        Err(err) => {
            log::debug!("no usable answer from the running instance: {err}");
            Ok(false)
        }
    }
}

/// Keeps the listening thread and the endpoint alive. Dropping it stops the thread and removes
/// the socket file (Linux).
pub struct IpcListener {
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for IpcListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // `accept` blocks, so wake the thread with a connection of our own. It sees the flag
        // before it reads anything. If the wake-up cannot connect (the file was removed behind
        // our back) the thread cannot be woken: leave it and do not wait.
        let woken = matches!(platform::ipc_connect(&self.socket, IO_TIMEOUT), Ok(Some(_)));
        if let Some(thread) = self.thread.take()
            && woken
            && thread.join().is_err()
        {
            log::error!("the ipc listener thread panicked");
        }
        platform::ipc_remove_endpoint(&self.socket);
    }
}

/// Starts listening on `socket` and calls `on_request` (on the listener's thread) for every
/// well-formed request.
///
/// On Linux `socket` is a socket file: a stale one is replaced, a live one fails with
/// [`io::ErrorKind::AddrInUse`], something else at that path fails with
/// [`io::ErrorKind::AlreadyExists`], and the new file is private to its owner (0600). On Windows
/// it is a named pipe (`\\.\pipe\…`) that only this user can open, from this computer only;
/// a pipe of that name that already exists fails with [`io::ErrorKind::AddrInUse`].
pub fn listen(
    socket: &Path,
    on_request: impl Fn(IpcRequest) + Send + 'static,
) -> io::Result<IpcListener> {
    let server = IpcServer::bind(socket)?;

    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let spawned = std::thread::Builder::new()
        .name("ipc-listener".into())
        .spawn(move || accept_loop(server, thread_stop, on_request));
    match spawned {
        Ok(thread) => Ok(IpcListener {
            socket: socket.to_path_buf(),
            stop,
            thread: Some(thread),
        }),
        Err(err) => {
            platform::ipc_remove_endpoint(socket);
            Err(err)
        }
    }
}

fn accept_loop(server: IpcServer, stop: Arc<AtomicBool>, on_request: impl Fn(IpcRequest)) {
    loop {
        let stream = server.accept();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match stream {
            Ok(stream) => handle_connection(&stream, &on_request),
            Err(err) => {
                log::warn!("ipc accept failed: {err}");
                // Do not spin if accept keeps failing (for example, out of file descriptors).
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Reads one request line from `stream`, passes it on, and answers. Problems with this one
/// connection are answered or logged, never propagated.
fn handle_connection(stream: &IpcStream, on_request: &impl Fn(IpcRequest)) {
    if stream.set_timeout(IO_TIMEOUT).is_err() {
        return;
    }
    let mut line = Vec::new();
    // One byte more than the limit tells "exactly at the limit" from "too long".
    let mut reader = BufReader::new(stream.take(MAX_REQUEST_BYTES + 1));
    match reader.read_until(b'\n', &mut line) {
        // The peer connected and left without a word (a liveness probe).
        Ok(0) => return,
        Ok(_) => {}
        Err(err) => {
            log::debug!("ipc: could not read a request: {err}");
            return;
        }
    }

    let reply = if line.len() as u64 > MAX_REQUEST_BYTES {
        "error: request too long".to_owned()
    } else if line.last() != Some(&b'\n') {
        "error: request is not terminated by a newline".to_owned()
    } else {
        match serde_json::from_slice::<IpcRequest>(&line) {
            Ok(request) => {
                if catch_unwind(AssertUnwindSafe(|| on_request(request))).is_err() {
                    log::error!("ipc: the request handler panicked");
                    "error: internal error".to_owned()
                } else {
                    "ok".to_owned()
                }
            }
            Err(err) => format!("error: {err}"),
        }
    };
    // The answer is one line, whatever the parser's message looks like.
    let reply = reply.replace(['\n', '\r'], " ");
    if let Err(err) = (&*stream).write_all(format!("{reply}\n").as_bytes()) {
        log::debug!("ipc: could not answer: {err}");
    }
}

#[cfg(test)]
mod tests;
