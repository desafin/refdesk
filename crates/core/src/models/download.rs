//! [`download`]: one model into the models folder, file by file (`docs/ARCHITECTURE.md` §4.19).
//!
//! A file is received into `.<name>.part` next to where it goes. The leading dot keeps it out
//! of the model list, and the fixed name lets the next download continue it (the old
//! `install-model.ps1` used the same name, so its partial downloads continue too). Only a file
//! whose size and SHA-256 match the list is renamed to its real name.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{CatalogModel, DownloadEnv, DownloadError, DownloadEvent, ModelFile};

/// Bytes read and written at a time; `cancel` is looked at after each.
const CHUNK: usize = 1024 * 1024;
/// Room left on the volume beyond the model, so that a download never fills a disk.
pub const SPACE_MARGIN: u64 = 64 * 1024 * 1024;
/// Progress is reported at most this often (or when it moved by 1%).
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Where `file` is received before it is checked: `<models_dir>/.<name>.part`.
pub fn part_path(models_dir: &Path, file: &ModelFile) -> PathBuf {
    models_dir.join(format!(".{}.part", file.name))
}

/// The file whose lock says that a download of `file` runs: `<models_dir>/.<name>.lock`. It is
/// never removed: a removed lock file lets two downloads lock two different files of that name.
pub fn lock_path(models_dir: &Path, file: &ModelFile) -> PathBuf {
    models_dir.join(format!(".{}.lock", file.name))
}

/// Takes the lock of every file of `model` without waiting (`File::try_lock`: per open file on
/// Linux, per handle on Windows, so two downloads of one process exclude each other too). The
/// locks go with the returned files.
fn lock_model(model: &CatalogModel, models_dir: &Path) -> Result<Vec<File>, DownloadError> {
    let mut held = Vec::new();
    for file in model.files {
        let path = lock_path(models_dir, file);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| io_error("cannot open", &path, &e))?;
        match lock.try_lock() {
            Ok(()) => held.push(lock),
            Err(std::fs::TryLockError::WouldBlock) => return Err(DownloadError::Busy),
            Err(std::fs::TryLockError::Error(e)) => return Err(io_error("cannot lock", &path, &e)),
        }
    }
    Ok(held)
}

fn io_error(what: &str, path: &Path, e: &std::io::Error) -> DownloadError {
    DownloadError::Io(format!("{what} {}: {e}", path.display()))
}

/// Downloads `model` into `models_dir` (created when missing) and returns the path of its first
/// file.
///
/// Before anything is requested: a model already there is `AlreadyInstalled`; a file of its name
/// with another size is `Unverified` (never overwritten — the user may have put it there); a
/// volume without room for what is left plus [`SPACE_MARGIN`] is `NoSpace`. A file whose
/// `.part` exists is asked for from its end (`Range`): 206 appends, 200 (the server ignored the
/// range) starts the file over, 416 takes the part as complete and goes on to the check. A part
/// as long as the file is checked without a request.
///
/// A `206` must continue at `from` (its `Content-Range`) and, when it says the whole size, of a
/// file of the list's size; a `200` to a range request must say the list's size
/// (`Content-Length`). Anything else is `BadResume` and the part is left as it is.
///
/// Every file of the model is locked (`.<name>.lock`, [`lock_path`]) from before the parts are
/// looked at until the last one has its name; a download that finds a lock taken ends at once
/// with `Busy` and touches nothing. The finished file gets its name with
/// [`crate::platform::move_entry`] (tried again while a virus scanner holds it; never over a
/// file).
///
/// `cancel` is looked at between pieces of 1 MiB; a cancel or a broken connection leaves the
/// `.part` for the next call. A finished file of another size (`WrongSize`) or another SHA-256
/// (`WrongHash`) is removed. A body that ends early without an error is a `Network` error and
/// the part stays.
pub fn download(
    model: &CatalogModel,
    models_dir: &Path,
    env: &DownloadEnv,
    cancel: &AtomicBool,
    on_event: &mut dyn FnMut(DownloadEvent),
) -> Result<PathBuf, DownloadError> {
    on_event(DownloadEvent::Checking);
    std::fs::create_dir_all(models_dir).map_err(|e| io_error("cannot create", models_dir, &e))?;
    // Held until the end of this function.
    let _locks = lock_model(model, models_dir)?;

    // What is there already.
    let mut todo: Vec<&ModelFile> = Vec::new();
    let mut have = 0u64;
    for file in model.files {
        let path = models_dir.join(file.name);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() == file.size => have += file.size,
            Ok(_) => return Err(DownloadError::Unverified(path)),
            Err(_) => {
                todo.push(file);
                if let Ok(meta) = std::fs::metadata(part_path(models_dir, file)) {
                    have += meta.len().min(file.size);
                }
            }
        }
    }
    let first = models_dir.join(model.files.first().map_or("", |f| f.name));
    if todo.is_empty() {
        return Err(DownloadError::AlreadyInstalled(first));
    }

    let total = model.total_size();
    let need = total.saturating_sub(have) + SPACE_MARGIN;
    match (env.free_space)(models_dir) {
        Ok(free) if free < need => return Err(DownloadError::NoSpace { need, free }),
        Ok(_) => {}
        // Not knowing is no reason to refuse; writing will tell.
        Err(e) => log::warn!(
            "cannot read the free space of {}: {e}",
            models_dir.display()
        ),
    }

    // Bytes of the files finished before the one in progress.
    let mut finished: u64 = model
        .files
        .iter()
        .filter(|f| !todo.iter().any(|t| t.name == f.name))
        .map(|f| f.size)
        .sum();
    for file in todo {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let mut progress = Progress::new(total, finished, on_event);
        let part = fetch_file(file, models_dir, env, cancel, &mut progress)?;
        on_event(DownloadEvent::Verifying);
        verify(file, &part, cancel)?;
        let target = models_dir.join(file.name);
        // Something of that name appeared meanwhile: leave both alone (the part stays).
        let in_the_way = |target: PathBuf| match std::fs::metadata(&target) {
            Ok(meta) if meta.len() == file.size => DownloadError::AlreadyInstalled(target),
            _ => DownloadError::Unverified(target),
        };
        if target.exists() {
            return Err(in_the_way(target));
        }
        match crate::platform::move_entry(&part, &target) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(in_the_way(target));
            }
            Err(e) => return Err(io_error("cannot rename", &part, &e)),
        }
        finished += file.size;
    }
    on_event(DownloadEvent::Done(first.clone()));
    Ok(first)
}

/// Reports progress no more often than [`PROGRESS_INTERVAL`] or 1% of the model.
struct Progress<'a> {
    total: u64,
    /// Bytes of the model before the file in progress.
    base: u64,
    last: Option<(Instant, u64)>,
    on_event: &'a mut dyn FnMut(DownloadEvent),
}

impl<'a> Progress<'a> {
    fn new(total: u64, base: u64, on_event: &'a mut dyn FnMut(DownloadEvent)) -> Progress<'a> {
        Progress {
            total,
            base,
            last: None,
            on_event,
        }
    }

    /// The transfer of the file starts with `from` bytes of it there.
    fn started(&mut self, from: u64) {
        let done = self.base + from;
        (self.on_event)(DownloadEvent::Started {
            total: self.total,
            from: done,
        });
        self.last = Some((Instant::now(), done));
    }

    /// `file_done` bytes of the file are there; `force` reports even when it is soon.
    fn at(&mut self, file_done: u64, force: bool) {
        let done = self.base + file_done;
        let step = (self.total / 100).max(1);
        let due = match self.last {
            None => true,
            Some((when, bytes)) => {
                done != bytes
                    && (force
                        || when.elapsed() >= PROGRESS_INTERVAL
                        || done.saturating_sub(bytes) >= step)
            }
        };
        if due {
            (self.on_event)(DownloadEvent::Progress {
                done,
                total: self.total,
            });
            self.last = Some((Instant::now(), done));
        }
    }
}

/// Receives `file` into its `.part` and returns the part's path.
fn fetch_file(
    file: &ModelFile,
    models_dir: &Path,
    env: &DownloadEnv,
    cancel: &AtomicBool,
    progress: &mut Progress<'_>,
) -> Result<PathBuf, DownloadError> {
    let part = part_path(models_dir, file);
    let mut from = std::fs::metadata(&part).map_or(0, |m| m.len());
    if from > file.size {
        // Longer than the file can be: not a beginning of it.
        std::fs::remove_file(&part).map_err(|e| io_error("cannot remove", &part, &e))?;
        from = 0;
    }
    if from == file.size {
        progress.started(from);
        return Ok(part);
    }
    let response = env.fetch.get(file.url, from)?;
    let append = match response.status {
        206 => {
            // The piece must start where the part ends, of a file of the list's size.
            match response.range {
                Some((start, total)) if start == from && total.is_none_or(|t| t == file.size) => {}
                _ => return Err(DownloadError::BadResume(206)),
            }
            from > 0
        }
        // The server ignored the range: start over only when it sends the file of the list.
        200 if from > 0 && response.length != Some(file.size) => {
            return Err(DownloadError::BadResume(200));
        }
        200 => false,
        416 if from > 0 => {
            // The server has nothing after `from`: what is there is checked as it is.
            progress.started(from);
            return Ok(part);
        }
        status => return Err(DownloadError::Http(status)),
    };
    let mut out = if append {
        OpenOptions::new().append(true).open(&part)
    } else {
        from = 0;
        File::create(&part)
    }
    .map_err(|e| io_error("cannot write", &part, &e))?;
    progress.started(from);

    let mut body = response.body;
    let mut buf = vec![0u8; CHUNK];
    let mut done = from;
    loop {
        if cancel.load(Ordering::Relaxed) {
            out.flush()
                .map_err(|e| io_error("cannot write", &part, &e))?;
            return Err(DownloadError::Cancelled);
        }
        let n = match body.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(DownloadError::Network(e.to_string())),
        };
        out.write_all(&buf[..n])
            .map_err(|e| io_error("cannot write", &part, &e))?;
        done += n as u64;
        if done > file.size {
            // More than the file has: stop before it fills the disk.
            drop(out);
            remove_part(&part);
            return Err(DownloadError::WrongSize {
                expected: file.size,
                got: done,
            });
        }
        progress.at(done, false);
    }
    out.sync_all()
        .map_err(|e| io_error("cannot write", &part, &e))?;
    progress.at(done, true);
    if done < file.size {
        return Err(DownloadError::Network(format!(
            "the connection ended after {done} of {} bytes",
            file.size
        )));
    }
    Ok(part)
}

fn remove_part(part: &Path) {
    if let Err(e) = std::fs::remove_file(part) {
        log::warn!("cannot remove {}: {e}", part.display());
    }
}

/// Checks the size and the SHA-256 of a received part; a wrong one is removed.
fn verify(file: &ModelFile, part: &Path, cancel: &AtomicBool) -> Result<(), DownloadError> {
    let got = std::fs::metadata(part)
        .map_err(|e| io_error("cannot read", part, &e))?
        .len();
    if got != file.size {
        remove_part(part);
        return Err(DownloadError::WrongSize {
            expected: file.size,
            got,
        });
    }
    let mut input = File::open(part).map_err(|e| io_error("cannot read", part, &e))?;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; CHUNK];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(DownloadError::Cancelled);
        }
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error("cannot read", part, &e)),
        };
        context.update(&buf[..n]);
    }
    let hex: String = context
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hex != file.sha256 {
        drop(input);
        remove_part(part);
        return Err(DownloadError::WrongHash);
    }
    Ok(())
}
