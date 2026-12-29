use super::*;
use egui::Modifiers;
use egui::accesskit::Role;
use refdesk_core::testutil::{PdfBuilder, TempPdf};

use crate::action::dispatch;
use crate::overlays::link_preview::tests::{Harness, opened_document};

/// The link preview's document (page 1 links to page 3 and to an address), the shortcut
/// table and the accessibility tree on.
fn rig(stem: &str) -> (Harness, TabId, TempPdf) {
    let (mut h, tab, pdf) = opened_document(stem);
    h.shortcuts = true;
    h.accesskit = true;
    h.frame_at(10.0, Vec::new());
    (h, tab, pdf)
}

fn hints(h: &Harness, tab: TabId) -> &LinkHints {
    &h.tab(tab).ui.links.hints
}

fn page(h: &Harness, tab: TabId) -> u32 {
    h.tab(tab).view.anchor.page
}

#[test]
fn f_labels_the_links_in_view_and_takes_the_keyboard() {
    let (mut h, tab, _pdf) = rig("hints-show");
    assert_eq!(h.state.key_grab, None);
    h.key_at(10.1, Key::F, Modifiers::NONE);
    assert_eq!(
        h.state.key_grab,
        Some(KeyGrab::LinkHints {
            tab,
            new_tab: false
        })
    );
    let labels: Vec<String> = hints(&h, tab).matching().map(|x| x.label.clone()).collect();
    assert_eq!(
        labels,
        vec!["a", "s"],
        "reading order: the page link, then the address"
    );
    // The labels are drawn and each is an accessible node named after its link.
    h.frame_at(10.2, Vec::new());
    let title = crate::i18n::tr("link.page_title")
        .replace("{page}", "3")
        .replace("{title}", "7.3.2 Transitions");
    let name = tr("hints.a11y")
        .replace("{label}", "a")
        .replace("{target}", &title);
    assert!(h.has_node(Role::Label, &name), "{:?}", h.nodes);
    let url = tr("hints.a11y")
        .replace("{label}", "s")
        .replace("{target}", "https://example.com/");
    assert!(h.has_node(Role::Label, &url), "{:?}", h.nodes);
    assert!(h.drew("A") && h.drew("S"), "{:?}", h.drawn);
}

#[test]
fn typing_a_label_follows_the_link_and_back_returns() {
    let (mut h, tab, _pdf) = rig("hints-follow");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    h.key_at(10.5, Key::A, Modifiers::NONE);
    h.frame_at(10.6, Vec::new());
    assert_eq!(page(&h, tab), 2, "the link's destination");
    assert_eq!(h.state.key_grab, None);
    assert!(!hints(&h, tab).is_active());
    assert_eq!(h.state.tabs.len(), 1);
    // Back with the keyboard, now that the shortcuts are free again.
    h.key_at(11.0, Key::ArrowLeft, Modifiers::ALT);
    h.frame_at(11.1, Vec::new());
    assert_eq!(page(&h, tab), 0);
}

#[test]
fn the_label_of_an_address_opens_it_in_the_browser() {
    let (mut h, tab, _pdf) = rig("hints-url");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    h.key_at(10.2, Key::S, Modifiers::NONE);
    assert_eq!(h.opened, vec!["https://example.com/".to_owned()]);
    assert_eq!(page(&h, tab), 0);
    assert_eq!(h.state.key_grab, None);
}

#[test]
fn shift_f_opens_the_chosen_link_in_a_new_tab() {
    let (mut h, tab, _pdf) = rig("hints-new-tab");
    h.key_at(10.1, Key::F, Modifiers::SHIFT);
    assert_eq!(
        h.state.key_grab,
        Some(KeyGrab::LinkHints { tab, new_tab: true })
    );
    h.key_at(10.2, Key::A, Modifiers::NONE);
    h.frame_at(10.3, Vec::new());
    assert_eq!(h.state.tabs.len(), 2);
    let new = h.state.focus.expect("focus");
    assert_ne!(new, tab);
    assert_eq!(page(&h, new), 2);
    assert_eq!(page(&h, tab), 0, "the asking view stays");
    assert_eq!(h.state.key_grab, None);
}

#[test]
fn every_way_out_takes_the_grab_down() {
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -40.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    let press = |pos| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };
    let esc = |pressed| egui::Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let cases: Vec<(&str, Vec<egui::Event>)> = vec![
        ("esc", vec![esc(true), esc(false)]),
        (
            "wheel",
            vec![egui::Event::PointerMoved(egui::pos2(400.0, 300.0)), wheel],
        ),
        ("click", vec![press(egui::pos2(400.0, 500.0))]),
    ];
    for (name, events) in cases {
        let (mut h, tab, _pdf) = rig(&format!("hints-end-{name}"));
        h.key_at(10.1, Key::F, Modifiers::NONE);
        assert!(h.state.key_grab.is_some(), "{name}");
        h.frame_at(10.2, events);
        assert_eq!(h.state.key_grab, None, "{name}");
        assert!(!hints(&h, tab).is_active(), "{name}");
        assert_eq!(page(&h, tab), 0, "{name}: nothing was followed");
    }

    // Two seconds without a key; the clock is moved by hand.
    let (mut h, tab, _pdf) = rig("hints-end-idle");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    h.frame_at(11.9, Vec::new());
    assert!(h.state.key_grab.is_some(), "still up at 1.8 s");
    h.frame_at(12.2, Vec::new());
    assert_eq!(h.state.key_grab, None);
    assert!(!hints(&h, tab).is_active());

    // The tab closes.
    let (mut h, tab, _pdf) = rig("hints-end-close");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    h.state.actions.push(Action::CloseTab(tab));
    h.frame_at(10.2, Vec::new());
    assert!(h.state.tabs.pdf(tab).is_none());
    assert_eq!(h.state.key_grab, None);

    // The focus goes to another tab.
    let (mut h, tab, _pdf) = rig("hints-end-focus");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    let other = crate::overlays::link_preview::tests::document("hints-end-focus-2");
    let second = h.open(other.path());
    h.frame_at(10.2, Vec::new());
    assert_eq!(h.state.focus, Some(second));
    assert_eq!(h.state.key_grab, None);
    assert!(!hints(&h, tab).is_active());
}

#[test]
fn letters_typed_while_labels_are_shown_run_no_command() {
    let (mut h, tab, _pdf) = rig("hints-no-command");
    h.key_at(10.1, Key::F, Modifiers::NONE);
    // Z is "Zoom to Area" otherwise; here it is a letter no label has.
    h.key_at(10.2, Key::Z, Modifiers::NONE);
    h.frame_at(10.3, Vec::new());
    assert!(!h.tab(tab).ui.region_zoom.is_active());
    assert_eq!(h.state.key_grab, None);
    assert!(!hints(&h, tab).is_active());
    // F again while shown: no new session, the letter ends this one.
    h.key_at(10.4, Key::F, Modifiers::NONE);
    assert!(hints(&h, tab).is_active());
    h.key_at(10.5, Key::F, Modifiers::NONE);
    assert!(!hints(&h, tab).is_active());
    assert_eq!(h.state.key_grab, None);
    // And once over, Z works again.
    h.key_at(10.6, Key::Z, Modifiers::NONE);
    assert!(h.tab(tab).ui.region_zoom.is_active());
}

/// A page with 30 links in two columns of 15 rows; link `i` (row-major, which is reading
/// order) leads to page 2 at y = 10 + 10 i.
fn many_links(stem: &str) -> TempPdf {
    PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            for i in 0..30u32 {
                let (row, col) = (i / 2, i % 2);
                let x = 72.0 + col as f32 * 250.0;
                let y = 60.0 + row as f32 * 20.0;
                p.link_to(
                    (x, y, x + 180.0, y + 12.0),
                    2,
                    Some((72.0, 10.0 + 10.0 * i as f32)),
                );
            }
        })
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "target page");
        })
        .write_temp(stem)
}

#[test]
fn with_thirty_links_two_letters_choose_and_backspace_takes_one_back() {
    let pdf = many_links("hints-many");
    let mut h = Harness::new();
    h.shortcuts = true;
    let tab = h.open(pdf.path());
    h.frames_until("the links", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        h.tab(tab).ui.layout().is_some() && doc.page_links(0).is_some()
    });
    h.frame_at(10.0, Vec::new());
    h.key_at(10.1, Key::F, Modifiers::NONE);
    assert_eq!(hints(&h, tab).matching().count(), 30);
    assert!(hints(&h, tab).matching().all(|x| x.label.len() == 2));
    h.key_at(10.2, Key::S, Modifiers::NONE);
    assert_eq!(hints(&h, tab).matching().count(), 4, "sa, ss, sd, sf");
    h.key_at(10.3, Key::Backspace, Modifiers::NONE);
    assert_eq!(hints(&h, tab).typed(), "");
    assert_eq!(hints(&h, tab).matching().count(), 30);
    h.key_at(10.4, Key::S, Modifiers::NONE);
    h.key_at(10.5, Key::D, Modifiers::NONE);
    h.frame_at(10.6, Vec::new());
    // "sd" is the 29th label: link 28.
    let at = h.tab(tab).view.anchor;
    assert_eq!(at.page, 1);
    assert!((at.y - 290.0).abs() < 0.5, "{at:?}");
    assert_eq!(h.state.key_grab, None);
}

#[test]
fn without_links_in_view_only_a_notice_says_so() {
    let pdf = PdfBuilder::new()
        .page(612.0, 792.0, |p| {
            p.text(72.0, 100.0, 12.0, "no links here");
        })
        .write_temp("hints-none");
    let mut h = Harness::new();
    h.shortcuts = true;
    let tab = h.open(pdf.path());
    h.frames_until("the links", |h| {
        let doc = h.state.docs.get(h.tab(tab).doc).expect("doc");
        h.tab(tab).ui.layout().is_some() && doc.page_links(0).is_some()
    });
    h.key_at(10.0, Key::F, Modifiers::NONE);
    assert_eq!(h.state.key_grab, None);
    assert!(!hints(&h, tab).is_active());
    assert_eq!(
        h.state.status_notice.as_ref().map(|n| n.text.as_str()),
        Some(tr("hints.none"))
    );
    // The command, too.
    dispatch(
        &mut h.state,
        Action::ShowLinkHints {
            tab,
            new_tab: false,
        },
        &h.ctx,
    );
    assert_eq!(h.state.key_grab, None);
}
