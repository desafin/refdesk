use super::*;

fn key(page: u32, scale_milli: u32, generation: u32) -> RenderKey {
    RenderKey {
        page,
        scale_milli,
        generation,
    }
}

/// A texture of `n` bytes (1 x n/4 pixels).
fn size_for(bytes: usize) -> [u32; 2] {
    [1, (bytes / 4) as u32]
}

fn docs() -> (DocId, DocId) {
    (DocId::for_test(1), DocId::for_test(2))
}

#[test]
fn insert_then_get_exact() {
    let (a, b) = docs();
    let mut c: Cache<&str> = Cache::new(1000);
    c.insert_handle(a, key(0, 1000, 0), "a0", [2, 3]);
    assert_eq!(c.get(a, key(0, 1000, 0)), Some(&"a0"));
    assert_eq!(c.get(a, key(0, 1001, 0)), None);
    assert_eq!(c.get(b, key(0, 1000, 0)), None);
    assert_eq!(c.bytes(), 24);
    // Replacing a key does not count its bytes twice.
    c.insert_handle(a, key(0, 1000, 0), "a0'", [2, 3]);
    assert_eq!(c.bytes(), 24);
    assert_eq!(c.len(), 1);
}

#[test]
fn nearest_scale_is_chosen_by_ratio_within_page_and_generation() {
    let (a, b) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.insert_handle(a, key(3, 500, 0), "half", [1, 1]);
    c.insert_handle(a, key(3, 2000, 0), "double", [1, 1]);
    c.insert_handle(a, key(3, 1300, 1), "other generation", [1, 1]);
    c.insert_handle(a, key(4, 1300, 0), "other page", [1, 1]);
    c.insert_handle(b, key(3, 1300, 0), "other doc", [1, 1]);

    assert_eq!(c.nearest(a, 3, 0, 1300), Some(&"double"));
    assert_eq!(c.nearest(a, 3, 0, 700), Some(&"half"));
    // Equal ratio (x2 and /2): the sharper one wins.
    assert_eq!(c.nearest(a, 3, 0, 1000), Some(&"double"));
    assert_eq!(c.nearest(a, 3, 1, 9999), Some(&"other generation"));
    assert_eq!(c.nearest(a, 3, 2, 1000), None);
    assert_eq!(c.nearest(a, 5, 0, 1000), None);
}

#[test]
fn pick_prefers_exact_then_nearest_then_blank() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Blank);
    c.insert_handle(a, key(0, 1500, 0), "near", [1, 1]);
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Stretched(&"near"));
    c.insert_handle(a, key(0, 1000, 0), "exact", [1, 1]);
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Exact(&"exact"));
    // Another generation is never used.
    assert_eq!(c.pick(a, key(0, 1000, 1)), Pick::Blank);
}

#[test]
fn over_budget_evicts_least_recently_used_first() {
    let (a, _) = docs();
    let mut c: Cache<u32> = Cache::new(300);
    for page in 0..3 {
        c.insert_handle(a, key(page, 1000, 0), page, size_for(100));
        c.begin_frame();
    }
    // Page 0 is used again: page 1 becomes the oldest.
    assert!(c.get(a, key(0, 1000, 0)).is_some());
    c.begin_frame();
    c.insert_handle(a, key(3, 1000, 0), 3, size_for(100));
    c.begin_frame();
    assert_eq!(c.bytes(), 300);
    assert!(!c.contains(a, key(1, 1000, 0)), "the oldest went first");
    for page in [0, 2, 3] {
        assert!(c.contains(a, key(page, 1000, 0)), "page {page} stays");
    }
}

#[test]
fn textures_used_this_frame_are_never_evicted() {
    let (a, _) = docs();
    let mut c: Cache<u32> = Cache::new(100);
    c.insert_handle(a, key(0, 1000, 0), 0, size_for(100));
    c.begin_frame();
    c.insert_handle(a, key(1, 1000, 0), 1, size_for(100));
    c.insert_handle(a, key(2, 1000, 0), 2, size_for(100));
    assert!(c.get(a, key(0, 1000, 0)).is_some());
    // All three were used in this frame: nothing can go, the cache stays over budget.
    c.trim();
    assert_eq!(c.len(), 3);
    // Next frame only page 2 is drawn: the others go.
    c.begin_frame();
    assert!(c.get(a, key(2, 1000, 0)).is_some());
    c.trim();
    assert_eq!(c.len(), 1);
    assert!(c.contains(a, key(2, 1000, 0)));
    assert_eq!(c.bytes(), 100);
}

#[test]
fn closed_documents_and_old_generations_are_dropped() {
    let (a, b) = docs();
    let mut c: Cache<u32> = Cache::new(usize::MAX);
    c.insert_handle(a, key(0, 1000, 0), 0, size_for(40));
    c.insert_handle(a, key(0, 1000, 1), 1, size_for(40));
    c.insert_handle(b, key(0, 1000, 0), 2, size_for(40));

    c.retain_generation(a, 1);
    assert!(!c.contains(a, key(0, 1000, 0)));
    assert!(c.contains(a, key(0, 1000, 1)));
    assert!(
        c.contains(b, key(0, 1000, 0)),
        "other documents keep theirs"
    );

    c.retain_docs(|d| d == b);
    assert_eq!(c.len(), 1);
    assert!(c.contains(b, key(0, 1000, 0)));
    assert_eq!(c.bytes(), 40);
}

/// A rendered page of `w` x `h` white pixels.
fn rendered(key: RenderKey, w: u32, h: u32) -> RenderedPage {
    RenderedPage {
        key,
        colors: PageColors::Original,
        width: w,
        height: h,
        rgb: vec![255; (w * h * 3) as usize],
    }
}

#[test]
fn previews_survive_budget_pressure_and_are_not_counted_in_it() {
    let (a, _) = docs();
    let mut c: Cache<u32> = Cache::new(100);
    c.set_preview_scale(a, 0, 300);
    for page in 0..5 {
        c.insert_handle(a, key(page, 300, 0), page, size_for(400));
    }
    assert_eq!(c.preview_count(a), 5);
    assert_eq!(c.preview_bytes(), 2000);
    assert_eq!(c.bytes(), 0, "previews are outside the sharp budget");
    // Sharp textures far over the budget: only sharp ones are evicted.
    for page in 0..5 {
        c.insert_handle(a, key(page, 1000, 0), 10 + page, size_for(100));
    }
    assert_eq!(c.bytes(), 500);
    for _ in 0..3 {
        c.begin_frame();
    }
    assert!(c.bytes() <= 100);
    assert_eq!(c.preview_count(a), 5);
    assert_eq!(c.preview_bytes(), 2000);
    for page in 0..5 {
        assert!(c.has_preview(a, key(page, 300, 0)));
        assert!(c.contains(a, key(page, 300, 0)));
    }
}

#[test]
fn a_new_preview_scale_replaces_previews_page_by_page() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.set_preview_scale(a, 0, 300);
    c.insert_handle(a, key(0, 300, 0), "old0", size_for(40));
    c.insert_handle(a, key(1, 300, 0), "old1", size_for(40));
    c.set_preview_scale(a, 0, 200);
    // The old previews still draw until replaced.
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Stretched(&"old0"));
    assert!(!c.has_preview(a, key(0, 200, 0)));
    c.insert_handle(a, key(0, 200, 0), "new0", size_for(20));
    assert_eq!(c.preview_count(a), 2);
    assert_eq!(c.preview_bytes(), 60);
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Stretched(&"new0"));
    assert_eq!(c.bytes(), 0);
}

#[test]
fn previews_go_with_their_document_and_generation() {
    let (a, b) = docs();
    let mut c: Cache<u32> = Cache::new(usize::MAX);
    c.set_preview_scale(a, 0, 300);
    c.set_preview_scale(b, 0, 300);
    c.insert_handle(a, key(0, 300, 0), 0, size_for(40));
    c.insert_handle(b, key(0, 300, 0), 1, size_for(40));
    c.queue(a, rendered(key(1, 300, 0), 1, 1));

    // A reload of `a`: its previews, its preview scale and its queued pages go.
    c.retain_generation(a, 1);
    assert_eq!(c.preview_count(a), 0);
    assert_eq!(c.pending_keys(a).count(), 0);
    assert_eq!(c.preview_count(b), 1);
    // Without a preview scale for generation 1 nothing counts as a preview yet.
    c.insert_handle(a, key(0, 300, 1), 2, size_for(40));
    assert_eq!(c.preview_count(a), 0);
    assert_eq!(c.bytes(), 40);

    // Closing `b`.
    c.queue(b, rendered(key(1, 300, 0), 1, 1));
    c.retain_docs(|d| d == a);
    assert_eq!(c.preview_count(b), 0);
    assert_eq!(c.preview_bytes(), 0);
    assert!(!c.has_pending());
}

#[test]
fn nearest_falls_back_to_the_preview() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.set_preview_scale(a, 0, 300);
    c.insert_handle(a, key(4, 300, 0), "preview", [1, 1]);
    assert_eq!(c.nearest(a, 4, 0, 2000), Some(&"preview"));
    assert_eq!(c.pick(a, key(4, 2000, 0)), Pick::Stretched(&"preview"));
    assert_eq!(c.pick(a, key(4, 300, 0)), Pick::Exact(&"preview"));
    assert_eq!(c.nearest(a, 4, 1, 2000), None, "other generation");
    // A sharp texture closer to the wanted scale wins over the preview.
    c.insert_handle(a, key(4, 1500, 0), "sharp", [1, 1]);
    assert_eq!(c.nearest(a, 4, 0, 2000), Some(&"sharp"));
    // Once it is evicted the preview is used again.
    c.remove((a, key(4, 1500, 0)));
    assert_eq!(c.nearest(a, 4, 0, 2000), Some(&"preview"));
}

#[test]
fn uploads_are_limited_per_frame_and_sharp_pages_go_first() {
    let (a, _) = docs();
    let mut c: Cache<u32> = Cache::new(usize::MAX);
    c.set_preview_scale(a, 0, 300);
    for page in 0..4 {
        c.queue(a, rendered(key(page, 300, 0), 10, 10)); // 400 bytes each
    }
    c.queue(a, rendered(key(9, 1000, 0), 10, 10));
    let first = c.take_uploads(800);
    let keys: Vec<RenderKey> = first.iter().map(|(_, p)| p.key).collect();
    assert_eq!(keys, vec![key(9, 1000, 0), key(0, 300, 0)]);
    assert_eq!(c.pending_keys(a).count(), 3);
    // A page larger than the limit still goes, alone.
    assert_eq!(c.take_uploads(1).len(), 1);
    assert_eq!(c.take_uploads(usize::MAX).len(), 2);
    assert!(!c.has_pending());
}

/// A rendered page in `colors`.
fn rendered_in(key: RenderKey, colors: PageColors) -> RenderedPage {
    RenderedPage {
        colors,
        ..rendered(key, 1, 1)
    }
}

#[test]
fn only_textures_in_the_current_colours_are_exact() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    assert_eq!(c.page_colors(), PageColors::Original);
    c.insert_handle(a, key(0, 1000, 0), "light", [1, 1]);
    c.set_page_colors(PageColors::Dark);
    // The light texture is no longer exact, so the view asks for a dark one ...
    assert!(!c.contains(a, key(0, 1000, 0)));
    assert_eq!(c.get(a, key(0, 1000, 0)), None);
    // ... and draws the light one until it comes (VIEW-3: never an empty page).
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Stretched(&"light"));
    assert!(c.insert_colored(a, key(0, 1000, 0), PageColors::Dark, "dark", [1, 1]));
    assert_eq!(c.pick(a, key(0, 1000, 0)), Pick::Exact(&"dark"));
    assert_eq!(c.len(), 1);
    assert_eq!(c.bytes(), 4);
}

#[test]
fn a_page_in_the_new_colours_drops_its_textures_in_the_old_ones() {
    let (a, b) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.insert_handle(a, key(0, 1000, 0), "a0 light", [1, 1]);
    c.insert_handle(a, key(0, 2000, 0), "a0 light sharp", [1, 1]);
    c.insert_handle(a, key(1, 1000, 0), "a1 light", [1, 1]);
    c.insert_handle(b, key(0, 1000, 0), "b0 light", [1, 1]);
    c.set_page_colors(PageColors::Dark);
    c.begin_frame();
    // A dark texture of page 0 at another scale arrives.
    c.insert_handle(a, key(0, 1500, 0), "a0 dark", [1, 1]);
    assert_eq!(c.len(), 3, "page 0's light textures went");
    assert_eq!(c.pick(a, key(0, 2000, 0)), Pick::Stretched(&"a0 dark"));
    // Other pages and documents keep theirs until their own dark ones come.
    assert_eq!(c.pick(a, key(1, 1000, 0)), Pick::Stretched(&"a1 light"));
    assert_eq!(c.pick(b, key(0, 1000, 0)), Pick::Stretched(&"b0 light"));
    // Back to light: the light textures are exact again, the dark one is a stand-in.
    c.set_page_colors(PageColors::Original);
    assert_eq!(c.pick(a, key(1, 1000, 0)), Pick::Exact(&"a1 light"));
    assert_eq!(c.pick(a, key(0, 1500, 0)), Pick::Stretched(&"a0 dark"));
}

#[test]
fn nearest_prefers_the_current_colours_over_a_closer_scale() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.insert_handle(a, key(0, 1000, 0), "light exact scale", [1, 1]);
    c.set_page_colors(PageColors::Dark);
    c.insert_handle(a, key(5, 1, 0), "unrelated", [1, 1]);
    c.set_preview_scale(a, 0, 300);
    c.insert_handle(a, key(0, 300, 0), "dark preview", [1, 1]);
    assert_eq!(c.nearest(a, 0, 0, 1000), Some(&"dark preview"));
}

#[test]
fn previews_in_old_colours_stay_until_replaced() {
    let (a, _) = docs();
    let mut c: Cache<&str> = Cache::new(usize::MAX);
    c.set_preview_scale(a, 0, 300);
    c.insert_handle(a, key(0, 300, 0), "light preview", [1, 1]);
    c.set_page_colors(PageColors::Dark);
    assert!(
        !c.has_preview(a, key(0, 300, 0)),
        "the preload must run again"
    );
    assert_eq!(c.preview_count(a), 1);
    assert_eq!(
        c.pick(a, key(0, 1000, 0)),
        Pick::Stretched(&"light preview")
    );
    // A dark sharp texture does not take the preview's place ...
    c.insert_handle(a, key(0, 1000, 0), "dark sharp", [1, 1]);
    assert_eq!(c.preview_count(a), 1);
    // ... a dark preview does.
    c.insert_handle(a, key(0, 300, 0), "dark preview", [1, 1]);
    assert!(c.has_preview(a, key(0, 300, 0)));
    assert_eq!(c.preview_count(a), 1);
    assert_eq!(c.preview_bytes(), 4);
}

#[test]
fn renders_in_old_colours_are_dropped_before_upload() {
    let (a, _) = docs();
    let mut c: Cache<u32> = Cache::new(usize::MAX);
    c.queue(a, rendered_in(key(0, 1000, 0), PageColors::Original));
    c.queue(a, rendered_in(key(1, 1000, 0), PageColors::Dark));
    c.set_page_colors(PageColors::Dark);
    let keys: Vec<RenderKey> = c.pending_keys(a).collect();
    assert_eq!(keys, vec![key(1, 1000, 0)]);
    let up = c.take_uploads(usize::MAX);
    assert_eq!(up.len(), 1);
    assert_eq!(up[0].1.colors, PageColors::Dark);
    assert!(!c.has_pending());
    // Inserting one in the wrong colours directly is refused too.
    assert!(!c.insert_colored(a, key(2, 1000, 0), PageColors::Original, 7, [1, 1]));
    assert_eq!(c.len(), 0);
}

#[test]
fn uploading_keeps_only_pages_in_the_current_colours() {
    let ctx = egui::Context::default();
    let (a, _) = docs();
    let mut c = TextureCache::new(usize::MAX);
    c.set_page_colors(PageColors::Dark);
    c.insert(&ctx, a, rendered_in(key(0, 1000, 0), PageColors::Original));
    assert!(!c.contains(a, key(0, 1000, 0)));
    c.insert(&ctx, a, rendered_in(key(0, 1000, 0), PageColors::Dark));
    assert!(c.contains(a, key(0, 1000, 0)));
}

#[test]
fn begin_frame_advances_the_frame() {
    let mut c: Cache<u32> = Cache::new(0);
    let f = c.frame();
    c.begin_frame();
    assert_eq!(c.frame(), f + 1);
}

#[test]
fn uploading_a_rendered_page_creates_a_texture() {
    let ctx = egui::Context::default();
    let (a, _) = docs();
    let mut c = TextureCache::new(usize::MAX);
    let k = key(0, 1000, 0);
    c.insert(
        &ctx,
        a,
        RenderedPage {
            key: k,
            colors: PageColors::Original,
            width: 2,
            height: 2,
            rgb: vec![255; 12],
        },
    );
    assert!(c.contains(a, k));
    assert_eq!(c.get(a, k).map(|t| t.size()), Some([2, 2]));
    // A malformed page is dropped, not a panic.
    c.insert(
        &ctx,
        a,
        RenderedPage {
            key: key(1, 1000, 0),
            colors: PageColors::Original,
            width: 2,
            height: 2,
            rgb: vec![255; 5],
        },
    );
    assert!(!c.contains(a, key(1, 1000, 0)));
}
