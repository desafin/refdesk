//! `search_history.json`: the searches the user made, newest first (FIND-13, FIND-14).
//!
//! One history is shared by the in-document search bar and the search across all open
//! documents. All the rules (what counts as "the same search", the limits, replacing a typed
//! prefix) live here so that they are tested without a window (R-10).

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::atomic::{Loaded, atomic_write, load_with};
use super::{FORMAT_VERSION, json_version, lenient_items, warn_if_newer};
use crate::search::SearchQuery;

/// The most entries the history keeps; the oldest ones go.
pub const MAX_SEARCH_HISTORY: usize = 100;
/// The most characters of search text an entry keeps; longer text is cut.
pub const MAX_SEARCH_TEXT_CHARS: usize = 1000;

/// One remembered search.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchHistoryEntry {
    /// The search text (or the regular expression), trimmed and at most
    /// [`MAX_SEARCH_TEXT_CHARS`] characters.
    pub text: String,
    /// The "match case" option.
    pub case_sensitive: bool,
    /// The "whole word" option.
    pub whole_word: bool,
    /// The "regular expression" option.
    pub regex: bool,
    /// When the search was last used, in Unix seconds.
    pub last_used: i64,
}

impl SearchHistoryEntry {
    /// The query this entry stands for.
    pub fn to_query(&self) -> SearchQuery {
        SearchQuery {
            text: self.text.clone(),
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
        }
    }

    /// Whether the entry is `query` (text compared after [`normalize_search_text`], and all
    /// three options equal).
    pub fn is(&self, query: &SearchQuery) -> bool {
        self.text == normalize_search_text(&query.text)
            && self.case_sensitive == query.case_sensitive
            && self.whole_word == query.whole_word
            && self.regex == query.regex
    }

    fn same_options(&self, query: &SearchQuery) -> bool {
        self.case_sensitive == query.case_sensitive
            && self.whole_word == query.whole_word
            && self.regex == query.regex
    }
}

/// The text a history entry keeps for `text`: trimmed, at most [`MAX_SEARCH_TEXT_CHARS`]
/// characters. Empty when there is nothing to remember. Applying it twice changes nothing more.
pub fn normalize_search_text(text: &str) -> String {
    let trimmed = text.trim();
    let cut: String = trimmed.chars().take(MAX_SEARCH_TEXT_CHARS).collect();
    cut.trim_end().to_string()
}

/// The remembered searches, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchHistory {
    /// Format version of the file.
    pub version: u32,
    entries: Vec<SearchHistoryEntry>,
}

impl Default for SearchHistory {
    fn default() -> Self {
        SearchHistory {
            version: FORMAT_VERSION,
            entries: Vec::new(),
        }
    }
}

impl SearchHistory {
    /// The entries, the most recently used first.
    pub fn entries(&self) -> &[SearchHistoryEntry] {
        &self.entries
    }

    /// No search is remembered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The most recently used entry.
    pub fn latest(&self) -> Option<&SearchHistoryEntry> {
        self.entries.first()
    }

    /// Whether the most recent entry is `query` (see [`SearchHistoryEntry::is`]).
    pub fn is_latest(&self, query: &SearchQuery) -> bool {
        self.latest().is_some_and(|e| e.is(query))
    }

    /// Remembers `query` as used at `now` (Unix seconds). The text is trimmed and cut to
    /// [`MAX_SEARCH_TEXT_CHARS`]; an empty text does nothing and gives `false`. An entry with
    /// the same text and the same three options is removed and the new one goes first. Entries
    /// beyond [`MAX_SEARCH_HISTORY`] are dropped, oldest first.
    pub fn record(&mut self, query: &SearchQuery, now: i64) -> bool {
        let text = normalize_search_text(&query.text);
        if text.is_empty() {
            return false;
        }
        let entry = SearchHistoryEntry {
            text,
            case_sensitive: query.case_sensitive,
            whole_word: query.whole_word,
            regex: query.regex,
            last_used: now,
        };
        self.entries
            .retain(|e| !(e.text == entry.text && e.same_options(query)));
        self.entries.insert(0, entry);
        self.entries.truncate(MAX_SEARCH_HISTORY);
        true
    }

    /// Removes the entry at `index`. `false` when there is none.
    pub fn remove(&mut self, index: usize) -> bool {
        if index < self.entries.len() {
            self.entries.remove(index);
            true
        } else {
            false
        }
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Removes the first entry when it is `older`, `newer` has the same options, and `older`'s
    /// text is a proper beginning of `newer`'s: typing "hel" then "hello" leaves "hello" only
    /// (FIND-14). Gives whether an entry was removed.
    pub fn replace_latest_if_prefix(&mut self, older: &SearchQuery, newer: &SearchQuery) -> bool {
        let (old_text, new_text) = (
            normalize_search_text(&older.text),
            normalize_search_text(&newer.text),
        );
        let same_options = older.case_sensitive == newer.case_sensitive
            && older.whole_word == newer.whole_word
            && older.regex == newer.regex;
        let proper_prefix = !old_text.is_empty()
            && old_text.len() < new_text.len()
            && new_text.starts_with(&old_text);
        if same_options && proper_prefix && self.is_latest(older) {
            self.entries.remove(0);
            true
        } else {
            false
        }
    }

    /// Reads the history. Never fails: a missing or empty file gives an empty history; a file
    /// that is not a JSON object gives an empty history and is moved to `.bad` (R-8). Unknown
    /// fields are ignored. The limits are applied again, and empty or repeated entries dropped.
    pub fn load(path: &Path) -> SearchHistory {
        load_with(path, "search history", parse)
    }

    /// Writes the history with [`atomic_write`].
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = self.clone();
        out.version = FORMAT_VERSION;
        let bytes = serde_json::to_vec_pretty(&out).map_err(io::Error::other)?;
        atomic_write(path, &bytes)
    }

    /// Puts a hand-edited list in order: newest first, text normalized, empty and repeated
    /// entries dropped, cut to the limit.
    fn tidy(&mut self) {
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.last_used));
        let mut kept: Vec<SearchHistoryEntry> = Vec::with_capacity(self.entries.len());
        for mut entry in self.entries.drain(..) {
            entry.text = normalize_search_text(&entry.text);
            if entry.text.is_empty() {
                continue;
            }
            let repeated = kept.iter().any(|k| {
                k.text == entry.text
                    && k.case_sensitive == entry.case_sensitive
                    && k.whole_word == entry.whole_word
                    && k.regex == entry.regex
            });
            if !repeated {
                kept.push(entry);
            }
        }
        kept.truncate(MAX_SEARCH_HISTORY);
        self.entries = kept;
    }
}

fn parse(bytes: &[u8]) -> Result<Loaded<SearchHistory>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or_else(|| "top level is not an object".to_string())?;
    warn_if_newer("search history", json_version(obj));
    let mut dropped = Vec::new();
    let entries = lenient_items(obj.get("entries"), "entries", &mut dropped);
    let mut history = SearchHistory {
        version: FORMAT_VERSION,
        entries,
    };
    history.tidy();
    Ok(Loaded {
        value: history,
        dropped: (!dropped.is_empty()).then(|| dropped.join("; ")),
    })
}

#[cfg(test)]
mod tests;
