//! The application's operating-system differences that touch the desktop: other programs, the
//! clipboard, the console, how the windows present themselves (rule R-11,
//! `docs/ARCHITECTURE.md` §4.18). Decisions live in `refdesk_core::platform` or in the plain
//! functions at the end of this file, which both systems test; the rest only runs things.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use egui::epaint::text::{FallbackRequest, FontData, FontInsert, FontPriority, InsertFontFamily};
use refdesk_core::platform::fonts::{self, FontOs};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as os;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// Hands a web address, a file or a folder to the desktop's default program and waits for the
/// launcher to finish (not for the program it starts). Blocks: call it off the UI thread.
/// Whether the target may be opened is decided before (links: `is_dangerous_to_open`).
///
/// * Linux: `xdg-open TARGET`.
/// * Windows: `ShellExecuteExW` with the `open` verb, without Windows' own error dialogs (the
///   error comes back as the text of the system's message). Never through `cmd /c start`, which
///   would read the target as a command line.
pub fn open_with_default(target: &OsStr) -> Result<(), String> {
    os::open_with_default(target)
}

/// Shows `file` in the file manager. Blocks like [`open_with_default`].
///
/// * Linux: opens the folder that holds it ([`open_with_default`] of the parent).
/// * Windows: `explorer.exe /select,"FILE"`: the folder, with the file selected
///   ([`explorer_select_argument`]).
pub fn show_in_file_manager(file: &Path) -> Result<(), String> {
    os::show_in_file_manager(file)
}

/// The application's identity on Windows' task bar: windows of processes with the same value
/// are grouped under one button, and the Start menu shortcut the installer makes (WP-105)
/// carries it too, so pinning works. Never change it once released.
#[cfg_attr(
    unix,
    allow(dead_code, reason = "Windows only; the installer uses the same value")
)]
pub const APP_USER_MODEL_ID: &str = "desafin.refdesk";

/// Tells the system which application this process is, before the first window opens.
///
/// * Linux: nothing (each window carries its app id, [`with_app_identity`]).
/// * Windows: `SetCurrentProcessExplicitAppUserModelID(`[`APP_USER_MODEL_ID`]`)`.
pub fn set_app_identity() {
    os::set_app_identity()
}

/// Gives a window the application's identity.
///
/// * Linux: the app id `refdesk`, so that GNOME matches the window to `refdesk.desktop`
///   (`StartupWMClass=refdesk`) and its icon.
/// * Windows: the icon of `assets/refdesk.ico` for the title bar and Alt+Tab (the executable
///   carries the same icon as a resource for Explorer and the task bar, `build.rs`).
pub fn with_app_identity(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    os::with_app_identity(builder)
}

/// The part of the primary screen that windows may cover (without the task bar), in points.
/// Read once; later calls give the same answer, so a window's builder stays the same from frame
/// to frame (egui would move a window whose builder changes).
///
/// * Linux: `None`; GNOME fits a window that is too big into the screen itself.
/// * Windows: the work area of the primary monitor (`GetMonitorInfoW`) divided by its scale
///   (`GetDpiForMonitor`). Windows opens a window as big as it is asked, past the screen's edge,
///   so [`crate::session::fit_on_screen`] shrinks it first.
pub fn screen_work_area() -> Option<egui::Rect> {
    os::screen_work_area()
}

/// Adds the interface's last resort for a character no font egui found has, asked after egui's
/// own lookup of the system fonts ([`fonts::ui_fallback_font`]).
///
/// * Linux: nothing; egui's lookup through fontconfig finds a font for any character.
/// * Windows: Segoe UI Symbol (`⏷` of the zoom button), then Malgun Gothic (the fullwidth
///   `＋ － ～` of the changes panel). egui asks DirectWrite for six generic families only.
pub fn add_font_fallback(ctx: &egui::Context) {
    if !fonts::ui_fallback_families(FontOs::CURRENT).is_empty() {
        ctx.add_font_provider(Arc::new(fallback_font_for));
    }
}

/// The font [`add_font_fallback`] gives egui for the first character of `request`.
fn fallback_font_for(request: &FallbackRequest<'_>) -> Option<FontInsert> {
    let c = request.cluster.chars().next()?;
    let font = fonts::ui_fallback_font(c)?;
    Some(FontInsert {
        // The same name for each family that asks, so that egui keeps the font once.
        name: format!("refdesk:{}:{}", font.name, font.index),
        data: FontData::from_blob(Arc::new(font.data), font.index),
        families: vec![InsertFontFamily {
            family: request.family.clone(),
            priority: FontPriority::Lowest,
        }],
    })
}

/// Lets `--help`, `--version`, `--translate` and command line errors, and the log, reach the
/// terminal refdesk was started from.
///
/// * Linux: nothing; standard output and error are the terminal's already.
/// * Windows: the executable is a GUI program (no console window opens when it starts from
///   Explorer or the Start menu, PORT-10), so it attaches to its parent's console
///   (`AttachConsole(ATTACH_PARENT_PROCESS)`) when there is one. Output that is redirected to a
///   file or a pipe goes there instead, untouched.
pub fn attach_console() {
    os::attach_console()
}

/// The `wl-copy` program the screen capture copies images with, when there is one.
///
/// * Linux: `wl-copy` on `PATH`, in a Wayland session only.
/// * Windows: never (the capture copies through egui).
pub fn wl_copy_program() -> Option<PathBuf> {
    if !os::wayland_session() {
        return None;
    }
    std::env::var_os("PATH")
        .and_then(|path| crate::overlays::capture::find_in_path("wl-copy", &path))
}

/// The argument `explorer.exe` needs to show `path` selected in its folder: `/select,"PATH"`,
/// with `\` separators and without the `\\?\` long path prefix, which Explorer does not take.
/// It is passed as it is (Explorer does not split its command line the usual way), so a path
/// with a quote or a NUL, which no Windows file has, is refused rather than quoted.
#[cfg_attr(unix, allow(dead_code, reason = "used on Windows, tested on both"))]
pub fn explorer_select_argument(path: &str) -> Result<String, String> {
    if path.contains(['"', '\0']) || path.is_empty() {
        return Err(format!("cannot show {path:?} in Explorer"));
    }
    let path = path.replace('/', "\\");
    let path = match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.starts_with(r"UNC\") => format!(r"\\{}", &rest[4..]),
        Some(rest) => rest.to_string(),
        None => path,
    };
    Ok(format!("/select,\"{path}\""))
}

/// The text a target is handed to the shell as: refused when it has a NUL (the wide string
/// would end there and something else would be opened).
#[cfg_attr(unix, allow(dead_code, reason = "used on Windows, tested on both"))]
pub fn shell_target(target: &str) -> Result<&str, String> {
    if target.is_empty() || target.contains('\0') {
        Err(format!("cannot open {target:?}"))
    } else {
        Ok(target)
    }
}

/// The PNG picture of the `size` × `size` entry of an icon file (`.ico`) whose entries are
/// stored as PNG, as `scripts/make-ico.py` writes them. `None` when there is no such entry or
/// the file is not an icon file.
#[cfg_attr(unix, allow(dead_code, reason = "used on Windows, tested on both"))]
pub fn ico_png_entry(ico: &[u8], size: u32) -> Option<&[u8]> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(ico.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    let count = usize::from(u16_at(4)?);
    (0..count).find_map(|i| {
        let entry = 6 + 16 * i;
        let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
        let (w, h) = (side(*ico.get(entry)?), side(*ico.get(entry + 1)?));
        if (w, h) != (size, size) {
            return None;
        }
        let len = usize::try_from(u32_at(entry + 8)?).ok()?;
        let offset = usize::try_from(u32_at(entry + 12)?).ok()?;
        let data = ico.get(offset..offset.checked_add(len)?)?;
        data.starts_with(b"\x89PNG\r\n\x1a\n").then_some(data)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The icon of the executable and the windows.
    const ICO: &[u8] = include_bytes!("../../../../assets/refdesk.ico");

    #[test]
    fn the_icon_file_has_every_size_windows_asks_for() {
        for size in [16, 20, 24, 32, 40, 48, 64, 256] {
            let png = ico_png_entry(ICO, size).unwrap_or_else(|| panic!("{size} px"));
            // The PNG header says the same size.
            let w = u32::from_be_bytes(png[16..20].try_into().unwrap());
            let h = u32::from_be_bytes(png[20..24].try_into().unwrap());
            assert_eq!((w, h), (size, size));
        }
        assert!(ico_png_entry(ICO, 128).is_none());
        assert!(ico_png_entry(b"not an icon", 16).is_none());
        assert!(ico_png_entry(&ICO[..40], 256).is_none(), "cut short");
    }

    #[test]
    fn explorer_gets_one_select_argument() {
        assert_eq!(
            explorer_select_argument(r"C:\Users\u\문서\a b.pdf").unwrap(),
            r#"/select,"C:\Users\u\문서\a b.pdf""#
        );
        assert_eq!(
            explorer_select_argument("C:/docs/a.pdf").unwrap(),
            r#"/select,"C:\docs\a.pdf""#
        );
        assert_eq!(
            explorer_select_argument(r"\\?\C:\docs\a.pdf").unwrap(),
            r#"/select,"C:\docs\a.pdf""#
        );
        assert_eq!(
            explorer_select_argument(r"\\?\UNC\server\share\a.pdf").unwrap(),
            r#"/select,"\\server\share\a.pdf""#
        );
        // Commas and spaces stay inside the quotes.
        assert_eq!(
            explorer_select_argument(r"C:\a,b\x.pdf").unwrap(),
            r#"/select,"C:\a,b\x.pdf""#
        );
        for bad in [r#"C:\a"b.pdf"#, "C:\\a\0.pdf", ""] {
            assert!(explorer_select_argument(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_app_user_model_id_has_the_form_windows_asks_for() {
        // At most 128 characters, no spaces, `Company.Product` (Microsoft's guidance).
        assert!(APP_USER_MODEL_ID.len() <= 128);
        assert!(!APP_USER_MODEL_ID.contains(' '));
        assert_eq!(APP_USER_MODEL_ID.split('.').count(), 2);
    }

    #[test]
    fn the_font_fallback_answers_only_where_egui_finds_nothing() {
        let request = |cluster| FallbackRequest {
            cluster,
            family: &egui::FontFamily::Proportional,
        };
        let name = |cluster| fallback_font_for(&request(cluster)).map(|f| f.name);
        assert_eq!(name(""), None);
        if FontOs::CURRENT == FontOs::Linux {
            assert_eq!(name("⏷"), None);
        } else {
            // The family's name as DirectWrite gives it, which may be localized (맑은 고딕).
            let named = |family| {
                let font = fonts::named_font(family, false, false).expect(family);
                Some(format!("refdesk:{}:{}", font.name, font.index))
            };
            assert_eq!(name("⏷"), named("Segoe UI Symbol"));
            assert_eq!(name("＋"), named("Malgun Gothic"));
        }
    }

    #[test]
    fn the_installer_gives_its_shortcuts_the_app_user_model_id() {
        // The Start menu shortcut and the running windows must carry the same ID, or Windows
        // shows them as two taskbar buttons (WP-105).
        let script = include_str!("../../../../packaging/windows/refdesk.iss");
        let define = format!("#define AppUserModelID \"{APP_USER_MODEL_ID}\"");
        assert!(script.lines().any(|line| line == define), "{define}");
        let shortcuts: Vec<&str> = script
            .lines()
            .filter(|line| {
                line.starts_with("Name:") && line.contains(r#"; Filename: "{app}\{#AppExe}""#)
            })
            .collect();
        // refdesk and "Install the translation model" (`--install-model`, WP-107) in the Start
        // menu, refdesk on the desktop. The model shortcut has an ID of its own: the Start menu
        // lists one entry per ID (its window still joins refdesk's button, see the script).
        assert_eq!(shortcuts.len(), 3, "Start menu and desktop: {shortcuts:?}");
        for line in shortcuts {
            let id = if line.contains("--install-model") {
                r#"AppUserModelID: "{#InstallModelUserModelID}""#
            } else {
                r#"AppUserModelID: "{#AppUserModelID}""#
            };
            assert!(line.contains(id), "{line}");
        }
    }

    #[test]
    fn shell_targets_with_a_nul_are_refused() {
        assert_eq!(
            shell_target("https://example.org/a b"),
            Ok("https://example.org/a b")
        );
        assert_eq!(shell_target(r"C:\a.txt"), Ok(r"C:\a.txt"));
        assert!(shell_target("C:\\a.txt\0.exe").is_err());
        assert!(shell_target("").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_icon_decodes() {
        let builder = with_app_identity(egui::ViewportBuilder::default());
        let icon = builder.icon.expect("an icon");
        assert!(icon.width >= 32 && icon.rgba.len() == (icon.width * icon.height * 4) as usize);
    }
}
