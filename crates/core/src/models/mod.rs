//! The list of models refdesk can download and the one way it downloads them
//! (`docs/ARCHITECTURE.md` §4.19, WP-107, TR-20 ~ 24).
//!
//! * [`catalog`]: the models, with their addresses (pinned to a revision), sizes and SHA-256.
//! * [`installed`]: whether a model is in the models folder (file sizes only; cheap).
//! * [`download`]: fetches a model into the models folder through a [`Fetch`], resumes a
//!   partial download, checks size and SHA-256 and only then gives the file its name.
//! * [`DownloadJob`]: the same on a thread of its own, for the app (R-1).
//! * [`HttpFetch`] (`http.rs`): the only code of refdesk that reaches the internet (R-12).
//!
//! The app's dialog asks for the user's consent to the model's license first (TR-21); nothing
//! here runs without it.

use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::engine::Notifier;

mod catalog;
mod download;
#[cfg(any(test, feature = "testutil"))]
pub mod fake;
mod http;

pub use catalog::{CATALOG, CatalogModel, ModelFile, default_model, default_model_file_name};
pub use download::{PROGRESS_INTERVAL, SPACE_MARGIN, download, lock_path, part_path};
pub use http::HttpFetch;

/// Whether a model is in the models folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    /// None of it.
    Missing,
    /// Part of it was downloaded (`.part` files and finished files): this many bytes.
    Partial {
        /// Bytes already there.
        bytes: u64,
    },
    /// Every file is there with its size; the path of the first.
    Present(PathBuf),
    /// A file of that name is there with another size: not ours, or damaged. It is never
    /// overwritten.
    Unverified(PathBuf),
}

/// Whether `model` is in `models_dir`. Looks at file sizes only; the SHA-256 is checked when a
/// download ends.
pub fn installed(model: &CatalogModel, models_dir: &Path) -> Installed {
    let mut partial = 0u64;
    let mut all_there = true;
    let mut first = None;
    for file in model.files {
        let path = models_dir.join(file.name);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() == file.size => partial += file.size,
            Ok(_) => return Installed::Unverified(path),
            Err(_) => {
                all_there = false;
                if let Ok(meta) = std::fs::metadata(part_path(models_dir, file)) {
                    partial += meta.len().min(file.size);
                }
            }
        }
        first.get_or_insert(path);
    }
    match first {
        Some(path) if all_there => Installed::Present(path),
        _ if partial > 0 => Installed::Partial { bytes: partial },
        _ => Installed::Missing,
    }
}

/// What a download reports while it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadEvent {
    /// Looking at the models folder and the free space.
    Checking,
    /// The transfer of a file began; `from` bytes of the model's `total` were already there
    /// (resumed, or files finished before). Progress starts again from here.
    Started {
        /// Bytes of the whole model.
        total: u64,
        /// Bytes already there.
        from: u64,
    },
    /// Bytes of the whole model so far. Never goes down between two `Started`, and comes at
    /// most every [`PROGRESS_INTERVAL`] or every 1% (and once at the end of each file).
    Progress {
        /// Bytes so far.
        done: u64,
        /// Bytes of the whole model.
        total: u64,
    },
    /// Checking the size and the SHA-256 of a finished file.
    Verifying,
    /// The model is in place; the path of its first file.
    Done(PathBuf),
}

/// Why a download did not end with the model in place.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// The model is there already.
    #[error("the model is already installed: {}", .0.display())]
    AlreadyInstalled(PathBuf),
    /// A file of the model's name is there with another size; it is left alone.
    #[error("a different file of the model's name is in the way: {}", .0.display())]
    Unverified(PathBuf),
    /// The folder's volume has not enough room (checked before anything is requested).
    #[error("not enough disk space: {need} bytes needed, {free} free")]
    NoSpace {
        /// Bytes needed, with a margin.
        need: u64,
        /// Bytes free.
        free: u64,
    },
    /// No connection, or it broke. What was received stays for the next try.
    #[error("network error: {0}")]
    Network(String),
    /// The server answered with this status.
    #[error("the server answered HTTP {0}")]
    Http(u16),
    /// The server's answer (this status) does not continue the part where it ends: a `206` that
    /// starts elsewhere or is of another file, a `200` of another or an unknown size. The part
    /// is left as it is.
    #[error("the server did not continue the download where it stopped (HTTP {0})")]
    BadResume(u16),
    /// Another download of this model runs (another refdesk window or process); nothing was
    /// touched.
    #[error("another download of this model is running")]
    Busy,
    /// The finished file has another size than the list says; it was removed.
    #[error("the downloaded file has {got} bytes instead of {expected}")]
    WrongSize {
        /// The size of the list.
        expected: u64,
        /// The size received.
        got: u64,
    },
    /// The finished file has another SHA-256 than the list says; it was removed.
    #[error("the downloaded file does not match its SHA-256 checksum")]
    WrongHash,
    /// Reading or writing the models folder failed.
    #[error("cannot write the models folder: {0}")]
    Io(String),
    /// Cancelled. What was received stays for the next try.
    #[error("cancelled")]
    Cancelled,
}

impl DownloadError {
    /// Whether this failure keeps what was received (so that the next download continues it,
    /// when there was something): everything but a wrong size or checksum, which remove it.
    pub fn resumable(&self) -> bool {
        !matches!(
            self,
            DownloadError::WrongSize { .. } | DownloadError::WrongHash
        )
    }
}

/// An answer to a GET.
pub struct FetchResponse {
    /// The HTTP status after redirects.
    pub status: u16,
    /// The body's length (`Content-Length`), when the server says it.
    pub length: Option<u64>,
    /// `Content-Range: bytes <start>-<end>/<total>` of a `206`: the start, and the total size
    /// unless it is `*`. `None` when the header is missing or not of that form.
    pub range: Option<(u64, Option<u64>)>,
    /// The body.
    pub body: Box<dyn Read + Send>,
}

impl fmt::Debug for FetchResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchResponse")
            .field("status", &self.status)
            .field("length", &self.length)
            .field("range", &self.range)
            .finish_non_exhaustive()
    }
}

/// Fetches an address. [`HttpFetch`] in the app; tests put in fakes.
pub trait Fetch: Send + Sync {
    /// GET `url`. With `from > 0` the request asks for `Range: bytes=from-`. Redirects are
    /// followed. Any status comes back as an answer; only a failure to get one is an error.
    fn get(&self, url: &str, from: u64) -> Result<FetchResponse, DownloadError>;
}

/// What [`download`] uses from the outside world.
#[derive(Clone)]
pub struct DownloadEnv {
    /// Fetches the files.
    pub fetch: Arc<dyn Fetch>,
    /// The bytes this user may still write in the volume of a folder.
    pub free_space: fn(&Path) -> io::Result<u64>,
}

impl Default for DownloadEnv {
    /// [`HttpFetch`] and [`crate::platform::free_space`].
    fn default() -> DownloadEnv {
        DownloadEnv {
            fetch: Arc::new(HttpFetch::new()),
            free_space: crate::platform::free_space,
        }
    }
}

impl fmt::Debug for DownloadEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadEnv").finish_non_exhaustive()
    }
}

/// Where a [`DownloadJob`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    /// Looking at the folder, or waiting for the server.
    Checking,
    /// Receiving.
    Running,
    /// Checking the finished file.
    Verifying,
    /// The model is in place: the path of its first file.
    Done(PathBuf),
    /// It ended without the model.
    Failed(DownloadError),
}

/// A [`DownloadJob`]'s state and progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadSnapshot {
    /// Where it is.
    pub state: DownloadState,
    /// Bytes of the model there so far.
    pub done: u64,
    /// Bytes of the whole model.
    pub total: u64,
}

impl DownloadSnapshot {
    /// Whether the job has ended.
    pub fn finished(&self) -> bool {
        matches!(
            self.state,
            DownloadState::Done(_) | DownloadState::Failed(_)
        )
    }

    /// `done / total` between 0 and 1.
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }
}

struct JobShared {
    cancel: AtomicBool,
    snapshot: Mutex<DownloadSnapshot>,
}

impl JobShared {
    fn update(&self, f: impl FnOnce(&mut DownloadSnapshot)) {
        f(&mut self.snapshot.lock().unwrap_or_else(PoisonError::into_inner));
    }
}

/// [`download`] on a thread of its own (like `TranslateJob`). [`DownloadJob::snapshot`] tells
/// where it is; dropping the job cancels it without waiting (the `.part` file stays).
pub struct DownloadJob {
    shared: Arc<JobShared>,
}

impl Drop for DownloadJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl fmt::Debug for DownloadJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadJob")
            .field("snapshot", &self.snapshot())
            .finish()
    }
}

impl DownloadJob {
    /// Starts downloading `model` into `models_dir` and returns at once. `notifier` is called
    /// whenever the snapshot changed (as often as the download reports, at most every
    /// [`PROGRESS_INTERVAL`] while receiving, not after a cancel) and always when the job ends.
    pub fn start(
        model: &'static CatalogModel,
        models_dir: PathBuf,
        env: DownloadEnv,
        notifier: Notifier,
    ) -> DownloadJob {
        let shared = Arc::new(JobShared {
            cancel: AtomicBool::new(false),
            snapshot: Mutex::new(DownloadSnapshot {
                state: DownloadState::Checking,
                done: 0,
                total: model.total_size(),
            }),
        });
        let worker = Arc::clone(&shared);
        let wake = Arc::clone(&notifier);
        let spawned = std::thread::Builder::new()
            .name("refdesk-model-download".into())
            .spawn(move || {
                let notify = || {
                    if !worker.cancel.load(Ordering::Relaxed) {
                        wake();
                    }
                };
                let result = download(model, &models_dir, &env, &worker.cancel, &mut |event| {
                    worker.update(|s| match event {
                        DownloadEvent::Checking => s.state = DownloadState::Checking,
                        DownloadEvent::Started { total, from } => {
                            s.state = DownloadState::Running;
                            s.total = total;
                            s.done = from;
                        }
                        DownloadEvent::Progress { done, total } => {
                            s.state = DownloadState::Running;
                            s.total = total;
                            s.done = done;
                        }
                        DownloadEvent::Verifying => s.state = DownloadState::Verifying,
                        DownloadEvent::Done(_) => {}
                    });
                    notify();
                });
                worker.update(|s| {
                    s.state = match result {
                        Ok(path) => {
                            s.done = s.total;
                            DownloadState::Done(path)
                        }
                        Err(e) => DownloadState::Failed(e),
                    }
                });
                // The end is always told, even after a cancel, so that the app sees it.
                wake();
            });
        if let Err(e) = spawned {
            shared.update(|s| {
                s.state =
                    DownloadState::Failed(DownloadError::Io(format!("cannot start a thread: {e}")))
            });
            notifier();
        }
        DownloadJob { shared }
    }

    /// Where the job is now.
    pub fn snapshot(&self) -> DownloadSnapshot {
        self.shared
            .snapshot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Asks the job to stop. It stops after the piece it is reading (the `.part` file stays) and
    /// then reports [`DownloadError::Cancelled`].
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests;
