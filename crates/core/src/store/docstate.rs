//! `documents.json`: what is remembered about each document (position, zoom, history, ...).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::atomic::{Loaded, atomic_write, load_with};
use super::{FORMAT_VERSION, SAVED_HISTORY_ENTRIES, json_version, lenient_items, warn_if_newer};
use crate::model::ViewState;
use crate::platform::{path_key, same_path};

/// The most records kept. Beyond this the least recently opened are dropped.
pub const MAX_RECORDS: usize = 2000;

/// The most recent workspace folders kept.
pub const MAX_RECENT_FOLDERS: usize = 50;

/// A folder that was opened as a workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentFolder {
    /// The folder, as given to [`DocStateDb::record_folder`].
    pub path: PathBuf,
    /// When it was last opened (Unix seconds, from the caller).
    #[serde(default)]
    pub last_opened: i64,
    /// The project's name, when the folder was a project when it was opened (PROJ-4). Files
    /// written before projects existed have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

/// What is remembered about one document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "DocRecordRepr")]
pub struct DocRecord {
    /// Where the file was when last opened, as given (shown and stored as it is). Compared by
    /// [`crate::platform::path_key`]: the caller decides whether to canonicalize it; on Windows
    /// two spellings that differ only in case or separators are the same path.
    pub path: PathBuf,
    /// XXH3-128 of the file contents (see `fingerprint_file`), once it has been computed.
    pub fingerprint: Option<String>,
    /// File size in bytes when the fingerprint was computed.
    pub size: u64,
    /// File modification time (Unix seconds) when the fingerprint was computed.
    pub mtime: i64,
    /// When the document was last opened (Unix seconds, from the caller).
    pub last_opened: i64,
    /// Where the reader was and how the view was set.
    pub view: ViewState,
    /// Table-of-contents nodes the reader collapsed, each as the path of titles down to it.
    pub toc_collapsed: Vec<Vec<String>>,
}

/// Stored form of [`DocRecord`] in which everything but `path` may be missing.
#[derive(Deserialize)]
struct DocRecordRepr {
    path: PathBuf,
    #[serde(default)]
    fingerprint: Option<String>,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    mtime: i64,
    #[serde(default)]
    last_opened: i64,
    #[serde(default)]
    view: Option<ViewState>,
    #[serde(default)]
    toc_collapsed: Vec<Vec<String>>,
}

impl From<DocRecordRepr> for DocRecord {
    fn from(r: DocRecordRepr) -> DocRecord {
        let view = r.view.unwrap_or_else(|| ViewState::new(r.path.clone()));
        DocRecord {
            path: r.path,
            fingerprint: r.fingerprint,
            size: r.size,
            mtime: r.mtime,
            last_opened: r.last_opened,
            view,
            toc_collapsed: r.toc_collapsed,
        }
    }
}

/// All document records.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DocStateDb {
    /// Format version of the file.
    pub version: u32,
    records: Vec<DocRecord>,
    /// Recently opened workspace folders, newest first.
    recent_folders: Vec<RecentFolder>,
}

impl Default for DocStateDb {
    fn default() -> DocStateDb {
        DocStateDb {
            version: FORMAT_VERSION,
            records: Vec::new(),
            recent_folders: Vec::new(),
        }
    }
}

impl DocStateDb {
    /// Reads the database. Never fails: a missing or empty file gives an empty database, a
    /// damaged one gives an empty database and is moved to `.bad`. Records that cannot be
    /// parsed are dropped (the original is then copied to `.bad`).
    pub fn load(path: &Path) -> DocStateDb {
        load_with(path, "documents", parse_db)
    }

    /// The file's bytes. Each history is cut to the 50 entries around the current one.
    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        let mut out = self.clone();
        out.version = FORMAT_VERSION;
        for rec in &mut out.records {
            rec.view.history = rec.view.history.trimmed(SAVED_HISTORY_ENTRIES);
        }
        serde_json::to_vec_pretty(&out).map_err(io::Error::other)
    }

    /// Writes the database with [`atomic_write`].
    pub fn save(&self, path: &Path) -> io::Result<()> {
        atomic_write(path, &self.to_bytes()?)
    }

    /// Number of records.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there are no records.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The record of a document: among the records with the same `path` (by
    /// [`crate::platform::path_key`]) or the same `fingerprint`, the one with the greatest
    /// `last_opened` (on a tie, the path match wins).
    ///
    /// The same path is the same document even if the fingerprint differs (a new version at the
    /// same place). A record without a fingerprint never matches by fingerprint, and neither does
    /// a lookup with `None`.
    pub fn lookup(&self, path: &Path, fingerprint: Option<&str>) -> Option<&DocRecord> {
        let key = path_key(path);
        self.records
            .iter()
            .filter_map(|rec| {
                let by_path = path_key(&rec.path) == key;
                let by_fingerprint = matches!(
                    (fingerprint, rec.fingerprint.as_deref()),
                    (Some(a), Some(b)) if a == b
                );
                (by_path || by_fingerprint).then_some((rec, by_path))
            })
            .max_by_key(|(rec, by_path)| (rec.last_opened, *by_path))
            .map(|(rec, _)| rec)
    }

    /// Stores `rec`, replacing the record with the same path (by [`crate::platform::path_key`];
    /// the path of `rec` is the one kept) if there is one. When there are more than
    /// [`MAX_RECORDS`] records, the least recently opened are dropped.
    pub fn record(&mut self, rec: DocRecord) {
        let key = path_key(&rec.path);
        match self.records.iter_mut().find(|r| path_key(&r.path) == key) {
            Some(existing) => *existing = rec,
            None => self.records.push(rec),
        }
        self.enforce_limit();
    }

    /// The `n` most recently opened records, newest first.
    pub fn recent(&self, n: usize) -> Vec<&DocRecord> {
        let mut all: Vec<&DocRecord> = self.records.iter().collect();
        all.sort_by_key(|r| std::cmp::Reverse(r.last_opened));
        all.truncate(n);
        all
    }

    /// Remembers that the folder `path` was opened as a workspace at `now` (Unix seconds). The
    /// same path (by [`crate::platform::path_key`]) is kept once, as given last. At most [`MAX_RECENT_FOLDERS`] are kept; the least recent go.
    pub fn record_folder(&mut self, path: &Path, now: i64) {
        self.record_project_folder(path, None, now);
    }

    /// Like [`DocStateDb::record_folder`] for a folder that is a project called `project` (or
    /// not a project, with `None`).
    pub fn record_project_folder(&mut self, path: &Path, project: Option<&str>, now: i64) {
        self.recent_folders.retain(|f| !same_path(&f.path, path));
        self.recent_folders.insert(
            0,
            RecentFolder {
                path: path.to_path_buf(),
                last_opened: now,
                project: project.map(str::to_owned),
            },
        );
        self.sort_folders();
    }

    /// The `n` most recently opened workspace folders, newest first.
    pub fn recent_folders(&self, n: usize) -> Vec<&RecentFolder> {
        self.recent_folders.iter().take(n).collect()
    }

    /// Newest first (a stable sort, so on equal times the one recorded last stays first), cut
    /// to the limit.
    fn sort_folders(&mut self) {
        self.recent_folders
            .sort_by_key(|f| std::cmp::Reverse(f.last_opened));
        self.recent_folders.truncate(MAX_RECENT_FOLDERS);
    }

    fn enforce_limit(&mut self) {
        while self.records.len() > MAX_RECORDS {
            let oldest = self
                .records
                .iter()
                .enumerate()
                .min_by_key(|(_, r)| r.last_opened)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => {
                    self.records.remove(i);
                }
                None => break,
            }
        }
    }
}

fn parse_db(bytes: &[u8]) -> Result<Loaded<DocStateDb>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or_else(|| "top level is not an object".to_string())?;
    warn_if_newer("documents", json_version(obj));

    let mut dropped = Vec::new();
    let records = lenient_items(obj.get("records"), "records", &mut dropped);
    let recent_folders = lenient_items(obj.get("recent_folders"), "recent_folders", &mut dropped);
    let mut db = DocStateDb {
        version: FORMAT_VERSION,
        records,
        recent_folders,
    };
    // A hand-edited file may hold a folder twice; newest first, then keep the first of each.
    db.recent_folders
        .sort_by_key(|f| std::cmp::Reverse(f.last_opened));
    let mut seen = std::collections::HashSet::new();
    db.recent_folders.retain(|f| seen.insert(path_key(&f.path)));
    db.sort_folders();
    // A hand-edited file may hold the same path twice; keep the most recent.
    let mut unique: Vec<DocRecord> = Vec::with_capacity(db.records.len());
    let mut index: std::collections::HashMap<crate::platform::PathKey, usize> =
        std::collections::HashMap::new();
    for rec in db.records.drain(..) {
        let at = *index.entry(path_key(&rec.path)).or_insert(unique.len());
        match unique.get_mut(at) {
            Some(existing) if existing.last_opened < rec.last_opened => *existing = rec,
            Some(_) => {}
            None => unique.push(rec),
        }
    }
    db.records = unique;
    db.enforce_limit();
    Ok(Loaded {
        value: db,
        dropped: (!dropped.is_empty()).then(|| dropped.join("; ")),
    })
}

#[cfg(test)]
mod tests;
