//! refdesk-core: document engine and view logic for refdesk.
//!
//! This crate holds everything that is not drawing or input handling. It must not depend on
//! egui, eframe or winit (rule R-4 in `docs/ARCHITECTURE.md`). Modules are added by later
//! work packages.

pub mod diff;
pub mod engine;
pub mod fingerprint;
pub mod geom;
pub mod ipc;
pub mod layout;
pub mod link;
pub mod markdown;
pub mod model;
pub mod models;
pub mod nav;
pub mod outline;
pub mod platform;
pub mod project;
pub mod recolor;
pub mod search;
pub mod store;
#[cfg(any(test, feature = "testutil"))]
pub mod testutil;
pub mod text;
pub mod translate;
pub mod workspace;

pub use diff::{
    Change, ChangeKind, DiffJob, DiffLimits, DiffOptions, DiffResult, Mark, MarkKind, Side, Span,
};
pub use engine::{
    DocKind, DocStatus, DocumentHandle, DocumentInfo, EngineError, EngineOptions, Notifier,
    Priority, RenderKey, RenderedImage, RenderedPage, is_document_name, markdown_line_length,
    set_markdown_line_length,
};
pub use fingerprint::{FileStamp, fingerprint_file, stamp};
pub use geom::{Point, Quad, Rect, Size};
pub use ipc::{IpcListener, IpcRequest, OpenTarget};
pub use layout::{LayoutParams, PageLayout};
pub use link::{Link, LinkTarget, RawLink};
pub use markdown::{MdGeometry, MdLineLength};
pub use model::{Location, ViewState, ZoomMode};
pub use nav::dest::{DestKind, Destination};
pub use nav::history::{History, Place};
pub use outline::{Outline, OutlineItem, OutlineNode};
pub use project::{
    Conflict, ConflictChoice, ConflictPolicy, ImportItem, ImportJob, ImportOutcome, ImportResult,
    ImportSnapshot, ImportState, Project, ProjectError, SkipReason, SourceSurvey, SurveyFile,
    SurveySnapshot, SurveyState, TrashEntry,
};
pub use recolor::{PageColors, PageColorsPref, effective_page_colors, toggled_page_colors};
pub use search::{
    MatchPart, ScopeChoice, SearchError, SearchJob, SearchMatch, SearchOptions, SearchQuery,
    SearchScope, SearchSnapshot, document_end, scope_choices, section_scope,
};
pub use store::config::{CaptureFormat, DEFAULT_JPEG_QUALITY, GpuLayers};
pub use store::prefs::{effective_capture_dir, effective_capture_format};
pub use store::{
    Annotations, Bookmark, DocAnnotations, GlobalMark, Highlight, HighlightColor, Item, ItemKind,
};
pub use store::{
    CaptureConfig, Config, DefaultZoom, DocRecord, DocStateDb, Language, LayoutNode, Paths, Prefs,
    RecentFolder, SaveStep, SaveTimer, ScrollSpeedItem, SearchHistory, SearchHistoryEntry, Session,
    SessionTab, SessionWindow, SessionWorkspace, Theme, TranslateBackendKind, TranslateConfig,
    atomic_write, clamp_scroll_speed, effective_markdown_line_length, effective_scroll_speed,
    effective_translate_config, effective_translate_mode, effective_translate_model,
    line_scroll_speed, multiplier_of_line_scroll_speed, scroll_speed_label, scroll_speed_menu,
    step_scroll_speed,
};
pub use text::{
    CopyOptions, PageText, Selection, TextBlock, TextChar, TextLine, TextPos, selection_text,
};
pub use translate::{
    EmbeddedBackend, OllamaBackend, OpenAiBackend, TranslateBackend, TranslateError, TranslateJob,
    TranslateKind, TranslateRequest, TranslateSnapshot, TranslateState, TranslationCache,
    backend_from_config,
};
pub use workspace::{
    EntryKind, ScanLimits, ScanOptions, WorkspaceEntry, WorkspaceIndex, WorkspaceScan,
    WorkspaceWatcher, natural_cmp,
};
