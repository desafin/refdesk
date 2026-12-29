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
mod tests;
