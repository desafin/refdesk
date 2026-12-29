//! `session.json`: what was open when the app last ran.

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::atomic::{Loaded, atomic_write, load_with};
use super::{FORMAT_VERSION, SAVED_HISTORY_ENTRIES, json_version, lenient_items, warn_if_newer};
use crate::model::ViewState;

/// Smallest and largest share of a split the first child may take.
const MIN_FRACTION: f32 = 0.05;
const MAX_FRACTION: f32 = 0.95;

/// Smallest and largest share of the sidebar the explorer may take.
const MIN_SIDEBAR_SPLIT: f32 = 0.1;
const MAX_SIDEBAR_SPLIT: f32 = 0.9;

/// The windows and tabs that were open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Format version of the file.
    pub version: u32,
    /// The windows, in the order they were opened.
    pub windows: Vec<SessionWindow>,
    /// Every tab, keyed by the key the layouts refer to.
    pub tabs: BTreeMap<String, SessionTab>,
    /// The folder opened as a workspace, if any.
    pub workspace: Option<SessionWorkspace>,
}

impl Default for Session {
    fn default() -> Session {
        Session {
            version: FORMAT_VERSION,
            windows: Vec::new(),
            tabs: BTreeMap::new(),
            workspace: None,
        }
    }
}

/// The workspace folder (`docs/ARCHITECTURE.md` §4.13) as remembered by the session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionWorkspace {
    /// The folder.
    pub root: PathBuf,
    /// Folders the explorer showed expanded, as paths relative to `root`.
    #[serde(default)]
    pub expanded: Vec<PathBuf>,
}

/// One window of the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionWindow {
    /// Whether this is the main window (closing it quits the app). Exactly one window has it.
    pub main: bool,
    /// Inner size in logical points. The position on screen is not stored.
    pub size: (f32, f32),
    /// Whether the window was maximized.
    pub maximized: bool,
    /// How the tabs are split and grouped.
    pub layout: LayoutNode,
    /// Whether the sidebar (explorer and outline together) was open. The name is kept from the
    /// time the sidebar held only the table of contents, so that stored files still match.
    pub toc_open: bool,
    /// Width of the sidebar in points.
    pub toc_width: f32,
    /// Whether the explorer section of the sidebar was expanded.
    pub explorer_open: bool,
    /// Whether the outline (table of contents) section of the sidebar was expanded.
    pub outline_open: bool,
    /// Share of the sidebar's height the explorer takes, within 0.1 ..= 0.9.
    pub sidebar_split: f32,
}

impl Default for SessionWindow {
    fn default() -> SessionWindow {
        SessionWindow {
            main: false,
            size: (1280.0, 800.0),
            maximized: false,
            layout: LayoutNode::default(),
            toc_open: false,
            toc_width: 260.0,
            explorer_open: true,
            outline_open: true,
            sidebar_split: default_fraction(),
        }
    }
}

fn default_fraction() -> f32 {
    0.5
}

/// The tab layout of a window: tab groups and the splits between them. This is our own format,
/// not the docking library's, so that a library upgrade cannot invalidate session files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayoutNode {
    /// A group of tabs shown one at a time.
    Tabs {
        /// Keys into [`Session::tabs`], in tab-bar order.
        #[serde(default)]
        tabs: Vec<String>,
        /// Index into `tabs` of the visible tab.
        #[serde(default)]
        active: usize,
    },
    /// Two areas side by side or one above the other.
    Split {
        /// `true` stacks the areas top to bottom, `false` puts them left to right.
        #[serde(default)]
        vertical: bool,
        /// Share of the space the first area takes, within 0.05 ..= 0.95.
        #[serde(default = "default_fraction")]
        fraction: f32,
        /// Left or top area.
        first: Box<LayoutNode>,
        /// Right or bottom area.
        second: Box<LayoutNode>,
    },
}

impl Default for LayoutNode {
    /// An empty tab group.
    fn default() -> LayoutNode {
        LayoutNode::Tabs {
            tabs: Vec::new(),
            active: 0,
        }
    }
}

impl LayoutNode {
    /// The tab keys of this layout in order (first area before second, tab-bar order).
    pub fn tab_keys(&self) -> TabKeys<'_> {
        TabKeys {
            pending: vec![self],
            current: [].iter(),
        }
    }
}

/// Iterator returned by [`LayoutNode::tab_keys`].
pub struct TabKeys<'a> {
    /// Nodes still to visit; the next one is at the end.
    pending: Vec<&'a LayoutNode>,
    current: std::slice::Iter<'a, String>,
}

impl<'a> Iterator for TabKeys<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        loop {
            if let Some(key) = self.current.next() {
                return Some(key.as_str());
            }
            match self.pending.pop()? {
                LayoutNode::Tabs { tabs, .. } => self.current = tabs.iter(),
                LayoutNode::Split { first, second, .. } => {
                    self.pending.push(second);
                    self.pending.push(first);
                }
            }
        }
    }
}

/// What one tab shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", from = "SessionTabRepr")]
pub enum SessionTab {
    /// A PDF and where the reader was in it.
    Pdf {
        /// The file.
        path: PathBuf,
        /// Position, zoom and history.
        view: ViewState,
        /// Whether this is a preview tab (replaced by the next file opened from the explorer).
        preview: bool,
    },
    /// A comparison of two PDFs.
    Diff {
        /// The left (older) file.
        left: PathBuf,
        /// The right (newer) file.
        right: PathBuf,
    },
}

/// Stored form of [`SessionTab`] in which a missing `view` is allowed.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SessionTabRepr {
    Pdf {
        path: PathBuf,
        #[serde(default)]
        view: Option<ViewState>,
        #[serde(default)]
        preview: bool,
    },
    Diff {
        left: PathBuf,
        right: PathBuf,
    },
}

impl From<SessionTabRepr> for SessionTab {
    fn from(repr: SessionTabRepr) -> SessionTab {
        match repr {
            SessionTabRepr::Pdf {
                path,
                view,
                preview,
            } => {
                let view = view.unwrap_or_else(|| ViewState::new(path.clone()));
                SessionTab::Pdf {
                    path,
                    view,
                    preview,
                }
            }
            SessionTabRepr::Diff { left, right } => SessionTab::Diff { left, right },
        }
    }
}

impl Session {
    /// Reads the session. Never fails: a missing or empty file gives an empty session, a damaged
    /// one gives an empty session and is moved to `.bad`. Windows or tabs that cannot be parsed
    /// are dropped (the original is then copied to `.bad`). The result is [`normalized`].
    ///
    /// [`normalized`]: Session::normalized
    pub fn load(path: &Path) -> Session {
        load_with(path, "session", parse_session).normalized()
    }

    /// The file's bytes. Histories are cut to the 50 entries around the current one.
    pub fn to_bytes(&self) -> io::Result<Vec<u8>> {
        let mut out = self.clone();
        out.version = FORMAT_VERSION;
        for tab in out.tabs.values_mut() {
            if let SessionTab::Pdf { view, .. } = tab {
                view.history = view.history.trimmed(SAVED_HISTORY_ENTRIES);
            }
        }
        serde_json::to_vec_pretty(&out).map_err(io::Error::other)
    }

    /// Writes the session with [`atomic_write`].
    pub fn save(&self, path: &Path) -> io::Result<()> {
        atomic_write(path, &self.to_bytes()?)
    }

    /// Repairs inconsistencies so the app can trust the session:
    ///
    /// * tab keys in a layout that are not in `tabs` are removed, and so are repeats of a key
    ///   already used earlier;
    /// * a tab group left with no tabs is removed, and a split that lost one side is replaced by
    ///   the other side (a window's root stays as an empty group);
    /// * tabs that no layout shows are removed from `tabs`;
    /// * if there is any window, exactly one is `main` (the first one marked, else the first);
    /// * `active` is moved into range and `fraction` into 0.05 ..= 0.95;
    /// * each window's `sidebar_split` is moved into 0.1 ..= 0.9.
    pub fn normalized(mut self) -> Session {
        let mut used = HashSet::new();
        for window in &mut self.windows {
            let layout = std::mem::take(&mut window.layout);
            window.layout = prune(layout, &self.tabs, &mut used).unwrap_or_default();
            window.sidebar_split = if window.sidebar_split.is_nan() {
                default_fraction()
            } else {
                window
                    .sidebar_split
                    .clamp(MIN_SIDEBAR_SPLIT, MAX_SIDEBAR_SPLIT)
            };
        }
        self.tabs.retain(|key, _| used.contains(key));

        if !self.windows.is_empty() {
            let main = self.windows.iter().position(|w| w.main).unwrap_or(0);
            for (i, window) in self.windows.iter_mut().enumerate() {
                window.main = i == main;
            }
        }
        self
    }
}

/// Removes unknown and repeated keys and empty parts; `None` when nothing is left.
fn prune(
    node: LayoutNode,
    tabs: &BTreeMap<String, SessionTab>,
    used: &mut HashSet<String>,
) -> Option<LayoutNode> {
    match node {
        LayoutNode::Tabs { tabs: keys, active } => {
            let active_key = keys.get(active).cloned();
            let kept: Vec<String> = keys
                .into_iter()
                .filter(|k| tabs.contains_key(k) && used.insert(k.clone()))
                .collect();
            if kept.is_empty() {
                return None;
            }
            // Keep the same tab visible when earlier ones were removed.
            let active = active_key
                .and_then(|k| kept.iter().position(|x| *x == k))
                .unwrap_or_else(|| active.min(kept.len() - 1));
            Some(LayoutNode::Tabs { tabs: kept, active })
        }
        LayoutNode::Split {
            vertical,
            fraction,
            first,
            second,
        } => {
            let first = prune(*first, tabs, used);
            let second = prune(*second, tabs, used);
            match (first, second) {
                (Some(first), Some(second)) => Some(LayoutNode::Split {
                    vertical,
                    fraction: if fraction.is_nan() {
                        default_fraction()
                    } else {
                        fraction.clamp(MIN_FRACTION, MAX_FRACTION)
                    },
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            }
        }
    }
}

fn parse_session(bytes: &[u8]) -> Result<Loaded<Session>, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let obj = value
        .as_object()
        .ok_or_else(|| "top level is not an object".to_string())?;
    warn_if_newer("session", json_version(obj));

    let mut dropped = Vec::new();
    let windows = lenient_items(obj.get("windows"), "windows", &mut dropped);
    let mut tabs = BTreeMap::new();
    match obj.get("tabs") {
        None => {}
        Some(serde_json::Value::Object(map)) => {
            for (key, item) in map {
                match serde_json::from_value::<SessionTab>(item.clone()) {
                    Ok(tab) => {
                        tabs.insert(key.clone(), tab);
                    }
                    Err(e) => dropped.push(format!("tabs.{key}: {e}")),
                }
            }
        }
        Some(_) => dropped.push("tabs: expected an object".to_string()),
    }
    let workspace = match obj.get("workspace") {
        None | Some(serde_json::Value::Null) => None,
        Some(item) => match serde_json::from_value::<SessionWorkspace>(item.clone()) {
            Ok(workspace) => Some(workspace),
            Err(e) => {
                dropped.push(format!("workspace: {e}"));
                None
            }
        },
    };
    Ok(Loaded {
        value: Session {
            version: FORMAT_VERSION,
            windows,
            tabs,
            workspace,
        },
        dropped: (!dropped.is_empty()).then(|| dropped.join("; ")),
    })
}

#[cfg(test)]
mod tests;
