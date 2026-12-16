//! Link URIs that MuPDF did not resolve to a page of the open document.
//!
//! MuPDF turns every link action into a URI. Destinations inside the document come back already
//! resolved; what is left is either an address for another program (`https:`, `mailto:` ...) or
//! a file (`GoToR` and `Launch` actions become `file:` URIs, see `pdf-link.c` in MuPDF).

use std::path::{Path, PathBuf};

use crate::link::{LinkTarget, file_path_of, join_link_path, percent_decode};
use crate::nav::dest::{DestKind, Destination};
use crate::platform::PathStyle;

/// Classifies a link URI that has no resolved in-document destination.
///
/// Relative file paths are taken relative to `base_dir`, the directory of the open document.
/// Returns `None` for URIs that cannot be followed (empty, or an unresolved `#` fragment).
pub(super) fn classify(uri: &str, base_dir: Option<&Path>) -> Option<LinkTarget> {
    classify_in(uri, base_dir, PathStyle::CURRENT)
}

/// [`classify`] under `style`'s path rules ([`file_path_of`]). A file on another computer
/// (`file://server/x` on Windows) becomes [`LinkTarget::OtherDocument`] with its UNC path; the
/// app refuses it ([`crate::platform::is_remote`]) before touching it.
fn classify_in(uri: &str, base_dir: Option<&Path>, style: PathStyle) -> Option<LinkTarget> {
    let uri = uri.trim();
    if uri.is_empty() || uri.starts_with('#') {
        return None;
    }
    let (path_part, fragment) = match uri.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (uri, None),
    };
    let Some(bytes) = file_path_of(path_part, style) else {
        return Some(LinkTarget::External(uri.to_string()));
    };
    if bytes.is_empty() {
        return None;
    }
    // Not a file name this system can have (bytes that are not UTF-8, on Windows).
    let path = PathBuf::from(crate::platform::os_string_from_bytes(bytes)?);
    let path = match base_dir {
        Some(dir) => join_link_path(dir, path, style),
        None => path,
    };
    // Only the page of a remote destination is kept: its coordinates are in the other
    // document's page space, which is unknown until that document is opened.
    let dest = fragment.and_then(fragment_page).map(|page| Destination {
        page,
        kind: DestKind::Fit,
    });
    // A fragment that is not a list of PDF open parameters (`page=`, `zoom=`, `nameddest=`)
    // names a place: a heading id of a Markdown document (MD-6).
    let fragment = fragment
        .filter(|f| dest.is_none() && !f.is_empty() && !f.contains('='))
        .map(|f| String::from_utf8_lossy(&percent_decode(f)).into_owned());
    Some(LinkTarget::OtherDocument {
        path,
        dest,
        fragment,
    })
}

/// Zero-based page of a `page=N` fragment parameter (N is 1-based).
fn fragment_page(fragment: &str) -> Option<u32> {
    fragment
        .split('&')
        .find_map(|kv| kv.strip_prefix("page="))
        .and_then(|n| n.parse::<u32>().ok())
        .and_then(|n| n.checked_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Linux rules, which these tests pin down on both systems.
    fn classify(uri: &str, base_dir: Option<&Path>) -> Option<LinkTarget> {
        classify_in(uri, base_dir, PathStyle::Unix)
    }

    fn windows(uri: &str) -> Option<LinkTarget> {
        classify_in(uri, None, PathStyle::Windows)
    }

    fn windows_path(uri: &str) -> String {
        match windows(uri) {
            Some(LinkTarget::OtherDocument { path, .. }) => path.to_string_lossy().into_owned(),
            other => panic!("{uri}: {other:?}"),
        }
    }

    #[test]
    fn on_windows_file_uris_and_drive_letters_are_local_paths() {
        for (uri, path) in [
            ("file:///C:/a/b.pdf", r"C:\a\b.pdf"),
            ("file:///c:/a%20b.pdf", r"c:\a b.pdf"),
            ("file://localhost/C:/a/b.pdf", r"C:\a\b.pdf"),
            ("FILE://LOCALHOST/C:/a/b.pdf", r"C:\a\b.pdf"),
            ("file:///C|/a/b.pdf", r"C:\a\b.pdf"),
            ("file://C:/a/b.pdf", r"C:\a\b.pdf"),
            ("file:///D/docs/x.pdf", r"D:\docs\x.pdf"),
            ("file:C:%5Cdocs%5Cx.pdf", r"C:\docs\x.pdf"),
            (r"C:\docs\x.pdf", r"C:\docs\x.pdf"),
            ("C:/docs/x%20y.pdf", r"C:\docs\x y.pdf"),
            ("sub/b.pdf", r"sub\b.pdf"),
            ("file:sub/b.pdf", r"sub\b.pdf"),
        ] {
            assert_eq!(windows_path(uri), path, "{uri}");
        }
        assert_eq!(
            windows("file:///C:/a/b.pdf#page=3"),
            Some(LinkTarget::OtherDocument {
                path: PathBuf::from(r"C:\a\b.pdf"),
                dest: Some(Destination {
                    page: 2,
                    kind: DestKind::Fit,
                }),
                fragment: None,
            })
        );
        // Linux keeps reading a drive letter as a scheme, and `/C:/a` as a path.
        assert_eq!(
            classify(r"C:\docs\x.pdf", None),
            Some(LinkTarget::External(r"C:\docs\x.pdf".into()))
        );
        assert_eq!(
            classify("file:///C:/a/b.pdf", None),
            other("/C:/a/b.pdf", None)
        );
        // Other schemes stay addresses; a single letter without a separator is not a drive.
        assert_eq!(
            windows("https://x/y"),
            Some(LinkTarget::External("https://x/y".into()))
        );
        assert_eq!(windows("c:x"), Some(LinkTarget::External("c:x".into())));
    }

    #[test]
    fn on_windows_a_host_makes_a_file_uri_remote() {
        for (uri, unc) in [
            ("file://server/share/x.pdf", r"\\server\share\x.pdf"),
            ("file:////server/share/x.pdf", r"\\server\share\x.pdf"),
            (r"file://\\server\share\x.pdf", r"\\server\share\x.pdf"),
            ("file:%5C%5Cserver%5Cshare%5Cx.pdf", r"\\server\share\x.pdf"),
            (r"\\server\share\x.pdf", r"\\server\share\x.pdf"),
            ("//server/share/x.pdf", r"\\server\share\x.pdf"),
        ] {
            let path = windows_path(uri);
            assert_eq!(path, unc, "{uri}");
            assert!(
                crate::platform::is_remote_name(&path, PathStyle::Windows),
                "{uri}"
            );
        }
        // A name alone is MuPDF's relative URI action: a file next to the document.
        assert_eq!(windows_path("file://d.pdf#page=1"), "d.pdf");
        assert!(!crate::platform::is_remote_name(
            "d.pdf",
            PathStyle::Windows
        ));
        // On Linux a host-like first part stays a relative folder (MuPDF's relative URI
        // action, below) and nothing is remote.
        assert_eq!(
            classify("file://server/share/x.pdf", Some(Path::new("/d"))),
            other("/d/server/share/x.pdf", None)
        );
    }

    fn other(path: &str, page: Option<u32>) -> Option<LinkTarget> {
        Some(LinkTarget::OtherDocument {
            path: PathBuf::from(path),
            dest: page.map(|page| Destination {
                page,
                kind: DestKind::Fit,
            }),
            fragment: None,
        })
    }

    #[test]
    fn web_and_mail_addresses_are_external() {
        for uri in [
            "https://example.com/a?b#c",
            "http://x",
            "mailto:a@b.c",
            "ftp://h/f",
        ] {
            assert_eq!(
                classify(uri, None),
                Some(LinkTarget::External(uri.to_string()))
            );
        }
    }

    #[test]
    fn absolute_file_uri_with_page() {
        assert_eq!(
            classify(
                "file:///docs/other%20spec.pdf#page=3&zoom=nan,72,100",
                Some(Path::new("/here"))
            ),
            other("/docs/other spec.pdf", Some(2))
        );
        assert_eq!(
            classify("file://localhost/docs/a.pdf", None),
            other("/docs/a.pdf", None)
        );
    }

    #[test]
    fn relative_file_uri_uses_the_document_directory() {
        let base = Some(Path::new("/home/u/docs"));
        assert_eq!(
            classify("file:sub/b.pdf#nameddest=intro", base),
            other("/home/u/docs/sub/b.pdf", None)
        );
        assert_eq!(classify("c.pdf", base), other("/home/u/docs/c.pdf", None));
        // MuPDF prefixes a relative URI action with "file://".
        assert_eq!(
            classify("file://d.pdf#page=1", base),
            other("/home/u/docs/d.pdf", Some(0))
        );
    }

    #[test]
    fn a_named_fragment_is_kept_for_the_other_document() {
        let base = Some(Path::new("/home/u/docs"));
        assert_eq!(
            classify("guide/other.md#%EC%84%A4%EC%B9%98", base),
            Some(LinkTarget::OtherDocument {
                path: PathBuf::from("/home/u/docs/guide/other.md"),
                dest: None,
                fragment: Some("설치".to_string()),
            })
        );
        assert_eq!(
            classify("other.md#page=2", base),
            other("/home/u/docs/other.md", Some(1))
        );
        assert_eq!(
            classify("other.md#", base),
            other("/home/u/docs/other.md", None)
        );
    }

    #[test]
    fn unfollowable_uris() {
        assert_eq!(classify("", None), None);
        assert_eq!(classify("#page=4", None), None);
        assert_eq!(classify("file:#page=2", None), None);
    }

    #[test]
    fn percent_decoding_keeps_malformed_escapes() {
        assert_eq!(percent_decode("a%2Fb%zz%4"), b"a/b%zz%4".to_vec());
    }
}
