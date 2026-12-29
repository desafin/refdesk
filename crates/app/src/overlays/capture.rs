//! Screen capture (SHOT-1 .. SHOT-10, `docs/ARCHITECTURE.md` §5.7).
//!
//! The capture command puts the focused PDF view into capture mode. A drag on a page draws a
//! rectangle; on release the rectangle becomes a page-space [`Rect`] (rule R-5) and a background
//! thread renders that region again through `render_region_wait` (rule R-1). The pixels of the
//! screen are never used, so the result is sharp whatever the zoom is. The image goes to the
//! clipboard, a notice with a "Save" button appears, and saving writes a PNG or JPEG file named
//! `{document}_p{page}_L{line}_{sequence}` into the capture folder.
//!
//! The capture series (SHOT-7) keeps the mode on after each drag and saves every capture without
//! the clipboard. Every file is written by one save line ([`SaveLine`]: one thread, first in
//! first out); a series puts its whole capture there, so the sequence numbers follow the order
//! of the drags.
//!
//! The decisions are plain functions on plain data, tested without egui (rule R-10): screen
//! rectangle to page rectangle, render scale and its limits, file names and sequence numbers,
//! which clipboard method to try, and the transitions of the capture mode. The egui part reads
//! input and paints. The clipboard sits behind the [`Clipboard`] trait, the folder chooser and
//! the file manager behind [`CaptureDesktop`], and the save folder comes from the state, so tests
//! use fakes and a temporary folder.

use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SendError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, CursorIcon, Key, Modifiers, PointerButton, Stroke, StrokeKind, Ui};
use refdesk_core::{
    CaptureFormat, DocumentHandle, Location, PageLayout, Point, Rect, RenderedImage, Size,
};

use crate::action::Action;
use crate::i18n::tr;
use crate::state::{AppState, Tab, TabId};
use crate::views::selection;

/// A side of the dragged rectangle shorter than this many logical pixels cancels the capture.
pub const MIN_SIDE: f32 = 4.0;
/// The longest side of a captured image in pixels; the scale is lowered to stay within it.
pub const MAX_SIDE_PX: u32 = 8000;
/// The engine renders the whole page and crops it; it refuses pages above this many pixels.
const MAX_PAGE_PIXELS: u64 = 120_000_000;
/// The capture scale relative to the screen scale when the setting is unusable (SHOT-2).
pub const DEFAULT_FACTOR: f32 = 2.0;
/// Seconds a notice stays up.
pub const NOTICE_SECS: f64 = 6.0;
/// How long `wl-copy` may take before the next clipboard method is tried.
pub const WL_COPY_TIMEOUT: Duration = Duration::from_secs(2);
/// The longest part of a document name used in a file name, in characters.
const MAX_NAME_CHARS: usize = 80;

// ------------------------------------------------------------------------------------------------
// Rectangles
// ------------------------------------------------------------------------------------------------

/// What a drag selects: a rectangle on one page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureRegion {
    /// The page the drag started on (zero-based).
    pub page: u32,
    /// The rectangle in page space (pt), inside the page.
    pub rect: Rect,
    /// The same rectangle relative to the top-left corner of the view, in logical pixels.
    pub screen: Rect,
}

impl CaptureRegion {
    /// Whether a side is shorter than [`MIN_SIDE`] logical pixels: the drag was a click or a
    /// slip, not a selection.
    pub fn is_too_small(&self) -> bool {
        self.screen.width() < MIN_SIDE || self.screen.height() < MIN_SIDE
    }
}

/// The rectangle a drag covers. `start` is where the button went down (page space, so scrolling
/// during the drag keeps it on the same spot of the page); `pointer` is where the pointer is now,
/// relative to the top-left corner of the view. The rectangle is limited to the page the drag
/// started on, even when the pointer is on the next page. `None` for a page the layout does not
/// have.
pub fn region_from_drag(
    layout: &PageLayout,
    scroll: Point,
    start: Location,
    pointer: Point,
) -> Option<CaptureRegion> {
    let scale = layout.scale();
    if start.page >= layout.page_count() || !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    let page = layout.page_rect(start.page);
    let size = Size::new(page.width() / scale, page.height() / scale);
    // The pointer in the coordinates of the start page, wherever the pointer really is.
    let end = Point::new(
        (scroll.x + pointer.x - page.x0) / scale,
        (scroll.y + pointer.y - page.y0) / scale,
    );
    let a = Point::new(start.x, start.y);
    let rect = clamp_rect(Rect::from_points(a, end), size);
    let screen = Rect::new(
        page.x0 + rect.x0 * scale - scroll.x,
        page.y0 + rect.y0 * scale - scroll.y,
        page.x0 + rect.x1 * scale - scroll.x,
        page.y0 + rect.y1 * scale - scroll.y,
    );
    Some(CaptureRegion {
        page: start.page,
        rect,
        screen,
    })
}

/// `rect` limited to the page `[0, size.w] × [0, size.h]`. A rectangle outside the page becomes a
/// zero-width or zero-height one on its edge.
fn clamp_rect(rect: Rect, size: Size) -> Rect {
    let cx = |v: f32| v.clamp(0.0, size.w.max(0.0));
    let cy = |v: f32| v.clamp(0.0, size.h.max(0.0));
    Rect::new(cx(rect.x0), cy(rect.y0), cx(rect.x1), cy(rect.y1))
}

/// The whole of a page as a capture rectangle (SHOT-4). `None` for a page the document does not
/// have.
pub fn whole_page(page_sizes: &[Size], page: u32) -> Option<Rect> {
    let size = page_sizes.get(page as usize)?;
    Some(Rect::new(0.0, 0.0, size.w, size.h))
}

// ------------------------------------------------------------------------------------------------
// Scale
// ------------------------------------------------------------------------------------------------

/// The setting `capture.scale` made safe to multiply with: a positive finite value, at most 16.
pub fn sanitize_factor(factor: f32) -> f32 {
    if factor.is_finite() && factor > 0.0 {
        factor.min(16.0)
    } else {
        DEFAULT_FACTOR
    }
}

/// The size in pixels of the image the engine makes for `rect` (page space) at `scale_milli`:
/// the same rounding as the engine's crop, with its tolerance for float noise.
pub fn pixel_size(rect: Rect, scale_milli: u32) -> (u32, u32) {
    let scale = scale_milli as f32 / 1000.0;
    let lo = |v: f32| (v * scale + 1e-3).floor().max(0.0) as u32;
    let hi = |v: f32| (v * scale - 1e-3).ceil().max(0.0) as u32;
    (
        hi(rect.x1).saturating_sub(lo(rect.x0)),
        hi(rect.y1).saturating_sub(lo(rect.y0)),
    )
}

/// The render scale (times 1000) for capturing `region` of a page of size `page`.
///
/// `screen_scale` is the scale the view renders at now (layout scale × pixels per point) and
/// `factor` the `capture.scale` setting (SHOT-2). The result is lowered so that the longest side
/// of the image stays within [`MAX_SIDE_PX`] and the engine can render the page behind it. It is
/// rounded up when it is not lowered, so an image is never smaller than the factor promises.
pub fn capture_scale_milli(screen_scale: f32, factor: f32, region: Rect, page: Size) -> u32 {
    let wanted = screen_scale.max(0.0) * sanitize_factor(factor);
    let mut milli = ((wanted * 1000.0).ceil() as u32).max(1);
    // The largest scale the limits allow, from their formulas; the loop below makes it exact.
    let longest = region.width().max(region.height());
    let mut limit = f32::INFINITY;
    if longest > 0.0 {
        limit = limit.min(MAX_SIDE_PX as f32 / longest);
    }
    let page_area = page.w * page.h;
    if page_area > 0.0 {
        limit = limit.min((MAX_PAGE_PIXELS as f32 / page_area).sqrt());
    }
    if limit.is_finite() {
        milli = milli.min(((limit * 1000.0).floor() as u32).max(1));
    }
    // Rounding up to whole pixels can add one; step down until the limits hold. The step count
    // is bounded: the limits are met within a few steps of the formula's answer.
    for _ in 0..20_000 {
        if milli <= 1 || within_limits(region, page, milli) {
            break;
        }
        milli -= 1;
    }
    milli.max(1)
}

fn within_limits(region: Rect, page: Size, milli: u32) -> bool {
    let (w, h) = pixel_size(region, milli);
    let scale = milli as f32 / 1000.0;
    let page_pixels = (page.w * scale).ceil() as u64 * (page.h * scale).ceil() as u64;
    w.max(h) <= MAX_SIDE_PX && page_pixels <= MAX_PAGE_PIXELS
}

// ------------------------------------------------------------------------------------------------
// File names and saving
// ------------------------------------------------------------------------------------------------

/// `name` with the characters a file name cannot hold replaced by `_`: the path separator, the
/// characters Windows and some file systems reject, and control characters. Then the rules of
/// this system ([`refdesk_core::platform::sanitize_file_name`]: on Windows no dot or space at the
/// end and no device name such as `CON`, PORT-8). A name that is empty or only dots becomes
/// `capture`; a long one is cut.
pub fn sanitize_file_name(name: &str) -> String {
    let bad = |c: char| {
        c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    };
    let clean: String = name
        .chars()
        .map(|c| if bad(c) { '_' } else { c })
        .take(MAX_NAME_CHARS)
        .collect();
    let clean = refdesk_core::platform::sanitize_file_name(clean.trim());
    if clean.chars().all(|c| c == '.') {
        "capture".to_string()
    } else {
        clean
    }
}

/// The file name of a capture (SHOT-3): `{document}_p{page}_L{line}_{sequence}.{png|jpg}`, for
/// example `process-manager_p12_L8_001.png`. `doc_name` goes through [`sanitize_file_name`];
/// `page` is zero-based and counts from 1 in the name; `line` is the line number of SHOT-9 (0
/// for none); the sequence has at least three digits.
pub fn capture_file_name(
    doc_name: &str,
    page: u32,
    line: u32,
    sequence: u32,
    format: CaptureFormat,
) -> String {
    format!(
        "{}_p{}_L{line}_{sequence:03}.{}",
        sanitize_file_name(doc_name),
        u64::from(page) + 1,
        format.extension()
    )
}

/// The document part and the sequence number of a capture file name, `None` for any other
/// name: `{document}_p{digits}_L{digits}_{digits}.png` or `.jpg` (the extension in any case).
fn parse_capture_name(name: &str) -> Option<(&str, u32)> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (stem, extension) = name.rsplit_once('.')?;
    if !(extension.eq_ignore_ascii_case("png") || extension.eq_ignore_ascii_case("jpg")) {
        return None;
    }
    let (rest, sequence) = stem.rsplit_once('_')?;
    let (rest, line) = rest.rsplit_once('_')?;
    let (document, page) = rest.rsplit_once('_')?;
    // `p` and `L` in any case: on Windows `_P1_l2_` is the same file name.
    let line = line.strip_prefix(['L', 'l'])?;
    let page = page.strip_prefix(['p', 'P'])?;
    if document.is_empty() || !digits(page) || !digits(line) || !digits(sequence) {
        return None;
    }
    Some((document, sequence.parse().ok()?))
}

/// The sequence number of the next capture of the document `doc_name` (already cleaned with
/// [`sanitize_file_name`]) in a folder holding the files `names` (SHOT-3): the highest number
/// among the captures of that document plus one, 1 when there are none. Other documents, other
/// names (such as the old `name-p3-20260102-030405.png`) and other extensions do not count. The
/// document part is compared with [`refdesk_core::platform::same_file_name`], so on Windows
/// `Manual_p1_L1_004.png` is a capture of `manual`.
pub fn next_sequence<S: AsRef<OsStr>>(doc_name: &str, names: impl IntoIterator<Item = S>) -> u32 {
    next_sequence_by(doc_name, names, |a, b| {
        refdesk_core::platform::same_file_name(OsStr::new(a), OsStr::new(b))
    })
}

/// [`next_sequence`] with the name comparison passed in, so that both systems' rules are tested
/// everywhere.
fn next_sequence_by<S: AsRef<OsStr>>(
    doc_name: &str,
    names: impl IntoIterator<Item = S>,
    same: impl Fn(&str, &str) -> bool,
) -> u32 {
    names
        .into_iter()
        .filter_map(|name| {
            let (document, sequence) = parse_capture_name(name.as_ref().to_str()?)?;
            same(document, doc_name).then_some(sequence)
        })
        .max()
        .map_or(1, |highest| highest.saturating_add(1))
}

/// Writes a capture of page `page` (zero-based), line `line`, into `dir` (created when missing)
/// under the next free sequence number of `doc_name`, and returns the path (SHOT-3). Never
/// overwrites a file: when the name is taken meanwhile (another program, another refdesk), the
/// folder is read again and the next number is tried. Blocks: run it on the save line.
pub fn save_capture(
    dir: &Path,
    doc_name: &str,
    page: u32,
    line: u32,
    format: CaptureFormat,
    bytes: &[u8],
) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let clean = sanitize_file_name(doc_name);
    let mut floor = 1;
    for _ in 0..1000 {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            names.push(entry?.file_name());
        }
        let sequence = next_sequence(&clean, &names).max(floor);
        let path = dir.join(capture_file_name(&clean, page, line, sequence, format));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        match file {
            Ok(mut file) => {
                let written = file.write_all(bytes).and_then(|()| file.flush());
                if let Err(e) = written {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            // Someone else took the name since we looked: count again, and never lower.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                floor = sequence.saturating_add(1);
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free file name"))
}

/// The part of a document's file name used in capture names: the name without its extension.
pub fn document_name(path: &Path) -> String {
    path.file_stem()
        .or_else(|| path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Encodes an RGB image as PNG.
pub fn encode_png(image: &RenderedImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header: {e}"))?;
        writer
            .write_image_data(&image.rgb)
            .map_err(|e| format!("png data: {e}"))?;
        writer.finish().map_err(|e| format!("png end: {e}"))?;
    }
    Ok(out)
}

/// Encodes an RGB image as JPEG at `quality` (1 to 100; anything else is limited to that).
pub fn encode_jpeg(image: &RenderedImage, quality: u8) -> Result<Vec<u8>, String> {
    let side = |v: u32| u16::try_from(v).map_err(|_| format!("jpeg: {v} pixels is too large"));
    let (width, height) = (side(image.width)?, side(image.height)?);
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100))
        .encode(&image.rgb, width, height, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| format!("jpeg: {e}"))?;
    Ok(out)
}

/// The bytes of the file of `image` in `format`.
pub fn encode_as(
    image: &RenderedImage,
    format: CaptureFormat,
    jpeg_quality: u8,
) -> Result<Vec<u8>, String> {
    match format {
        CaptureFormat::Png => encode_png(image),
        CaptureFormat::Jpeg => encode_jpeg(image, jpeg_quality),
    }
}

/// The bytes of the file of a capture held as PNG, in `format`: the PNG itself, or the picture
/// decoded and encoded again as JPEG.
fn png_as(png: &[u8], format: CaptureFormat, jpeg_quality: u8) -> Result<Vec<u8>, String> {
    match format {
        CaptureFormat::Png => Ok(png.to_vec()),
        CaptureFormat::Jpeg => encode_jpeg(&decode_rgb_png(png)?, jpeg_quality),
    }
}

/// Reads back a PNG made by [`encode_png`] (8-bit RGB).
fn decode_rgb_png(bytes: &[u8]) -> Result<RenderedImage, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| format!("png: {e}"))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "png: too large".to_string())?;
    let mut rgb = vec![0; size];
    let info = reader
        .next_frame(&mut rgb)
        .map_err(|e| format!("png: {e}"))?;
    if info.color_type != png::ColorType::Rgb || info.bit_depth != png::BitDepth::Eight {
        return Err("png: not 8-bit RGB".to_string());
    }
    rgb.truncate(info.buffer_size());
    Ok(RenderedImage {
        width: info.width,
        height: info.height,
        rgb,
    })
}

// ------------------------------------------------------------------------------------------------
// Clipboard
// ------------------------------------------------------------------------------------------------

/// A way of putting an image on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// The PNG piped to `wl-copy --type image/png`: reaches other Wayland applications.
    WlCopy,
    /// egui's `copy_image`, which goes to the clipboard of the windowing library.
    EguiImage,
}

/// The methods to try, in order. `wl-copy` first when it exists, because egui's copy lands in the
/// X11 clipboard on this machine and other applications do not see it (`docs/ARCHITECTURE.md` §6).
pub fn plan_methods(wl_copy_available: bool) -> Vec<Method> {
    if wl_copy_available {
        vec![Method::WlCopy, Method::EguiImage]
    } else {
        vec![Method::EguiImage]
    }
}

/// The clipboard the capture copies to. The application uses [`SystemClipboard`]; tests use a
/// fake.
pub trait Clipboard: Send + Sync {
    /// Whether `wl-copy` can be run.
    fn wl_copy_available(&self) -> bool;
    /// Copies a PNG with `wl-copy`. An error, or taking longer than [`WL_COPY_TIMEOUT`], means
    /// the next method is tried. Blocks.
    fn copy_png_with_wl_copy(&self, png: &[u8]) -> Result<(), String>;
    /// Copies an image through egui.
    fn copy_image_with_egui(&self, image: &RenderedImage) -> Result<(), String>;
}

/// Copies with the first method of [`plan_methods`] that works and returns it. When none works,
/// the error lists what each reported. Blocks (R-1: not for the UI thread).
pub fn copy_with_fallback(
    clipboard: &dyn Clipboard,
    png: &[u8],
    image: &RenderedImage,
) -> Result<Method, String> {
    let mut errors = Vec::new();
    for method in plan_methods(clipboard.wl_copy_available()) {
        let result = match method {
            Method::WlCopy => clipboard.copy_png_with_wl_copy(png),
            Method::EguiImage => clipboard.copy_image_with_egui(image),
        };
        match result {
            Ok(()) => return Ok(method),
            Err(e) => {
                log::warn!("clipboard method {method:?} failed: {e}");
                errors.push(e);
            }
        }
    }
    Err(errors.join("; "))
}

/// The first directory of `path_var` (a `PATH` value) that has an executable file `name`.
pub fn find_in_path(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && refdesk_core::platform::is_executable(&m))
}

/// The real clipboard: `wl-copy` when the session is Wayland and the program is installed, else
/// egui.
pub struct SystemClipboard {
    ctx: egui::Context,
    wl_copy: Option<PathBuf>,
}

impl SystemClipboard {
    /// Looks for `wl-copy` ([`crate::platform::wl_copy_program`]); nothing is run.
    pub fn new(ctx: egui::Context) -> SystemClipboard {
        let wl_copy = crate::platform::wl_copy_program();
        SystemClipboard { ctx, wl_copy }
    }
}

impl Clipboard for SystemClipboard {
    fn wl_copy_available(&self) -> bool {
        self.wl_copy.is_some()
    }

    fn copy_png_with_wl_copy(&self, png: &[u8]) -> Result<(), String> {
        let program = self.wl_copy.as_deref().ok_or("wl-copy was not found")?;
        run_wl_copy(program, png, WL_COPY_TIMEOUT)
    }

    fn copy_image_with_egui(&self, image: &RenderedImage) -> Result<(), String> {
        let size = [image.width as usize, image.height as usize];
        self.ctx
            .copy_image(egui::ColorImage::from_rgb(size, &image.rgb));
        Ok(())
    }
}

/// Runs `program --type image/png` with `png` on its standard input and waits for it to exit,
/// at most `timeout`. `wl-copy` puts a copy of the data in the background and exits, so it is
/// done quickly; one that hangs is killed.
fn run_wl_copy(program: &Path, png: &[u8], timeout: Duration) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run wl-copy: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("wl-copy has no input")?;
    // A separate thread writes, so a program that does not read cannot hold us past the timeout.
    let data = png.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&data));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("wl-copy took too long".to_string());
            }
            Err(e) => return Err(format!("wl-copy: {e}")),
        }
    };
    if !status.success() {
        return Err(format!("wl-copy exited with {status}"));
    }
    match writer.join() {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(format!("wl-copy input: {e}")),
        Err(_) => Err("wl-copy input thread failed".to_string()),
    }
}

// ------------------------------------------------------------------------------------------------
// The job on the background thread
// ------------------------------------------------------------------------------------------------

/// A PNG file in memory, shared between the notice and a save.
#[derive(Clone)]
pub struct Png(pub Arc<[u8]>);

impl std::fmt::Debug for Png {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Png({} bytes)", self.0.len())
    }
}

/// Where and how a capture is saved.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveSpec {
    /// The capture folder (SHOT-10).
    pub dir: PathBuf,
    /// The file format (SHOT-8).
    pub format: CaptureFormat,
    /// The JPEG quality, 1 to 100.
    pub jpeg_quality: u8,
}

impl SaveSpec {
    /// The folder and format in effect now; `None` when there is no place to save (tests).
    pub fn of(state: &AppState) -> Option<SaveSpec> {
        let paths = state.paths.as_ref()?;
        Some(SaveSpec {
            dir: refdesk_core::effective_capture_dir(&state.prefs, &state.config, paths),
            format: refdesk_core::effective_capture_format(&state.prefs, &state.config),
            jpeg_quality: state.config.capture.jpeg_quality,
        })
    }
}

/// Everything a capture job needs besides the document and the clipboard.
#[derive(Clone, Debug)]
pub struct JobParams {
    /// The page (zero-based).
    pub page: u32,
    /// The region in page space.
    pub region: Rect,
    /// The render scale times 1000.
    pub scale_milli: u32,
    /// The document's name for file names.
    pub doc_name: String,
    /// Saving is possible: there is a folder to save to, so the notice offers "Save".
    pub can_save: bool,
    /// Save without being asked (`capture.always_save`), there and so.
    pub always_save: Option<SaveSpec>,
}

/// A finished capture.
#[derive(Clone, Debug)]
pub struct Shot {
    /// Tells the captures apart, so that a save reports to the notice of its own capture.
    pub id: u64,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The image as PNG, for saving.
    pub png: Png,
    /// The document's name for the file name.
    pub doc_name: String,
    /// The page (zero-based).
    pub page: u32,
    /// The line number of the file name (SHOT-9), 0 for none.
    pub line: u32,
    /// Why the clipboard did not get the image; `None` when it did.
    pub copy_error: Option<String>,
    /// Saving is possible: there is a folder to save to.
    pub can_save: bool,
    /// The outcome of saving: the path, or the error. `None` before any save.
    pub saved: Option<Result<PathBuf, String>>,
    /// A save is running.
    pub saving: bool,
}

/// What a background thread reports to the view.
#[derive(Clone, Debug)]
pub enum Event {
    /// A capture is done.
    Captured(Shot),
    /// A capture failed.
    Failed(String),
    /// The save of the capture [`Shot::id`] is done.
    Saved {
        /// The capture.
        shot: u64,
        /// The path, or what went wrong.
        result: Result<PathBuf, String>,
    },
    /// A capture of the series is done and saved, or failed (SHOT-7).
    SeriesSaved(Result<PathBuf, String>),
}

/// A new [`Shot::id`].
fn next_shot_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Renders `region` of `page` in the page's own colours: captures go into other documents
/// (VIEW-7). Blocks.
fn render(
    doc: &DocumentHandle,
    page: u32,
    region: Rect,
    scale_milli: u32,
) -> Result<RenderedImage, String> {
    let colors = refdesk_core::PageColors::Original;
    doc.render_region_wait(page, region, scale_milli, colors)
        .map_err(|e| e.to_string())
}

/// The line number of SHOT-9 for `region` of `page`; 0 when the page has no text or the text
/// cannot be read. Blocks.
pub fn line_number(doc: &DocumentHandle, page: u32, region: Rect) -> u32 {
    match doc.page_text_wait(page) {
        Ok(text) => text.line_number_in(region),
        Err(e) => {
            log::debug!("no line number for a capture of page {page}: {e}");
            0
        }
    }
}

/// Renders the region, finds its line number and copies the image to the clipboard. Saving is
/// left to the caller (the save line). Blocks: run it on a background thread (R-1).
pub fn run_job(doc: &DocumentHandle, clipboard: &dyn Clipboard, params: &JobParams) -> Event {
    let image = match render(doc, params.page, params.region, params.scale_milli) {
        Ok(image) => image,
        Err(e) => return Event::Failed(e),
    };
    let png = match encode_png(&image) {
        Ok(png) => png,
        Err(e) => return Event::Failed(e),
    };
    let copy_error = copy_with_fallback(clipboard, &png, &image).err();
    let (width, height) = (image.width, image.height);
    drop(image);
    Event::Captured(Shot {
        id: next_shot_id(),
        width,
        height,
        png: Png(png.into()),
        doc_name: params.doc_name.clone(),
        page: params.page,
        line: line_number(doc, params.page, params.region),
        copy_error,
        can_save: params.can_save,
        saved: None,
        saving: false,
    })
}

/// Renders one capture of a series, finds its line number, encodes it in the format of `save`
/// and writes it under the next sequence number (SHOT-7). Nothing goes to the clipboard. Blocks:
/// it runs on the save line, so the numbers follow the order the rectangles were dragged in.
pub fn run_series_job(
    doc: &DocumentHandle,
    page: u32,
    region: Rect,
    scale_milli: u32,
    doc_name: &str,
    save: &SaveSpec,
) -> Result<PathBuf, String> {
    let image = render(doc, page, region, scale_milli)?;
    let bytes = encode_as(&image, save.format, save.jpeg_quality)?;
    drop(image);
    let line = line_number(doc, page, region);
    save_capture(&save.dir, doc_name, page, line, save.format, &bytes).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------------------------
// The save line
// ------------------------------------------------------------------------------------------------

/// Work for the save line.
pub type LineJob = Box<dyn FnOnce() + Send>;

/// The one queue every capture file goes through (SHOT-3, SHOT-7): one thread, first in first
/// out, so sequence numbers follow the order the saves were asked for. The thread starts with the
/// first job and lives as long as the app. Clones share the line.
#[derive(Clone, Default)]
pub struct SaveLine(Arc<Mutex<Option<Sender<LineJob>>>>);

impl std::fmt::Debug for SaveLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SaveLine")
    }
}

impl SaveLine {
    /// Puts `job` at the end of the line. Fails only when no thread can be started; the job is
    /// then dropped without running.
    pub fn submit(&self, job: LineJob) -> Result<(), String> {
        let mut sender = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let job = match sender.as_ref() {
            Some(tx) => match tx.send(job) {
                Ok(()) => return Ok(()),
                // The thread is gone; start another one below.
                Err(SendError(job)) => job,
            },
            None => job,
        };
        let (tx, rx) = mpsc::channel::<LineJob>();
        std::thread::Builder::new()
            .name("capture-save".to_string())
            .spawn(move || {
                for job in rx {
                    // A job that panics must not take the line (and the jobs after it) along.
                    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                        log::error!("a capture save failed with a panic");
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        tx.send(job)
            .map_err(|_| "the save line stopped".to_string())?;
        *sender = Some(tx);
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------
// The state of a view
// ------------------------------------------------------------------------------------------------

/// What the capture mode is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Not capturing.
    Off,
    /// Waiting for a drag.
    Armed,
    /// A drag is going on.
    Dragging {
        /// Where the button went down, in page space.
        start: Location,
        /// The pointer relative to the top-left corner of the view.
        pointer: Point,
    },
}

/// How a button release ended the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Released {
    /// There was no drag.
    Ignored,
    /// The rectangle was too small: nothing is captured.
    Cancelled,
    /// Capture this.
    Region(CaptureRegion),
}

/// The notice at the bottom of the view.
#[derive(Clone, Debug)]
pub enum Notice {
    /// A capture finished.
    Captured(Shot),
    /// A capture failed.
    Failed(String),
    /// A capture of the series was saved here (SHOT-7).
    SeriesSaved(PathBuf),
    /// A capture of the series could not be saved, for this reason.
    SeriesFailed(String),
}

/// Shared between the capture threads and the view.
#[derive(Clone, Debug, Default)]
pub struct Inbox(Arc<Mutex<Vec<Event>>>);

impl Inbox {
    /// Leaves an event for the view.
    pub fn post(&self, event: Event) {
        if let Ok(mut events) = self.0.lock() {
            events.push(event);
        }
    }

    fn take(&self) -> Vec<Event> {
        self.0
            .lock()
            .map(|mut events| std::mem::take(&mut *events))
            .unwrap_or_default()
    }
}

/// The capture state of one PDF view. Not saved; a copy of a view starts without it.
#[derive(Debug)]
pub struct CaptureState {
    mode: Mode,
    /// The capture series is on (SHOT-7): the mode goes back to armed after every capture.
    series: bool,
    /// Captures saved since the series was started.
    series_saved: u32,
    /// `capture.scale` as of the last time the mode was started.
    factor: f32,
    /// Jobs started and not yet reported.
    pending: u32,
    /// The notice and the time (seconds) it goes away.
    notice: Option<(Notice, f64)>,
    inbox: Inbox,
}

impl Default for CaptureState {
    fn default() -> CaptureState {
        CaptureState {
            mode: Mode::Off,
            series: false,
            series_saved: 0,
            factor: DEFAULT_FACTOR,
            pending: 0,
            notice: None,
            inbox: Inbox::default(),
        }
    }
}

impl Clone for CaptureState {
    /// A duplicated view is not capturing and shows no notice; it must not share the inbox.
    fn clone(&self) -> CaptureState {
        CaptureState::default()
    }
}

impl CaptureState {
    /// The mode.
    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Whether the capture mode is on (armed or dragging).
    pub fn is_active(&self) -> bool {
        self.mode != Mode::Off
    }

    /// Whether the capture series is on (SHOT-7).
    pub fn is_series(&self) -> bool {
        self.series && self.is_active()
    }

    /// Captures saved since the series was started.
    #[cfg(test)]
    pub fn series_saved(&self) -> u32 {
        self.series_saved
    }

    /// The notice, if one is up.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref().map(|(notice, _)| notice)
    }

    /// Captures that were started and have not reported yet.
    #[cfg(test)]
    pub fn pending(&self) -> u32 {
        self.pending
    }

    /// The inbox a capture thread reports to; clones share it.
    pub fn inbox(&self) -> Inbox {
        self.inbox.clone()
    }

    /// The capture command: turns the mode on, or off when it is on (also a series). `factor`
    /// is the `capture.scale` setting.
    pub fn toggle(&mut self, factor: f32) {
        if self.is_active() {
            self.cancel();
        } else {
            self.factor = sanitize_factor(factor);
            self.mode = Mode::Armed;
        }
    }

    /// The capture series command (SHOT-7): turns the series on, or off when it is on. A capture
    /// mode that is on for one capture becomes the series.
    pub fn toggle_series(&mut self, factor: f32) {
        if self.is_series() {
            self.cancel();
            return;
        }
        self.factor = sanitize_factor(factor);
        self.series = true;
        self.series_saved = 0;
        if self.mode == Mode::Off {
            self.mode = Mode::Armed;
        }
    }

    /// Leaves the capture mode, and the series, abandoning a drag.
    pub fn cancel(&mut self) {
        self.mode = Mode::Off;
        self.series = false;
    }

    /// The mode after a drag ended: armed again in a series, else off.
    fn after_drag(&mut self) {
        self.mode = if self.series { Mode::Armed } else { Mode::Off };
    }

    /// The button went down at `start` (page space); `pointer` is relative to the view. Only an
    /// armed mode starts a drag.
    pub fn press(&mut self, start: Location, pointer: Point) {
        if self.mode == Mode::Armed {
            self.mode = Mode::Dragging { start, pointer };
        }
    }

    /// The pointer moved.
    pub fn drag(&mut self, pointer: Point) {
        if let Mode::Dragging { start, .. } = self.mode {
            self.mode = Mode::Dragging { start, pointer };
        }
    }

    /// The button went up at `pointer`. A rectangle that is too small cancels; any other is
    /// returned to be captured. Afterwards the mode is off, or armed again in a series.
    pub fn release(&mut self, layout: &PageLayout, scroll: Point, pointer: Point) -> Released {
        let Mode::Dragging { start, .. } = self.mode else {
            return Released::Ignored;
        };
        self.after_drag();
        match region_from_drag(layout, scroll, start, pointer) {
            Some(region) if !region.is_too_small() => Released::Region(region),
            _ => Released::Cancelled,
        }
    }

    /// The region being dragged now, for drawing.
    pub fn dragged_region(&self, layout: &PageLayout, scroll: Point) -> Option<CaptureRegion> {
        match self.mode {
            Mode::Dragging { start, pointer } => region_from_drag(layout, scroll, start, pointer),
            _ => None,
        }
    }

    /// The render scale for a region of this view (see [`capture_scale_milli`]).
    pub fn scale_milli(
        &self,
        layout: &PageLayout,
        screen_scale: f32,
        region: &CaptureRegion,
    ) -> u32 {
        let scale = layout.scale();
        let page = layout.page_rect(region.page);
        let size = Size::new(page.width() / scale, page.height() / scale);
        capture_scale_milli(screen_scale, self.factor, region.rect, size)
    }

    /// A capture was started.
    pub fn begin_job(&mut self) {
        self.pending += 1;
    }

    /// Takes what the notice's capture needs for saving and marks the save as running. `None`
    /// when there is nothing to save, saving is not possible, the file is already saved or a
    /// save is running.
    pub fn begin_save(&mut self) -> Option<Shot> {
        let Some((Notice::Captured(shot), _)) = &mut self.notice else {
            return None;
        };
        if !shot.can_save || shot.saving || matches!(shot.saved, Some(Ok(_))) {
            return None;
        }
        shot.saving = true;
        Some(shot.clone())
    }

    /// Takes in what the threads reported and drops a notice that has run out. Returns how long
    /// the notice that is still up has to go.
    ///
    /// A notice whose capture is being saved does not run out (`None`, no timer): the save
    /// reports with a repaint, and its outcome (where the file went, or why it did not) is shown
    /// for [`NOTICE_SECS`] from then, however long the save took.
    pub fn poll(&mut self, now: f64) -> Option<Duration> {
        for event in self.inbox.take() {
            self.apply(event, now);
        }
        let (notice, until) = self.notice.as_ref()?;
        if matches!(notice, Notice::Captured(shot) if shot.saving) {
            return None;
        }
        let left = until - now;
        if left <= 0.0 {
            self.notice = None;
            return None;
        }
        Some(Duration::from_secs_f64(left))
    }

    fn apply(&mut self, event: Event, now: f64) {
        let until = now + NOTICE_SECS;
        match event {
            Event::Captured(shot) => {
                self.pending = self.pending.saturating_sub(1);
                self.notice = Some((Notice::Captured(shot), until));
            }
            Event::Failed(message) => {
                self.pending = self.pending.saturating_sub(1);
                self.notice = Some((Notice::Failed(message), until));
            }
            Event::Saved { shot: id, result } => {
                if let Some((Notice::Captured(shot), time)) = &mut self.notice
                    && shot.id == id
                {
                    shot.saving = false;
                    shot.saved = Some(result);
                    // Long enough to read where the file went.
                    *time = until;
                }
            }
            Event::SeriesSaved(result) => {
                self.pending = self.pending.saturating_sub(1);
                let notice = match result {
                    Ok(path) => {
                        self.series_saved += 1;
                        Notice::SeriesSaved(path)
                    }
                    Err(message) => Notice::SeriesFailed(message),
                };
                self.notice = Some((notice, until));
            }
        }
    }
}

/// The text of a notice.
pub fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::Failed(message) => tr("shot.failed").replace("{}", message),
        Notice::SeriesSaved(path) => {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into(),
            );
            tr("shot.saved").replace("{}", &name)
        }
        Notice::SeriesFailed(message) => tr("shot.save_failed").replace("{}", message),
        Notice::Captured(shot) => {
            let size = |text: &str| {
                text.replace("{w}", &shot.width.to_string())
                    .replace("{h}", &shot.height.to_string())
            };
            let mut text = match &shot.copy_error {
                None => size(tr("shot.copied")),
                Some(error) => size(tr("shot.copy_failed")).replace("{err}", error),
            };
            match &shot.saved {
                Some(Ok(path)) => {
                    text.push_str(" · ");
                    text.push_str(&tr("shot.saved").replace("{}", &path.display().to_string()));
                }
                Some(Err(error)) => {
                    text.push_str(" · ");
                    text.push_str(&tr("shot.save_failed").replace("{}", error));
                }
                None => {}
            }
            text
        }
    }
}

/// The band at the top of a view in a capture series: "Capture series · 3 saved · Esc to end".
pub fn series_banner_text(saved: u32) -> String {
    tr("shot.series_hint").replace("{n}", &saved.to_string())
}

// ------------------------------------------------------------------------------------------------
// The app's part: the save line, the folder dialog, opening the folder
// ------------------------------------------------------------------------------------------------

/// What the capture menu asks of the desktop. Both block; they run on threads of their own.
/// The app uses [`SystemDesktop`]; tests use a fake.
pub trait CaptureDesktop: Send + Sync {
    /// Shows a folder chooser starting in `start` and returns the folder picked.
    fn pick_folder(&self, title: &str, start: &Path) -> Option<PathBuf>;
    /// Shows `dir` in the file manager.
    fn open_folder(&self, dir: &Path) -> Result<(), String>;
}

/// The folder chooser of `rfd` and the desktop's file manager.
pub struct SystemDesktop;

impl CaptureDesktop for SystemDesktop {
    fn pick_folder(&self, title: &str, start: &Path) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if start.is_dir() {
            dialog = dialog.set_directory(start);
        }
        dialog.pick_folder()
    }

    fn open_folder(&self, dir: &Path) -> Result<(), String> {
        crate::platform::open_with_default(dir.as_os_str())
    }
}

/// The capture parts of the app that are not one view's: the save line, the desktop, and the
/// actions their threads leave for the next frame. Only `dispatch` changes it.
pub struct CaptureApp {
    /// Every capture file goes through here.
    pub line: SaveLine,
    desktop: Arc<dyn CaptureDesktop>,
    /// Actions from the threads (a picked folder, a folder that would not open), taken by
    /// [`take_actions`].
    outbox: Arc<Mutex<Vec<Action>>>,
    /// The folder chooser is open.
    picking: Arc<AtomicBool>,
}

impl Default for CaptureApp {
    fn default() -> CaptureApp {
        CaptureApp::with_desktop(Arc::new(SystemDesktop))
    }
}

impl CaptureApp {
    /// A capture app that reaches the desktop through `desktop`.
    pub fn with_desktop(desktop: Arc<dyn CaptureDesktop>) -> CaptureApp {
        CaptureApp {
            line: SaveLine::default(),
            desktop,
            outbox: Arc::default(),
            picking: Arc::default(),
        }
    }

    /// Runs `work` on a thread of its own; the actions it returns are dispatched in a coming
    /// frame.
    fn spawn(
        &self,
        name: &str,
        ctx: &egui::Context,
        work: impl FnOnce(&dyn CaptureDesktop) -> Vec<Action> + Send + 'static,
    ) -> std::io::Result<()> {
        let desktop = Arc::clone(&self.desktop);
        let outbox = Arc::clone(&self.outbox);
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let actions = work(desktop.as_ref());
                outbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(actions);
                ctx.request_repaint();
            })
            .map(|_| ())
    }
}

impl std::fmt::Debug for CaptureApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CaptureApp")
    }
}

/// Moves what the capture threads left (a picked folder, a status message) into the action
/// queue. Called at the start of every dispatch of the queue.
pub fn take_actions(state: &mut AppState) {
    let mut outbox = state
        .capture
        .outbox
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    state.actions.extend(outbox.drain(..));
}

// ------------------------------------------------------------------------------------------------
// Commands (called by `dispatch`)
// ------------------------------------------------------------------------------------------------

/// "Capture area": turns the capture mode of a PDF tab on, or off when it is on. Whatever was
/// selected is deselected, since the drag no longer selects text.
pub fn start(state: &mut AppState, tab: TabId) {
    let factor = state.config.capture.scale;
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.selection.clear();
        pdf.ui.capture.toggle(factor);
    }
}

/// "Capture series" (SHOT-7): turns the series of a PDF tab on, or off when it is on. Without a
/// place to save, nothing happens (the command is off then).
pub fn start_series(state: &mut AppState, tab: TabId) {
    if state.paths.is_none() {
        return;
    }
    let factor = state.config.capture.scale;
    if let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) {
        pdf.ui.selection.clear();
        pdf.ui.capture.toggle_series(factor);
    }
}

/// Whether the focused PDF view is in a capture series (the menu marks the command).
pub fn series_on(state: &AppState) -> bool {
    state
        .focused_pdf()
        .is_some_and(|(_, pdf)| pdf.ui.capture.is_series())
}

/// "Capture page": captures the whole page the view shows (SHOT-4).
pub fn capture_page(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let factor = state.config.capture.scale;
    let Some(Tab::Pdf(pdf)) = state.tabs.get(tab) else {
        return;
    };
    let Some(info) = state.docs.get(pdf.doc).and_then(|d| d.info()) else {
        return;
    };
    let page = pdf
        .ui
        .current_page
        .unwrap_or(pdf.view.anchor.page)
        .min((info.page_sizes.len() as u32).saturating_sub(1));
    let Some(region) = whole_page(&info.page_sizes, page) else {
        return;
    };
    let layout_scale = pdf
        .ui
        .layout()
        .map_or(refdesk_core::layout::PIXELS_PER_POINT_AT_100, |l| l.scale());
    let screen_scale = layout_scale * ctx.pixels_per_point();
    let size = info.page_sizes[page as usize];
    let scale_milli = capture_scale_milli(screen_scale, factor, region, size);
    launch(state, tab, page, region, scale_milli, ctx);
}

/// Captures a region the user dragged (SHOT-1). The rectangle is in page space. In a series the
/// whole capture goes onto the save line (SHOT-7).
pub fn capture_region(
    state: &mut AppState,
    tab: TabId,
    page: u32,
    rect: Rect,
    scale_milli: u32,
    series: bool,
    ctx: &egui::Context,
) {
    if series {
        launch_series(state, tab, page, rect, scale_milli, ctx);
    } else {
        launch(state, tab, page, rect, scale_milli, ctx);
    }
}

/// Starts the background thread of a capture.
fn launch(
    state: &mut AppState,
    tab: TabId,
    page: u32,
    region: Rect,
    scale_milli: u32,
    ctx: &egui::Context,
) {
    let save = SaveSpec::of(state);
    let line = state.capture.line.clone();
    let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc) else {
        return;
    };
    let params = JobParams {
        page,
        region,
        scale_milli,
        doc_name: document_name(doc.path()),
        can_save: save.is_some(),
        always_save: save.filter(|_| state.config.capture.always_save),
    };
    let clipboard: Arc<dyn Clipboard> = match &state.capture_clipboard {
        Some(clipboard) => Arc::clone(clipboard),
        None => Arc::new(SystemClipboard::new(ctx.clone())),
    };
    pdf.ui.capture.begin_job();
    let inbox = pdf.ui.capture.inbox();
    let doc = doc.clone();
    let thread_ctx = ctx.clone();
    let thread_inbox = inbox.clone();
    let spawned = std::thread::Builder::new()
        .name("capture".to_string())
        .spawn(move || {
            let event = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_job(&doc, clipboard.as_ref(), &params)
            }))
            .unwrap_or_else(|_| Event::Failed("internal error".to_string()));
            match (event, params.always_save) {
                (Event::Captured(mut shot), Some(save)) => {
                    shot.saving = true;
                    thread_inbox.post(Event::Captured(shot.clone()));
                    queue_save(&line, shot, save, thread_inbox, thread_ctx.clone());
                }
                (event, _) => thread_inbox.post(event),
            }
            thread_ctx.request_repaint();
        });
    if let Err(e) = spawned {
        inbox.post(Event::Failed(e.to_string()));
        ctx.request_repaint();
    }
}

/// Puts the save of `shot` on the save line; the outcome goes to `inbox` as [`Event::Saved`].
fn queue_save(line: &SaveLine, shot: Shot, save: SaveSpec, inbox: Inbox, ctx: egui::Context) {
    let id = shot.id;
    let (failed, failed_ctx) = (inbox.clone(), ctx.clone());
    let job: LineJob = Box::new(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let bytes = png_as(&shot.png.0, save.format, save.jpeg_quality)?;
            save_capture(
                &save.dir,
                &shot.doc_name,
                shot.page,
                shot.line,
                save.format,
                &bytes,
            )
            .map_err(|e| e.to_string())
        }))
        .unwrap_or_else(|_| Err("internal error".to_string()));
        inbox.post(Event::Saved { shot: id, result });
        ctx.request_repaint();
    });
    if let Err(e) = line.submit(job) {
        failed.post(Event::Saved {
            shot: id,
            result: Err(e),
        });
        failed_ctx.request_repaint();
    }
}

/// Puts a capture of a series on the save line: rendering, encoding and saving together, so the
/// sequence numbers follow the order of the drags (SHOT-7).
fn launch_series(
    state: &mut AppState,
    tab: TabId,
    page: u32,
    region: Rect,
    scale_milli: u32,
    ctx: &egui::Context,
) {
    let Some(save) = SaveSpec::of(state) else {
        return;
    };
    let line = state.capture.line.clone();
    let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) else {
        return;
    };
    let Some(doc) = state.docs.get(pdf.doc) else {
        return;
    };
    let doc = doc.clone();
    let doc_name = document_name(doc.path());
    pdf.ui.capture.begin_job();
    let inbox = pdf.ui.capture.inbox();
    let failed = inbox.clone();
    let thread_ctx = ctx.clone();
    let job: LineJob = Box::new(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_series_job(&doc, page, region, scale_milli, &doc_name, &save)
        }))
        .unwrap_or_else(|_| Err("internal error".to_string()));
        inbox.post(Event::SeriesSaved(result));
        thread_ctx.request_repaint();
    });
    if let Err(e) = line.submit(job) {
        failed.post(Event::SeriesSaved(Err(e)));
        ctx.request_repaint();
    }
}

/// The "Save" button of the notice: puts the last capture on the save line, in the format and
/// folder in effect now.
pub fn save(state: &mut AppState, tab: TabId, ctx: &egui::Context) {
    let Some(save) = SaveSpec::of(state) else {
        return;
    };
    let line = state.capture.line.clone();
    let Some(Tab::Pdf(pdf)) = state.tabs.get_mut(tab) else {
        return;
    };
    let Some(shot) = pdf.ui.capture.begin_save() else {
        return;
    };
    let inbox = pdf.ui.capture.inbox();
    queue_save(&line, shot, save, inbox, ctx.clone());
    ctx.request_repaint();
}

/// "Capture Format ▸" (SHOT-8): remembers the format in `prefs.json` and says so in the status
/// bar.
pub fn set_format(state: &mut AppState, format: CaptureFormat, ctx: &egui::Context) {
    state.prefs.capture_format = Some(format);
    save_prefs(state);
    let text = tr("status.capture_format").replace("{}", format_name(format));
    crate::action::dispatch(state, Action::ShowNotice(text), ctx);
}

/// The name of a format in the menu.
pub fn format_name(format: CaptureFormat) -> &'static str {
    match format {
        CaptureFormat::Png => "PNG",
        CaptureFormat::Jpeg => "JPEG",
    }
}

/// The capture folder in effect; `None` without a place to save.
pub fn capture_dir(state: &AppState) -> Option<PathBuf> {
    let paths = state.paths.as_ref()?;
    Some(refdesk_core::effective_capture_dir(
        &state.prefs,
        &state.config,
        paths,
    ))
}

/// "Choose Capture Folder…" (SHOT-10): the folder chooser on a thread of its own (R-1),
/// starting in the capture folder. The folder picked comes back as [`Action::SetCaptureDir`].
pub fn pick_folder(state: &mut AppState, ctx: &egui::Context) {
    let Some(start) = capture_dir(state) else {
        return;
    };
    let picking = Arc::clone(&state.capture.picking);
    if picking.swap(true, Ordering::SeqCst) {
        return; // One chooser at a time.
    }
    let done = Arc::clone(&picking);
    let spawned = state.capture.spawn("capture-folder", ctx, move |desktop| {
        let picked = desktop.pick_folder(tr("dialog.capture_folder_title"), &start);
        done.store(false, Ordering::SeqCst);
        picked.map(Action::SetCaptureDir).into_iter().collect()
    });
    if let Err(e) = spawned {
        picking.store(false, Ordering::SeqCst);
        log::error!("could not start the folder dialog thread: {e}");
    }
}

/// A capture folder was picked: remembered in `prefs.json`, said in the status bar.
pub fn set_dir(state: &mut AppState, dir: PathBuf, ctx: &egui::Context) {
    let text = tr("status.capture_folder").replace("{}", &dir.display().to_string());
    state.prefs.capture_dir = Some(dir);
    save_prefs(state);
    crate::action::dispatch(state, Action::ShowNotice(text), ctx);
}

/// "Open Capture Folder" (SHOT-10): makes the folder when it is missing and shows it in the file
/// manager, on a thread of its own. A failure is told in the status bar.
pub fn open_folder(state: &mut AppState, ctx: &egui::Context) {
    let Some(dir) = capture_dir(state) else {
        return;
    };
    let spawned = state.capture.spawn("capture-open", ctx, move |desktop| {
        let opened = std::fs::create_dir_all(&dir)
            .map_err(|e| e.to_string())
            .and_then(|()| desktop.open_folder(&dir));
        match opened {
            Ok(()) => Vec::new(),
            Err(e) => {
                log::warn!("could not open {}: {e}", dir.display());
                vec![Action::ShowNotice(
                    tr("status.capture_folder_failed").replace("{}", &e),
                )]
            }
        }
    });
    if let Err(e) = spawned {
        let text = tr("status.capture_folder_failed").replace("{}", &e.to_string());
        crate::action::dispatch(state, Action::ShowNotice(text), ctx);
    }
}

/// Writes `prefs.json` when there is a place for it; a failure is only logged.
fn save_prefs(state: &AppState) {
    if let Some(paths) = &state.paths
        && let Err(err) = state.prefs.save(&paths.prefs_file())
    {
        log::warn!("could not save {}: {err}", paths.prefs_file().display());
    }
}

// ------------------------------------------------------------------------------------------------
// The view
// ------------------------------------------------------------------------------------------------

fn viewport_pos(view_rect: egui::Rect, pos: egui::Pos2) -> Point {
    let v = pos - view_rect.min;
    Point::new(v.x, v.y)
}

impl CaptureState {
    /// Reads this frame's input for the capture mode. Returns true when the mode was on, in which
    /// case the pointer events are taken away from the rest of the view: no text is selected and
    /// no link is followed.
    ///
    /// A press on the page starts the rectangle, the release captures it (an action is queued),
    /// Esc or a right click cancels, and so does the view losing the focus.
    #[allow(clippy::too_many_arguments)]
    pub fn input(
        &mut self,
        ui: &Ui,
        response: &egui::Response,
        view_rect: egui::Rect,
        focused: bool,
        layout: &PageLayout,
        scroll: Point,
        tab: TabId,
        queue: &mut Vec<Action>,
    ) -> bool {
        if !self.is_active() {
            return false;
        }
        if !focused {
            self.cancel();
            return false;
        }
        let escape = !ui.ctx().text_edit_focused()
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if escape {
            self.cancel();
        }
        let screen_scale = layout.scale() * ui.ctx().pixels_per_point();
        let events = ui.input(|i| i.events.clone());
        for event in events {
            if !self.is_active() {
                break;
            }
            match event {
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    ..
                } if response.hovered() && view_rect.contains(pos) => {
                    let vp = viewport_pos(view_rect, pos);
                    if let Some(hit) = selection::locate(layout, scroll, vp) {
                        self.press(hit.loc, vp);
                    }
                }
                egui::Event::PointerMoved(pos) => self.drag(viewport_pos(view_rect, pos)),
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    ..
                } => {
                    let vp = viewport_pos(view_rect, pos);
                    let series = self.series;
                    if let Released::Region(region) = self.release(layout, scroll, vp) {
                        let scale_milli = self.scale_milli(layout, screen_scale, &region);
                        queue.push(Action::CaptureRegion {
                            tab,
                            page: region.page,
                            rect: region.rect,
                            scale_milli,
                            series,
                        });
                    }
                }
                egui::Event::PointerButton {
                    pos,
                    button: PointerButton::Secondary,
                    pressed: true,
                    ..
                } if view_rect.contains(pos) => self.cancel(),
                _ => {}
            }
        }
        if matches!(self.mode, Mode::Dragging { .. }) {
            // The pointer may be still while the view scrolls under it.
            if let Some(pos) = ui.input(|i| i.pointer.latest_pos()) {
                self.drag(viewport_pos(view_rect, pos));
            }
            // The release happened where this view saw no event (another window had the pointer).
            // The drag is lost; a series stays on.
            if !ui.input(|i| i.pointer.primary_down()) {
                self.after_drag();
            }
        }
        ui.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::PointerButton { .. } | egui::Event::PointerMoved(_)
                )
            });
        });
        true
    }

    /// Draws the capture mode: the hint above the view, the dimmed surroundings of the rectangle,
    /// the rectangle and the size of the image it makes. Sets the crosshair cursor.
    pub fn paint(
        &self,
        ui: &Ui,
        view_rect: egui::Rect,
        hovered: bool,
        layout: &PageLayout,
        scroll: Point,
    ) {
        if !self.is_active() {
            return;
        }
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let painter = ui.painter_at(view_rect);
        if let Some(region) = self.dragged_region(layout, scroll) {
            let r = egui::Rect::from_min_max(
                view_rect.min + egui::vec2(region.screen.x0, region.screen.y0),
                view_rect.min + egui::vec2(region.screen.x1, region.screen.y1),
            );
            let dim = Color32::from_black_alpha(110);
            let all = view_rect;
            // Four bands around the rectangle.
            for band in [
                egui::Rect::from_min_max(all.min, egui::pos2(all.max.x, r.min.y)),
                egui::Rect::from_min_max(egui::pos2(all.min.x, r.max.y), all.max),
                egui::Rect::from_min_max(
                    egui::pos2(all.min.x, r.min.y),
                    egui::pos2(r.min.x, r.max.y),
                ),
                egui::Rect::from_min_max(
                    egui::pos2(r.max.x, r.min.y),
                    egui::pos2(all.max.x, r.max.y),
                ),
            ] {
                if band.is_positive() {
                    painter.rect_filled(band, 0.0, dim);
                }
            }
            painter.rect_stroke(
                r,
                0.0,
                Stroke::new(1.5, Color32::from_rgb(90, 170, 255)),
                StrokeKind::Outside,
            );
            let screen_scale = layout.scale() * ui.ctx().pixels_per_point();
            let (w, h) = pixel_size(region.rect, self.scale_milli(layout, screen_scale, &region));
            let label = tr("shot.size")
                .replace("{w}", &w.to_string())
                .replace("{h}", &h.to_string());
            paint_label(
                &painter,
                view_rect,
                r.right_bottom() + egui::vec2(6.0, 6.0),
                &label,
            );
        }
        let hint = if self.series {
            series_banner_text(self.series_saved)
        } else {
            tr("shot.hint").to_string()
        };
        let hint = painter.layout_no_wrap(hint, egui::FontId::proportional(14.0), Color32::WHITE);
        let pad = egui::vec2(12.0, 6.0);
        let size = hint.size() + pad * 2.0;
        let rect = egui::Rect::from_min_size(
            egui::pos2(view_rect.center().x - size.x / 2.0, view_rect.min.y + 12.0),
            size,
        );
        painter.rect_filled(rect, 6.0, Color32::from_black_alpha(210));
        painter.galley(rect.min + pad, hint, Color32::WHITE);
    }

    /// Takes in what the capture threads reported and shows the notice at the bottom of the view:
    /// "captured" with a Save button, an error, or "capturing" while a job runs. A click on Save
    /// queues [`Action::SaveCapture`].
    pub fn show_notice(
        &mut self,
        ui: &Ui,
        view_rect: egui::Rect,
        now: f64,
        tab: TabId,
        queue: &mut Vec<Action>,
    ) {
        if let Some(left) = self.poll(now) {
            ui.ctx().request_repaint_after(left);
        }
        let working = self.notice.is_none() && self.pending > 0;
        let (text, savable, saving) = match self.notice() {
            Some(notice) => {
                let (savable, saving) = match notice {
                    Notice::Captured(shot) => (
                        shot.can_save && !matches!(shot.saved, Some(Ok(_))),
                        shot.saving,
                    ),
                    Notice::Failed(_) | Notice::SeriesSaved(_) | Notice::SeriesFailed(_) => {
                        (false, false)
                    }
                };
                (notice_text(notice), savable, saving)
            }
            None if working => (tr("shot.working").to_string(), false, false),
            None => return,
        };
        let id = ui.scope_id().with(("capture_notice", tab));
        let max_width = (view_rect.width() - 32.0).max(120.0);
        let mut save_clicked = false;
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(egui::pos2(view_rect.center().x, view_rect.max.y - 16.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(max_width);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(text);
                        if saving {
                            ui.label(tr("shot.saving"));
                        } else if savable {
                            save_clicked = ui.button(tr("shot.save")).clicked();
                        }
                    });
                });
            });
        if save_clicked {
            queue.push(Action::SaveCapture(tab));
        }
    }
}

/// Draws a small label with a dark background at `at`, moved so that it stays inside `view_rect`.
fn paint_label(painter: &egui::Painter, view_rect: egui::Rect, at: egui::Pos2, text: &str) {
    let galley = painter.layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(13.0),
        Color32::WHITE,
    );
    let pad = egui::vec2(6.0, 3.0);
    let size = galley.size() + pad * 2.0;
    let min = egui::pos2(
        at.x.min(view_rect.max.x - size.x).max(view_rect.min.x),
        at.y.min(view_rect.max.y - size.y).max(view_rect.min.y),
    );
    let rect = egui::Rect::from_min_size(min, size);
    painter.rect_filled(rect, 4.0, Color32::from_black_alpha(210));
    painter.galley(rect.min + pad, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests;
