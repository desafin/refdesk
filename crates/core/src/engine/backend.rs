//! Every call into MuPDF (rule R-2: the only file under `crates/*/src` that imports `mupdf`).
//!
//! A [`Backend`] wraps one open MuPDF document. MuPDF objects are bound to the thread that made
//! them, so a backend is created and used on its document's worker thread only, and everything
//! it returns is plain data in page space (§3): MuPDF coordinates minus the page's bounds origin.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Once;

use mupdf::pdf::PdfDocument;
use mupdf::{
    CjkFontOrdering, Colorspace, DestinationKind, Document, Font, FontHints, FontLoader, Matrix,
    MetadataName, Page, TextPageFlags, text_page::TextBlockType,
};

use super::uri;
use super::{DocKind, DocumentInfo, EngineError, RenderedImage};
use crate::geom::{Point, Quad, Rect, Size};
use crate::link::{self, Link, LinkTarget, RawLink};
use crate::markdown::{self, MdGeometry, MdLineLength};
use crate::model::Location;
use crate::nav::dest::{self, DestKind, Destination};
use crate::outline::{Outline, OutlineNode};
use crate::platform::{self, DocumentSource};
use crate::recolor::{self, PageColors};
use crate::text::{PageText, TextBlock, TextChar, TextLine};

/// Upper bound on the pixels of one rendering, so a wild scale fails instead of exhausting memory.
const MAX_PIXELS: u64 = 120_000_000;

/// Used for a page whose bounds cannot be read (US Letter).
const FALLBACK_SIZE: Size = Size { w: 612.0, h: 792.0 };

/// Largest Markdown file that is opened, in bytes. Far above any real document; it keeps a
/// mistaken multi-gigabyte `.md` from exhausting memory.
const MAX_MARKDOWN_BYTES: u64 = 64 * 1024 * 1024;

// UCDN script numbers (`mupdf_sys::UCDN_SCRIPT_*`).
const SCRIPT_HANGUL: u32 = 24;
const SCRIPT_HIRAGANA: u32 = 32;
const SCRIPT_KATAKANA: u32 = 33;
const SCRIPT_HAN: u32 = 35;

/// Answers MuPDF's font requests from the system's fonts (`platform::fonts`, §4.18):
///
/// * "no loaded font has this glyph" (Korean in a font without it, ☑, arrows ...): mupdf 0.8's
///   system font loader does not implement this hook, so missing glyphs came out as boxes
///   (§4.17);
/// * on Windows also fonts by name (CSS families, PDF fonts without their file) and CJK fonts,
///   where the `mupdf` crate's own loader is not built (it searched every font file for each
///   name it did not find). On Linux those return `None` and that loader answers.
struct SystemFonts;

impl SystemFonts {
    fn to_mupdf(found: platform::fonts::SystemFont) -> Option<Font> {
        Font::from_bytes_with_index(&found.name, i32::try_from(found.index).ok()?, &found.data).ok()
    }
}

impl FontLoader for SystemFonts {
    fn load_font(&self, name: &str, hints: FontHints) -> Option<Font> {
        let found = platform::fonts::named_font(name, hints.bold, hints.italic)?;
        let font = Self::to_mupdf(found)?;
        // As the `mupdf` crate's loader: a font whose metrics must match is refused in the
        // wrong style rather than drawn with made-up bold or slant.
        if hints.needs_exact_metrics
            && ((hints.bold && !font.is_bold()) || (hints.italic && !font.is_italic()))
        {
            return None;
        }
        Some(font)
    }

    fn load_cjk_font(&self, name: &str, ordering: CjkFontOrdering, serif: bool) -> Option<Font> {
        use platform::fonts::CjkCollection;
        let collection = match ordering {
            CjkFontOrdering::AdobeCns => CjkCollection::Cns,
            CjkFontOrdering::AdobeGb => CjkCollection::Gb,
            CjkFontOrdering::AdobeJapan => CjkCollection::Japan,
            CjkFontOrdering::AdobeKorea => CjkCollection::Korea,
        };
        Self::to_mupdf(platform::fonts::cjk_font(name, collection, serif)?)
    }

    fn load_fallback_font(&self, script: u32, _language: u32, hints: FontHints) -> Option<Font> {
        use platform::fonts::FallbackScript;
        let script = match script {
            SCRIPT_HANGUL | SCRIPT_HAN => FallbackScript::Korean,
            SCRIPT_HIRAGANA | SCRIPT_KATAKANA => FallbackScript::Japanese,
            _ => FallbackScript::Symbols,
        };
        Self::to_mupdf(platform::fonts::fallback_font(script, hints.bold)?)
    }
}

/// Registers [`SystemFonts`] with MuPDF, once per process, before the first document opens.
fn install_font_loader() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| mupdf::set_font_loader(SystemFonts));
}

/// Runs `f`, turning a panic inside the `mupdf` crate into an error (rule R-9). The crate has a
/// few `unwrap`s on paths a damaged document can reach (for example while iterating links).
pub(super) fn guarded<T>(f: impl FnOnce() -> Result<T, EngineError>) -> Result<T, EngineError> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(EngineError::Failed(
            "internal error in the PDF library".to_string(),
        ))
    })
}

fn failed(context: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Failed(format!("{context}: {e}"))
}

/// Geometry of one page in MuPDF's coordinates.
#[derive(Clone, Copy, Debug)]
struct PageGeom {
    /// Top-left corner of the page bounds. Subtracted from everything MuPDF returns.
    origin: (f32, f32),
    size: Size,
}

/// One open document.
pub(super) struct Backend {
    doc: Document,
    path: PathBuf,
    kind: DocKind,
    /// For Markdown: the line length it was laid out with and its heading ids.
    markdown: Option<(MdLineLength, Vec<String>)>,
    /// Filled by [`Backend::load_info`].
    pages: Vec<PageGeom>,
    /// For Markdown: the text line boxes (page space) of each page asked for so far, to put
    /// heading destinations at the top of the heading's line.
    line_boxes: RefCell<HashMap<u32, Rc<[Rect]>>>,
    /// The image rectangles (page space) of each page asked for so far, for dark page colours.
    /// A reload makes a new backend, so they never outlive the document they came from.
    image_rects: RefCell<HashMap<u32, Rc<[Rect]>>>,
}

impl Backend {
    /// Opens a file. Fails with a message for the user.
    pub(super) fn open(path: &Path) -> Result<Backend, String> {
        if !path.is_file() {
            return Err(format!("file not found: {}", path.display()));
        }
        install_font_loader();
        let kind = DocKind::of_path(path);
        let (doc, markdown) = match kind {
            DocKind::Pdf => (open_pdf(path)?, None),
            DocKind::Markdown => {
                let line = super::markdown_line_length();
                let (doc, anchors) = open_markdown(path, &MdGeometry::new(line))?;
                (doc, Some((line, anchors)))
            }
        };
        Ok(Backend {
            doc,
            path: path.to_path_buf(),
            kind,
            markdown,
            line_boxes: RefCell::new(HashMap::new()),
            pages: Vec::new(),
            image_rects: RefCell::new(HashMap::new()),
        })
    }

    /// Whether the document is encrypted and no password has been accepted yet.
    pub(super) fn needs_password(&self) -> bool {
        guarded(|| {
            self.doc
                .needs_password()
                .map_err(|e| failed("password check", e))
        })
        .unwrap_or(false)
    }

    /// Tries a password. `true` when it was accepted.
    pub(super) fn authenticate(&mut self, password: &str) -> bool {
        let doc = &mut self.doc;
        guarded(|| {
            doc.authenticate(password)
                .map_err(|e| failed("authenticate", e))
        })
        .unwrap_or(false)
    }

    /// Reads page sizes, labels, title and outline. Fails when the document has no usable pages.
    pub(super) fn load_info(&mut self, generation: u32) -> Result<DocumentInfo, String> {
        let count = guarded(|| self.doc.page_count().map_err(|e| failed("page count", e)))
            .map_err(|e| e.to_string())?;
        if count <= 0 {
            return Err("the document has no pages".to_string());
        }
        let mut pages = Vec::with_capacity(count as usize);
        let mut broken = 0usize;
        for i in 0..count {
            match guarded(|| self.page_geom(i)) {
                Ok(g) => pages.push(g),
                Err(e) => {
                    // A damaged page must not make the whole document unreadable: give it the
                    // size of its predecessor and let rendering it fail later.
                    log::warn!("{}: page {}: {e}", self.path.display(), i + 1);
                    broken += 1;
                    let size = pages.last().map_or(FALLBACK_SIZE, |g: &PageGeom| g.size);
                    pages.push(PageGeom {
                        origin: (0.0, 0.0),
                        size,
                    });
                }
            }
        }
        if broken == pages.len() {
            return Err("none of the pages can be read".to_string());
        }
        self.pages = pages;

        let title = guarded(|| {
            self.doc
                .metadata(MetadataName::Title)
                .map_err(|e| failed("title", e))
        })
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

        let outline = match guarded(|| self.outline()) {
            Ok(o) => o,
            Err(e) => {
                log::warn!("{}: outline: {e}", self.path.display());
                Outline::new()
            }
        };

        Ok(DocumentInfo {
            path: self.path.clone(),
            generation,
            page_sizes: self.pages.iter().map(|g| g.size).collect(),
            page_labels: self.page_labels(),
            title,
            outline,
            kind: self.kind,
            line_length: self.markdown.as_ref().map(|(line, _)| *line),
            anchors: self.anchors(),
        })
    }

    /// Where the heading ids of a Markdown document are, as MuPDF resolves `#id`.
    fn anchors(&self) -> BTreeMap<String, Location> {
        let Some((_, ids)) = &self.markdown else {
            return BTreeMap::new();
        };
        let mut out = BTreeMap::new();
        for id in ids {
            let found = guarded(|| {
                self.doc
                    .resolve_link(&format!("#{id}"))
                    .map_err(|e| failed("resolve link", e))
            });
            if let Ok(Some(d)) = found {
                let dest = self.destination(d.loc.page_number, d.kind);
                out.insert(id.clone(), dest::resolve(&dest, self.page_size(dest.page)));
            }
        }
        out
    }

    fn page_geom(&self, index: i32) -> Result<PageGeom, EngineError> {
        let page = self
            .doc
            .load_page(index)
            .map_err(|e| failed("cannot load page", e))?;
        let b = page.bounds().map_err(|e| failed("page bounds", e))?;
        let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err(EngineError::Failed(format!(
                "page has an empty size {w}x{h}"
            )));
        }
        Ok(PageGeom {
            origin: (b.x0, b.y0),
            size: Size::new(w, h),
        })
    }

    /// Labels of all pages when the PDF defines `/PageLabels`; otherwise empty.
    fn page_labels(&self) -> Vec<String> {
        let labels = guarded(|| {
            if !self.doc.is_pdf() {
                return Ok(Vec::new());
            }
            let pdf = PdfDocument::try_from(self.doc.clone()).map_err(|e| failed("pdf", e))?;
            let has_labels = pdf
                .catalog()
                .and_then(|c| c.get_dict("PageLabels"))
                .map_err(|e| failed("catalog", e))?
                .is_some();
            if !has_labels {
                return Ok(Vec::new());
            }
            (0..self.pages.len())
                .map(|i| pdf.page_label(i).map_err(|e| failed("page label", e)))
                .collect()
        });
        labels.unwrap_or_else(|e| {
            log::warn!("{}: page labels: {e}", self.path.display());
            Vec::new()
        })
    }

    fn outline(&self) -> Result<Outline, EngineError> {
        let roots = self.doc.outlines().map_err(|e| failed("outline", e))?;
        Ok(Outline::from_tree(self.outline_nodes(&roots)))
    }

    fn outline_nodes(&self, items: &[mupdf::Outline]) -> Vec<OutlineNode> {
        items
            .iter()
            .map(|o| {
                let target = o.dest.map(|d| {
                    let dest = self.destination(d.loc.page_number, d.kind);
                    dest::resolve(&dest, self.page_size(dest.page))
                });
                // An entry that resolved inside the document needs no URI; an unresolved
                // fragment ("#...") is not an address either.
                let uri = match (&target, &o.uri) {
                    (None, Some(u)) if !u.starts_with('#') && !u.is_empty() => Some(u.clone()),
                    _ => None,
                };
                OutlineNode {
                    title: o.title.clone(),
                    target,
                    uri,
                    children: self.outline_nodes(&o.down),
                }
            })
            .collect()
    }

    fn page_size(&self, page: u32) -> Size {
        self.pages
            .get(page as usize)
            .map_or(FALLBACK_SIZE, |g| g.size)
    }

    fn origin(&self, page: u32) -> (f32, f32) {
        self.pages
            .get(page as usize)
            .map_or((0.0, 0.0), |g| g.origin)
    }

    /// A destination on `page`, moved from MuPDF's coordinates into page space.
    ///
    /// MuPDF 0.8.0 already reports destination coordinates with a top-left origin (observed in
    /// WP-11, `docs/ARCHITECTURE.md` §3), so only the bounds origin is subtracted; nothing is
    /// flipped.
    fn destination(&self, page: u32, kind: DestinationKind) -> Destination {
        let (ox, oy) = self.origin(page);
        let x = |v: Option<f32>| v.map(|v| v - ox);
        // MuPDF puts the destination of a heading in an HTML document a little below the top of
        // its line; a jump there would cut the heading off at the top of the view.
        let y = |v: Option<f32>| v.map(|v| self.markdown_line_top(page, v - oy));
        let kind = match kind {
            DestinationKind::Fit | DestinationKind::FitB => DestKind::Fit,
            DestinationKind::FitH { top } | DestinationKind::FitBH { top } => {
                DestKind::FitH { top: y(top) }
            }
            DestinationKind::FitV { left } | DestinationKind::FitBV { left } => {
                DestKind::FitV { left: x(left) }
            }
            DestinationKind::XYZ { left, top, .. } => DestKind::Xyz {
                left: x(left),
                top: y(top),
            },
            DestinationKind::FitR {
                left,
                bottom,
                right,
                top,
            } => DestKind::FitR(Rect::from_points(
                Point::new(left - ox, bottom - oy),
                Point::new(right - ox, top - oy),
            )),
        };
        Destination { page, kind }
    }

    /// For a Markdown document: a little above the top of the text line at `y` (page space) on
    /// `page`, when there is one. `y` as it is otherwise.
    fn markdown_line_top(&self, page: u32, y: f32) -> f32 {
        /// Room left above the line.
        const ABOVE: f32 = 4.0;
        if self.markdown.is_none() {
            return y;
        }
        let boxes = match self.line_boxes.borrow().get(&page) {
            Some(b) => Some(Rc::clone(b)),
            None => None,
        };
        let boxes = match boxes {
            Some(b) => b,
            None => {
                let b: Rc<[Rect]> = match guarded(|| self.page_text(page)) {
                    Ok(t) => t.lines.iter().map(|l| l.bounds).collect(),
                    Err(_) => Rc::from(Vec::new()),
                };
                self.line_boxes.borrow_mut().insert(page, Rc::clone(&b));
                b
            }
        };
        boxes
            .iter()
            .filter(|r| r.y0 - 0.5 <= y && y <= r.y1 + 0.5)
            .map(|r| r.y0)
            .reduce(f32::min)
            .map_or(y, |top| (top - ABOVE).max(0.0))
    }

    fn load_page(&self, page: u32) -> Result<Page, EngineError> {
        let count = self.pages.len() as u32;
        if page >= count {
            return Err(EngineError::PageOutOfRange { page, count });
        }
        self.doc
            .load_page(page as i32)
            .map_err(|e| failed(&format!("cannot load page {}", page + 1), e))
    }

    /// Renders a whole page at `scale_milli / 1000` device pixels per point in `colors`: opaque
    /// RGB (on white for [`PageColors::Original`]).
    pub(super) fn render(
        &self,
        page: u32,
        scale_milli: u32,
        colors: PageColors,
    ) -> Result<(u32, u32, Vec<u8>), EngineError> {
        let (w, h, mut rgb) = self.render_original(page, scale_milli)?;
        self.recolor(page, scale_milli, colors, (0, 0), w, h, &mut rgb);
        Ok((w, h, rgb))
    }

    /// Turns a rendering of (part of) `page` into `colors`. `origin` is the buffer's top-left
    /// pixel within the whole page rendered at `scale_milli`.
    #[allow(clippy::too_many_arguments)]
    fn recolor(
        &self,
        page: u32,
        scale_milli: u32,
        colors: PageColors,
        origin: (u32, u32),
        w: u32,
        h: u32,
        rgb: &mut [u8],
    ) {
        if colors == PageColors::Original {
            return;
        }
        let images = match self.image_rects(page) {
            Ok(r) => r,
            Err(e) => {
                // Without the image positions the whole page is recoloured: still readable.
                log::warn!("{}: images of page {}: {e}", self.path.display(), page + 1);
                Rc::from(Vec::new())
            }
        };
        let scale = scale_milli as f32 / 1000.0;
        let keep = recolor::image_keep_rects(&images, self.page_size(page), scale, origin, w, h);
        recolor::recolor_dark(rgb, w, h, 3, &keep);
    }

    /// The rectangles (page space) of the image blocks of a page, from MuPDF's structured text
    /// extracted with images preserved. Remembered per page.
    fn image_rects(&self, page: u32) -> Result<Rc<[Rect]>, EngineError> {
        if let Some(r) = self.image_rects.borrow().get(&page) {
            return Ok(Rc::clone(r));
        }
        let p = self.load_page(page)?;
        let tp = p
            .to_text_page(TextPageFlags::PRESERVE_IMAGES)
            .map_err(|e| failed(&format!("cannot read the images of page {}", page + 1), e))?;
        let (ox, oy) = self.origin(page);
        let rects: Rc<[Rect]> = tp
            .blocks()
            .filter(|b| b.r#type() == TextBlockType::Image)
            .map(|b| {
                let r = b.bounds();
                Rect::new(r.x0 - ox, r.y0 - oy, r.x1 - ox, r.y1 - oy)
            })
            .filter(|r| [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()))
            .collect();
        self.image_rects
            .borrow_mut()
            .insert(page, Rc::clone(&rects));
        Ok(rects)
    }

    /// Renders a whole page in its own colours.
    fn render_original(
        &self,
        page: u32,
        scale_milli: u32,
    ) -> Result<(u32, u32, Vec<u8>), EngineError> {
        if scale_milli == 0 {
            return Err(EngineError::Failed("render scale is zero".to_string()));
        }
        let scale = scale_milli as f32 / 1000.0;
        let size = self.page_size(page);
        let pixels = (size.w * scale).ceil() as u64 * (size.h * scale).ceil() as u64;
        if pixels > MAX_PIXELS {
            return Err(EngineError::Failed(format!(
                "page {} at scale {scale} is too large to render",
                page + 1
            )));
        }
        let p = self.load_page(page)?;
        let pm = p
            .to_pixmap(
                &Matrix::new_scale(scale, scale),
                &Colorspace::device_rgb(),
                false,
                true,
            )
            .map_err(|e| failed(&format!("cannot render page {}", page + 1), e))?;
        let (w, h) = (pm.width(), pm.height());
        let n = pm.n() as usize;
        let stride = usize::try_from(pm.stride()).map_err(|e| failed("pixmap stride", e))?;
        let samples = pm.samples();
        if n < 3 || stride < w as usize * n || samples.len() < stride * h as usize {
            return Err(EngineError::Failed(format!(
                "unexpected pixmap layout (n={n}, stride={stride}, {w}x{h})"
            )));
        }
        let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
        for row in samples.chunks(stride).take(h as usize) {
            let row = &row[..w as usize * n];
            if n == 3 {
                rgb.extend_from_slice(row);
            } else {
                for px in row.chunks_exact(n) {
                    rgb.extend_from_slice(&px[..3]);
                }
            }
        }
        Ok((w, h, rgb))
    }

    /// Renders `region` (page space) of a page. The region is clipped to the page; an empty
    /// result is an error.
    pub(super) fn render_region(
        &self,
        page: u32,
        region: Rect,
        scale_milli: u32,
        colors: PageColors,
    ) -> Result<RenderedImage, EngineError> {
        let count = self.pages.len() as u32;
        if page >= count {
            return Err(EngineError::PageOutOfRange { page, count });
        }
        let size = self.page_size(page);
        let clip = clip_region(region, size).ok_or_else(|| {
            EngineError::Failed("the region does not overlap the page".to_string())
        })?;
        let (w, h, rgb) = self.render_original(page, scale_milli)?;
        let scale = scale_milli as f32 / 1000.0;
        let (mut image, origin) = crop(&rgb, w, h, clip, scale).ok_or_else(|| {
            EngineError::Failed("the region is smaller than one pixel".to_string())
        })?;
        drop(rgb);
        let (cw, ch) = (image.width, image.height);
        self.recolor(page, scale_milli, colors, origin, cw, ch, &mut image.rgb);
        Ok(image)
    }

    /// Extracts the text of a page in MuPDF's reading order. Image blocks are skipped.
    pub(super) fn page_text(&self, page: u32) -> Result<PageText, EngineError> {
        let p = self.load_page(page)?;
        let tp = p
            .to_text_page(TextPageFlags::empty())
            .map_err(|e| failed(&format!("cannot read the text of page {}", page + 1), e))?;
        let (ox, oy) = self.origin(page);
        let pt = |p: mupdf::Point| Point::new(p.x - ox, p.y - oy);
        let rect = |r: mupdf::Rect| Rect::new(r.x0 - ox, r.y0 - oy, r.x1 - ox, r.y1 - oy);
        let mut out = PageText::default();
        for block in tp.blocks() {
            if block.r#type() != TextBlockType::Text {
                continue;
            }
            let first_line = out.lines.len() as u32;
            for line in block.lines() {
                let first_char = out.chars.len() as u32;
                for c in line.chars() {
                    let q = c.quad();
                    out.chars.push(TextChar {
                        ch: c.char().unwrap_or(char::REPLACEMENT_CHARACTER),
                        quad: Quad {
                            ul: pt(q.ul),
                            ur: pt(q.ur),
                            ll: pt(q.ll),
                            lr: pt(q.lr),
                        },
                        size: c.size(),
                    });
                }
                out.lines.push(TextLine {
                    chars: first_char..out.chars.len() as u32,
                    bounds: rect(line.bounds()),
                });
            }
            out.blocks.push(TextBlock {
                lines: first_line..out.lines.len() as u32,
                bounds: rect(block.bounds()),
            });
        }
        Ok(out)
    }

    /// Reads the link annotations of a page and merges the ones broken over several lines.
    pub(super) fn page_links(&self, page: u32) -> Result<Vec<Link>, EngineError> {
        let p = self.load_page(page)?;
        let (ox, oy) = self.origin(page);
        let base_dir = self.path.parent();
        let mut raw = Vec::new();
        for l in p
            .links()
            .map_err(|e| failed(&format!("cannot read the links of page {}", page + 1), e))?
        {
            let b = l.bounds;
            let rect = Rect::from_points(
                Point::new(b.x0 - ox, b.y0 - oy),
                Point::new(b.x1 - ox, b.y1 - oy),
            );
            let target = match l.dest {
                Some(d) => Some(LinkTarget::Internal(
                    self.destination(d.loc.page_number, d.kind),
                )),
                None => uri::classify(&l.uri, base_dir),
            };
            if let Some(target) = target {
                raw.push(RawLink { rect, target });
            }
        }
        Ok(link::merge(raw))
    }
}

/// Opens a PDF the way [`platform::read_document`] says: by path (Linux), or from its bytes so
/// that the file is not held open (Windows, PORT-6).
fn open_pdf(path: &Path) -> Result<Document, String> {
    let source = platform::read_document(path).map_err(|e| format!("cannot open: {e}"))?;
    guarded(|| {
        match &source {
            DocumentSource::Path(file) => Document::open(file.as_str()),
            DocumentSource::Bytes(bytes) => Document::from_bytes(bytes, "application/pdf"),
        }
        .map_err(|e| failed("cannot open", e))
    })
    .map_err(|e| e.to_string())
}

/// Reads a Markdown file, converts it (§4.17) and lays it out into pages of `geometry`.
/// Returns the document and its heading ids.
fn open_markdown(path: &Path, geometry: &MdGeometry) -> Result<(Document, Vec<String>), String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("cannot open: {e}"))?
        .len();
    if size > MAX_MARKDOWN_BYTES {
        return Err(format!(
            "the file is too large to show as Markdown ({} MB)",
            size / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot open: {e}"))?;
    let source = String::from_utf8_lossy(&bytes);
    let base = path.parent().unwrap_or(Path::new("."));
    let converted = markdown::convert(&source, base, geometry);
    let doc = guarded(|| {
        let mut doc = Document::from_bytes(converted.html.as_bytes(), "text/html")
            .map_err(|e| failed("cannot open", e))?;
        doc.layout(geometry.page_w, geometry.page_h, geometry.em)
            .map_err(|e| failed("cannot lay out", e))?;
        Ok(doc)
    })
    .map_err(|e| e.to_string())?;
    Ok((doc, converted.anchors))
}

/// Clips `region` to a page of `size`. `None` when nothing is left.
fn clip_region(region: Rect, size: Size) -> Option<Rect> {
    let vals = [region.x0, region.y0, region.x1, region.y1];
    if vals.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let r = Rect::from_points(
        Point::new(region.x0, region.y0),
        Point::new(region.x1, region.y1),
    );
    let c = Rect::new(
        r.x0.max(0.0),
        r.y0.max(0.0),
        r.x1.min(size.w),
        r.y1.min(size.h),
    );
    (c.x1 > c.x0 && c.y1 > c.y0).then_some(c)
}

/// Cuts the pixels covering `clip` (page space) out of a `w`×`h` RGB image rendered at `scale`.
/// Also returns the position of the cut's top-left pixel in the image.
fn crop(rgb: &[u8], w: u32, h: u32, clip: Rect, scale: f32) -> Option<(RenderedImage, (u32, u32))> {
    // A small tolerance keeps float noise (96.00001) from adding a pixel row or column.
    let lo = |v: f32, max: u32| ((v * scale + 1e-3).floor().max(0.0) as u32).min(max);
    let hi = |v: f32, max: u32| ((v * scale - 1e-3).ceil().max(0.0) as u32).min(max);
    let (x0, y0) = (lo(clip.x0, w), lo(clip.y0, h));
    let (x1, y1) = (hi(clip.x1, w), hi(clip.y1, h));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut out = Vec::with_capacity(cw as usize * ch as usize * 3);
    let row_len = w as usize * 3;
    for y in y0..y1 {
        let start = y as usize * row_len + x0 as usize * 3;
        out.extend_from_slice(rgb.get(start..start + cw as usize * 3)?);
    }
    Some((
        RenderedImage {
            width: cw,
            height: ch,
            rgb: out,
        },
        (x0, y0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PDF font without its file (`ArialMT`, `TimesNewRoman,Bold`) is drawn with the system's
    /// font of that name; Linux answers through the `mupdf` crate's own loader instead.
    #[cfg(windows)]
    #[test]
    fn fonts_named_by_documents_come_from_windows() {
        let loader = SystemFonts;
        let font = loader
            .load_font("ArialMT", FontHints::default())
            .expect("Arial");
        assert_eq!(font.name(), "Arial");
        let bold = FontHints {
            bold: true,
            ..FontHints::default()
        };
        let font = loader.load_font("TimesNewRoman,Bold", bold).expect("Times");
        assert!(
            font.name().starts_with("Times New Roman"),
            "{}",
            font.name()
        );
        assert!(font.is_bold());
        assert!(
            loader
                .load_font("Noto Sans CJK KR", FontHints::default())
                .is_none()
        );
        let korean = loader
            .load_cjk_font("", CjkFontOrdering::AdobeKorea, false)
            .expect("a Korean font");
        assert!(!korean.name().is_empty());
        let fallback = loader
            .load_fallback_font(SCRIPT_HANGUL, 0, FontHints::default())
            .expect("Malgun Gothic");
        // DirectWrite names it in the system's language first ("맑은 고딕" on Korean Windows).
        assert!(!fallback.name().is_empty());
    }

    const PAGE: Size = Size { w: 100.0, h: 200.0 };

    #[test]
    fn region_is_clipped_to_the_page() {
        assert_eq!(
            clip_region(Rect::new(-10.0, 150.0, 50.0, 300.0), PAGE),
            Some(Rect::new(0.0, 150.0, 50.0, 200.0))
        );
        // Corners in any order.
        assert_eq!(
            clip_region(Rect::new(50.0, 60.0, 10.0, 20.0), PAGE),
            Some(Rect::new(10.0, 20.0, 50.0, 60.0))
        );
        assert_eq!(clip_region(Rect::new(120.0, 0.0, 150.0, 10.0), PAGE), None);
        assert_eq!(clip_region(Rect::new(10.0, 10.0, 10.0, 50.0), PAGE), None);
        assert_eq!(
            clip_region(Rect::new(f32::NAN, 0.0, 10.0, 10.0), PAGE),
            None
        );
    }

    #[test]
    fn crop_takes_the_covered_pixels() {
        // 4x2 image whose pixel value is its index.
        let rgb: Vec<u8> = (0..8u8).flat_map(|i| [i, i, i]).collect();
        let (img, origin) =
            crop(&rgb, 4, 2, Rect::new(1.0, 1.0, 3.0, 2.0), 1.0).expect("non-empty");
        assert_eq!(origin, (1, 1));
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.rgb, vec![5, 5, 5, 6, 6, 6]);
        // A fraction of a pixel still covers the whole pixel.
        let (img, _) = crop(&rgb, 4, 2, Rect::new(0.5, 0.0, 0.75, 0.25), 1.0).expect("non-empty");
        assert_eq!((img.width, img.height), (1, 1));
        assert_eq!(img.rgb, vec![0, 0, 0]);
        // Scale 2: page-space (1,0)-(2,1) is pixels 2..4 x 0..2.
        assert_eq!(
            crop(&rgb, 4, 2, Rect::new(1.0, 0.0, 2.0, 1.0), 2.0).map(|(i, _)| i.width),
            Some(2)
        );
    }
}
