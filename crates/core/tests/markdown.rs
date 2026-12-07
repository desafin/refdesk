//! Markdown documents through the engine (`docs/ARCHITECTURE.md` §4.17): a `.md` file written to
//! a temporary folder is opened like a PDF. Nothing here depends on which fonts the system has
//! (the CI runner has no Korean font): only ASCII text is looked for, and sizes are measured on
//! images, not on text.
//!
//! The line length setting is process-wide; the test that changes it lives in its own file
//! (`markdown_line_length.rs`) so it cannot disturb these.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use refdesk_core::{
    DocKind, DocStatus, DocumentHandle, DocumentInfo, LinkTarget, MdGeometry, RenderKey,
};

const TIMEOUT: Duration = Duration::from_secs(60);

struct Doc {
    handle: DocumentHandle,
    notes: Receiver<()>,
}

impl Doc {
    fn open(path: &Path) -> Doc {
        let (tx, notes) = mpsc::channel();
        let tx = Mutex::new(tx);
        let handle = DocumentHandle::open(
            path,
            Arc::new(move || {
                let _ = tx.lock().unwrap().send(());
            }),
        );
        Doc { handle, notes }
    }

    fn ready(&self) -> Arc<DocumentInfo> {
        let deadline = Instant::now() + TIMEOUT;
        while self.handle.status() == DocStatus::Loading {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(self.notes.recv_timeout(left).is_ok(), "timed out opening");
        }
        assert_eq!(self.handle.status(), DocStatus::Ready);
        self.handle.info().expect("info")
    }

    fn text(&self, page: u32) -> String {
        let t = self.handle.page_text_wait(page).expect("text");
        t.chars.iter().map(|c| c.ch).collect()
    }
}

/// A PNG of one colour, `w`×`h` pixels.
fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * h).flat_map(|_| rgb).collect();
        writer.write_image_data(&data).unwrap();
    }
    out
}

/// The bounding box (pixels) of the pixels close to pure red in an RGB image.
fn red_box(width: u32, rgb: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let mut b: Option<(u32, u32, u32, u32)> = None;
    for (i, px) in rgb.chunks_exact(3).enumerate() {
        if px[0] > 200 && px[1] < 60 && px[2] < 60 {
            let (x, y) = (i as u32 % width, i as u32 / width);
            b = Some(match b {
                None => (x, y, x, y),
                Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            });
        }
    }
    b
}

const SAMPLE: &str = "---\ntitle: Hidden front matter\n---\n\n# Process Manager\n\n\
Intro text with a [jump](#stop-the-process) and a [file](other.md#usage).\n\n\
## Start\n\nThe manager starts processes.\n\n## Stop the process\n\nwatchdog interval\n\n\
### Details\n\n- [x] done item\n";

#[test]
fn opens_with_pages_outline_text_and_anchors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("api.md");
    std::fs::write(&path, SAMPLE).unwrap();
    let doc = Doc::open(&path);
    let info = doc.ready();
    assert_eq!(info.kind, DocKind::Markdown);
    assert!(info.line_length.is_some());
    assert!(!info.page_sizes.is_empty());
    let geometry = MdGeometry::new(info.line_length.unwrap());
    assert!((info.page_sizes[0].w - geometry.page_w).abs() < 0.5);
    assert!((info.page_sizes[0].h - geometry.page_h).abs() < 0.5);

    // The outline comes from the headings.
    let titles: Vec<(&str, u16)> = info
        .outline
        .items
        .iter()
        .map(|i| (i.title.as_str(), i.depth))
        .collect();
    assert_eq!(
        titles,
        vec![
            ("Process Manager", 0),
            ("Start", 1),
            ("Stop the process", 1),
            ("Details", 2)
        ]
    );
    // Each entry points at its heading, not at the top of a page: later headings lower down.
    let ys: Vec<f32> = info
        .outline
        .items
        .iter()
        .map(|i| i.target.expect("target").y)
        .collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    assert!(ys[1] > geometry.doc_pad_y + 10.0, "{ys:?}");

    // Heading ids and where they are.
    let ids: Vec<&str> = info.anchors.keys().map(String::as_str).collect();
    assert_eq!(
        ids,
        vec!["details", "process-manager", "start", "stop-the-process"]
    );
    let stop = info.anchors["stop-the-process"];
    let stop_entry = info.outline.items[2].target.unwrap();
    assert_eq!(stop.page, stop_entry.page);
    assert!(
        (stop.y - stop_entry.y).abs() < 1.0,
        "{stop:?} {stop_entry:?}"
    );

    // A heading's place is just above its line, so a jump shows the whole heading.
    let t = doc.handle.page_text_wait(0).expect("text");
    let start_line = t
        .lines
        .iter()
        .find(|l| {
            let s: String = t.chars[l.chars.start as usize..l.chars.end as usize]
                .iter()
                .map(|c| c.ch)
                .collect();
            s.trim() == "Start"
        })
        .expect("the heading line");
    let start = info.anchors["start"];
    assert!(
        start.y <= start_line.bounds.y0 && start.y >= start_line.bounds.y0 - 6.0,
        "{start:?} {:?}",
        start_line.bounds
    );

    // Text.
    let text = doc.text(0);
    assert!(text.contains("watchdog interval"), "{text}");
    assert!(text.contains("The manager starts processes."));
    assert!(!text.contains("Hidden front matter"));

    // Links: `#id` resolves inside the document; a relative file is another document.
    let links = doc.handle.page_links(0);
    let deadline = Instant::now() + TIMEOUT;
    let links = match links {
        Some(l) => l,
        None => loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(doc.notes.recv_timeout(left).is_ok(), "no links");
            if let Some(l) = doc.handle.page_links(0) {
                break l;
            }
        },
    };
    let internal: Vec<_> = links
        .iter()
        .filter_map(|l| match &l.target {
            LinkTarget::Internal(d) => Some(*d),
            _ => None,
        })
        .collect();
    assert_eq!(internal.len(), 1, "{links:?}");
    let to = refdesk_core::nav::dest::resolve(&internal[0], info.page_sizes[0]);
    assert_eq!(to.page, stop.page);
    assert!((to.y - stop.y).abs() < 1.0, "{to:?} {stop:?}");
    let other = links.iter().find_map(|l| match &l.target {
        LinkTarget::OtherDocument { path, fragment, .. } => Some((path.clone(), fragment.clone())),
        _ => None,
    });
    assert_eq!(
        other,
        Some((dir.path().join("other.md"), Some("usage".to_string())))
    );
}

#[test]
fn images_are_shown_at_their_size_even_at_the_end_of_the_first_page() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("img")).unwrap();
    // 160x120 px = 120x90 pt: narrower than any line length's column.
    std::fs::write(dir.path().join("img/red.png"), png(160, 120, [255, 0, 0])).unwrap();
    let path = dir.path().join("pics.md");
    let mut pages_seen = Vec::new();
    for filler in 28usize..=40 {
        // Move the image down a little at a time so one run puts it across the page end.
        let mut text = String::from("# Images\n\n");
        for i in 0..filler {
            text.push_str(&format!("Line {i} of filler text.\n\n"));
        }
        text.push_str("![red](img/red.png)\n\nAfter the image.\n");
        std::fs::write(&path, &text).unwrap();
        let doc = Doc::open(&path);
        let info = doc.ready();
        let scale_milli = 1000;
        let mut found = None;
        for page in 0..info.page_sizes.len() as u32 {
            let r = doc
                .handle
                .render_wait(RenderKey {
                    page,
                    scale_milli,
                    generation: info.generation,
                })
                .unwrap();
            if let Some(b) = red_box(r.width, &r.rgb) {
                found = Some((page, b));
                break;
            }
        }
        let (page, (x0, y0, x1, y1)) = found.unwrap_or_else(|| panic!("no image ({filler})"));
        pages_seen.push(page);
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        assert!(
            (119..=121).contains(&w) && (89..=91).contains(&h),
            "filler {filler}: image on page {page} drawn {w}x{h} px, expected 120x90"
        );
    }
    // The range moved the image from the first page to the second: one run crossed the end.
    assert!(
        pages_seen.contains(&0) && pages_seen.iter().any(|p| *p > 0),
        "{pages_seen:?}"
    );
}

#[test]
fn internet_and_missing_images_do_not_break_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("net.md");
    std::fs::write(
        &path,
        "# Net\n\n![Build badge](https://example.com/badge.svg)\n\n![](missing.png)\n\nEnd.\n",
    )
    .unwrap();
    let doc = Doc::open(&path);
    doc.ready();
    let text = doc.text(0);
    assert!(text.contains("[Build badge]"), "{text}");
    assert!(text.contains("[missing.png]"), "{text}");
}

#[test]
fn svg_images_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("box.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\">\
         <rect x=\"0\" y=\"0\" width=\"200\" height=\"100\" fill=\"#ff0000\"/></svg>",
    )
    .unwrap();
    let path = dir.path().join("svg.md");
    std::fs::write(&path, "# SVG\n\n![box](box.svg)\n").unwrap();
    let doc = Doc::open(&path);
    let info = doc.ready();
    let r = doc
        .handle
        .render_wait(RenderKey {
            page: 0,
            scale_milli: 1000,
            generation: info.generation,
        })
        .unwrap();
    let (x0, y0, x1, y1) = red_box(r.width, &r.rgb).expect("the SVG is drawn");
    // 200x100 px = 150x75 pt.
    let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
    assert!(
        (149..=151).contains(&w) && (74..=76).contains(&h),
        "{w}x{h}"
    );
}

#[test]
fn a_reload_reads_the_file_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("r.md");
    std::fs::write(&path, "# One\n\nfirst version\n").unwrap();
    let doc = Doc::open(&path);
    doc.ready();
    assert!(doc.text(0).contains("first version"));
    std::fs::write(&path, "# One\n\nsecond version\n").unwrap();
    doc.handle.reload();
    let deadline = Instant::now() + TIMEOUT;
    while doc.handle.info().is_none_or(|i| i.generation == 0) {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(doc.notes.recv_timeout(left).is_ok(), "no reload");
    }
    assert!(doc.text(0).contains("second version"));
}
