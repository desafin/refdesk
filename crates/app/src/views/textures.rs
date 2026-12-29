//! The texture cache (`docs/ARCHITECTURE.md` §5.6).
//!
//! Rendered pages arrive from the document workers as RGB bytes (`poll_rendered`); `logic()`
//! queues them here and uploads them as textures, a bounded amount per frame; the PDF view draws
//! them. The cache owns the textures: core keeps no rendered pixels.
//!
//! Two layers (VIEW-10):
//! - **Previews**: every page of a document at one low scale per document (chosen by
//!   `views::preload`). Kept while the document is open, never evicted, counted apart from the
//!   budget. A render whose scale is the document's preview scale goes here.
//! - **Sharp**: everything else, under a byte budget with least-recently-used eviction.
//!
//! The bookkeeping (lookup, nearest scale, eviction) lives in [`Cache`], which is generic over
//! the texture handle so it is tested without egui. [`TextureCache`] is the egui instance.
//!
//! Page colours (VIEW-7): the cache holds the colours pages are drawn in now
//! ([`Cache::set_page_colors`]); `collect_rendered` hands them to every document, so requests
//! are made in them. Only a texture in those colours is "exact"; a texture in the previous
//! colours is still drawn (stretched) until the new one of its page arrives, so a change of
//! colours never shows an empty page (VIEW-3). When a page's texture in the new colours arrives,
//! that page's textures in other colours go, so the cache does not hold a page in both.

use std::collections::{HashMap, VecDeque};

use refdesk_core::{PageColors, RenderKey, RenderedPage};

use crate::state::{DocId, DocStore};

/// Default byte budget of the sharp layer: 2 GB (SPEC principle 2: memory is used generously).
pub const DEFAULT_BUDGET: usize = 2 * 1024 * 1024 * 1024;

/// Most texture bytes uploaded in one frame; the rest waits for the next frame so a burst of
/// finished renders does not stall scrolling. At least one page is uploaded per frame.
/// Converting and uploading measured about 1 ms per 1.6 MB page on the target machine, so this
/// keeps a frame's upload work near 10 ms while a 1 GB preload still takes about a second.
pub const UPLOAD_BYTES_PER_FRAME: usize = 16 * 1024 * 1024;

/// Bytes a texture of this size occupies. egui keeps textures as RGBA.
pub fn texture_bytes(width: u32, height: u32) -> usize {
    width as usize * height as usize * 4
}

/// One cached texture.
#[derive(Clone, Debug)]
pub struct Entry<H> {
    /// The texture.
    pub handle: H,
    /// Bytes it occupies.
    pub bytes: usize,
    /// The frame it was last inserted or looked up in.
    pub last_used: u64,
    /// The colours it was rendered in.
    pub colors: PageColors,
}

/// One page's preview texture.
#[derive(Clone, Debug)]
struct Preview<H> {
    key: RenderKey,
    handle: H,
    bytes: usize,
    colors: PageColors,
}

/// A texture chosen for drawing a page.
#[derive(Debug, PartialEq, Eq)]
pub enum Pick<'a, H> {
    /// Rendered at exactly the requested scale.
    Exact(&'a H),
    /// Rendered at another scale; it must be stretched to the page rectangle.
    Stretched(&'a H),
    /// Nothing for this page: draw a white page.
    Blank,
}

/// Texture bookkeeping, generic over the texture handle `H`.
#[derive(Debug)]
pub struct Cache<H> {
    /// The sharp layer.
    entries: HashMap<(DocId, RenderKey), Entry<H>>,
    /// Bytes of the sharp layer.
    bytes: usize,
    budget: usize,
    frame: u64,
    /// The preview layer: one texture per page.
    previews: HashMap<(DocId, u32), Preview<H>>,
    /// Bytes of the preview layer.
    preview_bytes: usize,
    /// Each document's preview scale: (generation, scale_milli).
    preview_scales: HashMap<DocId, (u32, u32)>,
    /// Rendered pages waiting to be uploaded.
    pending: VecDeque<(DocId, RenderedPage)>,
    /// The colours pages are drawn in now.
    colors: PageColors,
    /// Sharp textures in other than the current colours may be held.
    mixed: bool,
}

impl<H> Cache<H> {
    /// An empty cache whose sharp layer keeps at most `budget` bytes (except textures used this
    /// frame).
    pub fn new(budget: usize) -> Cache<H> {
        Cache {
            entries: HashMap::new(),
            bytes: 0,
            budget,
            frame: 0,
            previews: HashMap::new(),
            preview_bytes: 0,
            preview_scales: HashMap::new(),
            pending: VecDeque::new(),
            colors: PageColors::Original,
            mixed: false,
        }
    }

    /// The colours pages are drawn (and requested) in now.
    pub fn page_colors(&self) -> PageColors {
        self.colors
    }

    /// Changes the colours pages are drawn in. Textures in other colours stay as stand-ins until
    /// their pages arrive in the new colours; pages waiting for upload in other colours are
    /// dropped when their turn comes.
    pub fn set_page_colors(&mut self, colors: PageColors) {
        if colors != self.colors {
            self.colors = colors;
            self.mixed = true;
        }
    }

    /// Ends the previous frame and starts a new one.
    ///
    /// First evicts down to the budget, sparing what the previous frame drew (or inserted);
    /// then advances the frame counter. Call once per frame before inserting new textures.
    pub fn begin_frame(&mut self) {
        self.trim();
        self.frame += 1;
        if self.mixed {
            let colors = self.colors;
            self.mixed = self.entries.values().any(|e| e.colors != colors);
        }
    }

    /// The current frame number.
    #[cfg(test)]
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Total bytes held by the sharp layer (previews are not counted).
    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Total bytes held by the preview layer.
    #[cfg(test)]
    pub fn preview_bytes(&self) -> usize {
        self.preview_bytes
    }

    /// Number of textures held by the sharp layer.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Number of preview textures held for `doc`.
    #[cfg(test)]
    pub fn preview_count(&self, doc: DocId) -> usize {
        self.previews.keys().filter(|(d, _)| *d == doc).count()
    }

    /// Sets the scale at which `doc`'s previews are rendered. Renders of that key arriving
    /// later go to the preview layer. Previews at an older scale stay until the new one of the
    /// same page replaces them, so changing the scale never leaves a page without a texture.
    pub fn set_preview_scale(&mut self, doc: DocId, generation: u32, scale_milli: u32) {
        self.preview_scales.insert(doc, (generation, scale_milli));
    }

    /// Whether `key` is the preview key of its page for `doc`.
    fn is_preview_key(&self, doc: DocId, key: RenderKey) -> bool {
        self.preview_scales.get(&doc) == Some(&(key.generation, key.scale_milli))
    }

    /// Whether the preview texture of this exact key, in the current colours, is held.
    pub fn has_preview(&self, doc: DocId, key: RenderKey) -> bool {
        self.previews
            .get(&(doc, key.page))
            .is_some_and(|p| p.key == key && p.colors == self.colors)
    }

    /// Whether a texture for exactly this key in the current colours is held, in either layer.
    /// Does not count as a use.
    pub fn contains(&self, doc: DocId, key: RenderKey) -> bool {
        self.entries
            .get(&(doc, key))
            .is_some_and(|e| e.colors == self.colors)
            || self.has_preview(doc, key)
    }

    /// Stores a texture in the current colours, replacing one with the same key. A key at the
    /// document's preview scale goes to the preview layer (replacing that page's preview);
    /// anything else to the sharp layer, where it counts as used in this frame.
    #[cfg(test)]
    pub fn insert_handle(&mut self, doc: DocId, key: RenderKey, handle: H, size: [u32; 2]) {
        self.insert_colored(doc, key, self.colors, handle, size);
    }

    /// [`Cache::insert_handle`] for a texture rendered in `colors`. A texture in other than the
    /// current colours is dropped (it was requested before the colours changed). The page's
    /// sharp textures in other colours go. Returns whether the texture was stored.
    pub fn insert_colored(
        &mut self,
        doc: DocId,
        key: RenderKey,
        colors: PageColors,
        handle: H,
        size: [u32; 2],
    ) -> bool {
        if colors != self.colors {
            return false;
        }
        self.drop_other_colors(doc, key.page);
        let bytes = texture_bytes(size[0], size[1]);
        if self.is_preview_key(doc, key) {
            let preview = Preview {
                key,
                handle,
                bytes,
                colors,
            };
            if let Some(old) = self.previews.insert((doc, key.page), preview) {
                self.preview_bytes -= old.bytes;
            }
            self.preview_bytes += bytes;
            return true;
        }
        let entry = Entry {
            handle,
            bytes,
            last_used: self.frame,
            colors,
        };
        if let Some(old) = self.entries.insert((doc, key), entry) {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        true
    }

    /// Drops the sharp textures of a page that are not in the current colours. (The page's
    /// preview in other colours stays until its replacement arrives: previews are what every
    /// page falls back to.)
    fn drop_other_colors(&mut self, doc: DocId, page: u32) {
        if !self.mixed {
            return;
        }
        let colors = self.colors;
        let old: Vec<_> = self
            .entries
            .iter()
            .filter(|((d, k), e)| *d == doc && k.page == page && e.colors != colors)
            .map(|(k, _)| *k)
            .collect();
        for key in old {
            self.remove(key);
        }
    }

    /// The texture for exactly this key in the current colours, from either layer. A sharp one
    /// is marked as used in this frame.
    pub fn get(&mut self, doc: DocId, key: RenderKey) -> Option<&H> {
        if !self.contains(doc, key) {
            return None;
        }
        self.get_any(doc, key)
    }

    /// The texture of this key in whatever colours, from either layer. A sharp one is marked as
    /// used in this frame.
    fn get_any(&mut self, doc: DocId, key: RenderKey) -> Option<&H> {
        let frame = self.frame;
        if let Some(e) = self.entries.get_mut(&(doc, key)) {
            e.last_used = frame;
            return Some(&e.handle);
        }
        self.previews
            .get(&(doc, key.page))
            .filter(|p| p.key == key)
            .map(|p| &p.handle)
    }

    /// The key of the texture of the same document, page and generation whose scale is closest
    /// to `scale_milli` (by ratio; on a tie the larger, sharper one), in either layer. A texture
    /// in the current colours is preferred over any in other colours. Does not count as a use.
    fn nearest_key(
        &self,
        doc: DocId,
        page: u32,
        generation: u32,
        scale_milli: u32,
    ) -> Option<RenderKey> {
        let target = f64::from(scale_milli.max(1)).ln();
        let distance = |k: &RenderKey| (f64::from(k.scale_milli.max(1)).ln() - target).abs();
        let current = self.colors;
        let preview = self
            .previews
            .get(&(doc, page))
            .map(|p| (p.key, p.colors))
            .filter(|(k, _)| k.generation == generation);
        self.entries
            .iter()
            .filter(|((d, k), _)| *d == doc && k.page == page && k.generation == generation)
            .map(|((_, k), e)| (*k, e.colors))
            .chain(preview)
            .min_by(|(a, ac), (b, bc)| {
                (*ac != current)
                    .cmp(&(*bc != current))
                    .then(distance(a).total_cmp(&distance(b)))
                    .then(b.scale_milli.cmp(&a.scale_milli))
            })
            .map(|(k, _)| k)
    }

    /// The texture of the same page and generation whose scale is closest to `scale_milli`,
    /// marked as used in this frame. With no sharp texture of the page, its preview.
    pub fn nearest(
        &mut self,
        doc: DocId,
        page: u32,
        generation: u32,
        scale_milli: u32,
    ) -> Option<&H> {
        let key = self.nearest_key(doc, page, generation, scale_milli)?;
        self.get_any(doc, key)
    }

    /// What to draw for a page wanted at `key`: the exact texture, else the nearest scale of the
    /// same page and generation, else nothing. The chosen texture is marked as used.
    pub fn pick(&mut self, doc: DocId, key: RenderKey) -> Pick<'_, H> {
        if self.contains(doc, key) {
            return self.get(doc, key).map_or(Pick::Blank, Pick::Exact);
        }
        self.nearest(doc, key.page, key.generation, key.scale_milli)
            .map_or(Pick::Blank, Pick::Stretched)
    }

    /// Evicts least recently used sharp textures until their total is within the budget.
    /// Textures used in the current frame are kept even when that leaves the cache over budget.
    /// Previews are never evicted.
    pub fn trim(&mut self) {
        if self.bytes <= self.budget {
            return;
        }
        let mut candidates: Vec<((DocId, RenderKey), u64)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.last_used < self.frame)
            .map(|(k, e)| (*k, e.last_used))
            .collect();
        candidates.sort_by_key(|(_, used)| *used);
        for (key, _) in candidates {
            if self.bytes <= self.budget {
                break;
            }
            self.remove(key);
        }
    }

    fn remove(&mut self, key: (DocId, RenderKey)) {
        if let Some(e) = self.entries.remove(&key) {
            self.bytes -= e.bytes;
        }
    }

    fn remove_previews(&mut self, gone: impl Fn(DocId, RenderKey) -> bool) {
        let keys: Vec<(DocId, u32)> = self
            .previews
            .iter()
            .filter(|((d, _), p)| gone(*d, p.key))
            .map(|(k, _)| *k)
            .collect();
        for k in keys {
            if let Some(p) = self.previews.remove(&k) {
                self.preview_bytes -= p.bytes;
            }
        }
    }

    /// Drops the textures (both layers) and pending uploads of documents for which `open` is
    /// false.
    pub fn retain_docs(&mut self, open: impl Fn(DocId) -> bool) {
        let gone: Vec<_> = self
            .entries
            .keys()
            .filter(|(d, _)| !open(*d))
            .copied()
            .collect();
        for key in gone {
            self.remove(key);
        }
        self.remove_previews(|d, _| !open(d));
        self.preview_scales.retain(|d, _| open(*d));
        self.pending.retain(|(d, _)| open(*d));
    }

    /// Drops the textures (both layers) and pending uploads of `doc` that belong to another
    /// generation (rule R-7).
    pub fn retain_generation(&mut self, doc: DocId, generation: u32) {
        let old: Vec<_> = self
            .entries
            .keys()
            .filter(|(d, k)| *d == doc && k.generation != generation)
            .copied()
            .collect();
        for key in old {
            self.remove(key);
        }
        self.remove_previews(|d, k| d == doc && k.generation != generation);
        if self
            .preview_scales
            .get(&doc)
            .is_some_and(|(g, _)| *g != generation)
        {
            self.preview_scales.remove(&doc);
        }
        self.pending
            .retain(|(d, p)| *d != doc || p.key.generation == generation);
    }

    /// Queues a rendered page for upload.
    pub fn queue(&mut self, doc: DocId, page: RenderedPage) {
        self.pending.push_back((doc, page));
    }

    /// The keys of `doc`'s rendered pages in the current colours that wait for upload.
    pub fn pending_keys(&self, doc: DocId) -> impl Iterator<Item = RenderKey> + '_ {
        self.pending
            .iter()
            .filter(move |(d, p)| *d == doc && p.colors == self.colors)
            .map(|(_, p)| p.key)
    }

    /// Takes the pending pages to upload this frame: sharp ones before previews (what the
    /// views wait for comes first), in arrival order, until `max_bytes` of texture is reached
    /// (always at least one page). The rest stays queued. Pages in other than the current
    /// colours are dropped.
    pub fn take_uploads(&mut self, max_bytes: usize) -> Vec<(DocId, RenderedPage)> {
        let colors = self.colors;
        let (mut sharp, previews): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|(_, p)| p.colors == colors)
            .partition(|(d, p)| !self.is_preview_key(*d, p.key));
        sharp.extend(previews);
        let mut out = Vec::new();
        let mut bytes = 0;
        while let Some((doc, page)) = sharp.pop_front() {
            if !out.is_empty() && bytes >= max_bytes {
                sharp.push_front((doc, page));
                break;
            }
            bytes += texture_bytes(page.width, page.height);
            out.push((doc, page));
        }
        self.pending = sharp;
        out
    }

    /// Whether rendered pages wait for upload.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

impl<H> Default for Cache<H> {
    fn default() -> Self {
        Cache::new(DEFAULT_BUDGET)
    }
}

/// The application's texture cache.
pub type TextureCache = Cache<egui::TextureHandle>;

impl Cache<egui::TextureHandle> {
    /// Uploads a rendered page as a texture.
    pub fn insert(&mut self, ctx: &egui::Context, doc: DocId, page: RenderedPage) {
        let (w, h) = (page.width, page.height);
        if page.rgb.len() != texture_bytes(w, h) / 4 * 3 {
            log::warn!(
                "dropping a rendered page with {} bytes for {w}x{h} pixels",
                page.rgb.len()
            );
            return;
        }
        if page.colors != self.page_colors() {
            // Requested before the colours changed: nobody wants it any more.
            return;
        }
        let image = egui::ColorImage::from_rgb([w as usize, h as usize], &page.rgb);
        let name = format!(
            "doc{doc:?}-p{}-s{}-g{}-{:?}",
            page.key.page, page.key.scale_milli, page.key.generation, page.colors
        );
        let handle = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
        self.insert_colored(doc, page.key, page.colors, handle, [w, h]);
    }
}

/// Takes the finished renders of every open document, drops the textures of closed documents
/// and of old generations, and uploads up to [`UPLOAD_BYTES_PER_FRAME`] of the queue. When more
/// is queued, asks for another frame. Also tells every document the page colours to request
/// in. Called from `logic()` once per frame.
pub fn collect_rendered(ctx: &egui::Context, docs: &DocStore, textures: &mut TextureCache) {
    textures.begin_frame();
    for (id, doc) in docs.iter() {
        doc.set_page_colors(textures.page_colors());
        if let Some(info) = doc.info() {
            textures.retain_generation(id, info.generation);
        }
        for page in doc.poll_rendered() {
            textures.queue(id, page);
        }
    }
    textures.retain_docs(|id| docs.get(id).is_some());
    for (doc, page) in textures.take_uploads(UPLOAD_BYTES_PER_FRAME) {
        textures.insert(ctx, doc, page);
    }
    if textures.has_pending() {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests;
