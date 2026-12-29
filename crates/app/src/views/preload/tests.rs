use super::*;

const A4: Size = Size { w: 595.0, h: 842.0 };

fn width_px(sizes: &[Size], scale_milli: u32) -> f32 {
    let widest = sizes.iter().map(|s| s.w).fold(0.0, f32::max);
    widest * scale_milli as f32 / 1000.0
}

#[test]
fn preview_width_follows_the_page_count() {
    let few = vec![A4; 30];
    let many = vec![A4; 660];
    let huge = vec![A4; 5000];
    let s30 = preview_scale_milli(&few, 1, 8192).expect("scale");
    let s660 = preview_scale_milli(&many, 1, 8192).expect("scale");
    let s5000 = preview_scale_milli(&huge, 1, 8192).expect("scale");
    // A few dozen pages: the upper limit.
    assert!((width_px(&few, s30) - PREVIEW_MAX_WIDTH).abs() < 1.0);
    // Hundreds of pages: in between.
    let w660 = width_px(&many, s660);
    assert!(
        w660 > PREVIEW_MIN_WIDTH + 50.0 && w660 < PREVIEW_MAX_WIDTH - 50.0,
        "{w660}"
    );
    // Thousands of pages: the lower limit.
    assert!((width_px(&huge, s5000) - PREVIEW_MIN_WIDTH).abs() < 1.0);
    // 660 A4 pages fit the 1 GB budget.
    let h = A4.h * s660 as f32 / 1000.0;
    assert!((w660 * h * 4.0 * 660.0) as usize <= GIB);
}

#[test]
fn more_open_documents_get_smaller_budgets() {
    assert_eq!(doc_budget(0), GIB);
    assert_eq!(doc_budget(1), GIB);
    assert_eq!(doc_budget(3), GIB);
    assert_eq!(doc_budget(4), 3 * GIB / 4);
    assert_eq!(doc_budget(12), GIB / 4);
    let pages = vec![A4; 660];
    let one = preview_scale_milli(&pages, 1, 8192).expect("scale");
    let six = preview_scale_milli(&pages, 6, 8192).expect("scale");
    let many = preview_scale_milli(&pages, 100, 8192).expect("scale");
    assert!(six < one, "{six} < {one}");
    assert!(many <= six);
    assert!(width_px(&pages, many) >= PREVIEW_MIN_WIDTH - 1.0);
}

#[test]
fn no_page_exceeds_the_texture_limit() {
    // A wide page among portrait ones, and a small texture limit.
    let mut sizes = vec![A4; 10];
    sizes.push(Size::new(3000.0, 400.0));
    let s = preview_scale_milli(&sizes, 1, 512).expect("scale");
    for p in &sizes {
        assert!(p.w.max(p.h) * s as f32 / 1000.0 <= 512.0, "{p:?} at {s}");
    }
    // A very tall page: the widest page alone would allow far more.
    let mut sizes = vec![Size::new(300.0, 400.0); 3];
    sizes.push(Size::new(300.0, 20000.0));
    let s = preview_scale_milli(&sizes, 1, 2048).expect("scale");
    for p in &sizes {
        assert!(p.w.max(p.h) * s as f32 / 1000.0 <= 2048.0, "{p:?} at {s}");
    }
}

#[test]
fn no_pages_means_no_preview() {
    assert_eq!(preview_scale_milli(&[], 1, 2048), None);
    assert_eq!(preview_width(&[], GIB), None);
    assert_eq!(
        preview_scale_milli(&[Size::new(0.0, 0.0)], 1, 2048),
        None,
        "a page without size is not usable"
    );
    assert!(next_requests(0, 5, 48, |_| false).is_empty());
    assert_eq!(progress(0, |_| false), Progress { done: 0, total: 0 });
    assert!(progress(0, |_| false).is_complete());
}

#[test]
fn requests_start_at_the_interest_page_and_spread_out() {
    assert_eq!(
        next_requests(100, 50, 5, |_| false),
        vec![50, 51, 49, 52, 48]
    );
    // At the start and end of the document only one side is left.
    assert_eq!(next_requests(10, 0, 4, |_| false), vec![0, 1, 2, 3]);
    assert_eq!(next_requests(10, 9, 3, |_| false), vec![9, 8, 7]);
    // An interest page past the end counts as the last page.
    assert_eq!(next_requests(10, 99, 2, |_| false), vec![9, 8]);
    // At most the batch size.
    assert_eq!(next_requests(1000, 0, PRELOAD_BATCH, |_| false).len(), 48);
}

#[test]
fn requests_skip_done_and_failed_pages_and_end_empty() {
    let done: HashSet<u32> = [50, 51, 49].into_iter().collect();
    let failed: HashSet<u32> = [52].into_iter().collect();
    let is_done = |p: u32| done.contains(&p) || failed.contains(&p);
    assert_eq!(next_requests(100, 50, 3, is_done), vec![48, 53, 47]);
    let p = progress(100, is_done);
    assert_eq!(
        p,
        Progress {
            done: 4,
            total: 100
        }
    );
    assert!(!p.is_complete());

    // Everything done (some of it failed): nothing more to ask, and complete.
    let failed: HashSet<u32> = [7].into_iter().collect();
    let all = |p: u32| p != 7 || failed.contains(&p);
    assert!(next_requests(10, 3, 48, all).is_empty());
    assert!(progress(10, all).is_complete());
}

#[test]
fn only_ready_documents_are_planned() {
    let none = |_| false;
    assert!(plan_doc(&DocStatus::Loading, None, 0, none).is_none());
    assert!(plan_doc(&DocStatus::NeedsPassword, None, 0, none).is_none());
    assert!(plan_doc(&DocStatus::Failed("x".into()), Some(3), 0, none).is_none());
    let (requests, p) = plan_doc(&DocStatus::Ready, Some(3), 1, none).expect("plan");
    assert_eq!(requests, vec![1, 2, 0]);
    assert_eq!(p, Progress { done: 0, total: 3 });
    let (requests, p) = plan_doc(&DocStatus::Ready, Some(3), 1, |_| true).expect("plan");
    assert!(requests.is_empty());
    assert!(p.is_complete());
}

#[test]
fn the_focused_view_decides_the_interest_page() {
    assert_eq!(interest_page([]), 0);
    assert_eq!(interest_page([(false, 7)]), 7);
    assert_eq!(interest_page([(false, 7), (true, 30), (false, 2)]), 30);
    assert_eq!(interest_page([(false, 7), (false, 2)]), 7);
}
