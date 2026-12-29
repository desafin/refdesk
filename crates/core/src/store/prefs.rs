//! `prefs.json`: settings changed from inside the app (see `docs/ARCHITECTURE.md` §4.10).
//!
//! `config.toml` belongs to the user and the app never rewrites it, so a value picked in a menu
//! lives here instead. A value present here wins over the same item of `config.toml`.
//!
//! The scroll speed rules (the allowed range, the menu steps, stepping up and down) are here too
//! so that they are tested without a window (R-10).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::atomic::{Loaded, atomic_write, load_with};
use super::config::{CaptureFormat, Config, Theme, TranslateConfig};
use super::paths::Paths;
use super::{FORMAT_VERSION, json_version, warn_if_newer};
use crate::diff::{MarginSide, Margins};
use crate::markdown::MdLineLength;
use crate::recolor::PageColorsPref;

/// Smallest scroll speed multiplier that is accepted.
pub const MIN_SCROLL_SPEED: f32 = 0.25;
/// Largest scroll speed multiplier that is accepted.
pub const MAX_SCROLL_SPEED: f32 = 10.0;
/// The multiplier used when neither `prefs.json` nor `config.toml` says anything.
pub const DEFAULT_SCROLL_SPEED: f32 = 2.5;
/// Logical pixels one mouse wheel notch scrolls at multiplier 1 (egui's own default).
pub const BASE_LINE_SCROLL_SPEED: f32 = 40.0;
/// The multipliers of the scroll speed menu, ascending.
pub const SCROLL_SPEED_STEPS: [f32; 9] = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 8.0];

/// Two multipliers closer than this are the same one.
const SAME_SPEED: f32 = 0.005;

/// Settings the user changed inside the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// Format version of the file.
    pub version: u32,
    /// The theme picked in the menu (VIEW-7). `None` means "use `config.toml`".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    /// The page colours picked in the menu (VIEW-7). `None` means [`PageColorsPref::Original`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_colors: Option<PageColorsPref>,
    /// The scroll speed multiplier picked in the menu. `None` means "use `config.toml`".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_speed: Option<f32>,
    /// The Markdown line length picked in the menu (MD-8). `None` means "use `config.toml`".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub markdown_line_length: Option<MdLineLength>,
    /// Whether translation mode is on. `None` (never switched) means off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translate_mode: Option<bool>,
    /// The translation model picked in the menu. `None` means "use `config.toml`".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translate_model: Option<String>,
    /// The page margins a comparison leaves out, as last used. A new comparison starts with
    /// these. All zero (the default) is not written.
    #[serde(skip_serializing_if = "Margins::is_zero")]
    pub diff_margins: Margins,
    /// The format of saved captures picked in the menu (SHOT-8). `None` means "use
    /// `config.toml`".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_format: Option<CaptureFormat>,
    /// The capture folder picked in the menu (SHOT-10). `None` means "use `config.toml`, else
    /// the default".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_dir: Option<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            version: FORMAT_VERSION,
            theme: None,
            page_colors: None,
            scroll_speed: None,
            markdown_line_length: None,
            translate_mode: None,
            translate_model: None,
            diff_margins: Margins::default(),
            capture_format: None,
            capture_dir: None,
        }
    }
}

impl Prefs {
    /// Reads the preferences. Never fails: a missing or empty file gives the defaults; a file
    /// that is not a JSON object gives the defaults and is moved to `.bad` (R-8). Unknown fields
    /// are ignored; a field of the wrong type takes its default and is logged.
    pub fn load(path: &Path) -> Prefs {
        load_with(path, "prefs", |bytes| {
            let value: serde_json::Value =
                serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            let serde_json::Value::Object(obj) = value else {
                return Err("expected a JSON object".to_string());
            };
            warn_if_newer("prefs", json_version(&obj));
            let theme = enum_field(&obj, "theme");
            let page_colors = enum_field(&obj, "page_colors");
            let scroll_speed = match obj.get("scroll_speed") {
                None | Some(serde_json::Value::Null) => None,
                Some(v) => match v.as_f64().filter(|s| s.is_finite()) {
                    Some(s) => Some(s as f32),
                    None => {
                        log::warn!("prefs: scroll_speed: expected a number, got {v}; ignored");
                        None
                    }
                },
            };
            let translate_mode = match obj.get("translate_mode") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::Bool(b)) => Some(*b),
                Some(v) => {
                    log::warn!("prefs: translate_mode: expected true or false, got {v}; ignored");
                    None
                }
            };
            let translate_model = match obj.get("translate_model") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(m)) if !m.trim().is_empty() => {
                    Some(m.trim().to_string())
                }
                Some(v) => {
                    log::warn!("prefs: translate_model: expected a model name, got {v}; ignored");
                    None
                }
            };
            let diff_margins = load_margins(obj.get("diff_margins"));
            let markdown_line_length = enum_field(&obj, "markdown_line_length");
            let capture_format = enum_field(&obj, "capture_format");
            let capture_dir = match obj.get("capture_dir") {
                None | Some(serde_json::Value::Null) => None,
                Some(serde_json::Value::String(d)) if !d.trim().is_empty() => {
                    Some(PathBuf::from(d))
                }
                Some(v) => {
                    log::warn!("prefs: capture_dir: expected a folder, got {v}; ignored");
                    None
                }
            };
            Ok(Loaded {
                value: Prefs {
                    version: FORMAT_VERSION,
                    theme,
                    page_colors,
                    scroll_speed,
                    markdown_line_length,
                    translate_mode,
                    translate_model,
                    diff_margins,
                    capture_format,
                    capture_dir,
                },
                dropped: None,
            })
        })
    }

    /// Writes the preferences with [`atomic_write`].
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut out = self.clone();
        out.version = FORMAT_VERSION;
        let bytes = serde_json::to_vec_pretty(&out).map_err(io::Error::other)?;
        atomic_write(path, &bytes)
    }
}

/// The margins of a comparison from the `diff_margins` entry: a missing entry gives none; an
/// entry that is not an object, or a side that is not a number, is logged and read as 0.
/// Values are limited to the allowed range.
fn load_margins(value: Option<&serde_json::Value>) -> Margins {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Margins::default();
    };
    let Some(obj) = value.as_object() else {
        log::warn!("prefs: diff_margins: expected an object, got {value}; ignored");
        return Margins::default();
    };
    let mut margins = Margins::default();
    for side in MarginSide::ALL {
        let key = match side {
            MarginSide::Top => "top",
            MarginSide::Bottom => "bottom",
            MarginSide::Left => "left",
            MarginSide::Right => "right",
        };
        match obj.get(key) {
            None | Some(serde_json::Value::Null) => {}
            Some(v) => match v.as_f64().filter(|n| n.is_finite()) {
                Some(n) => margins.set(side, n as f32),
                None => {
                    log::warn!("prefs: diff_margins.{key}: expected a number, got {v}; ignored")
                }
            },
        }
    }
    margins.clamped()
}

/// The value of a field holding one of the names of an enum; a missing, null or unknown value is
/// `None` (logged when present).
fn enum_field<T: serde::de::DeserializeOwned>(
    obj: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Option<T> {
    match obj.get(name) {
        None | Some(serde_json::Value::Null) => None,
        Some(v) => match serde_json::from_value(v.clone()) {
            Ok(t) => Some(t),
            Err(_) => {
                log::warn!("prefs: {name}: unknown value {v}; ignored");
                None
            }
        },
    }
}

/// The theme to use: the preference if there is one, else `config.toml`'s (VIEW-7).
pub fn effective_theme(prefs: &Prefs, config: &Config) -> Theme {
    prefs.theme.unwrap_or(config.theme)
}

/// The Markdown line length to use (MD-8): the preference if there is one, else
/// `config.toml`'s.
pub fn effective_markdown_line_length(prefs: &Prefs, config: &Config) -> MdLineLength {
    prefs
        .markdown_line_length
        .unwrap_or(config.markdown_line_length)
}

/// The format of saved captures (SHOT-8): the preference if there is one, else `config.toml`'s.
pub fn effective_capture_format(prefs: &Prefs, config: &Config) -> CaptureFormat {
    prefs.capture_format.unwrap_or(config.capture.format)
}

/// The folder captures are saved in (SHOT-10): the one picked in the menu, else `config.toml`'s
/// `[capture] dir`, else the default of `paths`.
pub fn effective_capture_dir(prefs: &Prefs, config: &Config, paths: &Paths) -> PathBuf {
    prefs
        .capture_dir
        .clone()
        .unwrap_or_else(|| config.capture_dir(paths))
}

/// `speed` limited to [`MIN_SCROLL_SPEED`]..=[`MAX_SCROLL_SPEED`]; something that is not a
/// number gives [`DEFAULT_SCROLL_SPEED`].
pub fn clamp_scroll_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(MIN_SCROLL_SPEED, MAX_SCROLL_SPEED)
    } else {
        DEFAULT_SCROLL_SPEED
    }
}

/// The scroll speed to use: the preference if there is one, else `config.toml`'s, limited to the
/// allowed range.
pub fn effective_scroll_speed(prefs: &Prefs, config: &Config) -> f32 {
    clamp_scroll_speed(prefs.scroll_speed.unwrap_or(config.scroll_speed))
}

/// Whether translation mode is on: the preference, off when it was never set.
pub fn effective_translate_mode(prefs: &Prefs) -> bool {
    prefs.translate_mode.unwrap_or(false)
}

/// The model to translate with: the one picked in the app if there is one, else
/// `config.toml`'s.
pub fn effective_translate_model(prefs: &Prefs, config: &TranslateConfig) -> String {
    prefs
        .translate_model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map_or_else(|| config.model.clone(), str::to_string)
}

/// `config` with the model replaced by [`effective_translate_model`]: what the backend is built
/// from.
pub fn effective_translate_config(prefs: &Prefs, config: &TranslateConfig) -> TranslateConfig {
    TranslateConfig {
        model: effective_translate_model(prefs, config),
        ..config.clone()
    }
}

/// The multiplier one step above (`up`) or below `current` in [`SCROLL_SPEED_STEPS`]. A value
/// between steps moves to the nearest step in that direction. At or beyond the end of the list
/// the value stays as it is.
pub fn step_scroll_speed(current: f32, up: bool) -> f32 {
    let next = if up {
        SCROLL_SPEED_STEPS
            .iter()
            .copied()
            .find(|s| *s > current + SAME_SPEED)
    } else {
        SCROLL_SPEED_STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < current - SAME_SPEED)
    };
    next.unwrap_or(current)
}

/// One row of the scroll speed menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSpeedItem {
    /// The multiplier the row sets.
    pub speed: f32,
    /// The row is the current speed (shown with a check mark).
    pub checked: bool,
}

/// The rows of the scroll speed menu for the current speed: every step, plus the current value
/// in its place when it is not a step (it came from the configuration file).
pub fn scroll_speed_menu(current: f32) -> Vec<ScrollSpeedItem> {
    let same = |a: f32, b: f32| (a - b).abs() < SAME_SPEED;
    let mut items: Vec<ScrollSpeedItem> = SCROLL_SPEED_STEPS
        .iter()
        .map(|s| ScrollSpeedItem {
            speed: *s,
            checked: same(*s, current),
        })
        .collect();
    if !items.iter().any(|i| i.checked) {
        let at = items
            .iter()
            .position(|i| i.speed > current)
            .unwrap_or(items.len());
        items.insert(
            at,
            ScrollSpeedItem {
                speed: current,
                checked: true,
            },
        );
    }
    items
}

/// "2.5×": the multiplier with at most two decimals.
pub fn scroll_speed_label(speed: f32) -> String {
    let text = format!("{speed:.2}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text}×")
}

/// The egui `line_scroll_speed` for a multiplier.
pub fn line_scroll_speed(multiplier: f32) -> f32 {
    BASE_LINE_SCROLL_SPEED * multiplier
}

/// The multiplier an egui `line_scroll_speed` stands for.
pub fn multiplier_of_line_scroll_speed(line_scroll_speed: f32) -> f32 {
    line_scroll_speed / BASE_LINE_SCROLL_SPEED
}

#[cfg(test)]
mod tests;
