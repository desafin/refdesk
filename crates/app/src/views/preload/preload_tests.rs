use super::*;
use std::path::Path;
use std::time::Instant;

use crate::action::{Action, OpenTarget, dispatch};
use crate::views::test_support::{TIMEOUT, watch_repaints};
use crate::views::textures::collect_rendered;

/// Opens `path`, runs `logic()`-only frames until every page has its preview, and prints
/// what it took. Measures the 660-page sample of the reference sources.
#[test]
#[ignore = "measurement on a large reference document; run with --ignored"]
fn measure_preload_of_a_660_page_document() {
    let path = Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../references/viewers/tdf/benches/example_dictionary.pdf"
    ));
    assert!(path.exists(), "missing {}", path.display());
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let mut state = AppState::new();
    let target = OpenTarget {
        path: path.to_path_buf(),
        page: None,
    };
    dispatch(&mut state, Action::OpenFiles(vec![target]), &ctx);
    let doc_id = state.focused_pdf().map(|(_, p)| p.doc).expect("tab");
    // The longest time one frame spent uploading and planning, and the number of frames.
    let mut slowest = Duration::ZERO;
    let mut frames = 0u32;
    let mut frame = |state: &mut AppState| {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let started = Instant::now();
            collect_rendered(ui.ctx(), &state.docs, &mut state.textures);
            step(ui.ctx(), state);
            slowest = slowest.max(started.elapsed());
            frames += 1;
        })
        .drop_without_applying_deltas();
    };
    let deadline = Instant::now() + TIMEOUT * 10;
    let mut ready_at = None;
    loop {
        frame(&mut state);
        let doc = state.docs.get(doc_id).expect("doc");
        if ready_at.is_none() && doc.info().is_some() {
            ready_at = Some(Instant::now());
        }
        let count = doc.info().map_or(0, |i| i.page_sizes.len());
        if count > 0 && state.textures.preview_count(doc_id) == count {
            break;
        }
        repaints.wait_one("previews", deadline);
    }
    let took = ready_at.map(|t| t.elapsed()).unwrap_or_default();
    let info = state.docs.get(doc_id).and_then(|d| d.info()).expect("info");
    let scale = state.preload.scale_milli(doc_id).unwrap_or(0);
    let widest = info.page_sizes.iter().map(|s| s.w).fold(0.0, f32::max);
    let mean_aspect =
        info.page_sizes.iter().map(|s| s.h / s.w).sum::<f32>() / info.page_sizes.len() as f32;
    println!(
        "pages {}, widest {widest:.1} pt, mean h/w {mean_aspect:.3}, preview scale {scale}, \
             width {:.0} px, all previews in {took:?}, preview bytes {} ({:.1} MiB), \
             {frames} frames, slowest frame {slowest:?}",
        info.page_sizes.len(),
        widest * scale as f32 / 1000.0,
        state.textures.preview_bytes(),
        state.textures.preview_bytes() as f64 / (1024.0 * 1024.0),
    );
}
