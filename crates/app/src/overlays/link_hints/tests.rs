use super::*;
use refdesk_core::{DestKind, Destination, LayoutParams, LinkTarget, ZoomMode};

use crate::views::pdf_view::{MARGIN, PAGE_GAP};

#[test]
fn labels_have_the_fewest_letters_and_follow_the_alphabet() {
    assert_eq!(labels(1), vec!["a"]);
    let l26 = labels(26);
    assert!(l26.iter().all(|l| l.len() == 1));
    assert_eq!(l26.concat(), ALPHABET);
    let l27 = labels(27);
    assert!(l27.iter().all(|l| l.len() == 2));
    assert_eq!(&l27[..3], &["aa", "as", "ad"]);
    assert_eq!(l27[26], "sa");
    let l100 = labels(100);
    assert!(l100.iter().all(|l| l.len() == 2));
    assert_eq!(l100[0], "aa");
    // 26 * 3 + 21 = 99: the fourth letter, then the 22nd.
    assert_eq!(l100[99], "fc");
    for l in [&l26, &l27, &l100] {
        let mut sorted = (*l).clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), l.len(), "labels are distinct");
        // No label is the start of another (they all have the same length).
        assert!(
            l.iter()
                .all(|a| l.iter().all(|b| a == b || !b.starts_with(a.as_str())))
        );
    }
    assert_eq!(label_len(676), 2);
    assert_eq!(label_len(677), 3);
    assert!(labels(0).is_empty());
}

fn internal(page: u32) -> LinkTarget {
    LinkTarget::Internal(Destination {
        page,
        kind: DestKind::Xyz {
            left: Some(0.0),
            top: Some(0.0),
        },
    })
}

fn link(rect: Rect, page: u32) -> Link {
    Link {
        rects: vec![rect],
        target: internal(page),
    }
}

#[test]
fn two_pieces_of_one_link_on_consecutive_lines_get_one_label() {
    let links = [
        link(Rect::new(400.0, 100.0, 550.0, 112.0), 5),
        link(Rect::new(72.0, 114.0, 150.0, 126.0), 5),
        // The same target again, but far below: another link.
        link(Rect::new(72.0, 400.0, 150.0, 412.0), 5),
        // Right after, another target.
        link(Rect::new(72.0, 414.0, 150.0, 426.0), 6),
    ];
    let g = group(0, &links);
    assert_eq!(g.len(), 3);
    assert_eq!(g[0].link.rects.len(), 2);
    assert_eq!((g[0].index, g[1].index, g[2].index), (0, 2, 3));
}

#[test]
fn targets_are_in_reading_order() {
    let mut t: Vec<Target> = [
        (1, Rect::new(72.0, 50.0, 100.0, 62.0)),
        (0, Rect::new(300.0, 100.5, 350.0, 112.0)),
        (0, Rect::new(72.0, 101.0, 150.0, 113.0)),
        (0, Rect::new(72.0, 30.0, 150.0, 42.0)),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (page, r))| Target {
        page,
        index: i,
        link: link(r, 9),
    })
    .collect();
    reading_order(&mut t);
    let order: Vec<usize> = t.iter().map(|t| t.index).collect();
    // Page 1: the top line, then the line at y ≈ 100 from the left; then page 2.
    assert_eq!(order, vec![3, 2, 1, 0]);
}

#[test]
fn only_links_in_view_get_labels() {
    let sizes = vec![Size::new(595.0, 842.0); 3];
    let layout = PageLayout::new(
        &sizes,
        LayoutParams {
            viewport: Size::new(800.0, 600.0),
            zoom: ZoomMode::Custom(1.0),
            gap: PAGE_GAP,
            margin: MARGIN,
            fit_page: 0,
        },
    );
    let page0: Arc<[Link]> = vec![
        link(Rect::new(72.0, 100.0, 150.0, 112.0), 2),
        // Below the bottom of the view at 100%: 800 pt is about 1067 px.
        link(Rect::new(72.0, 800.0, 150.0, 812.0), 2),
    ]
    .into();
    let t = visible_targets(
        &[(0, page0)],
        &layout,
        Point::new(0.0, 0.0),
        Size::new(800.0, 600.0),
    );
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].index, 0);
}

pub(crate) fn hint(label: &str) -> Hint {
    Hint {
        label: label.to_owned(),
        target: Target {
            page: 0,
            index: 0,
            link: link(Rect::new(0.0, 0.0, 10.0, 10.0), 1),
        },
        name: format!("link {label}"),
    }
}

#[test]
fn typing_narrows_and_the_last_one_left_is_chosen() {
    let mut h = LinkHints::default();
    h.begin(labels(30).iter().map(|l| hint(l)).collect(), false, 10.0);
    assert!(h.is_active());
    assert_eq!(h.matching().count(), 30);
    assert_eq!(h.type_char('a', 10.5), Step::Narrowed);
    assert_eq!(h.matching().count(), 26);
    assert_eq!(h.typed(), "a");
    // Backspace takes it back.
    h.backspace(10.6);
    assert_eq!(h.typed(), "");
    assert_eq!(h.matching().count(), 30);
    // "s" leaves "sa" .. "sf": four.
    assert_eq!(h.type_char('S', 10.7), Step::Narrowed);
    assert_eq!(h.matching().count(), 4);
    match h.type_char('d', 10.8) {
        Step::Chosen { hint, new_tab } => {
            assert_eq!(hint.label, "sd");
            assert!(!new_tab);
        }
        other => panic!("{other:?}"),
    }
    assert!(!h.is_active());

    // A letter no label has ends the session.
    h.begin(labels(3).iter().map(|l| hint(l)).collect(), true, 20.0);
    assert!(h.new_tab());
    assert_eq!(h.type_char('z', 20.1), Step::Cancelled);
    assert!(!h.is_active());

    // A single letter label is chosen at once, in new-tab mode it says so.
    h.begin(labels(3).iter().map(|l| hint(l)).collect(), true, 20.0);
    assert!(matches!(
        h.type_char('d', 20.1),
        Step::Chosen { new_tab: true, .. }
    ));
}

#[test]
fn the_new_commands_have_their_keys_and_are_in_the_menus() {
    use crate::commands::{COMMANDS, MenuGroup, command, in_menu};
    use crate::i18n::{Lang, lookup};
    use egui::{KeyboardShortcut, Modifiers};
    for (id, menu, shortcut) in [
        (
            "view.zoom_region",
            MenuGroup::View,
            Some((Modifiers::NONE, Key::Z)),
        ),
        (
            "view.zoom_back",
            MenuGroup::View,
            Some((Modifiers::SHIFT, Key::Z)),
        ),
        (
            "nav.link_hints",
            MenuGroup::Go,
            Some((Modifiers::NONE, Key::F)),
        ),
        (
            "nav.link_hints_new_tab",
            MenuGroup::Go,
            Some((Modifiers::SHIFT, Key::F)),
        ),
        ("view.close_pinned", MenuGroup::View, None),
    ] {
        let c = command(id).expect(id);
        assert_eq!(c.menu, menu, "{id}");
        assert!(in_menu(menu).any(|m| m.id == id), "{id}");
        assert_eq!(
            c.shortcut,
            shortcut.map(|(m, k)| KeyboardShortcut::new(m, k)),
            "{id}"
        );
        for lang in [Lang::Ko, Lang::En] {
            assert!(lookup(lang, c.name_key).is_some(), "{id} {lang:?}");
        }
        // No other command has the same key.
        if let Some(s) = c.shortcut {
            let users = COMMANDS
                .iter()
                .filter(|o| o.all_shortcuts().any(|x| x == s))
                .count();
            assert_eq!(users, 1, "{id}");
        }
    }
    for key in [
        "zoom_region.hint",
        "hints.none",
        "hints.a11y",
        "pin.button",
        "pin.window",
        "pin.go",
        "pin.close",
        "pin.resize",
    ] {
        assert!(
            lookup(Lang::Ko, key).is_some() && lookup(Lang::En, key).is_some(),
            "{key}"
        );
    }
}

#[test]
fn the_session_expires_two_seconds_after_the_last_key() {
    let mut h = LinkHints::default();
    h.begin(labels(30).iter().map(|l| hint(l)).collect(), false, 10.0);
    assert!(!h.expired(11.9));
    h.type_char('a', 11.9);
    assert!(!h.expired(13.8));
    assert!(h.expired(13.9));
    let left = h.remaining(12.4).expect("active");
    assert!((left.as_secs_f64() - 1.5).abs() < 1e-9);
    // A copy of a view does not take the session along.
    assert!(!h.clone().is_active());
}
