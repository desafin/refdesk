//! Finding matches in a normalized page and mapping them back to the page's characters.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

use super::normalize::{Normalized, normalize_page, normalize_query};
use super::{MatchPart, SearchError, SearchMatch, SearchQuery};
use crate::text::PageText;

/// How many characters of context are kept on each side of a match.
const CONTEXT_CHARS: usize = 40;

enum Pattern {
    /// The normalized needle.
    Plain(String),
    Regex(Regex),
}

/// A compiled query. Cheap to share between threads.
pub(super) struct Matcher {
    pattern: Pattern,
    whole_word: bool,
    /// Whether the page text is lowercased before matching. Regular expressions do their own
    /// case handling, so the text is left alone for them.
    fold: bool,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The byte offset after the character that starts at `i`.
fn next_boundary(text: &str, i: usize) -> usize {
    i + text
        .get(i..)
        .and_then(|s| s.chars().next())
        .map_or(1, char::len_utf8)
}

impl Matcher {
    /// Compiles `query`.
    pub(super) fn new(query: &SearchQuery) -> Result<Matcher, SearchError> {
        if query.regex {
            if query.text.is_empty() {
                return Err(SearchError::Empty);
            }
            let re = RegexBuilder::new(&query.text)
                .case_insensitive(!query.case_sensitive)
                .build()
                .map_err(|e| SearchError::InvalidRegex(e.to_string()))?;
            Ok(Matcher {
                pattern: Pattern::Regex(re),
                whole_word: query.whole_word,
                fold: false,
            })
        } else {
            let fold = !query.case_sensitive;
            let needle = normalize_query(&query.text, fold);
            if needle.is_empty() {
                return Err(SearchError::Empty);
            }
            Ok(Matcher {
                pattern: Pattern::Plain(needle),
                whole_word: query.whole_word,
                fold,
            })
        }
    }

    /// Byte ranges of the matches that start in the page's own part of `norm`, in order and
    /// without overlap.
    fn scan(&self, norm: &Normalized) -> Vec<Range<usize>> {
        let text = norm.text.as_str();
        let mut out = Vec::new();
        let mut pos = 0usize;
        while pos <= text.len() {
            let found = match &self.pattern {
                Pattern::Plain(needle) => text
                    .get(pos..)
                    .and_then(|rest| rest.find(needle.as_str()))
                    .map(|i| pos + i..pos + i + needle.len()),
                Pattern::Regex(re) => re.find_at(text, pos).map(|m| m.range()),
            };
            let Some(r) = found else {
                break;
            };
            if norm.char_of_byte(r.start) >= norm.own {
                break;
            }
            if r.is_empty() {
                pos = next_boundary(text, r.end);
                continue;
            }
            if self.whole_word && !at_word_boundaries(text, &r) {
                pos = next_boundary(text, r.start);
                continue;
            }
            pos = r.end;
            out.push(r);
        }
        out
    }

    /// All matches that start on `page`. `next` is the following page of the document, if any;
    /// it lets a phrase run over the page break.
    pub(super) fn find_in_page(
        &self,
        page_index: u32,
        page: &PageText,
        next: Option<&PageText>,
    ) -> Vec<SearchMatch> {
        if page.chars.is_empty() {
            return Vec::new();
        }
        let norm = normalize_page(page, self.fold, next);
        let found = self.scan(&norm);
        if found.is_empty() {
            return Vec::new();
        }
        // The context is shown to the reader, so it keeps the letters as they are written
        // (`SWS_EM_01004`, not `sws_em_01004`). Lowercasing lengthens a few letters (`ß`, `İ`);
        // on a page that has one the two texts do not line up and the folded one is shown.
        let written = self
            .fold
            .then(|| normalize_page(page, false, next))
            .filter(|w| w.chars.len() == norm.chars.len() && w.own == norm.own);
        let shown = written.as_ref().map_or(&norm.chars, |w| &w.chars);
        found
            .into_iter()
            .filter_map(|r| build_match(page_index, page, next, &norm, shown, &r))
            .collect()
    }
}

/// A match must not run into a word: if it starts with a word character the one before must not
/// be one, and likewise at the end.
fn at_word_boundaries(text: &str, r: &Range<usize>) -> bool {
    let first = text.get(r.start..).and_then(|s| s.chars().next());
    let prev = text.get(..r.start).and_then(|s| s.chars().next_back());
    let last = text.get(..r.end).and_then(|s| s.chars().next_back());
    let next = text.get(r.end..).and_then(|s| s.chars().next());
    let start_ok = !(first.is_some_and(is_word) && prev.is_some_and(is_word));
    let end_ok = !(last.is_some_and(is_word) && next.is_some_and(is_word));
    start_ok && end_ok
}

fn build_match(
    page_index: u32,
    page: &PageText,
    next: Option<&PageText>,
    norm: &Normalized,
    shown: &[char],
    bytes: &Range<usize>,
) -> Option<SearchMatch> {
    let a = norm.char_of_byte(bytes.start);
    let b = norm.char_of_byte(bytes.end);
    if a >= b || a >= norm.own {
        return None;
    }
    let own_end = b.min(norm.own);
    let start = norm.origin(a)?;
    let end = norm.origin(own_end - 1)? + 1;
    let chars = start..end;
    let rects = page.rects(chars.clone());

    let cont = if b > norm.own {
        match (next, norm.origin(norm.own), norm.origin(b - 1)) {
            (Some(next), Some(s), Some(e)) => Some(MatchPart {
                page: page_index + 1,
                chars: s..e + 1,
                rects: next.rects(s..e + 1),
            }),
            _ => None,
        }
    } else {
        None
    };

    let (before, matched, after) = context(shown, a, b);
    Some(SearchMatch {
        page: page_index,
        chars,
        rects,
        cont,
        before,
        matched,
        after,
    })
}

/// The text before, inside and after `a..b`, about [`CONTEXT_CHARS`] on each side, cut where a
/// white space is (so that a word or identifier is never cut in the middle).
fn context(chars: &[char], a: usize, b: usize) -> (String, String, String) {
    let is_cut = |i: usize| {
        i == 0
            || i >= chars.len()
            || chars.get(i - 1).is_some_and(|c| c.is_whitespace())
            || chars.get(i).is_some_and(|c| c.is_whitespace())
    };

    let mut from = a.saturating_sub(CONTEXT_CHARS);
    while from < a && !is_cut(from) {
        from += 1;
    }
    if from == a && a > 0 && !is_cut(a) {
        from = a.saturating_sub(CONTEXT_CHARS);
    }

    let mut to = (b + CONTEXT_CHARS).min(chars.len());
    while to > b && !is_cut(to) {
        to -= 1;
    }
    if to == b && b < chars.len() && !is_cut(b) {
        to = (b + CONTEXT_CHARS).min(chars.len());
    }

    // The outer ends do not need white space.
    while from < a && chars.get(from).is_some_and(|c| c.is_whitespace()) {
        from += 1;
    }
    while to > b && chars.get(to - 1).is_some_and(|c| c.is_whitespace()) {
        to -= 1;
    }

    let collect = |r: Range<usize>| -> String { chars.get(r).unwrap_or_default().iter().collect() };
    (collect(from..a), collect(a..b), collect(b..to))
}

#[cfg(test)]
mod tests;
