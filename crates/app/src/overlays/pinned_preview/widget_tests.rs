use super::*;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
use refdesk_core::testutil::TempPdf;

use crate::action::dispatch;
use crate::overlays::link_preview::tests::{Harness, LINK, document, hover_from, opened_document};

fn rig(stem: &str) -> (Harness, TabId, TempPdf) {
    let (mut h, tab, pdf) = opened_document(stem);
    h.accesskit = true;
    (h, tab, pdf)
}

fn pinned(h: &Harness, tab: TabId) -> &PinnedPreviews {
    &h.tab(tab).ui.links.pinned
}

fn parts_of(h: &Harness, tab: TabId) -> Vec<Parts> {
    screen_parts(&h.ctx, &h.tab(tab).ui, h.view_rect())
}

/// Opens the popup of the first link from the time `at` and presses its pin. Returns the
/// popup's rectangle.
fn pin_at(h: &mut Harness, tab: TabId, at: f64) -> egui::Rect {
    let pos = h.link_pos(tab, 0, LINK);
    hover_from(h, at, pos);
    h.frame_at(at + 0.4, Vec::new());
    h.frame_at(at + 0.45, Vec::new());
    assert!(h.is_open(tab));
    let (popup, _) = h.popup(tab).expect("popup");
    let header = egui::Rect::from_min_size(popup.min, vec2(popup.width(), HEADER_HEIGHT));
    assert!(h.has_node(Role::Button, tr("pin.button")), "{:?}", h.nodes);
    h.click_at(at + 0.5, link_preview::pin_rect(header).center());
    // (egui sizes a new area in its first frame without drawing it.)
    h.frame_at(at + 0.6, Vec::new());
    h.frame_at(at + 0.62, Vec::new());
    popup
}

#[test]
fn the_pin_turns_the_popup_into_a_preview_that_stays_after_the_pointer_leaves() {
    let (mut h, tab, _pdf) = rig("pin-stay");
    let popup = pin_at(&mut h, tab, 100.0);
    assert_eq!(pinned(&h, tab).len(), 1);
    assert!(!h.is_open(tab), "the popup became the pinned preview");
    let p = &pinned(&h, tab).items()[0];
    let title = crate::i18n::tr("link.page_title")
        .replace("{page}", "3")
        .replace("{title}", "7.3.2 Transitions");
    assert_eq!(p.title, title);
    assert_eq!(p.anchor.page, 2);
    // Where the popup was.
    let r = parts_of(&h, tab)[0].rect;
    assert!((r.min - popup.min).length() < 0.5 && (r.size() - popup.size()).length() < 0.5);
    // The pointer goes far away; time passes; the view scrolls, a key, a click: it stays.
    h.frame_at(101.0, vec![Event::PointerMoved(pos2(700.0, 560.0))]);
    h.frame_at(105.0, Vec::new());
    h.key_at(105.1, egui::Key::ArrowDown, Modifiers::NONE);
    h.click_at(105.2, pos2(700.0, 560.0));
    h.frame_at(106.0, Vec::new());
    assert_eq!(pinned(&h, tab).len(), 1);
    // Its title line and buttons are in the accessibility tree.
    assert!(h.drew(&title), "{:?}", h.drawn);
    let window = tr("pin.window").replace("{title}", &title);
    assert!(h.has_node(Role::Label, &window), "{:?}", h.nodes);
    assert!(h.has_node(Role::Button, tr("pin.go")));
    assert!(h.has_node(Role::Button, tr("pin.close")));
    assert!(h.has_node(Role::Button, tr("pin.resize")));
}

#[test]
fn the_wheel_over_it_scrolls_only_its_content() {
    let (mut h, tab, _pdf) = rig("pin-wheel");
    pin_at(&mut h, tab, 100.0);
    let before = pinned(&h, tab).items()[0].anchor;
    let view_scroll = h.tab(tab).ui.scroll();
    let inside = parts_of(&h, tab)[0].content.center();
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    h.frame_at(101.0, vec![Event::PointerMoved(inside), wheel]);
    for i in 1..30 {
        h.frame_at(101.0 + f64::from(i) / 60.0, Vec::new());
    }
    let after = pinned(&h, tab).items()[0].anchor;
    assert!(
        after.page > before.page || after.y > before.y + 10.0,
        "{before:?} -> {after:?}"
    );
    assert_eq!(h.tab(tab).ui.scroll(), view_scroll, "the view did not move");
    assert_eq!(pinned(&h, tab).len(), 1);
}

#[test]
fn go_there_jumps_to_the_destination_and_back_returns() {
    let (mut h, tab, _pdf) = rig("pin-go");
    pin_at(&mut h, tab, 100.0);
    let go = parts_of(&h, tab)[0].go.center();
    h.click_at(101.0, go);
    h.frame_at(101.1, Vec::new());
    let at = h.tab(tab).view.anchor;
    assert_eq!(at.page, 2);
    assert!(h.tab(tab).view.history.can_back());
    assert_eq!(pinned(&h, tab).len(), 1, "it stays pinned");
    dispatch(&mut h.state, Action::Back(tab), &h.ctx);
    h.frame_at(101.5, Vec::new());
    assert_eq!(h.tab(tab).view.anchor.page, 0);
}

#[test]
fn the_close_button_and_the_command_close_them() {
    let (mut h, tab, _pdf) = rig("pin-close");
    pin_at(&mut h, tab, 100.0);
    let close = parts_of(&h, tab)[0].close.center();
    h.click_at(101.0, close);
    h.frame_at(101.1, Vec::new());
    assert!(pinned(&h, tab).is_empty());

    let command = crate::commands::command("view.close_pinned").expect("command");
    assert!(command.run(&h.state).is_none(), "nothing to close");
    pin_at(&mut h, tab, 110.0);
    h.frame_at(111.0, vec![Event::PointerMoved(pos2(700.0, 560.0))]);
    pin_at(&mut h, tab, 120.0);
    assert_eq!(pinned(&h, tab).len(), 2);
    let action = command.run(&h.state).expect("possible");
    assert_eq!(action, Action::CloseAllPinned(tab));
    dispatch(&mut h.state, action, &h.ctx);
    assert!(pinned(&h, tab).is_empty());
}

fn drag(h: &mut Harness, at: f64, from: Pos2, to: Pos2) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame_at(at, vec![Event::PointerMoved(from), button(from, true)]);
    let mid = from + (to - from) / 2.0;
    h.frame_at(at + 0.02, vec![Event::PointerMoved(mid)]);
    h.frame_at(at + 0.04, vec![Event::PointerMoved(to)]);
    h.frame_at(at + 0.06, vec![button(to, false)]);
    h.frame_at(at + 0.08, Vec::new());
}

#[test]
fn the_title_line_moves_it_and_the_corner_resizes_it_within_the_view() {
    let (mut h, tab, _pdf) = rig("pin-move");
    pin_at(&mut h, tab, 100.0);
    let before = parts_of(&h, tab)[0];
    let from = before.handle.left_center() + vec2(20.0, 0.0);
    drag(&mut h, 101.0, from, from + vec2(40.0, 30.0));
    let after = parts_of(&h, tab)[0];
    assert!(
        (after.rect.min - (before.rect.min + vec2(40.0, 30.0))).length() < 1.0,
        "{before:?} -> {after:?}"
    );
    assert!((after.rect.size() - before.rect.size()).length() < 0.5);
    assert!(
        !h.tab(tab).ui.has_selection(),
        "the drag selected nothing below"
    );

    // Far out of the view: it stops at the edge.
    let from = after.handle.left_center() + vec2(20.0, 0.0);
    drag(&mut h, 102.0, from, from + vec2(-2000.0, 2000.0));
    let r = parts_of(&h, tab)[0].rect;
    let view = h.view_rect();
    assert!(
        (r.min.x - view.min.x).abs() < 0.5 && (r.max.y - view.max.y).abs() < 0.5,
        "{r:?}"
    );

    // The corner: far smaller than allowed gives the smallest size.
    let grip = parts_of(&h, tab)[0].grip.center();
    drag(&mut h, 103.0, grip, grip + vec2(-1000.0, -1000.0));
    let r = parts_of(&h, tab)[0].rect;
    assert!(
        (r.width() - MIN_W).abs() < 0.5 && (r.height() - MIN_H).abs() < 0.5,
        "{r:?}"
    );
}

#[test]
fn the_pointer_over_it_does_not_hover_the_link_below() {
    let (mut h, tab, _pdf) = rig("pin-cover");
    pin_at(&mut h, tab, 100.0);
    // Put it over the link.
    let link = h.link_pos(tab, 0, LINK);
    let view = Size::new(h.view_rect().width(), h.view_rect().height());
    if let Some(Tab::Pdf(pdf)) = h.state.tabs.get_mut(tab) {
        let r = Rect::new(
            link.x - 150.0,
            link.y - 40.0,
            link.x + 150.0,
            link.y + 160.0,
        );
        pdf.ui.links.pinned.items[0].frac = to_frac(r, view);
    }
    h.frame_at(101.0, Vec::new());
    h.frame_at(101.1, Vec::new());
    for t in [101.2, 101.5, 102.0] {
        h.frame_at(t, vec![Event::PointerMoved(link)]);
        assert_eq!(h.tab(tab).ui.links.hover_text, None, "at {t}");
        assert!(!h.is_open(tab), "at {t}");
    }
}

#[test]
fn they_stay_with_their_tab_while_another_tab_is_shown() {
    let (mut h, tab, _pdf) = rig("pin-tabs");
    pin_at(&mut h, tab, 100.0);
    let other = document("pin-tabs-2");
    let second = h.open(other.path());
    h.frame_at(101.0, Vec::new());
    assert_eq!(h.state.focus, Some(second));
    assert!(pinned(&h, second).is_empty());
    h.frame_at(101.5, Vec::new());
    dispatch(&mut h.state, Action::FocusTab(tab), &h.ctx);
    h.frame_at(102.0, Vec::new());
    h.frame_at(102.1, Vec::new());
    assert_eq!(pinned(&h, tab).len(), 1);
    assert!(h.has_node(Role::Button, tr("pin.close")));
    // A copy of the tab starts without them.
    dispatch(&mut h.state, Action::DuplicateTab(tab), &h.ctx);
    let copy = h.state.focus.expect("focus");
    assert!(pinned(&h, copy).is_empty());
}
