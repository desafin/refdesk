//! Feasibility spike: Markdown -> HTML (pulldown-cmark) -> MuPDF's HTML engine -> pages.
//! Prints the page count, outline, links and extracted text, and writes each page as a PNG.
//!
//!   cargo run -- FILE.md OUT_DIR [PAGE_WIDTH_PT] [EM_PT]
use base64::Engine;
use mupdf::{Colorspace, Document, Font, FontHints, FontLoader, ImageFormat, Matrix, Outline, TextPageFlags};
use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};
use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

const CSS: &str = r#"
@page { margin: 36pt 40pt; }
body { font-family: "Noto Sans CJK KR", "Noto Sans KR", "NanumGothic", sans-serif; line-height: 1.45; }
h1 { font-size: 1.9em; border-bottom: 1px solid #d0d7de; padding-bottom: 0.2em; margin: 0.4em 0 0.6em 0; }
h2 { font-size: 1.45em; border-bottom: 1px solid #d0d7de; padding-bottom: 0.15em; margin: 1.2em 0 0.5em 0; }
h3 { font-size: 1.2em; margin: 1.1em 0 0.4em 0; }
p { margin: 0.5em 0; }
code { font-family: "Noto Sans Mono CJK KR", "D2Coding", "NanumGothicCoding", monospace; font-size: 0.9em; background-color: #eff1f3; }
pre { font-family: "Noto Sans Mono CJK KR", "D2Coding", "NanumGothicCoding", monospace; font-size: 0.85em; white-space: pre-wrap; background-color: #f6f8fa;
      border: 1px solid #d0d7de; padding: 8pt; margin: 0.7em 0; }
pre code { background-color: transparent; font-size: 1em; }
blockquote { margin: 0.7em 0; padding: 0 0 0 10pt; border-left: 3pt solid #d0d7de; color: #57606a; }
table { border-collapse: collapse; margin: 0.7em 0; }
th, td { border: 1px solid #d0d7de; padding: 3pt 7pt; }
th { background-color: #f6f8fa; font-weight: bold; }
hr { border: 0; border-top: 2px solid #d0d7de; margin: 1.2em 0; }
th { white-space: nowrap; }
.footnote-definition { font-size: 0.9em; margin: 0.3em 0; }
.footnote-definition p { display: inline; }
.footnote-definition-label { padding-right: 4pt; }
.img { margin: 0.7em 0; }
a { color: #0969da; text-decoration: none; }
del { text-decoration: line-through; }
"#;

// UCDN script numbers (mupdf-sys bindings).
const SCRIPT_HANGUL: u32 = 24;
const SCRIPT_HIRAGANA: u32 = 32;
const SCRIPT_KATAKANA: u32 = 33;
const SCRIPT_HAN: u32 = 35;

/// MuPDF asks this when no loaded font has a glyph (Korean in the built-in Helvetica, ☑ …).
/// mupdf 0.8's Linux system loader does not implement the fallback hook, so do it with font-kit.
struct FallbackFonts;

impl FontLoader for FallbackFonts {
    fn load_fallback_font(&self, script: u32, language: u32, hints: FontHints) -> Option<Font> {
        use font_kit::family_name::FamilyName;
        use font_kit::handle::Handle;
        use font_kit::properties::{Properties, Weight};
        use font_kit::source::SystemSource;
        let families: &[&str] = match script {
            SCRIPT_HANGUL | SCRIPT_HAN => &["Noto Sans CJK KR", "Noto Sans KR", "NanumGothic", "UnDotum"],
            SCRIPT_HIRAGANA | SCRIPT_KATAKANA => &["Noto Sans CJK JP", "Noto Sans JP"],
            _ => &["Noto Sans Symbols2", "Noto Sans Symbols", "DejaVu Sans"],
        };
        eprintln!("fallback asked: script={script} language={language} bold={}", hints.bold);
        let names: Vec<FamilyName> = families.iter().map(|f| FamilyName::Title(f.to_string())).collect();
        let mut props = Properties::new();
        props.weight(if hints.bold { Weight::BOLD } else { Weight::NORMAL });
        let handle = SystemSource::new().select_best_match(&names, &props).ok()?;
        let index = match &handle {
            Handle::Path { font_index, .. } | Handle::Memory { font_index, .. } => *font_index,
        };
        let loaded = handle.load().ok()?;
        let data = loaded.copy_font_data()?;
        eprintln!("  -> {} (index {index})", loaded.full_name());
        Font::from_bytes_with_index(&loaded.family_name(), index as i32, &data).ok()
    }
}

/// GitHub-style heading anchor: lowercase, letters/digits/'-'/'_' kept, spaces to '-'.
fn slug(text: &str, seen: &mut HashMap<String, usize>) -> String {
    let mut s = String::new();
    for c in text.trim().chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            s.push(c);
        } else if c == ' ' {
            s.push('-');
        }
    }
    let n = seen.entry(s.clone()).or_insert(0);
    let out = if *n == 0 { s.clone() } else { format!("{s}-{n}") };
    *n += 1;
    out
}

/// Page geometry the HTML is laid out for (points).
struct Geometry {
    content_w: f32,
    content_h: f32,
}

/// HTML for a paragraph that holds only an image. MuPDF 1.27 shrinks an image to the space left
/// on the *first* page (it measures against the first page's bottom), so the image sits in a
/// block whose CSS height is the image's final height; MuPDF treats that height as the room.
fn image_block(url: &str, alt: &str, base: &Path, g: &Geometry) -> String {
    let local = !url.contains("://") && !url.starts_with("data:");
    let path = base.join(url);
    let is_svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let size = if !local {
        None
    } else if is_svg {
        svg_size(&std::fs::read_to_string(&path).unwrap_or_default())
    } else {
        imagesize::size(&path).ok().map(|sz| (sz.width as f32, sz.height as f32))
    };
    let (w, h) = match size {
        Some((pw, ph)) => {
            let (mut w, mut h) = (pw * 0.75, ph * 0.75);
            if w > g.content_w { h *= g.content_w / w; w = g.content_w; }
            if h > g.content_h { w *= g.content_h / h; h = g.content_h; }
            (w, h)
        }
        None => return format!("<p class=\"img\">[{}]</p>", html_escape(if alt.is_empty() { url } else { alt })),
    };
    if is_svg {
        let svg = std::fs::read_to_string(&path).unwrap_or_default();
        let body = svg.find("<svg").map(|i| &svg[i..]).unwrap_or("");
        return format!("<div class=\"img\" style=\"height:{h:.1}pt\"><div style=\"width:{w:.1}pt;height:{h:.1}pt\">{body}</div></div>");
    }
    match inline_image(url, base) {
        Some(data) => format!(
            "<div class=\"img\" style=\"height:{h:.1}pt\"><img src=\"{data}\" alt=\"{}\" style=\"width:{w:.1}pt;height:{h:.1}pt\"></div>",
            html_escape(alt)
        ),
        None => format!("<p class=\"img\">[{}]</p>", html_escape(alt)),
    }
}

/// Width and height (CSS px) of an SVG from its root's width/height, else its viewBox.
fn svg_size(svg: &str) -> Option<(f32, f32)> {
    let start = svg.find("<svg")?;
    let tag = &svg[start..start + svg[start..].find('>')?];
    let attr = |name: &str| -> Option<String> {
        let i = tag.find(&format!(" {name}=\""))? + name.len() + 3;
        Some(tag[i..i + tag[i..].find('"')?].to_string())
    };
    let num = |v: String| v.trim_end_matches("px").parse::<f32>().ok();
    if let (Some(w), Some(h)) = (attr("width").and_then(num), attr("height").and_then(num)) {
        return Some((w, h));
    }
    let vb: Vec<f32> = attr("viewBox")?.split([' ', ',']).filter_map(|v| v.parse().ok()).collect();
    (vb.len() == 4).then(|| (vb[2], vb[3]))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn inline_image(url: &str, base: &Path) -> Option<String> {
    if url.contains("://") || url.starts_with("data:") {
        return None;
    }
    let path = base.join(url);
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        _ => return None,
    };
    let bytes = std::fs::read(&path).ok()?;
    Some(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn to_html(md: &str, base: &Path, g: &Geometry) -> String {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let events: Vec<Event> = Parser::new_ext(md, opts).collect();
    let mut out = Vec::with_capacity(events.len());
    let mut seen = HashMap::new();
    let mut in_meta = false;
    let mut skip_until = 0;
    for (i, ev) in events.iter().enumerate() {
        if i < skip_until {
            continue;
        }
        // A paragraph that is just one image: Start(P) Start(Image) [alt text…] End(Image) End(P).
        if let (Event::Start(Tag::Paragraph), Some(Event::Start(Tag::Image { dest_url, .. }))) = (ev, events.get(i + 1)) {
            let mut j = i + 2;
            let mut alt = String::new();
            while let Some(Event::Text(t)) = events.get(j) {
                alt.push_str(t);
                j += 1;
            }
            if matches!(events.get(j), Some(Event::End(TagEnd::Image))) && matches!(events.get(j + 1), Some(Event::End(TagEnd::Paragraph))) {
                out.push(Event::Html(CowStr::from(image_block(dest_url, &alt, base, g))));
                skip_until = j + 2;
                continue;
            }
        }
        match ev {
            Event::Start(Tag::MetadataBlock(_)) => in_meta = true,
            Event::End(TagEnd::MetadataBlock(_)) => {
                in_meta = false;
                continue;
            }
            _ => {}
        }
        if in_meta {
            continue;
        }
        match ev.clone() {
            Event::Start(Tag::Heading { level, id: None, classes, attrs }) => {
                let mut text = String::new();
                for e in &events[i + 1..] {
                    match e {
                        Event::End(TagEnd::Heading(_)) => break,
                        Event::Text(t) | Event::Code(t) => text.push_str(t),
                        _ => {}
                    }
                }
                let id = slug(&text, &mut seen);
                out.push(Event::Start(Tag::Heading { level, id: Some(CowStr::from(id)), classes, attrs }));
            }
            Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
                let url = inline_image(&dest_url, base).map(CowStr::from).unwrap_or(dest_url);
                out.push(Event::Start(Tag::Image { link_type, dest_url: url, title, id }));
            }
            Event::TaskListMarker(done) => out.push(Event::Text(CowStr::from(if done { "☑ " } else { "☐ " }))),
            other => out.push(other),
        }
    }
    let mut body = String::new();
    html::push_html(&mut body, out.into_iter());
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>{CSS}</style></head><body>{body}</body></html>"
    )
}

fn print_outline(items: &[Outline], depth: usize) {
    for o in items {
        let page = o.dest.as_ref().map(|d| format!("{:?}", d.loc)).unwrap_or_default();
        println!("  {}{}  -> {page} {:?}", "  ".repeat(depth), o.title, o.uri);
        print_outline(&o.down, depth + 1);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let md_path = Path::new(&args[1]);
    let out = Path::new(&args[2]);
    let width: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(595.0);
    let em: f32 = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(11.0);
    std::fs::create_dir_all(out)?;
    mupdf::set_font_loader(FallbackFonts);

    let md = std::fs::read_to_string(md_path)?;
    let t = Instant::now();
    let geometry = Geometry { content_w: width - 80.0, content_h: width * 1.4142 - 72.0 };
    let html = if md_path.extension().is_some_and(|e| e == "html") {
        md.clone()
    } else {
        to_html(&md, md_path.parent().unwrap_or(Path::new(".")), &geometry)
    };
    let convert = t.elapsed();
    std::fs::write(out.join("out.html"), &html)?;

    let t = Instant::now();
    let mut doc = Document::from_bytes(html.as_bytes(), "text/html")?;
    doc.layout(width, width * 1.4142, em)?;
    let n = doc.page_count()?;
    println!(
        "convert={convert:?} open+layout={:?} pages={n} reflowable={} is_pdf={}",
        t.elapsed(),
        doc.is_reflowable()?,
        doc.is_pdf()
    );
    println!("outline:");
    print_outline(&doc.outlines()?, 0);

    for i in 0..n {
        let page = doc.load_page(i)?;
        let b = page.bounds()?;
        println!("page {i}: {:.0}x{:.0}pt", b.x1 - b.x0, b.y1 - b.y0);
        for l in page.links()? {
            let dest = l.dest.as_ref().map(|d| format!("{:?}", d.loc)).unwrap_or_default();
            println!(
                "  link [{:.0},{:.0}] uri={:?} dest={dest}",
                l.bounds.x0, l.bounds.y0, l.uri
            );
        }
        let tp = page.to_text_page(TextPageFlags::empty())?;
        let mut lines = Vec::new();
        for block in tp.blocks() {
            for line in block.lines() {
                lines.push(line.chars().filter_map(|c| c.char()).collect::<String>());
            }
        }
        for l in lines.iter().take(4) {
            println!("  text: {l}");
        }
        if let Some(hit) = lines.iter().find(|l| l.contains("watchdog interval")) {
            println!("  FOUND search phrase: {hit}");
        }
        let t = Instant::now();
        let pm = page.to_pixmap(&Matrix::new_scale(1.5, 1.5), &Colorspace::device_rgb(), false, true)?;
        pm.save_as(out.join(format!("page-{i}.png")).to_str().unwrap_or("page.png"), ImageFormat::PNG)?;
        println!("  render@1.5x={:?}", t.elapsed());
    }
    Ok(())
}
