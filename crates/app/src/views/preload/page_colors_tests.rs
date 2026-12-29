use super::*;

use crate::action::{Action, OpenTarget, dispatch};
use crate::views::test_support::watch_repaints;
use crate::views::textures::collect_rendered;
use refdesk_core::testutil::PdfBuilder;

#[test]
fn the_preload_runs_again_in_new_page_colours() {
    let pdf = PdfBuilder::new()
        .page(300.0, 400.0, |p| {
            p.text(20.0, 50.0, 20.0, "ONE");
        })
        .page(300.0, 400.0, |p| {
            p.text(20.0, 50.0, 20.0, "TWO");
        })
        .page(300.0, 400.0, |_| {})
        .write_temp("preload-colors");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    let target = OpenTarget {
        path: pdf.path().to_path_buf(),
        page: None,
    };
    dispatch(&mut state, Action::OpenFiles(vec![target]), &ctx);
    let doc_id = state.focused_pdf().map(|(_, p)| p.doc).expect("tab");
    let frame = |state: &mut AppState| {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            collect_rendered(ui.ctx(), &state.docs, &mut state.textures);
            step(ui.ctx(), state);
        })
        .drop_without_applying_deltas();
    };
    let all_previews = |state: &AppState| {
        let Some(scale) = state.preload.scale_milli(doc_id) else {
            return false;
        };
        (0..3).all(|page| {
            state.textures.has_preview(
                doc_id,
                RenderKey {
                    page,
                    scale_milli: scale,
                    generation: 0,
                },
            )
        })
    };
    repaints.wait_until("original previews", || {
        frame(&mut state);
        all_previews(&state) && state.preload.progress(doc_id).is_none()
    });
    let doc = state.docs.get(doc_id).expect("doc").clone();
    assert_eq!(doc.page_colors(), PageColors::Original);

    state.textures.set_page_colors(PageColors::Dark);
    assert!(
        !all_previews(&state),
        "the old previews are not the new colours"
    );
    assert_eq!(state.textures.preview_count(doc_id), 3, "but still drawn");
    frame(&mut state);
    assert_eq!(doc.page_colors(), PageColors::Dark, "requests go out dark");
    repaints.wait_until("dark previews", || {
        frame(&mut state);
        all_previews(&state) && state.preload.progress(doc_id).is_none()
    });
    assert_eq!(state.textures.preview_count(doc_id), 3);
}
