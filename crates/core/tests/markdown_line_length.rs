//! The Markdown line length setting (MD-8) is process-wide, so it is tested in its own test
//! binary: changing it cannot disturb the other Markdown tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use refdesk_core::{
    DocStatus, DocumentHandle, MdGeometry, MdLineLength, markdown_line_length,
    set_markdown_line_length,
};

#[test]
fn a_reload_lays_the_document_out_with_the_new_line_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.md");
    std::fs::write(&path, "# Width\n\nSome text.\n").unwrap();
    assert_eq!(markdown_line_length(), MdLineLength::Normal);
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let handle = DocumentHandle::open(
        &path,
        Arc::new(move || {
            let _ = tx.lock().unwrap().send(());
        }),
    );
    let wait = |generation: u32| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if handle.status() != DocStatus::Loading
                && let Some(info) = handle.info().filter(|i| i.generation == generation)
            {
                return info;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(rx.recv_timeout(left).is_ok(), "timed out");
        }
    };
    let info = wait(0);
    assert_eq!(info.line_length, Some(MdLineLength::Normal));
    assert_eq!(info.page_sizes[0].w, 595.0);

    set_markdown_line_length(MdLineLength::Wide);
    assert_eq!(markdown_line_length(), MdLineLength::Wide);
    // An open document keeps its layout until it is reloaded.
    assert_eq!(handle.info().unwrap().page_sizes[0].w, 595.0);
    handle.reload();
    let info = wait(1);
    assert_eq!(info.line_length, Some(MdLineLength::Wide));
    let wide = MdGeometry::new(MdLineLength::Wide);
    assert_eq!(info.page_sizes[0].w, wide.page_w);
    assert_eq!(info.page_sizes[0].h, wide.page_h);

    set_markdown_line_length(MdLineLength::Narrow);
    handle.reload();
    assert_eq!(wait(2).page_sizes[0].w, 480.0);
    set_markdown_line_length(MdLineLength::Normal);
}
