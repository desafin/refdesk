use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn each_system_has_its_own_lists() {
    use FallbackScript::*;
    assert_eq!(
        fallback_families(FontOs::Windows, Korean),
        &["Malgun Gothic"]
    );
    assert_eq!(
        fallback_families(FontOs::Windows, Japanese)[..2],
        ["Yu Gothic", "Meiryo"]
    );
    assert_eq!(
        fallback_families(FontOs::Windows, Symbols),
        &["Segoe UI Symbol", "Segoe UI Emoji"]
    );
    // Linux keeps what it had.
    assert_eq!(
        fallback_families(FontOs::Linux, Korean)[0],
        "Noto Sans CJK KR"
    );
    assert_eq!(
        fallback_families(FontOs::Linux, Symbols)[0],
        "Noto Sans Symbols2"
    );
    // No Linux name comes first on Windows, where each would be one more failed lookup.
    for script in [Korean, Japanese, Symbols] {
        for name in fallback_families(FontOs::Windows, script) {
            assert!(
                !name.starts_with("Noto") && !name.starts_with("Nanum"),
                "{name}"
            );
        }
    }
    let body = css_font_families(FontOs::Windows, CssFonts::Body);
    assert!(body.starts_with("\"Malgun Gothic\""), "{body}");
    let code = css_font_families(FontOs::Windows, CssFonts::Code);
    assert!(code.contains("\"Consolas\"") && code.contains("\"Cascadia Mono\""));
    assert!(code.ends_with("monospace"));
    assert!(!code.contains("D2Coding") && !body.contains("Noto"));
    assert!(css_font_families(FontOs::Linux, CssFonts::Body).starts_with("\"Noto Sans CJK KR\""));
    assert!(css_font_families(FontOs::Linux, CssFonts::Code).contains("\"D2Coding\""));
}

#[test]
fn the_interface_falls_back_to_fonts_only_on_windows() {
    assert!(ui_fallback_families(FontOs::Linux).is_empty());
    assert_eq!(
        ui_fallback_families(FontOs::Windows),
        &["Segoe UI Symbol", "Malgun Gothic"]
    );
    if FontOs::CURRENT == FontOs::Linux {
        assert!(ui_fallback_font('⏷').is_none());
    }
}

/// The characters of the interface that egui's own lookup finds no font for on Windows
/// (WP-105's check in the VM: the zoom button showed a box).
#[cfg(windows)]
#[test]
fn windows_has_a_font_for_the_symbols_of_the_interface() {
    // The same file as the family's own lookup gives (its name may be localized: 맑은 고딕).
    let from = |c, family| {
        let found = ui_fallback_font(c).expect("a font");
        let named = named_font(family, false, false).expect(family);
        Arc::ptr_eq(&found.data, &named.data) && found.index == named.index
    };
    assert!(from('⏷', "Segoe UI Symbol"));
    for c in ['＋', '－', '～'] {
        assert!(from(c, "Malgun Gothic"), "{c}");
    }
    // A character neither has: nothing, and no panic from DirectWrite.
    assert!(ui_fallback_font('\u{10FFFD}').is_none());
}

#[test]
fn cjk_collections_name_windows_fonts_only_on_windows() {
    for c in [
        CjkCollection::Cns,
        CjkCollection::Gb,
        CjkCollection::Japan,
        CjkCollection::Korea,
    ] {
        for serif in [false, true] {
            assert!(cjk_names(FontOs::Linux, c, serif).is_empty());
            assert!(cjk_names(FontOs::Windows, c, serif).len() >= 2);
        }
    }
    assert_eq!(
        cjk_names(FontOs::Windows, CjkCollection::Korea, true),
        &["Batang", "Malgun Gothic"]
    );
    assert_eq!(
        cjk_names(FontOs::Windows, CjkCollection::Korea, false),
        &["Gulim", "Malgun Gothic"]
    );
    assert_eq!(
        cjk_names(FontOs::Windows, CjkCollection::Japan, true)[0],
        "MS-Mincho"
    );
}

fn guess(family: &str, bold: bool, italic: bool) -> NameGuess {
    NameGuess {
        family: family.to_string(),
        bold,
        italic,
    }
}

#[test]
fn pdf_font_names_are_read_as_families_and_styles() {
    assert_eq!(name_guesses("ArialMT"), vec![guess("Arial", false, false)]);
    assert_eq!(
        name_guesses("Arial-BoldMT"),
        vec![
            guess("Arial-Bold", false, false),
            guess("Arial", true, false)
        ]
    );
    assert_eq!(
        name_guesses("Arial,BoldItalic"),
        vec![guess("Arial", true, true)]
    );
    assert_eq!(
        name_guesses("TimesNewRomanPS-ItalicMT"),
        vec![
            guess("TimesNewRomanPS-Italic", false, false),
            guess("TimesNewRoman", false, true)
        ]
    );
    assert_eq!(
        name_guesses("ABCDEF+Calibri-Light"),
        vec![
            guess("Calibri-Light", false, false),
            guess("Calibri", false, false)
        ]
    );
    assert_eq!(
        name_guesses("Times-Roman"),
        vec![guess("Times", false, false)]
    );
    // Nothing else to try.
    assert!(name_guesses("Malgun Gothic").is_empty());
    assert!(name_guesses("").is_empty());
    assert!(name_guesses("MT").is_empty());
}

#[test]
fn a_lookup_is_made_once_found_or_not() {
    let cache: LookupCache<String, u32> = LookupCache::default();
    let calls = AtomicUsize::new(0);
    let find = |answer: Option<u32>| {
        calls.fetch_add(1, Ordering::SeqCst);
        answer
    };
    assert_eq!(
        cache.get_or_find("Malgun".into(), || find(Some(7))),
        Some(7)
    );
    assert_eq!(
        cache.get_or_find("Malgun".into(), || find(Some(8))),
        Some(7)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // A name that is not there is not asked for again either.
    assert_eq!(cache.get_or_find("Noto".into(), || find(None)), None);
    assert_eq!(cache.get_or_find("Noto".into(), || find(Some(9))), None);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn named_lookups_are_left_to_mupdf_on_linux() {
    if FontOs::CURRENT == FontOs::Linux {
        assert!(named_font("DejaVu Sans", false, false).is_none());
        assert!(cjk_font("", CjkCollection::Korea, false).is_none());
    }
}

#[cfg(windows)]
#[test]
fn windows_fonts_are_found_by_family_and_postscript_name() {
    let malgun = named_font("Malgun Gothic", false, false).expect("Malgun Gothic");
    assert!(malgun.data.len() > 1000);
    let bold = named_font("Malgun Gothic", true, false).expect("Malgun Gothic Bold");
    assert!(!Arc::ptr_eq(&malgun.data, &bold.data));
    assert_eq!(named_font("ArialMT", false, false).unwrap().name, "Arial");
    assert_eq!(
        named_font("Arial-BoldMT", false, false).unwrap().name,
        "Arial"
    );
    assert_eq!(
        named_font("TimesNewRomanPSMT", false, false).unwrap().name,
        "Times New Roman"
    );
    assert_eq!(
        named_font("TimesNewRoman,Bold", false, false).unwrap().name,
        "Times New Roman"
    );
    assert!(named_font("Noto Sans CJK KR", false, false).is_none());
    // A name that is not there is answered from the cache the second time.
    let started = std::time::Instant::now();
    assert!(named_font("Noto Sans CJK KR", false, false).is_none());
    assert!(started.elapsed() < std::time::Duration::from_millis(50));
    assert!(
        !cjk_font("", CjkCollection::Korea, false)
            .unwrap()
            .name
            .is_empty()
    );
    assert!(fallback_font(FallbackScript::Korean, false).is_some());
    assert!(fallback_font(FallbackScript::Symbols, false).is_some());
}
