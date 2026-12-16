//! Links on a page and the merging of per-line annotations. See `docs/ARCHITECTURE.md` §4.6.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::geom::{Point, Rect};
use crate::nav::dest::Destination;
use crate::platform::PathStyle;

/// Where a link leads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LinkTarget {
    /// A place in the same document.
    Internal(Destination),
    /// An external address (http, https, mailto, ...).
    External(String),
    /// Another document, optionally at a destination in it.
    OtherDocument {
        /// Path of the other document.
        path: PathBuf,
        /// Place in the other document.
        dest: Option<Destination>,
        /// A named place in the other document: the fragment of a link such as
        /// `other.md#usage` (a Markdown heading id, MD-6). `None` when the link names a page
        /// (`#page=3`) or nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fragment: Option<String>,
    },
}

/// A link on a page, possibly spanning several lines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// Active areas in page space, one per line of text.
    pub rects: Vec<Rect>,
    /// Where the link leads.
    pub target: LinkTarget,
}

/// A link annotation as the engine reads it: one rectangle and one target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RawLink {
    /// Active area in page space.
    pub rect: Rect,
    /// Where the link leads.
    pub target: LinkTarget,
}

/// The index of the first link that has a rectangle containing `p` (edges included).
pub fn hit_test(links: &[Link], p: Point) -> Option<usize> {
    links
        .iter()
        .position(|l| l.rects.iter().any(|r| r.contains(p)))
}

/// Merges annotations that belong to one link broken over several lines.
///
/// Two neighbouring annotations (in the given order) are merged when they have the same target
/// and the second one is on the same line as the first (their vertical ranges overlap) or on the
/// line right below it (it starts within 1.5 times the height of the first below its bottom).
pub fn merge(raw: Vec<RawLink>) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let mut last: Option<Rect> = None;
    for r in raw {
        if let (Some(prev), Some(link)) = (last, out.last_mut())
            && link.target == r.target
            && continues(&prev, &r.rect)
        {
            link.rects.push(r.rect);
        } else {
            out.push(Link {
                rects: vec![r.rect],
                target: r.target,
            });
        }
        last = Some(r.rect);
    }
    out
}

/// Whether `next` continues the link that ended with `prev`.
fn continues(prev: &Rect, next: &Rect) -> bool {
    let same_line = next.y0 < prev.y1 && prev.y0 < next.y1;
    let next_line = next.y0 >= prev.y1 && next.y0 <= prev.y1 + 1.5 * prev.height();
    same_line || next_line
}

// ------------------------------------------------------------------------------------------------
// The file a link address names (PORT-7, MD-6)
// ------------------------------------------------------------------------------------------------

/// The file a link address names, as the percent-decoded bytes of a path written in `style`'s
/// form, before it is taken relative to the document's folder ([`join_link_path`]). `None`
/// when the address is for another program (`https:`, `mailto:` …). Pure, so that both
/// systems' rules are tested on either.
///
/// `address` is a `file:` URI or a plain path, without its `#fragment` (and, for an image,
/// its `?query`). Under [`PathStyle::Unix`] `file:///a` and `file://localhost/a` are `/a`, and
/// `file://a/b` is the relative `a/b` (MuPDF writes a relative URI action that way). Under
/// [`PathStyle::Windows`]:
/// * `file:///C:/a/b.pdf`, `file://localhost/c|/a`, `file://C:/a`, `C:/a` and `C:\a` are
///   `C:\a…`; the PDF form `file:///C/a` (PDF 32000-1 §7.11.2) is `C:\a` too;
/// * `file://server/share/x` is the UNC path `\\server\share\x`, which
///   [`crate::platform::is_remote_name`] refuses (so is a written `\\server\share\x`). A name
///   with nothing after it, `file://other.pdf`, is the relative `other.pdf`: MuPDF writes a
///   relative URI action that way, and a file next to the document is never on a server;
/// * every `/` becomes `\`.
pub fn file_path_of(address: &str, style: PathStyle) -> Option<Vec<u8>> {
    let windows = style == PathStyle::Windows;
    let path: Cow<str> = match strip_prefix_ignore_case(address, "file:") {
        Some(rest) if windows => windows_file_uri_path(rest),
        Some(rest) => {
            let rest = rest.strip_prefix("//").unwrap_or(rest);
            // `file://localhost/x` names the local file `/x`.
            Cow::Borrowed(
                strip_prefix_ignore_case(rest, "localhost/")
                    .map(|_| &rest["localhost".len()..])
                    .unwrap_or(rest),
            )
        }
        None if windows && starts_with_drive(address.as_bytes()) => Cow::Borrowed(address),
        None if has_scheme(address) => return None,
        None => Cow::Borrowed(address),
    };
    let mut bytes = percent_decode(&path);
    if windows {
        let is_sep = |b: u8| b == b'/' || b == b'\\';
        let from_uri = strip_prefix_ignore_case(address, "file:").is_some();
        if from_uri
            && let [first, letter, rest @ ..] = bytes.as_slice()
            && is_sep(*first)
            && letter.is_ascii_alphabetic()
        {
            let (letter, pdf_form) = (*letter, rest.first().is_none_or(|b| is_sep(*b)));
            if starts_with_drive(&bytes[1..]) {
                // `/C:/a`, from `file:///C:/a`.
                bytes.remove(0);
            } else if pdf_form {
                // `/C/a`; `/C` alone is the root of the drive.
                bytes.splice(..2, [letter, b':']);
                if bytes.len() == 2 {
                    bytes.push(b'\\');
                }
            }
        }
        if starts_with_drive(&bytes) {
            // `C|` is an old way to write `C:`.
            bytes[1] = b':';
        }
        for b in &mut bytes {
            if *b == b'/' {
                *b = b'\\';
            }
        }
    }
    Some(bytes)
}

/// The path part of a `file:` URI after `file:`, under Windows' rules (see [`file_path_of`]).
fn windows_file_uri_path(rest: &str) -> Cow<'_, str> {
    let Some(after) = rest.strip_prefix("//") else {
        // `file:/C:/a`, `file:C:%5Ca` (MuPDF's form of a DOS path), `file:sub/a`.
        return Cow::Borrowed(rest);
    };
    let host_end = after.find(['/', '\\']).unwrap_or(after.len());
    let (host, tail) = after.split_at(host_end);
    if host.is_empty() || starts_with_drive(after.as_bytes()) {
        // `file:///C:/a`, `file:////server/x`, `file://C:/a`.
        Cow::Borrowed(after)
    } else if host.eq_ignore_ascii_case("localhost") {
        Cow::Borrowed(tail)
    } else if tail.is_empty() {
        // `file://other.pdf`: MuPDF's form of the relative URI action `other.pdf`. A name
        // alone stays a file in the document's folder, so it never reaches a server.
        Cow::Borrowed(host)
    } else {
        // Windows reads `file://server/share` as `\\server\share`.
        Cow::Owned(format!("//{after}"))
    }
}

/// Whether `text` starts with a drive: a letter and `:` (or the old `|`), then a separator or
/// nothing more.
fn starts_with_drive(text: &[u8]) -> bool {
    match text {
        [letter, b':' | b'|', rest @ ..] if letter.is_ascii_alphabetic() => {
            rest.first().is_none_or(|b| *b == b'/' || *b == b'\\')
        }
        _ => false,
    }
}

/// `path` (from [`file_path_of`]) taken relative to `base`, the folder of the document the link
/// is in, unless it is absolute under `style`'s rules. On Windows a path from the root of a
/// drive (`\a`) is joined too: it takes the drive of `base`.
pub fn join_link_path(base: &Path, path: PathBuf, style: PathStyle) -> PathBuf {
    let absolute = match style {
        PathStyle::Unix => path.has_root(),
        PathStyle::Windows => {
            let text = path.as_os_str().to_string_lossy();
            let b = text.as_bytes();
            let is_sep = |c: &u8| *c == b'/' || *c == b'\\';
            (b.len() >= 3 && starts_with_drive(b) && b.get(2).is_some_and(is_sep))
                || (b.first().is_some_and(is_sep) && b.get(1).is_some_and(is_sep))
        }
    };
    if absolute { path } else { base.join(path) }
}

/// `s` without `prefix`, compared without regard to ASCII case.
pub(crate) fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// Whether `uri` starts with an RFC 3986 scheme followed by `:` (as `fz_is_external_link`).
/// A Windows drive letter (`C:`) has that form too; [`file_path_of`] looks for drives first.
pub(crate) fn has_scheme(uri: &str) -> bool {
    let mut chars = uri.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.') {
            return false;
        }
    }
    false
}

/// Decodes `%XX` escapes. Malformed escapes are kept as written.
pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(h), Some(l)) = (
                bytes.get(i + 1).and_then(|b| hex(*b)),
                bytes.get(i + 2).and_then(|b| hex(*b)),
            )
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::dest::DestKind;

    fn dest(page: u32) -> LinkTarget {
        LinkTarget::Internal(Destination {
            page,
            kind: DestKind::Fit,
        })
    }

    fn raw(x0: f32, y0: f32, x1: f32, y1: f32, target: LinkTarget) -> RawLink {
        RawLink {
            rect: Rect::new(x0, y0, x1, y1),
            target,
        }
    }

    #[test]
    fn two_line_link_becomes_one() {
        // "see section 4.2 on the next" / "page for details": line height 12, 2pt leading.
        let merged = merge(vec![
            raw(400.0, 100.0, 540.0, 112.0, dest(7)),
            raw(72.0, 114.0, 150.0, 126.0, dest(7)),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].rects.len(), 2);
        assert_eq!(merged[0].target, dest(7));
    }

    #[test]
    fn same_line_pieces_merge() {
        let merged = merge(vec![
            raw(72.0, 100.0, 120.0, 112.0, dest(1)),
            raw(121.0, 100.5, 180.0, 112.5, dest(1)),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].rects.len(), 2);
    }

    #[test]
    fn three_lines_chain() {
        let merged = merge(vec![
            raw(300.0, 100.0, 500.0, 112.0, dest(1)),
            raw(72.0, 114.0, 500.0, 126.0, dest(1)),
            raw(72.0, 128.0, 200.0, 140.0, dest(1)),
        ]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].rects.len(), 3);
    }

    #[test]
    fn different_targets_do_not_merge() {
        let merged = merge(vec![
            raw(400.0, 100.0, 540.0, 112.0, dest(7)),
            raw(72.0, 114.0, 150.0, 126.0, dest(8)),
        ]);
        assert_eq!(merged.len(), 2);
        let ext = |s: &str| LinkTarget::External(s.to_string());
        let merged = merge(vec![
            raw(0.0, 0.0, 10.0, 10.0, ext("https://a.example")),
            raw(0.0, 11.0, 10.0, 21.0, ext("https://b.example")),
        ]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn distant_links_with_same_target_do_not_merge() {
        // Next rectangle starts 18pt below the first; allowed is 1.5 * 12 = 18, so 18.5 is out.
        let far = merge(vec![
            raw(72.0, 100.0, 150.0, 112.0, dest(2)),
            raw(72.0, 130.5, 150.0, 142.5, dest(2)),
        ]);
        assert_eq!(far.len(), 2);
        let very_far = merge(vec![
            raw(72.0, 100.0, 150.0, 112.0, dest(2)),
            raw(72.0, 600.0, 150.0, 612.0, dest(2)),
        ]);
        assert_eq!(very_far.len(), 2);
        // A rectangle above the previous one is not a continuation either.
        let above = merge(vec![
            raw(72.0, 200.0, 150.0, 212.0, dest(2)),
            raw(72.0, 100.0, 150.0, 112.0, dest(2)),
        ]);
        assert_eq!(above.len(), 2);
    }

    #[test]
    fn next_line_limit_is_inclusive() {
        let merged = merge(vec![
            raw(72.0, 100.0, 150.0, 112.0, dest(2)),
            raw(72.0, 130.0, 150.0, 142.0, dest(2)),
        ]);
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn only_consecutive_annotations_merge() {
        // A link to another target sits between two pieces of the same target.
        let merged = merge(vec![
            raw(72.0, 100.0, 150.0, 112.0, dest(1)),
            raw(72.0, 114.0, 150.0, 126.0, dest(2)),
            raw(72.0, 128.0, 150.0, 140.0, dest(1)),
        ]);
        assert_eq!(merged.len(), 3);
    }

    #[test]
    fn merge_of_nothing_is_empty() {
        assert!(merge(Vec::new()).is_empty());
    }

    #[test]
    fn hit_test_on_edges_and_misses() {
        let links = merge(vec![
            raw(400.0, 100.0, 540.0, 112.0, dest(7)),
            raw(72.0, 114.0, 150.0, 126.0, dest(7)),
            raw(200.0, 300.0, 260.0, 312.0, dest(3)),
        ]);
        assert_eq!(links.len(), 2);
        // Inside either line of the first link.
        assert_eq!(hit_test(&links, Point::new(450.0, 105.0)), Some(0));
        assert_eq!(hit_test(&links, Point::new(100.0, 120.0)), Some(0));
        // On the boundary counts as inside.
        assert_eq!(hit_test(&links, Point::new(400.0, 100.0)), Some(0));
        assert_eq!(hit_test(&links, Point::new(540.0, 112.0)), Some(0));
        assert_eq!(hit_test(&links, Point::new(260.0, 312.0)), Some(1));
        // Just outside.
        assert_eq!(hit_test(&links, Point::new(540.1, 105.0)), None);
        assert_eq!(hit_test(&links, Point::new(399.9, 105.0)), None);
        // Between the lines of the first link there is a gap.
        assert_eq!(hit_test(&links, Point::new(450.0, 113.0)), None);
        assert_eq!(hit_test(&[], Point::new(0.0, 0.0)), None);
    }
}
