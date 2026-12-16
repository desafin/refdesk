//! System fonts for MuPDF (WP-103, PORT-9) and for the interface's last resort: which font names
//! to ask for on each system, and the lookups themselves.
//!
//! MuPDF asks for fonts by name whenever a document names one it does not embed: every name of
//! a CSS `font-family` list in a Markdown document, the base font of a PDF font without its
//! file. `engine/backend.rs` answers through the functions here (rule R-2 keeps `mupdf` there,
//! rule R-11 keeps the system calls here) and turns a [`SystemFont`] into a MuPDF font.
//!
//! * Linux: the `mupdf` crate's own system font loader (font-kit with fontconfig) answers names
//!   ([`named_font`] and [`cjk_font`] give `None` to let it); refdesk only adds the fallback
//!   fonts for missing glyphs ([`fallback_font`]).
//! * Windows: the `mupdf` crate's loader is not built (its PostScript name lookup reads every
//!   installed font file for every name it does not find, minutes for one Markdown document).
//!   Everything goes through DirectWrite: a family lookup by name, then a PostScript name table
//!   made once. Answers, found or not, are kept for the rest of the process.
//!
//! The name lists and the name parsing are plain functions that both systems test.

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};

/// Which system's font names to use. [`FontOs::CURRENT`] is this one; the lists of the other
/// stay testable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontOs {
    /// Linux desktops (fontconfig names: Noto, Nanum, D2Coding …).
    Linux,
    /// Windows (Malgun Gothic, Yu Gothic, Segoe UI Symbol, Consolas …).
    Windows,
}

impl FontOs {
    /// The system this program runs on.
    pub const CURRENT: FontOs = if cfg!(windows) {
        FontOs::Windows
    } else {
        FontOs::Linux
    };
}

/// The scripts refdesk picks fallback fonts for (MuPDF asks when no loaded font has a glyph).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FallbackScript {
    /// Hangul and Han (Korean documents write Hanja).
    Korean,
    /// Hiragana and Katakana.
    Japanese,
    /// Everything else: symbols, arrows, check boxes.
    Symbols,
}

/// The families tried, in order, for a missing glyph of `script` on `os`.
pub fn fallback_families(os: FontOs, script: FallbackScript) -> &'static [&'static str] {
    match (os, script) {
        (FontOs::Linux, FallbackScript::Korean) => &[
            "Noto Sans CJK KR",
            "Noto Sans KR",
            "NanumGothic",
            "UnDotum",
            "Malgun Gothic",
        ],
        (FontOs::Linux, FallbackScript::Japanese) => &["Noto Sans CJK JP", "Noto Sans JP"],
        (FontOs::Linux, FallbackScript::Symbols) => {
            &["Noto Sans Symbols2", "Noto Sans Symbols", "DejaVu Sans"]
        }
        (FontOs::Windows, FallbackScript::Korean) => &["Malgun Gothic"],
        (FontOs::Windows, FallbackScript::Japanese) => &["Yu Gothic", "Meiryo", "MS Gothic"],
        (FontOs::Windows, FallbackScript::Symbols) => &["Segoe UI Symbol", "Segoe UI Emoji"],
    }
}

/// The text kinds of a Markdown document's style sheet that name fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CssFonts {
    /// Body text.
    Body,
    /// Code, inline and in blocks.
    Code,
}

/// The CSS `font-family` value for `kind` on `os`. On Windows only names Windows has come
/// before the generic family: MuPDF asks for every name in turn until one is found.
pub fn css_font_families(os: FontOs, kind: CssFonts) -> &'static str {
    match (os, kind) {
        (FontOs::Linux, CssFonts::Body) => {
            r#""Noto Sans CJK KR", "Noto Sans KR", "NanumGothic", "Malgun Gothic", sans-serif"#
        }
        (FontOs::Linux, CssFonts::Code) => {
            r#""Noto Sans Mono CJK KR", "D2Coding", "NanumGothicCoding", "Consolas", monospace"#
        }
        (FontOs::Windows, CssFonts::Body) => r#""Malgun Gothic", sans-serif"#,
        (FontOs::Windows, CssFonts::Code) => r#""Consolas", "Cascadia Mono", monospace"#,
    }
}

/// [`css_font_families`] of this system.
pub fn css_fonts(kind: CssFonts) -> &'static str {
    css_font_families(FontOs::CURRENT, kind)
}

/// The character collection a PDF's CJK font without its file asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CjkCollection {
    /// Traditional Chinese (Adobe-CNS1).
    Cns,
    /// Simplified Chinese (Adobe-GB1).
    Gb,
    /// Japanese (Adobe-Japan1).
    Japan,
    /// Korean (Adobe-Korea1).
    Korea,
}

/// The fonts (family or PostScript names) tried for a CJK collection on `os`. Linux: none, the
/// `mupdf` crate's own loader answers there. Windows: the table of the `mupdf` crate's loader
/// (`system_font.rs`), each followed by the font every Windows 10 and 11 has.
pub fn cjk_names(os: FontOs, collection: CjkCollection, serif: bool) -> &'static [&'static str] {
    match os {
        FontOs::Linux => &[],
        FontOs::Windows => match (collection, serif) {
            (CjkCollection::Cns, true) => &["MingLiU", "Microsoft JhengHei"],
            (CjkCollection::Gb, true) => &["SimSun", "Microsoft YaHei"],
            (CjkCollection::Japan, true) => &["MS-Mincho", "Yu Mincho", "Yu Gothic"],
            (CjkCollection::Korea, true) => &["Batang", "Malgun Gothic"],
            (CjkCollection::Cns, false) => &["DFKaiShu-SB-Estd-BF", "Microsoft JhengHei"],
            (CjkCollection::Gb, false) => &["KaiTi", "KaiTi_GB2312", "Microsoft YaHei"],
            (CjkCollection::Japan, false) => &["MS-Gothic", "Yu Gothic", "Meiryo"],
            (CjkCollection::Korea, false) => &["Gulim", "Malgun Gothic"],
        },
    }
}

/// One way of reading a font name a document gives: a family and the style its name implies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameGuess {
    /// The family name to look up.
    pub family: String,
    /// The name says bold (`Arial,Bold`, `Arial-BoldMT`).
    pub bold: bool,
    /// The name says italic or oblique.
    pub italic: bool,
}

/// The families a font name may mean once it is not a family or PostScript name as it is, most
/// likely first: without a subset tag (`ABCDEF+`), without the endings PDF producers add (`MT`,
/// `PS`, `IdentityH`), and the part before a style (`Arial,Bold`, `Arial-BoldItalicMT`). Empty
/// when nothing differs from `name`.
pub fn name_guesses(name: &str) -> Vec<NameGuess> {
    let mut out: Vec<NameGuess> = Vec::new();
    let mut push = |family: &str, style: &str| {
        let family = family.trim();
        if family.is_empty() || family == name || out.iter().any(|g| g.family == family) {
            return;
        }
        let style = style.to_ascii_lowercase();
        out.push(NameGuess {
            family: family.to_string(),
            bold: style.contains("bold") || style.contains("black") || style.contains("heavy"),
            italic: style.contains("italic") || style.contains("oblique"),
        });
    };
    // A subset tag: six capital letters and a plus.
    let name_ = match name.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => name,
    };
    let strip = |text: &str| -> String {
        let mut text = text.to_string();
        for suffix in ["IdentityH", "MT", "PS"] {
            if let Some(rest) = text.strip_suffix(suffix) {
                text = rest.to_string();
            }
        }
        text
    };
    let whole = strip(name_);
    push(&whole, "");
    if let Some((family, style)) = whole.split_once([',', '-']) {
        push(&strip(family), style);
    }
    out
}

/// A font file found on the system, ready for MuPDF.
#[derive(Clone)]
pub struct SystemFont {
    /// The name MuPDF gives the font (its family).
    pub name: String,
    /// The whole font file. Shared: several names often lead to the same file.
    pub data: Arc<[u8]>,
    /// The face in a collection (`.ttc`); 0 for a single font.
    pub index: u32,
}

impl fmt::Debug for SystemFont {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemFont")
            .field("name", &self.name)
            .field("bytes", &self.data.len())
            .field("index", &self.index)
            .finish()
    }
}

/// Lookups already made, found or not, so that a name is asked of the system once per process.
/// MuPDF asks again for a name each time a style rule names it and nothing was found.
pub struct LookupCache<K, V> {
    answers: Mutex<HashMap<K, Option<V>>>,
}

impl<K: Eq + Hash, V: Clone> Default for LookupCache<K, V> {
    fn default() -> Self {
        LookupCache {
            answers: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash, V: Clone> LookupCache<K, V> {
    /// The answer for `key`: the kept one, or else `find()`'s, which is kept. The lock is not
    /// held while `find` runs (it reads files); two threads asking at once may both look.
    pub fn get_or_find(&self, key: K, find: impl FnOnce() -> Option<V>) -> Option<V> {
        let lock = || self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(answer) = lock().get(&key) {
            return answer.clone();
        }
        let answer = find();
        lock().entry(key).or_insert(answer).clone()
    }
}

/// What a name lookup is keyed by: the name as MuPDF gave it and the style asked for.
type NameKey = (String, bool, bool);

fn named_cache() -> &'static LookupCache<NameKey, SystemFont> {
    static CACHE: std::sync::OnceLock<LookupCache<NameKey, SystemFont>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(LookupCache::default)
}

/// The installed font a document names (a CSS family, a PDF base font such as `ArialMT`),
/// `bold` and `italic` as asked.
///
/// * Linux: `None`; the `mupdf` crate's system font loader answers.
/// * Windows: DirectWrite: the family of that name, else the font of that PostScript name, else
///   the families of [`name_guesses`]. Kept for the process, also when nothing was found.
pub fn named_font(name: &str, bold: bool, italic: bool) -> Option<SystemFont> {
    if name.is_empty() {
        return None;
    }
    named_cache().get_or_find((name.to_string(), bold, italic), || {
        sys::named_font(name, bold, italic)
    })
}

/// The installed font for a PDF's CJK font without its file: the font it names, else one for
/// its character collection ([`cjk_names`]).
///
/// * Linux: `None`; the `mupdf` crate's system font loader answers.
/// * Windows: [`named_font`] of `name`, then of each of [`cjk_names`].
pub fn cjk_font(name: &str, collection: CjkCollection, serif: bool) -> Option<SystemFont> {
    named_font(name, false, false).or_else(|| {
        cjk_names(FontOs::CURRENT, collection, serif)
            .iter()
            .find_map(|n| named_font(n, false, false))
    })
}

fn fallback_cache() -> &'static LookupCache<(FallbackScript, bool), SystemFont> {
    static CACHE: std::sync::OnceLock<LookupCache<(FallbackScript, bool), SystemFont>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(LookupCache::default)
}

/// A font with the glyphs of `script` for text no loaded font has a glyph for (☑, Hangul in a
/// Latin font …): the first installed one of [`fallback_families`]. Kept for the process.
///
/// * Linux: font-kit with fontconfig, the closest weight.
/// * Windows: DirectWrite.
pub fn fallback_font(script: FallbackScript, bold: bool) -> Option<SystemFont> {
    fallback_cache().get_or_find((script, bold), || {
        let families = fallback_families(FontOs::CURRENT, script);
        let found = sys::family_font(families, bold, false);
        if let Some(font) = &found {
            log::debug!("fallback font for {script:?}: {}", font.name);
        }
        found
    })
}

/// The families the interface's text falls back to, in order, for a character no font egui
/// found has. egui asks the system for a font per script, and for a character of no script
/// (symbols, punctuation) for its generic families only.
///
/// * Linux: none; fontconfig's generic families fall back further and cover any character.
/// * Windows: egui's generic families are Arial, Segoe UI, Segoe UI Emoji, Cambria Math, Times
///   New Roman and Consolas, which lack `⏷` (in Segoe UI Symbol) and the fullwidth `＋ － ～` of
///   the changes panel (in Malgun Gothic, which every Windows 10 and 11 has).
pub fn ui_fallback_families(os: FontOs) -> &'static [&'static str] {
    match os {
        FontOs::Linux => &[],
        FontOs::Windows => &["Segoe UI Symbol", "Malgun Gothic"],
    }
}

/// The first of [`ui_fallback_families`] with a glyph for `c`, or `None`. Font files are read
/// once and shared.
///
/// * Linux: `None` (the list is empty).
/// * Windows: DirectWrite, the regular face of each family.
pub fn ui_fallback_font(c: char) -> Option<SystemFont> {
    let families = ui_fallback_families(FontOs::CURRENT);
    if families.is_empty() {
        return None;
    }
    let found = sys::font_with_char(families, c);
    if let Some(font) = &found {
        log::debug!("interface fallback font for {c:?}: {}", font.name);
    }
    found
}

#[cfg(unix)]
mod sys {
    //! Linux: font-kit with fontconfig.

    use std::sync::Arc;

    use super::SystemFont;

    pub(super) fn named_font(_name: &str, _bold: bool, _italic: bool) -> Option<SystemFont> {
        None
    }

    pub(super) fn font_with_char(_families: &[&str], _c: char) -> Option<SystemFont> {
        None
    }

    pub(super) fn family_font(families: &[&str], bold: bool, italic: bool) -> Option<SystemFont> {
        use font_kit::family_name::FamilyName;
        use font_kit::handle::Handle;
        use font_kit::properties::{Properties, Style, Weight};
        use font_kit::source::SystemSource;
        let names: Vec<FamilyName> = families
            .iter()
            .map(|f| FamilyName::Title((*f).to_string()))
            .collect();
        let mut props = Properties::new();
        props.weight(if bold { Weight::BOLD } else { Weight::NORMAL });
        if italic {
            props.style(Style::Italic);
        }
        let handle = SystemSource::new().select_best_match(&names, &props).ok()?;
        let index = match &handle {
            Handle::Path { font_index, .. } | Handle::Memory { font_index, .. } => *font_index,
        };
        let loaded = handle.load().ok()?;
        let data = loaded.copy_font_data()?;
        Some(SystemFont {
            name: loaded.family_name(),
            data: Arc::from(data.as_slice()),
            index,
        })
    }
}

#[cfg(windows)]
mod sys {
    //! Windows: DirectWrite (through `dwrote`, which font-kit used here before).
    //!
    //! A family lookup (`FindFamilyName`) is quick and matches every localized name. PostScript
    //! names are not indexed by DirectWrite: a table of them is made once, from the fonts'
    //! informational strings, the first time a name is not a family.

    use std::collections::HashMap;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    use dwrote::{Font, FontCollection, FontStretch, FontStyle, FontWeight, InformationalStringId};

    use super::{SystemFont, name_guesses};

    /// Where a font of the system collection is: its family and its style, enough to find it
    /// again without keeping DirectWrite objects (they are not `Send`).
    #[derive(Clone, Debug)]
    struct FontRef {
        family: String,
        weight: u32,
        stretch: u32,
        style: u32,
    }

    /// The system fonts by PostScript name and the families by their name without spaces
    /// (`TimesNewRoman,Bold`), both lower case. Made once.
    struct NameTable {
        postscript: HashMap<String, FontRef>,
        compact_families: HashMap<String, String>,
    }

    fn name_table() -> &'static NameTable {
        static TABLE: OnceLock<NameTable> = OnceLock::new();
        TABLE.get_or_init(|| {
            let started = std::time::Instant::now();
            let table = catch_unwind(make_name_table).unwrap_or_else(|_| NameTable {
                postscript: HashMap::new(),
                compact_families: HashMap::new(),
            });
            log::debug!(
                "PostScript name table: {} fonts, {} families in {:?}",
                table.postscript.len(),
                table.compact_families.len(),
                started.elapsed()
            );
            table
        })
    }

    fn make_name_table() -> NameTable {
        let mut postscript = HashMap::new();
        let mut compact_families = HashMap::new();
        for family in FontCollection::system().families_iter() {
            let Ok(family_name) = family.family_name() else {
                continue;
            };
            let compact: String = family_name
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_lowercase();
            compact_families
                .entry(compact)
                .or_insert_with(|| family_name.clone());
            for i in 0..family.get_font_count() {
                let Ok(font) = family.font(i) else {
                    continue;
                };
                if let Some(ps) = font.informational_string(InformationalStringId::PostscriptName) {
                    postscript.entry(ps.to_lowercase()).or_insert(FontRef {
                        family: family_name.clone(),
                        weight: font.weight().to_u32(),
                        stretch: font.stretch() as u32,
                        style: font.style() as u32,
                    });
                }
            }
        }
        NameTable {
            postscript,
            compact_families,
        }
    }

    fn weight(bold: bool) -> FontWeight {
        if bold {
            FontWeight::Bold
        } else {
            FontWeight::Regular
        }
    }

    fn style(italic: bool) -> FontStyle {
        if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        }
    }

    /// The font of `family` closest to the style asked for.
    fn in_family(family: &str, bold: bool, italic: bool) -> Option<Font> {
        let family = FontCollection::system()
            .font_family_by_name(family)
            .ok()??;
        family
            .first_matching_font(weight(bold), FontStretch::Normal, style(italic))
            .ok()
    }

    /// The font a [`FontRef`] describes.
    fn by_ref(r: &FontRef) -> Option<Font> {
        let family = FontCollection::system()
            .font_family_by_name(&r.family)
            .ok()??;
        (0..family.get_font_count())
            .filter_map(|i| family.font(i).ok())
            .find(|f| {
                f.weight().to_u32() == r.weight
                    && f.stretch() as u32 == r.stretch
                    && f.style() as u32 == r.style
            })
    }

    /// Font files read so far, so that names leading to the same file share its bytes.
    fn read_file(path: PathBuf) -> Option<Arc<[u8]>> {
        static FILES: OnceLock<Mutex<HashMap<PathBuf, Arc<[u8]>>>> = OnceLock::new();
        let files = FILES.get_or_init(Mutex::default);
        let lock = || files.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(data) = lock().get(&path) {
            return Some(Arc::clone(data));
        }
        let data: Arc<[u8]> = Arc::from(std::fs::read(&path).ok()?);
        // Another thread may have read the file meanwhile: share the bytes that went in first.
        Some(Arc::clone(lock().entry(path).or_insert(data)))
    }

    /// The file of a DirectWrite font.
    fn load(font: &Font) -> Option<SystemFont> {
        let face = font.create_font_face();
        let path = face.files().ok()?.first()?.font_file_path().ok()?;
        let data = read_file(path)?;
        Some(SystemFont {
            name: font.family_name(),
            data,
            index: face.get_index(),
        })
    }

    fn find_named(name: &str, bold: bool, italic: bool) -> Option<SystemFont> {
        if let Some(font) = in_family(name, bold, italic) {
            return load(&font);
        }
        let table = name_table();
        let key = name.to_lowercase();
        if let Some(r) = table.postscript.get(&key) {
            return by_ref(r).and_then(|f| load(&f));
        }
        for guess in name_guesses(name) {
            let (b, i) = (bold || guess.bold, italic || guess.italic);
            let compact: String = guess
                .family
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .to_lowercase();
            let family = in_family(&guess.family, b, i).or_else(|| {
                let spaced = table.compact_families.get(&compact)?;
                in_family(spaced, b, i)
            });
            if let Some(font) = family {
                return load(&font);
            }
        }
        None
    }

    /// `dwrote` asserts on failed calls; a panic is a font not found.
    fn guarded(f: impl FnOnce() -> Option<SystemFont>) -> Option<SystemFont> {
        catch_unwind(AssertUnwindSafe(f)).unwrap_or(None)
    }

    pub(super) fn named_font(name: &str, bold: bool, italic: bool) -> Option<SystemFont> {
        guarded(|| find_named(name, bold, italic))
    }

    pub(super) fn family_font(families: &[&str], bold: bool, italic: bool) -> Option<SystemFont> {
        guarded(|| {
            families
                .iter()
                .find_map(|f| in_family(f, bold, italic))
                .and_then(|font| load(&font))
        })
    }

    pub(super) fn font_with_char(families: &[&str], c: char) -> Option<SystemFont> {
        guarded(|| {
            families
                .iter()
                .filter_map(|f| in_family(f, false, false))
                .find(|font| {
                    // Glyph 0 is the "missing" glyph.
                    let glyphs = font.create_font_face().glyph_indices(&[c as u32]);
                    glyphs.is_ok_and(|g| g.first().is_some_and(|&g| g != 0))
                })
                .and_then(|font| load(&font))
        })
    }
}

#[cfg(test)]
mod tests {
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
        assert!(
            css_font_families(FontOs::Linux, CssFonts::Body).starts_with("\"Noto Sans CJK KR\"")
        );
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
}
