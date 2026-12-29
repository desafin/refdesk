use super::*;

const VIEW: Size = Size {
    w: 1000.0,
    h: 800.0,
};

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

fn request(title: &str) -> PinRequest {
    PinRequest {
        title: title.to_owned(),
        dest: Location::new(2, 72.0, 300.0),
        top: 284.0,
        rect: Rect::new(100.0, 100.0, 500.0, 340.0),
        view: VIEW,
    }
}

#[test]
fn a_fifth_pin_closes_the_oldest() {
    let mut p = PinnedPreviews::default();
    for i in 0..4 {
        p.pin(request(&format!("p{i}")));
    }
    assert_eq!(p.len(), 4);
    p.pin(request("p4"));
    assert_eq!(p.len(), MAX_PINNED);
    let titles: Vec<&str> = p.items().iter().map(|x| x.title.as_str()).collect();
    assert_eq!(titles, vec!["p1", "p2", "p3", "p4"]);
    // Ids stay distinct after the drop.
    let mut ids: Vec<u64> = p.items().iter().map(|x| x.id).collect();
    ids.dedup();
    assert_eq!(ids.len(), 4);
    // A copy of the view starts without them.
    assert!(p.clone().is_empty());
    p.close_all();
    assert!(p.is_empty());
}

#[test]
fn a_pin_starts_where_the_popup_was_and_shows_the_same_place() {
    let mut p = PinnedPreviews::default();
    p.pin(request("x"));
    let x = &p.items()[0];
    assert_eq!(x.frac, Rect::new(0.1, 0.125, 0.5, 0.425));
    assert_eq!(x.anchor, Location::new(2, 0.0, 284.0));
    // Not scrolled: "Go there" goes to the destination itself.
    assert_eq!(x.go_target(), Location::new(2, 72.0, 300.0));
    let mut y = x.clone();
    y.anchor = Location::new(3, 0.0, 40.0);
    assert_eq!(y.go_target(), Location::new(3, 0.0, 40.0));
}

#[test]
fn moving_keeps_the_window_inside_the_view() {
    let r = Rect::new(100.0, 100.0, 400.0, 300.0);
    let m = moved(r, 50.0, -20.0, VIEW);
    assert_eq!(m, Rect::new(150.0, 80.0, 450.0, 280.0));
    let m = moved(r, -500.0, -500.0, VIEW);
    assert_eq!(m, Rect::new(0.0, 0.0, 300.0, 200.0));
    let m = moved(r, 2000.0, 2000.0, VIEW);
    assert_eq!(m, Rect::new(700.0, 600.0, 1000.0, 800.0));
}

#[test]
fn resizing_stops_at_the_smallest_size_and_at_the_view_edge() {
    let r = Rect::new(100.0, 100.0, 400.0, 300.0);
    let s = resized(r, 100.0, 50.0, VIEW);
    assert_eq!(s, Rect::new(100.0, 100.0, 500.0, 350.0));
    let s = resized(r, -500.0, -500.0, VIEW);
    assert!(close(s.width(), MIN_W) && close(s.height(), MIN_H));
    assert_eq!((s.x0, s.y0), (100.0, 100.0));
    let s = resized(r, 5000.0, 5000.0, VIEW);
    assert_eq!(s, Rect::new(100.0, 100.0, 1000.0, 800.0));
}

#[test]
fn fractions_follow_a_resized_view() {
    let r = Rect::new(100.0, 100.0, 500.0, 340.0);
    let f = to_frac(r, VIEW);
    assert_eq!(from_frac(f, VIEW), r);
    // Twice as large a view: twice as large a window, at the same relative place.
    let big = from_frac(f, Size::new(2000.0, 1600.0));
    assert_eq!(big, Rect::new(200.0, 200.0, 1000.0, 680.0));
    // A small view: the window keeps its smallest size and stays inside.
    let small = from_frac(f, Size::new(400.0, 300.0));
    assert!(close(small.width(), MIN_W) && close(small.height(), MIN_H));
    assert!(small.x1 <= 400.0 && small.y1 <= 300.0);
    // A view smaller than the smallest window: as large as the view.
    let tiny = from_frac(f, Size::new(200.0, 100.0));
    assert_eq!(tiny, Rect::new(0.0, 0.0, 200.0, 100.0));
}

fn pages() -> Vec<Size> {
    vec![Size::new(612.0, 792.0); 4]
}

#[test]
fn markdown_pages_touch_in_a_pinned_preview_like_in_the_view() {
    use refdesk_core::DocKind;
    let sizes = pages();
    let area = Size::new(400.0, 300.0);
    let md = content_layout(&sizes, preview_gap(DocKind::Markdown), area, 1.0);
    assert_eq!(md.page_rect(1).y0, md.page_rect(0).y1);
    let pdf = content_layout(&sizes, preview_gap(DocKind::Pdf), area, 1.0);
    assert!(close(pdf.page_rect(1).y0 - pdf.page_rect(0).y1, PAGE_GAP));
}

#[test]
fn the_content_scrolls_through_the_pages_and_stops_at_both_ends() {
    let sizes = pages();
    let area = Size::new(400.0, 300.0);
    let layout = content_layout(&sizes, PAGE_GAP, area, 1.0);
    // The page is as wide as the area.
    assert!(close(layout.page_rect(0).width(), 400.0));
    let start = Location::new(1, 0.0, 700.0);
    // Down past the bottom of page 2: on to page 3.
    let a = scrolled(&layout, start, Point::new(0.0, 200.0), area);
    assert_eq!(a.page, 2);
    // Far up: the start of the document.
    let top = scrolled(&layout, start, Point::new(0.0, -1e6), area);
    assert_eq!(top.page, 0);
    assert!(close(top.y, 0.0));
    // Far down: the bottom of the last page is at the bottom of the area, no further.
    let end = scrolled(&layout, start, Point::new(0.0, 1e6), area);
    let s = content_scroll(&layout, end, area);
    assert!(close(s.y, layout.max_scroll(area).y));
    assert_eq!(end.page, 3);
    let again = scrolled(&layout, end, Point::new(0.0, 500.0), area);
    assert_eq!(again, end);
}

#[test]
fn zooming_the_content_keeps_the_point_under_the_pointer() {
    let sizes = pages();
    let area = Size::new(400.0, 300.0);
    let anchor = Location::new(1, 0.0, 100.0);
    let pointer = Point::new(200.0, 150.0);
    let old = content_layout(&sizes, PAGE_GAP, area, 1.0);
    let s = content_scroll(&old, anchor, area);
    let under = anchor_at(&old, Point::new(s.x + pointer.x, s.y + pointer.y));
    let (a, z) = zoomed(&sizes, PAGE_GAP, area, anchor, 1.0, 2.0, pointer);
    assert!(close(z, 2.0));
    let new = content_layout(&sizes, PAGE_GAP, area, z);
    let s2 = content_scroll(&new, a, area);
    let p = new.content_pos(under);
    assert!(close(p.x - s2.x, pointer.x) && close(p.y - s2.y, pointer.y));
    // Limited.
    assert!(close(
        zoomed(&sizes, PAGE_GAP, area, anchor, 1.0, 100.0, pointer).1,
        MAX_ZOOM
    ));
    assert!(close(
        zoomed(&sizes, PAGE_GAP, area, anchor, 1.0, 0.01, pointer).1,
        MIN_ZOOM
    ));
}

#[test]
fn the_parts_of_the_window_do_not_overlap() {
    let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(300.0, 200.0));
    let p = parts(r, 60.0);
    assert!(close(p.header.height(), HEADER_HEIGHT));
    assert!(p.handle.max.x <= p.go.min.x && p.go.max.x <= p.close.min.x);
    assert!(close(p.close.max.x, r.max.x));
    assert!(close(p.content.min.y, p.header.max.y) && close(p.content.max.y, r.max.y));
    assert!(r.contains_rect(p.grip));
}
