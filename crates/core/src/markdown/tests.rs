use super::*;

fn g() -> MdGeometry {
    MdGeometry::default()
}

/// A 1x1 PNG.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// A PNG header claiming `w`×`h` pixels (enough for the size reader).
fn png_of(w: u32, h: u32) -> Vec<u8> {
    let mut b = PNG_1X1.to_vec();
    b[16..20].copy_from_slice(&w.to_be_bytes());
    b[20..24].copy_from_slice(&h.to_be_bytes());
    b
}

fn body(html: &str) -> &str {
    let start = html.find("<body>").map_or(0, |i| i + "<body>".len());
    let end = html.rfind("</body>").unwrap_or(html.len());
    &html[start..end]
}

fn html_of(md: &str) -> String {
    to_html(md, Path::new("/refdesk-test/none"), &g())
}

#[test]
fn headings_get_github_ids_made_unique() {
    let c = convert(
        "# Process Manager API 1.1\n## 설치 방법\n## Usage\n## Usage\n## Usage\n### `Start()` and *more*!\n",
        Path::new("/x"),
        &g(),
    );
    assert_eq!(
        c.anchors,
        vec![
            "process-manager-api-11",
            "설치-방법",
            "usage",
            "usage-1",
            "usage-2",
            "start-and-more"
        ]
    );
    assert!(c.html.contains("<h2 id=\"설치-방법\">"), "{}", c.html);
    assert!(c.html.contains("<h2 id=\"usage-2\">"));
}

#[test]
fn written_ids_are_kept_and_avoided() {
    let c = convert("# A {#usage}\n# Usage\n# Usage-1\n", Path::new("/x"), &g());
    assert_eq!(c.anchors[0], "usage");
    assert_eq!(c.anchors[1], "usage-1");
    // "usage-1" is taken by the second heading.
    assert_ne!(c.anchors[2], "usage-1");
    let mut unique = c.anchors.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 3, "{:?}", c.anchors);
}

#[test]
fn front_matter_is_hidden() {
    let html = html_of("---\ntitle: Secret\nversion: 1\n---\n\n# Shown\n");
    assert!(!html.contains("Secret"), "{html}");
    assert!(!html.contains("version"));
    assert!(html.contains("Shown"));
}

#[test]
fn task_boxes_become_characters() {
    let html = html_of("- [x] done\n- [ ] open\n");
    assert!(html.contains("☑ done"), "{html}");
    assert!(html.contains("☐ open"));
    assert!(!html.contains("<input"));
}

#[test]
fn scripts_are_dropped_but_escaped_text_stays() {
    let html = html_of(
        "<script>alert(1)</script>\n\nText <SCRIPT type=x>bad()</SCRIPT> after.\n\n`<script>` in code\n",
    );
    let b = body(&html);
    assert!(!b.to_ascii_lowercase().contains("<script"), "{b}");
    assert!(!b.contains("alert(1)"));
    assert!(!b.contains("bad()"));
    assert!(b.contains("after."));
    assert!(b.contains("&lt;script&gt;"), "{b}");
}

#[test]
fn css_has_korean_fonts_and_wrapping_code() {
    let html = html_of("x");
    // This system's lists (`platform::fonts`): Noto CJK on Linux, Malgun Gothic on Windows.
    use crate::platform::fonts::{CssFonts, css_fonts};
    let body = format!("body {{ font-family: {}; ", css_fonts(CssFonts::Body));
    assert!(html.contains(&body), "{html}");
    let code = format!("code {{ font-family: {}; ", css_fonts(CssFonts::Code));
    assert!(html.contains(&code), "{html}");
    assert!(css_fonts(CssFonts::Body).contains("Noto Sans CJK KR") || cfg!(windows));
    assert!(html.contains("white-space: pre-wrap"));
    assert!(html.contains("@page { margin: 0pt 40pt; }"), "{html}");
    assert!(html.contains("margin: 0; padding: 24pt 0;"), "{html}");
}

#[test]
fn tables_strikethrough_and_footnotes_are_converted() {
    let html = html_of("| a | b |\n|---|---|\n| 1 | 2 |\n\n~~old~~ x[^n]\n\n[^n]: note\n");
    assert!(html.contains("<table>"));
    assert!(html.contains("<th>a</th>"));
    assert!(html.contains("<del>old</del>"));
    assert!(html.contains("class=\"footnote-definition\""));
}

#[test]
fn image_size_follows_attributes_and_fits_the_page() {
    let g = g();
    let (cw, ch) = (g.content_w(), g.content_h());
    // Natural size: px * 0.75.
    assert_eq!(image_size((200.0, 100.0), None, None, &g), (150.0, 75.0));
    // Width only keeps the proportions.
    assert_eq!(
        image_size((200.0, 100.0), Some(Len::Px(400.0)), None, &g),
        (300.0, 150.0)
    );
    // Height only.
    assert_eq!(
        image_size((200.0, 100.0), None, Some(Len::Px(40.0)), &g),
        (60.0, 30.0)
    );
    // Both, even when the proportions change.
    assert_eq!(
        image_size((200.0, 100.0), Some(Len::Px(40.0)), Some(Len::Px(40.0)), &g),
        (30.0, 30.0)
    );
    // Percent of the column.
    let (w, _) = image_size((200.0, 100.0), Some(Len::Percent(50.0)), None, &g);
    assert!((w - cw / 2.0).abs() < 0.01);
    // Too wide: shrunk to the column.
    let (w, h) = image_size((2000.0, 1000.0), None, None, &g);
    assert!(
        (w - cw).abs() < 0.01 && (h - cw / 2.0).abs() < 0.01,
        "{w}x{h}"
    );
    // Too tall: shrunk to the page height.
    let (w, h) = image_size((100.0, 5000.0), None, None, &g);
    assert!(
        (h - ch).abs() < 0.01 && (w - ch / 50.0).abs() < 0.01,
        "{w}x{h}"
    );
}

#[test]
fn lengths_parse() {
    assert_eq!(Len::parse("900"), Some(Len::Px(900.0)));
    assert_eq!(Len::parse(" 12px "), Some(Len::Px(12.0)));
    assert_eq!(Len::parse("50%"), Some(Len::Percent(50.0)));
    assert_eq!(Len::parse("auto"), None);
    assert_eq!(Len::parse("0"), None);
    assert_eq!(Len::parse("-3"), None);
}

#[test]
fn local_image_becomes_a_block_of_its_height() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("img")).expect("mkdir");
    std::fs::write(dir.path().join("img/a b.png"), png_of(400, 200)).expect("write");
    let html = to_html(
        "Text\n\n![Alt *text*](img/a%20b.png)\n\nMore\n",
        dir.path(),
        &g(),
    );
    let b = body(&html);
    assert!(
        b.contains("<div class=\"img\" style=\"height:150pt\"><img src=\"data:image/png;base64,"),
        "{b}"
    );
    assert!(b.contains("style=\"width:300pt;height:150pt\""));
    assert!(b.contains("alt=\"Alt text\""));
    // The paragraph around the image is gone.
    assert!(!b.contains("<p><div"), "{b}");
}

#[test]
fn internet_and_missing_images_show_their_alt_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("big.png"), b"not an image").expect("write");
    let html = to_html(
        "![build](https://img.shields.io/x.svg)\n\n![](nothere/pic.png)\n\nsee ![broken](big.png) inline\n",
        dir.path(),
        &g(),
    );
    let b = body(&html);
    assert!(b.contains("[build]"), "{b}");
    assert!(b.contains("[pic.png]"), "{b}");
    assert!(b.contains("see [broken] inline"), "{b}");
    assert!(!b.contains("shields.io"), "the address is not fetched: {b}");
    assert!(!b.contains("<img"));
}

#[test]
fn oversized_image_is_not_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("huge.png");
    let f = std::fs::File::create(&path).expect("create");
    f.set_len(MAX_IMAGE_BYTES + 1).expect("size");
    let html = to_html("![huge](huge.png)\n", dir.path(), &g());
    assert!(body(&html).contains("[huge]"));
}

#[test]
fn html_img_tags_are_rewritten_with_their_width() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("docs")).expect("mkdir");
    std::fs::write(dir.path().join("docs/a.png"), png_of(1000, 500)).expect("write");
    std::fs::write(dir.path().join("docs/b.png"), png_of(100, 100)).expect("write");
    let md = "# T\n\n<img src=\"docs/a.png\" width=\"900\" alt=\"wide\">\n\n\
                  <img src='docs/b.png' width=40 alt=\"one\"> <img src=\"docs/none.png\" alt=\"gone &amp; lost\">\n\n\
                  inline <img src=\"docs/b.png\"> here\n";
    let html = to_html(md, dir.path(), &g());
    let b = body(&html);
    // 900 px = 675 pt, wider than the column (515 pt): shrunk, 2:1 kept.
    assert!(b.contains("style=\"width:515pt;height:257.5pt\""), "{b}");
    // width=40 px = 30 pt.
    assert!(b.contains("style=\"width:30pt;height:30pt\""), "{b}");
    assert!(b.contains("[gone &amp; lost]"), "{b}");
    // Inline: natural size 75 pt.
    assert!(b.contains("style=\"width:75pt;height:75pt\""), "{b}");
    assert_eq!(b.matches("<div class=\"img\"").count(), 3, "{b}");
    assert!(!b.contains("docs/"), "no file path is left for MuPDF: {b}");
}

#[test]
fn data_uri_img_tags_are_left_alone() {
    let html = html_of("<img src=\"data:image/png;base64,AAAA\" alt=\"x\">\n");
    assert!(html.contains("<img src=\"data:image/png;base64,AAAA\" alt=\"x\">"));
}

#[test]
fn svg_size_comes_from_its_attributes_or_view_box() {
    let s = |t: &str| Svg::parse(t).and_then(|s| s.size);
    assert_eq!(
        s("<?xml version=\"1.0\"?><svg xmlns=\"x\" width=\"200\" height=\"100px\"></svg>"),
        Some((200.0, 100.0))
    );
    assert_eq!(
        s("<svg viewBox=\"0 0 640 480\"><g/></svg>"),
        Some((640.0, 480.0))
    );
    assert_eq!(
        s("<svg width=\"320\" viewBox=\"0,0,640,480\"></svg>"),
        Some((320.0, 240.0))
    );
    assert_eq!(
        s("<svg width=\"30pt\" height=\"15pt\"/>"),
        Some((40.0, 20.0))
    );
    assert_eq!(s("<svg width=\"100%\"></svg>"), None);
    assert!(Svg::parse("<html></html>").is_none());
}

#[test]
fn svg_is_inlined_at_its_shown_size() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
            dir.path().join("s.svg"),
            "<?xml version=\"1.0\"?>\n<!DOCTYPE svg>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"2000\" height=\"1000\"><script>x()</script><rect width=\"10\" height=\"10\"/></svg>\n",
        )
        .expect("write");
    let html = to_html("![states](s.svg)\n", dir.path(), &g());
    let b = body(&html);
    assert!(
            b.contains("<div class=\"img\" style=\"height:257.5pt\"><svg width=\"515pt\" height=\"257.5pt\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 2000 1000\">"),
            "{b}"
        );
    assert!(
        b.contains("<rect width=\"10\" height=\"10\"/></svg></div>"),
        "{b}"
    );
    assert!(!b.contains("<?xml") && !b.contains("DOCTYPE"));
    assert!(!b.contains("x()"), "scripts inside SVG are dropped too");
}

#[test]
fn local_images_lists_existing_local_files_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("img")).expect("mkdir");
    std::fs::write(dir.path().join("img/a.png"), PNG_1X1).expect("write");
    std::fs::write(dir.path().join("b.svg"), "<svg/>").expect("write");
    let outside = tempfile::tempdir().expect("tempdir");
    let far = outside.path().join("far.png");
    std::fs::write(&far, PNG_1X1).expect("write");
    let md = format!(
        "![a](img/a.png) ![again](img/a.png) ![net](https://x/y.png) ![none](no.png)\n\n\
             <img src=\"b.svg\">\n\n![far]({})\n",
        // A backslash before punctuation is an escape in Markdown (`\.tmp`), so a Windows
        // path is written with doubled ones (`C:\\Users\\…`).
        far.display().to_string().replace('\\', "\\\\")
    );
    assert_eq!(
        local_images(&md, dir.path()),
        vec![dir.path().join("img/a.png"), dir.path().join("b.svg"), far]
    );
}

#[test]
fn local_paths() {
    let base = Path::new("/doc");
    assert_eq!(
        local_path("img/a%20b.png?raw=1", base),
        Some(PathBuf::from("/doc/img/a b.png"))
    );
    assert_eq!(
        local_path("/abs/x.png", base),
        Some(PathBuf::from("/abs/x.png"))
    );
    assert_eq!(
        local_path("file:///abs/x.png", base),
        Some(PathBuf::from("/abs/x.png"))
    );
    assert_eq!(local_path("https://a/b.png", base), None);
    assert_eq!(local_path("data:image/png;base64,AA", base), None);
    assert_eq!(local_path("", base), None);
}

#[test]
fn on_windows_drive_letters_are_absolute_and_remote_images_are_not_read() {
    let w = |url: &str| local_path_in(url, Path::new(r"C:\doc"), PathStyle::Windows);
    let text = |url: &str| w(url).map(|p| p.to_string_lossy().into_owned());
    for url in [
        r"C:\img\a.png",
        "C:/img/a.png",
        "file:///C:/img/a.png",
        "file:///c|/img/a.png",
    ] {
        assert_eq!(
            text(url).map(|t| t.to_ascii_uppercase()),
            Some(r"C:\IMG\A.PNG".to_string()),
            "{url}"
        );
    }
    for url in [
        r"\\server\share\a.png",
        "//server/share/a.png",
        "file://server/share/a.png",
        "file:////server/share/a.png",
        "file:%5C%5Cserver%5Cshare%5Ca.png",
        r"\\?\UNC\server\share\a.png",
        r"\\.\pipe\x",
        "img/nul.png",
    ] {
        assert_eq!(w(url), None, "{url}");
    }
    assert_eq!(w("https://a/b.png"), None);
    assert_eq!(w("data:image/png;base64,AA"), None);
    // Linux reads the same addresses as before: no drive letters, nothing remote.
    let base = Path::new("/doc");
    assert_eq!(local_path_in(r"C:\img\a.png", base, PathStyle::Unix), None);
    assert_eq!(
        local_path_in("file://server/share/a.png", base, PathStyle::Unix),
        Some(base.join("server/share/a.png"))
    );
}

#[test]
fn remote_images_are_shown_as_their_alt_text() {
    // On Windows these are on a server and are not read; on Linux they are missing files.
    let dir = tempfile::tempdir().expect("tempdir");
    let md =
        "![logo](//server/share/logo.png)\n\n<img src=\"file://server/share/b.png\" alt=\"b\">\n";
    let html = to_html(md, dir.path(), &g());
    let b = body(&html);
    assert!(b.contains("[logo]") && b.contains("[b]"), "{b}");
    assert!(local_images(md, dir.path()).is_empty());
}

#[test]
fn attributes_parse() {
    assert_eq!(
        parse_attrs(" src=\"a b\" alt='x &amp; y' width=40 hidden /"),
        vec![
            ("src".to_string(), "a b".to_string()),
            ("alt".to_string(), "x & y".to_string()),
            ("width".to_string(), "40".to_string()),
            ("hidden".to_string(), String::new()),
        ]
    );
}

#[test]
fn markdown_names() {
    use std::ffi::OsStr;
    assert!(is_markdown_name(OsStr::new("a.md")));
    assert!(is_markdown_name(OsStr::new("README.MARKDOWN")));
    assert!(!is_markdown_name(OsStr::new("a.pdf")));
    assert!(!is_markdown_name(OsStr::new("md")));
}

#[test]
fn line_lengths() {
    assert_eq!(MdGeometry::new(MdLineLength::Narrow).page_w, 480.0);
    assert_eq!(MdGeometry::new(MdLineLength::Normal).page_w, 595.0);
    assert_eq!(MdGeometry::new(MdLineLength::Wide).page_w, 760.0);
    assert_eq!(MdGeometry::new(MdLineLength::Normal).page_h, 841.0);
    for v in MdLineLength::ALL {
        assert_eq!(MdLineLength::parse(v.as_str()), Some(v));
    }
}
