//! Markdown documents as pages (`docs/ARCHITECTURE.md` §4.17, MD-1 ~ MD-9).
//!
//! [`to_html`] turns Markdown into one self-contained HTML document that MuPDF's HTML engine
//! lays out into fixed-size pages (the engine does that part, in `engine/backend.rs`). The
//! conversion is a pure function apart from reading the local images the text points to:
//! MuPDF opens the HTML from memory and has no folder to find them in, so they are put into
//! the HTML itself (raster images as `data:` URIs, SVG as inline `<svg>` elements).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};
use serde::{Deserialize, Serialize};

use crate::link;
use crate::platform::{self, PathStyle};

/// Largest image file that is put into a document, in bytes (§4.17).
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// CSS pixels to points.
const PX_TO_PT: f32 = 0.75;

/// Size an SVG without `width`/`height` or `viewBox` gets, in CSS pixels (the CSS default for
/// replaced elements).
const SVG_DEFAULT_PX: (f32, f32) = (300.0, 150.0);

/// The "Markdown line length" setting (MD-8): how wide the pages are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MdLineLength {
    /// 480 pt pages.
    Narrow,
    /// 595 pt pages (A4 width). The default.
    #[default]
    Normal,
    /// 760 pt pages.
    Wide,
}

impl MdLineLength {
    /// All values in menu order.
    pub const ALL: [MdLineLength; 3] = [
        MdLineLength::Narrow,
        MdLineLength::Normal,
        MdLineLength::Wide,
    ];

    /// The name used in `config.toml` and in keys (`narrow`, `normal`, `wide`).
    pub fn as_str(self) -> &'static str {
        match self {
            MdLineLength::Narrow => "narrow",
            MdLineLength::Normal => "normal",
            MdLineLength::Wide => "wide",
        }
    }

    /// The value named by [`MdLineLength::as_str`].
    pub fn parse(name: &str) -> Option<MdLineLength> {
        MdLineLength::ALL.into_iter().find(|v| v.as_str() == name)
    }
}

/// The page geometry a Markdown document is laid out for, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdGeometry {
    /// Page width.
    pub page_w: f32,
    /// Page height.
    pub page_h: f32,
    /// Base font size (CSS `em`).
    pub em: f32,
    /// Left and right page margin.
    pub margin_x: f32,
    /// Top and bottom page margin: none. Pages are shown without gaps (MD-3), so page margins
    /// would show as a blank band wherever a page ends, even in the middle of a code block.
    pub margin_y: f32,
    /// Space above the first line and below the last line of the document (CSS `body`
    /// padding), in place of page margins.
    pub doc_pad_y: f32,
}

impl MdGeometry {
    /// Page height over page width (ISO 216).
    pub const ASPECT: f32 = std::f32::consts::SQRT_2;
    /// Base font size.
    pub const EM: f32 = 11.0;
    /// Left and right margin.
    pub const MARGIN_X: f32 = 40.0;
    /// Top and bottom page margin.
    pub const MARGIN_Y: f32 = 0.0;
    /// Space above the start and below the end of the document.
    pub const DOC_PAD_Y: f32 = 24.0;

    /// The geometry of a line length setting.
    pub fn new(line: MdLineLength) -> MdGeometry {
        let page_w = match line {
            MdLineLength::Narrow => 480.0,
            MdLineLength::Normal => 595.0,
            MdLineLength::Wide => 760.0,
        };
        MdGeometry {
            page_w,
            page_h: (page_w * MdGeometry::ASPECT).round(),
            em: MdGeometry::EM,
            margin_x: MdGeometry::MARGIN_X,
            margin_y: MdGeometry::MARGIN_Y,
            doc_pad_y: MdGeometry::DOC_PAD_Y,
        }
    }

    /// Width of the text column.
    pub fn content_w(&self) -> f32 {
        (self.page_w - 2.0 * self.margin_x).max(1.0)
    }

    /// The tallest an image may be: the text area of one page less the document's own top and
    /// bottom space, so that it fits on the first page too.
    pub fn content_h(&self) -> f32 {
        (self.page_h - 2.0 * (self.margin_y + self.doc_pad_y)).max(1.0)
    }
}

impl Default for MdGeometry {
    fn default() -> MdGeometry {
        MdGeometry::new(MdLineLength::default())
    }
}

/// Whether a file name ends in `.md` or `.markdown` (any case).
pub fn is_markdown_name(name: &std::ffi::OsStr) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
}

/// The result of [`convert`].
#[derive(Clone, Debug, PartialEq)]
pub struct Converted {
    /// The HTML document.
    pub html: String,
    /// The `id` of every heading, in document order. Links `#id` and the outline point at them.
    pub anchors: Vec<String>,
}

/// Converts Markdown to a self-contained HTML document laid out for `geometry`. Local images
/// are read relative to `base_dir`, the folder of the Markdown file.
pub fn to_html(source: &str, base_dir: &Path, geometry: &MdGeometry) -> String {
    convert(source, base_dir, geometry).html
}

fn parser_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

/// [`to_html`] that also returns the heading ids.
pub fn convert(source: &str, base_dir: &Path, geometry: &MdGeometry) -> Converted {
    let events: Vec<Event> = Parser::new_ext(source, parser_options()).collect();
    let images = Images {
        base: base_dir,
        geometry,
    };
    let mut out: Vec<Event> = Vec::with_capacity(events.len());
    let mut slugs = Slugs::default();
    let mut anchors = Vec::new();
    // Consecutive raw HTML pieces of one HTML block, rewritten together (a tag may span lines).
    let mut html_block = String::new();
    let mut i = 0;
    while i < events.len() {
        let ev = &events[i];
        if !matches!(ev, Event::Html(_)) && !html_block.is_empty() {
            out.push(Event::Html(images.rewrite_html(&html_block).into()));
            html_block.clear();
        }
        match ev {
            Event::Html(h) => {
                html_block.push_str(h);
                i += 1;
            }
            Event::InlineHtml(h) => {
                out.push(Event::InlineHtml(images.rewrite_html(h).into()));
                i += 1;
            }
            Event::Start(Tag::MetadataBlock(_)) => {
                // Front matter is not shown.
                i = skip_to_end(&events, i);
            }
            Event::Start(Tag::Paragraph) => {
                // A paragraph that is just one image becomes the image block alone.
                if let Some(Event::Start(Tag::Image { dest_url, .. })) = events.get(i + 1) {
                    let img_end = skip_to_end(&events, i + 1);
                    if img_end > i + 1
                        && matches!(events.get(img_end + 1), Some(Event::End(TagEnd::Paragraph)))
                    {
                        let alt = plain_text(&events[i + 2..img_end]);
                        let html = match images.image(dest_url, &alt, None, None) {
                            ImageHtml::Block(b) => b,
                            ImageHtml::Missing(text) => {
                                format!("<p class=\"img-missing\">{}</p>", escape(&text))
                            }
                        };
                        out.push(Event::Html(html.into()));
                        i = img_end + 2;
                        continue;
                    }
                }
                out.push(ev.clone());
                i += 1;
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let end = skip_to_end(&events, i);
                let alt = plain_text(&events[i + 1..end.min(events.len())]);
                match images.image(dest_url, &alt, None, None) {
                    ImageHtml::Block(b) => out.push(Event::InlineHtml(b.into())),
                    ImageHtml::Missing(text) => out.push(Event::Text(text.into())),
                }
                i = end + 1;
            }
            Event::Start(Tag::Heading {
                level,
                id,
                classes,
                attrs,
            }) => {
                let id = match id {
                    Some(id) => slugs.claim(id),
                    None => {
                        let end = skip_to_end(&events, i);
                        slugs.slug(&plain_text(&events[i + 1..end.min(events.len())]))
                    }
                };
                anchors.push(id.clone());
                out.push(Event::Start(Tag::Heading {
                    level: *level,
                    id: Some(CowStr::from(id)),
                    classes: classes.clone(),
                    attrs: attrs.clone(),
                }));
                i += 1;
            }
            // MuPDF does not draw form controls.
            Event::TaskListMarker(done) => {
                out.push(Event::Text(if *done { "☑ " } else { "☐ " }.into()));
                i += 1;
            }
            other => {
                out.push(other.clone());
                i += 1;
            }
        }
    }
    if !html_block.is_empty() {
        out.push(Event::Html(images.rewrite_html(&html_block).into()));
    }
    let mut body = String::new();
    html::push_html(&mut body, out.into_iter());
    let body = strip_scripts(&body);
    Converted {
        html: format!(
            "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>{}</style></head><body>{body}</body></html>",
            css(geometry)
        ),
        anchors,
    }
}

/// The local image files `source` points to (Markdown images and HTML `<img>`), relative paths
/// taken from `base_dir`, each once, in document order. Only files that exist are listed;
/// internet images are not.
pub fn local_images(source: &str, base_dir: &Path) -> Vec<PathBuf> {
    let mut urls: Vec<String> = Vec::new();
    let mut html_block = String::new();
    for ev in Parser::new_ext(source, parser_options()) {
        if !matches!(ev, Event::Html(_)) && !html_block.is_empty() {
            urls.extend(img_tags(&html_block).into_iter().filter_map(|t| t.src));
            html_block.clear();
        }
        match ev {
            Event::Start(Tag::Image { dest_url, .. }) => urls.push(dest_url.into_string()),
            Event::Html(h) => html_block.push_str(&h),
            Event::InlineHtml(h) => {
                urls.extend(img_tags(&h).into_iter().filter_map(|t| t.src));
            }
            _ => {}
        }
    }
    urls.extend(img_tags(&html_block).into_iter().filter_map(|t| t.src));
    let mut out: Vec<PathBuf> = Vec::new();
    for url in urls {
        if let Some(path) = local_path(&url, base_dir)
            && path.is_file()
            && !out.contains(&path)
        {
            out.push(path);
        }
    }
    out
}

/// The index of the `End` event that closes the `Start` event at `start` (the last index when
/// the events end first).
fn skip_to_end(events: &[Event], start: usize) -> usize {
    let mut depth = 0usize;
    for (j, ev) in events.iter().enumerate().skip(start) {
        match ev {
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return j;
                }
            }
            _ => {}
        }
    }
    events.len().saturating_sub(1)
}

/// The visible text of some inline events (for heading ids and image alt text).
fn plain_text(events: &[Event]) -> String {
    let mut s = String::new();
    for ev in events {
        match ev {
            Event::Text(t) | Event::Code(t) => s.push_str(t),
            Event::SoftBreak | Event::HardBreak => s.push(' '),
            _ => {}
        }
    }
    s
}

/// GitHub-style heading ids, made unique within one document.
#[derive(Default)]
struct Slugs {
    seen: HashMap<String, usize>,
}

impl Slugs {
    /// The id for a heading with this text: lowercase, letters, digits, `-` and `_` kept
    /// (Hangul too), each space a `-`, everything else dropped; `-1`, `-2` ... when taken.
    fn slug(&mut self, text: &str) -> String {
        let mut base = String::new();
        for c in text.trim().chars().flat_map(char::to_lowercase) {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                base.push(c);
            } else if c == ' ' {
                base.push('-');
            }
        }
        let mut n = self.seen.get(&base).copied().unwrap_or(0);
        loop {
            let id = if n == 0 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            n += 1;
            if !self.seen.contains_key(&id) {
                self.seen.insert(base.clone(), n);
                self.seen.entry(id.clone()).or_insert(1);
                return id;
            }
        }
    }

    /// An id written in the text (`{#id}`): kept as it is, and later slugs avoid it.
    fn claim(&mut self, id: &str) -> String {
        *self.seen.entry(id.to_string()).or_insert(0) += 1;
        id.to_string()
    }
}

/// The style sheet of a converted document.
fn css(g: &MdGeometry) -> String {
    format!(
        r#"@page {{ margin: {my}pt {mx}pt; }}
body {{ font-family: {body_fonts}; line-height: 1.45; margin: 0; padding: {pad}pt 0; }}
h1 {{ font-size: 1.9em; border-bottom: 1px solid #d0d7de; padding-bottom: 0.2em; margin: 0.4em 0 0.6em 0; }}
h2 {{ font-size: 1.45em; border-bottom: 1px solid #d0d7de; padding-bottom: 0.15em; margin: 1.2em 0 0.5em 0; }}
h3 {{ font-size: 1.2em; margin: 1.1em 0 0.4em 0; }}
h4, h5, h6 {{ font-size: 1em; margin: 1em 0 0.4em 0; }}
p {{ margin: 0.5em 0; }}
code {{ font-family: {code_fonts}; font-size: 0.9em; background-color: #eff1f3; }}
pre {{ font-family: {code_fonts}; font-size: 0.85em; white-space: pre-wrap; background-color: #f6f8fa; border: 1px solid #d0d7de; padding: 8pt; margin: 0.7em 0; }}
pre code {{ background-color: transparent; font-size: 1em; }}
blockquote {{ margin: 0.7em 0; padding: 0 0 0 10pt; border-left: 3pt solid #d0d7de; color: #57606a; }}
table {{ border-collapse: collapse; margin: 0.7em 0; }}
th, td {{ border: 1px solid #d0d7de; padding: 3pt 7pt; }}
th {{ background-color: #f6f8fa; font-weight: bold; white-space: nowrap; }}
hr {{ border: 0; border-top: 2px solid #d0d7de; margin: 1.2em 0; }}
.footnote-definition {{ font-size: 0.9em; margin: 0.3em 0; }}
.footnote-definition p {{ display: inline; }}
.footnote-definition-label {{ padding-right: 4pt; }}
.img {{ margin: 0.7em 0; }}
.img-missing {{ color: #57606a; }}
a {{ color: #0969da; text-decoration: none; }}
del {{ text-decoration: line-through; }}
"#,
        my = fmt_pt(g.margin_y),
        pad = fmt_pt(g.doc_pad_y),
        mx = fmt_pt(g.margin_x),
        body_fonts = crate::platform::fonts::css_fonts(crate::platform::fonts::CssFonts::Body),
        code_fonts = crate::platform::fonts::css_fonts(crate::platform::fonts::CssFonts::Code),
    )
}

/// A length in points for CSS, with at most one decimal.
fn fmt_pt(v: f32) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

// ---------------------------------------------------------------------------------------------
// Images

/// A `width` or `height` attribute.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Len {
    /// CSS pixels.
    Px(f32),
    /// Percent of the text column width.
    Percent(f32),
}

impl Len {
    fn parse(v: &str) -> Option<Len> {
        let v = v.trim();
        if let Some(p) = v.strip_suffix('%') {
            return p
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|p| p.is_finite() && *p > 0.0)
                .map(Len::Percent);
        }
        let n = v.strip_suffix("px").unwrap_or(v).trim();
        n.parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.0)
            .map(Len::Px)
    }

    fn to_pt(self, content_w: f32) -> f32 {
        match self {
            Len::Px(px) => px * PX_TO_PT,
            Len::Percent(p) => content_w * p / 100.0,
        }
    }
}

/// The size an image is shown at, in points: its own size (`natural`, CSS pixels) unless the
/// attributes say otherwise (keeping its proportions when only one is given), then shrunk into
/// the text area of a page with its proportions kept.
fn image_size(
    natural: (f32, f32),
    width: Option<Len>,
    height: Option<Len>,
    g: &MdGeometry,
) -> (f32, f32) {
    let (nw, nh) = (natural.0.max(1.0), natural.1.max(1.0));
    let ratio = nh / nw;
    let cw = g.content_w();
    let (mut w, mut h) = match (width, height) {
        (Some(w), Some(h)) => (w.to_pt(cw), h.to_pt(cw)),
        (Some(w), None) => {
            let w = w.to_pt(cw);
            (w, w * ratio)
        }
        (None, Some(h)) => {
            let h = h.to_pt(cw);
            (h / ratio, h)
        }
        (None, None) => (nw * PX_TO_PT, nh * PX_TO_PT),
    };
    if w > cw {
        h *= cw / w;
        w = cw;
    }
    let ch = g.content_h();
    if h > ch {
        w *= ch / h;
        h = ch;
    }
    (w.max(1.0), h.max(1.0))
}

/// What an image becomes.
#[derive(Clone, Debug, PartialEq)]
enum ImageHtml {
    /// A block holding the image.
    Block(String),
    /// The text shown instead (not escaped): `[alt]`, or `[file name]` without alt text.
    Missing(String),
}

/// The local file an image address names, relative ones taken from `base`. `None` for internet
/// addresses, `data:` URIs, empty addresses, and files on another computer.
fn local_path(url: &str, base: &Path) -> Option<PathBuf> {
    local_path_in(url, base, PathStyle::CURRENT)
}

/// [`local_path`] under `style`'s path rules ([`link::file_path_of`]): on Windows `C:\a.png`,
/// `C:/a.png` and `file:///C:/a.png` are absolute paths, and a file on another computer
/// (`\\server\share\a.png`, `file://server/share/a.png`) is never read — opening it could send
/// the user's credentials there (PORT-7).
fn local_path_in(url: &str, base: &Path, style: PathStyle) -> Option<PathBuf> {
    let address = url.trim().split(['?', '#']).next().unwrap_or("");
    let bytes = link::file_path_of(address, style)?;
    if bytes.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if platform::is_remote_name(&text, style) {
        return None;
    }
    Some(link::join_link_path(base, PathBuf::from(text), style))
}

/// Reads and places the images of one document.
struct Images<'a> {
    base: &'a Path,
    geometry: &'a MdGeometry,
}

impl Images<'_> {
    /// The HTML for an image at `url` with the given alt text and size attributes.
    fn image(&self, url: &str, alt: &str, width: Option<Len>, height: Option<Len>) -> ImageHtml {
        let missing = || {
            let name = if alt.trim().is_empty() {
                url.rsplit('/').find(|s| !s.is_empty()).unwrap_or(url)
            } else {
                alt.trim()
            };
            ImageHtml::Missing(format!("[{name}]"))
        };
        let Some(path) = local_path(url, self.base) else {
            return missing();
        };
        match fs::metadata(&path) {
            Ok(m) if m.is_file() && m.len() <= MAX_IMAGE_BYTES => {}
            _ => return missing(),
        }
        let Ok(bytes) = fs::read(&path) else {
            return missing();
        };
        let is_svg = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let g = self.geometry;
        if is_svg {
            let Ok(text) = String::from_utf8(bytes) else {
                return missing();
            };
            let Some(svg) = Svg::parse(&text) else {
                return missing();
            };
            let natural = svg.size.unwrap_or(SVG_DEFAULT_PX);
            let (w, h) = image_size(natural, width, height, g);
            return ImageHtml::Block(image_block(h, &svg.sized(w, h, natural)));
        }
        let mime = match imagesize::image_type(&bytes) {
            Ok(imagesize::ImageType::Png) => "image/png",
            Ok(imagesize::ImageType::Jpeg) => "image/jpeg",
            Ok(imagesize::ImageType::Gif) => "image/gif",
            _ => return missing(),
        };
        let Ok(size) = imagesize::blob_size(&bytes) else {
            return missing();
        };
        let natural = (size.width as f32, size.height as f32);
        let (w, h) = image_size(natural, width, height, g);
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let img = format!(
            "<img src=\"data:{mime};base64,{data}\" alt=\"{}\" style=\"width:{}pt;height:{}pt\">",
            escape(alt),
            fmt_pt(w),
            fmt_pt(h),
        );
        ImageHtml::Block(image_block(h, &img))
    }

    /// Replaces the `<img>` tags in raw HTML with image blocks (or their alt text). Tags whose
    /// `src` is a `data:` URI are left alone.
    fn rewrite_html(&self, html: &str) -> String {
        let tags = img_tags(html);
        if tags.is_empty() {
            return html.to_string();
        }
        let mut out = String::with_capacity(html.len());
        let mut at = 0;
        for tag in tags {
            out.push_str(&html[at..tag.range.start]);
            at = tag.range.end;
            let src = tag.src.unwrap_or_default();
            if src
                .trim_start()
                .get(..5)
                .is_some_and(|h| h.eq_ignore_ascii_case("data:"))
            {
                out.push_str(&html[tag.range.clone()]);
                continue;
            }
            let alt = tag.alt.unwrap_or_default();
            let width = tag.width.as_deref().and_then(Len::parse);
            let height = tag.height.as_deref().and_then(Len::parse);
            match self.image(&src, &alt, width, height) {
                ImageHtml::Block(b) => out.push_str(&b),
                ImageHtml::Missing(text) => out.push_str(&escape(&text)),
            }
        }
        out.push_str(&html[at..]);
        out
    }
}

/// An image inside a block as tall as the image.
///
/// MuPDF 1.27 shrinks an image to the room left between it and the bottom of the *first* page
/// (`max_h = bounds[B] - bounds[T]` in `html-layout.c`), so an image near the end of page one
/// came out tiny or not at all. A block with a CSS `height` is laid out at least that tall and
/// gives the image that room: it is not shrunk, and when it does not fit on the page the whole
/// line moves to the next page.
fn image_block(h: f32, inner: &str) -> String {
    format!(
        "<div class=\"img\" style=\"height:{}pt\">{inner}</div>",
        fmt_pt(h)
    )
}

/// The root element of an SVG file.
struct Svg<'a> {
    /// The whole file from `<svg` to the end of the last `</svg>`.
    element: &'a str,
    /// Byte range of the root tag's attributes in `element`.
    attrs: std::ops::Range<usize>,
    /// Size from `width`/`height` (CSS pixels), else from `viewBox`.
    size: Option<(f32, f32)>,
    has_view_box: bool,
}

impl<'a> Svg<'a> {
    fn parse(text: &'a str) -> Option<Svg<'a>> {
        let start = find_tag(text, "svg", 0)?;
        let end = text
            .rfind("</svg>")
            .map(|e| e + "</svg>".len())
            .unwrap_or(text.len());
        let element = text.get(start..end)?;
        let close = tag_end(element, 0)?;
        let attrs_end = if element[..close].ends_with('/') {
            close - 1
        } else {
            close
        };
        let attrs = 4..attrs_end;
        let list = parse_attrs(element.get(attrs.clone())?);
        let get = |name: &str| {
            list.iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.as_str())
        };
        let num = |v: &str| -> Option<f32> {
            let v = v.trim();
            let (n, scale) = if let Some(n) = v.strip_suffix("pt") {
                (n, 1.0 / PX_TO_PT)
            } else {
                (v.strip_suffix("px").unwrap_or(v), 1.0)
            };
            n.trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.0)
                .map(|n| n * scale)
        };
        let view_box: Option<(f32, f32)> = get("viewBox").and_then(|vb| {
            let v: Vec<f32> = vb
                .split([' ', ','])
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            (v.len() == 4 && v[2] > 0.0 && v[3] > 0.0).then(|| (v[2], v[3]))
        });
        let size = match (get("width").and_then(num), get("height").and_then(num)) {
            (Some(w), Some(h)) => Some((w, h)),
            (Some(w), None) => view_box.map(|(vw, vh)| (w, w * vh / vw)),
            (None, Some(h)) => view_box.map(|(vw, vh)| (h * vw / vh, h)),
            (None, None) => view_box,
        };
        Some(Svg {
            element,
            attrs,
            size,
            has_view_box: view_box.is_some(),
        })
    }

    /// The element drawn `w`×`h` points: the root's `width` and `height` replaced, and a
    /// `viewBox` of the natural size added when it has none, so the drawing scales.
    fn sized(&self, w: f32, h: f32, natural: (f32, f32)) -> String {
        let attrs = &self.element[self.attrs.clone()];
        let mut kept = String::new();
        for (name, value) in parse_attrs(attrs) {
            if name.eq_ignore_ascii_case("width") || name.eq_ignore_ascii_case("height") {
                continue;
            }
            kept.push_str(&format!(" {name}=\"{}\"", escape(&value)));
        }
        if !self.has_view_box {
            kept.push_str(&format!(
                " viewBox=\"0 0 {} {}\"",
                fmt_pt(natural.0),
                fmt_pt(natural.1)
            ));
        }
        format!(
            "<svg width=\"{}pt\" height=\"{}pt\"{kept}{}",
            fmt_pt(w),
            fmt_pt(h),
            &self.element[self.attrs.end..]
        )
    }
}

/// One `<img>` tag in raw HTML.
#[derive(Clone, Debug, Default, PartialEq)]
struct ImgTag {
    /// Byte range of the whole tag.
    range: std::ops::Range<usize>,
    src: Option<String>,
    alt: Option<String>,
    width: Option<String>,
    height: Option<String>,
}

/// The `<img>` tags of some raw HTML, in order.
fn img_tags(html: &str) -> Vec<ImgTag> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(start) = find_tag(html, "img", from) {
        let Some(end) = tag_end(html, start) else {
            break;
        };
        let inner = &html[start + 4..end];
        let inner = inner.strip_suffix('/').unwrap_or(inner);
        let mut tag = ImgTag {
            range: start..end + 1,
            ..ImgTag::default()
        };
        for (name, value) in parse_attrs(inner) {
            let slot = match name.to_ascii_lowercase().as_str() {
                "src" => &mut tag.src,
                "alt" => &mut tag.alt,
                "width" => &mut tag.width,
                "height" => &mut tag.height,
                _ => continue,
            };
            slot.get_or_insert(value);
        }
        out.push(tag);
        from = end + 1;
    }
    out
}

/// Byte index of the next `<name` tag opening (case-insensitive, followed by a space, `/` or
/// `>`) at or after `from`.
fn find_tag(html: &str, name: &str, from: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let n = name.len();
    let mut i = from;
    while let Some(off) = html.get(i..)?.find('<') {
        let at = i + off;
        let word = bytes.get(at + 1..at + 1 + n);
        let after = bytes.get(at + 1 + n).copied();
        if word.is_some_and(|w| w.eq_ignore_ascii_case(name.as_bytes()))
            && after.is_some_and(|c| c.is_ascii_whitespace() || c == b'/' || c == b'>')
        {
            return Some(at);
        }
        i = at + 1;
    }
    None
}

/// Byte index of the `>` that ends the tag starting at `start`, skipping quoted values.
fn tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (j, &c) in html.as_bytes().iter().enumerate().skip(start + 1) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == b'"' || c == b'\'' => quote = Some(c),
            None if c == b'>' => return Some(j),
            None => {}
        }
    }
    None
}

/// The attributes of a tag (the text between the tag name and `>`), values unescaped.
fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = s.char_indices().peekable();
    loop {
        while chars
            .next_if(|(_, c)| c.is_whitespace() || *c == '/')
            .is_some()
        {}
        let Some(&(start, _)) = chars.peek() else {
            break;
        };
        let mut end = start;
        while let Some((j, c)) = chars.next_if(|(_, c)| !c.is_whitespace() && *c != '=') {
            end = j + c.len_utf8();
        }
        let name = s[start..end].to_string();
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        if chars.next_if(|(_, c)| *c == '=').is_none() {
            if !name.is_empty() {
                out.push((name, String::new()));
            }
            continue;
        }
        while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
        let value = match chars.peek().copied() {
            Some((j, q @ ('"' | '\''))) => {
                chars.next();
                let mut end = s.len();
                for (k, c) in chars.by_ref() {
                    if c == q {
                        end = k;
                        break;
                    }
                }
                &s[j + 1..end]
            }
            Some((j, _)) => {
                let mut end = s.len();
                while let Some((k, c)) = chars.next_if(|(_, c)| !c.is_whitespace()) {
                    end = k + c.len_utf8();
                }
                &s[j..end.max(j)]
            }
            None => "",
        };
        if !name.is_empty() {
            out.push((name, unescape(value)));
        }
    }
    out
}

/// Escapes text for HTML content and attribute values.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Undoes the common character references in an attribute value.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Removes `<script>` elements. Only raw HTML can produce the tag here: text is escaped.
fn strip_scripts(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(start) = find_tag(html, "script", at) {
        out.push_str(&html[at..start]);
        let lower_rest = html[start..].to_ascii_lowercase();
        at = match lower_rest.find("</script") {
            Some(close) => {
                let close = start + close;
                tag_end(html, close).map_or(html.len(), |e| e + 1)
            }
            None => html.len(),
        };
    }
    out.push_str(&html[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g() -> MdGeometry {
        MdGeometry::default()
    }

    /// A 1x1 PNG.
    const PNG_1X1: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8,
        0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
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
            b.contains(
                "<div class=\"img\" style=\"height:150pt\"><img src=\"data:image/png;base64,"
            ),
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
        let md = "![logo](//server/share/logo.png)\n\n<img src=\"file://server/share/b.png\" alt=\"b\">\n";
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
}
