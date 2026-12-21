//! Test doubles for downloads (with the `testutil` feature, for the app's tests too): a model
//! made of given bytes and a [`Fetch`] that serves it from memory, as scripted.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::{CatalogModel, DownloadEnv, DownloadError, Fetch, FetchResponse, ModelFile};

/// The SHA-256 of `bytes` in lowercase hexadecimal.
pub fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `n` bytes that differ from place to place (so that a shifted copy has another hash).
pub fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 251) as u8).collect()
}

/// A model of one file `name` with the size and SHA-256 of `bytes`, served at
/// `https://models.invalid/<name>`. Leaked: the list's rows are `'static`.
pub fn model_of(name: &str, bytes: &[u8]) -> &'static CatalogModel {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let file = ModelFile {
        name: leak(name.to_string()),
        url: leak(format!("https://models.invalid/{name}")),
        size: bytes.len() as u64,
        sha256: leak(sha256_hex(bytes)),
    };
    let files: &'static [ModelFile] = Box::leak(vec![file].into_boxed_slice());
    Box::leak(Box::new(CatalogModel {
        id: "test-model",
        title: "Test Model",
        files,
        source: "https://models.invalid/",
        license: "Test License",
        license_url: "https://models.invalid/license",
    }))
}

/// How the fake server answers the next request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// 200 with everything, or 206 with the rest when a range is asked for.
    Normal,
    /// 200 with everything, whatever was asked.
    IgnoreRange,
    /// 416 to a range request.
    RangeNotSatisfiable,
    /// This status with an empty body.
    Status(u16),
    /// 206 with the bytes from `start`, saying that start and `total` in `Content-Range`.
    Partial {
        /// Where the piece starts.
        start: u64,
        /// The whole size it claims (`None`: `*`).
        total: Option<u64>,
    },
    /// 200 with everything, saying this `Content-Length` (`None`: none).
    Whole {
        /// The length it claims.
        length: Option<u64>,
    },
    /// No answer.
    Unreachable,
}

/// What the fake server serves and what it was asked.
#[derive(Debug)]
pub struct FakeState {
    /// The bytes served for every address.
    pub bytes: Vec<u8>,
    /// Answers for the next requests, in order; [`Answer::Normal`] when none is left.
    pub answers: VecDeque<Answer>,
    /// Requests made: address and range start.
    pub requests: Vec<(String, u64)>,
    /// The body breaks (an error) after this many bytes of a response.
    pub break_after: Option<u64>,
    /// The body stops to wait while this is set, after `hold_after` bytes.
    pub hold: bool,
    /// See `hold`.
    pub hold_after: u64,
    /// Bytes handed out by bodies so far.
    pub served: u64,
    /// Bodies read in pieces of at most this many bytes.
    pub piece: usize,
}

/// A [`Fetch`] that serves from memory. Clones share the state.
#[derive(Clone)]
pub struct FakeFetch {
    inner: Arc<(Mutex<FakeState>, Condvar)>,
}

impl FakeFetch {
    /// Serves `bytes` at every address.
    pub fn new(bytes: Vec<u8>) -> FakeFetch {
        FakeFetch {
            inner: Arc::new((
                Mutex::new(FakeState {
                    bytes,
                    answers: VecDeque::new(),
                    requests: Vec::new(),
                    break_after: None,
                    hold: false,
                    hold_after: 0,
                    served: 0,
                    piece: 64 * 1024,
                }),
                Condvar::new(),
            )),
        }
    }

    fn lock(&self) -> MutexGuard<'_, FakeState> {
        self.inner.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the script and wakes a held body.
    pub fn set(&self, f: impl FnOnce(&mut FakeState)) {
        f(&mut self.lock());
        self.inner.1.notify_all();
    }

    /// Reads the record.
    pub fn get<R>(&self, f: impl FnOnce(&FakeState) -> R) -> R {
        f(&self.lock())
    }

    /// The requests made so far.
    pub fn requests(&self) -> Vec<(String, u64)> {
        self.get(|s| s.requests.clone())
    }

    /// Waits until `done` holds (at most 20 s).
    pub fn wait(&self, what: &str, done: impl Fn(&FakeState) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut guard = self.lock();
        while !done(&guard) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for {what}");
            guard = self
                .inner
                .1
                .wait_timeout(guard, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// A [`DownloadEnv`] with this fetch and `free` bytes free everywhere.
    pub fn env(&self, free: FreeSpace) -> DownloadEnv {
        DownloadEnv {
            fetch: Arc::new(self.clone()),
            free_space: free.function(),
        }
    }
}

/// The free space a fake [`DownloadEnv`] reports.
#[derive(Clone, Copy, Debug)]
pub enum FreeSpace {
    /// Plenty (1 TiB).
    Plenty,
    /// None at all.
    None,
    /// Cannot be read.
    Unknown,
}

impl FreeSpace {
    fn function(self) -> fn(&Path) -> io::Result<u64> {
        match self {
            FreeSpace::Plenty => |_| Ok(1 << 40),
            FreeSpace::None => |_| Ok(0),
            FreeSpace::Unknown => |_| Err(io::Error::other("no statvfs here")),
        }
    }
}

impl Fetch for FakeFetch {
    fn get(&self, url: &str, from: u64) -> Result<FetchResponse, DownloadError> {
        let (answer, bytes) = {
            let mut s = self.lock();
            s.requests.push((url.to_string(), from));
            let answer = s.answers.pop_front().unwrap_or(Answer::Normal);
            (answer, s.bytes.clone())
        };
        self.inner.1.notify_all();
        let at = |n: u64| usize::try_from(n).unwrap_or(usize::MAX).min(bytes.len());
        let whole = bytes.len() as u64;
        let (status, body, range, length) = match answer {
            Answer::Normal if from > 0 => {
                let body = bytes[at(from)..].to_vec();
                (206, body, Some((from, Some(whole))), None)
            }
            Answer::Normal | Answer::IgnoreRange => (200, bytes, None, None),
            Answer::RangeNotSatisfiable => (416, Vec::new(), None, None),
            Answer::Status(status) => (status, Vec::new(), None, None),
            Answer::Partial { start, total } => {
                (206, bytes[at(start)..].to_vec(), Some((start, total)), None)
            }
            Answer::Whole { length } => (200, bytes, None, Some(length)),
            Answer::Unreachable => {
                return Err(DownloadError::Network("connection refused".into()));
            }
        };
        let length = length.unwrap_or(Some(body.len() as u64));
        Ok(FetchResponse {
            status,
            length,
            range,
            body: Box::new(FakeBody {
                fetch: self.clone(),
                bytes: body,
                at: 0,
            }),
        })
    }
}

struct FakeBody {
    fetch: FakeFetch,
    bytes: Vec<u8>,
    at: usize,
}

impl Read for FakeBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut s = self.fetch.lock();
        if let Some(limit) = s.break_after
            && self.at as u64 >= limit
        {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionReset,
                "connection reset",
            ));
        }
        while s.hold && s.served >= s.hold_after {
            s = self
                .fetch
                .inner
                .1
                .wait_timeout(s, Duration::from_millis(5))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let mut n = buf.len().min(s.piece).min(self.bytes.len() - self.at);
        if let Some(limit) = s.break_after {
            n = n.min(
                usize::try_from(limit)
                    .unwrap_or(usize::MAX)
                    .saturating_sub(self.at),
            );
        }
        if s.hold {
            let left = s.hold_after.saturating_sub(s.served);
            n = n.min(usize::try_from(left).unwrap_or(usize::MAX).max(1));
        }
        buf[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
        self.at += n;
        s.served += n as u64;
        drop(s);
        self.fetch.inner.1.notify_all();
        Ok(n)
    }
}
