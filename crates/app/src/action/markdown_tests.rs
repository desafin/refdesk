use super::scroll_tests::ScratchDir;
use super::*;
use crate::views::test_support::{MARKDOWN_LINE_LENGTH, watch_repaints};
use refdesk_core::{DocKind, MdLineLength, Prefs};
use std::sync::PoisonError;

/// Runs empty frames until `check` holds: egui calls the repaint callback again only after
/// a frame has taken the previous request.
fn frames_until(
    ctx: &egui::Context,
    repaints: &crate::views::test_support::Repaints,
    what: &str,
    mut check: impl FnMut() -> bool,
) {
    let deadline = std::time::Instant::now() + crate::views::test_support::TIMEOUT;
    loop {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        if check() {
            return;
        }
        repaints.wait_one(what, deadline);
    }
}

fn info_of(state: &AppState, path: &Path) -> Option<Arc<refdesk_core::DocumentInfo>> {
    state
        .docs
        .get(state.docs.find(&normalize_path(path))?)?
        .info()
}

#[test]
fn a_new_line_length_lays_out_the_open_markdown_documents_again() {
    // The line length is one for the process: no app may start in another test and put it
    // back to Normal before the document is laid out again with Wide.
    let _hold = MARKDOWN_LINE_LENGTH
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let dir = ScratchDir::new("md-line");
    let md = dir.0.join("notes.md");
    std::fs::write(&md, "# Notes\n\nSome text.\n").expect("write");
    let pdf = refdesk_core::testutil::PdfBuilder::new()
        .page(300.0, 400.0, |p| {
            p.text(20.0, 50.0, 12.0, "pdf");
        })
        .write_temp("md-line");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    state.paths = Some(dir.paths());
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(&md.to_string_lossy())]),
        &ctx,
    );
    dispatch(
        &mut state,
        Action::OpenFiles(vec![OpenTarget::parse(&pdf.path().to_string_lossy())]),
        &ctx,
    );
    frames_until(&ctx, &repaints, "both open", || {
        info_of(&state, &md).is_some() && info_of(&state, pdf.path()).is_some()
    });
    let before = info_of(&state, &md).expect("md");
    assert_eq!(before.kind, DocKind::Markdown);
    assert_eq!(before.line_length, Some(MdLineLength::Normal));
    assert_eq!(
        markdown_docs_to_reload(state.docs.iter(), MdLineLength::Normal),
        Vec::new()
    );
    assert_eq!(
        markdown_docs_to_reload(state.docs.iter(), MdLineLength::Wide).len(),
        1,
        "only the Markdown document"
    );

    dispatch(
        &mut state,
        Action::SetMarkdownLineLength(MdLineLength::Wide),
        &ctx,
    );
    assert_eq!(state.markdown_line_length(), MdLineLength::Wide);
    assert_eq!(
        Prefs::load(&dir.paths().prefs_file()).markdown_line_length,
        Some(MdLineLength::Wide)
    );
    assert!(state.status_notice.is_some());
    frames_until(
        &ctx,
        &repaints,
        "the Markdown document laid out again",
        || info_of(&state, &md).is_some_and(|i| i.generation == 1),
    );
    let after = info_of(&state, &md).expect("md");
    assert_eq!(after.line_length, Some(MdLineLength::Wide));
    assert!(after.page_sizes[0].w > before.page_sizes[0].w);
    assert_eq!(info_of(&state, pdf.path()).expect("pdf").generation, 0);
    refdesk_core::set_markdown_line_length(MdLineLength::Normal);
}

#[test]
fn a_link_to_a_heading_of_another_document_waits_in_its_tab() {
    let dir = ScratchDir::new("md-anchor");
    let md = dir.0.join("guide.md");
    std::fs::write(&md, "# Guide\n\n## Install\n\ntext\n").expect("write");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(
        &mut state,
        Action::OpenAtAnchor {
            path: md.clone(),
            anchor: "install".into(),
        },
        &ctx,
    );
    let tab = state.focus.expect("a tab");
    let pdf = state.tabs.pdf(tab).expect("document tab");
    assert_eq!(pdf.ui.pending_anchor.as_deref(), Some("install"));
    // Opening it again by a link focuses the same tab and asks again.
    dispatch(
        &mut state,
        Action::OpenAtAnchor {
            path: md,
            anchor: "guide".into(),
        },
        &ctx,
    );
    assert_eq!(state.focus, Some(tab));
    let pdf = state.tabs.pdf(tab).expect("document tab");
    assert_eq!(pdf.ui.pending_anchor.as_deref(), Some("guide"));
}

/// An opener that records what it was asked to open.
#[derive(Default)]
struct Recorder(std::sync::Mutex<Vec<PathBuf>>);

impl crate::panels::explorer::FolderOpener for Recorder {
    fn open_folder(&self, dir: &Path, ctx: &egui::Context) -> crate::panels::explorer::Opening {
        self.0.lock().expect("lock").push(dir.to_path_buf());
        crate::task::Background::spawn("test-open", ctx, || Ok(()))
    }
}

#[test]
fn another_local_file_opens_only_after_the_confirmation() {
    let dir = ScratchDir::new("md-confirm");
    // On Windows a `.jar` runs (PORT-7); a file of an unknown type is asked about there.
    let file = dir.0.join(if cfg!(unix) {
        "tool.jar"
    } else {
        "diagram.drawio"
    });
    std::fs::write(&file, "PK").expect("write");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    let opener = Arc::new(Recorder::default());
    state.help.opener = Arc::clone(&opener) as Arc<dyn crate::panels::explorer::FolderOpener>;
    let opened = |o: &Recorder| o.0.lock().expect("lock").clone();

    // Asked, nothing opened yet.
    dispatch(&mut state, Action::OpenWithDefaultApp(file.clone()), &ctx);
    assert_eq!(state.open_confirm.as_deref(), Some(file.as_path()));
    assert!(opened(&opener).is_empty());
    // "Cancel".
    dispatch(
        &mut state,
        Action::ConfirmOpenWithDefaultApp { open: false },
        &ctx,
    );
    assert_eq!(state.open_confirm, None);
    assert!(opened(&opener).is_empty());
    // Asked again, "Open".
    dispatch(&mut state, Action::OpenWithDefaultApp(file.clone()), &ctx);
    dispatch(
        &mut state,
        Action::ConfirmOpenWithDefaultApp { open: true },
        &ctx,
    );
    assert_eq!(state.open_confirm, None);
    assert_eq!(opened(&opener), vec![file.clone()]);
    // A file that became executable while the question was open is refused after all.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dispatch(&mut state, Action::OpenWithDefaultApp(file.clone()), &ctx);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        dispatch(
            &mut state,
            Action::ConfirmOpenWithDefaultApp { open: true },
            &ctx,
        );
        assert_eq!(opened(&opener).len(), 1);
        assert!(state.status_notice.is_some());
    }
}

#[cfg(unix)]
#[test]
fn an_executable_a_link_points_to_is_not_started() {
    use std::os::unix::fs::PermissionsExt;
    let dir = ScratchDir::new("md-exec");
    let script = dir.0.join("setup.sh");
    std::fs::write(&script, "#!/bin/sh\n").expect("write");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::OpenWithDefaultApp(script), &ctx);
    assert_eq!(state.open_confirm, None, "not even asked");
    let notice = state.status_notice.expect("a notice");
    assert_eq!(
        notice.text,
        crate::i18n::tr("link.not_opened").replace("{name}", "setup.sh")
    );
}

#[cfg(windows)]
#[test]
fn on_windows_programs_and_files_on_another_computer_are_not_opened() {
    let dir = ScratchDir::new("md-win");
    let tool = dir.0.join("setup.cmd");
    std::fs::write(&tool, "@echo off\n").expect("write");
    let ctx = egui::Context::default();
    let mut state = AppState::new();
    dispatch(&mut state, Action::OpenWithDefaultApp(tool), &ctx);
    assert_eq!(state.open_confirm, None, "not even asked");
    let notice = state.status_notice.take().expect("a notice");
    assert_eq!(
        notice.text,
        crate::i18n::tr("link.not_opened").replace("{name}", "setup.cmd")
    );
    let remote = PathBuf::from(r"\\server\share\spec.pdf");
    dispatch(&mut state, Action::OpenWithDefaultApp(remote), &ctx);
    assert_eq!(state.open_confirm, None, "not even asked");
    let notice = state.status_notice.expect("a notice");
    assert_eq!(
        notice.text,
        crate::i18n::tr("link.remote_not_opened").replace("{name}", "spec.pdf")
    );
}
