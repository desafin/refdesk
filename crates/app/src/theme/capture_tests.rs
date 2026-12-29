use std::sync::{Arc, Mutex};

use refdesk_core::testutil::PdfBuilder;
use refdesk_core::{DocStatus, DocumentHandle, Rect, RenderedImage};

use super::*;
use crate::overlays::capture::{self, Clipboard, Event, JobParams};
use crate::views::test_support::watch_repaints;

/// Keeps what it is given; `wl-copy` is never there.
#[derive(Default)]
struct KeepingClipboard(Mutex<Option<RenderedImage>>);

impl Clipboard for KeepingClipboard {
    fn wl_copy_available(&self) -> bool {
        false
    }
    fn copy_png_with_wl_copy(&self, _png: &[u8]) -> Result<(), String> {
        Err("not here".to_string())
    }
    fn copy_image_with_egui(&self, image: &RenderedImage) -> Result<(), String> {
        *self.0.lock().map_err(|e| e.to_string())? = Some(image.clone());
        Ok(())
    }
}

#[test]
fn a_capture_is_in_original_colours_while_the_pages_are_dark() {
    let pdf = PdfBuilder::new()
        .page(200.0, 200.0, |p| {
            p.text(20.0, 50.0, 20.0, "TEXT");
        })
        .write_temp("capture-colors");
    let ctx = egui::Context::default();
    let repaints = watch_repaints(&ctx);
    let doc = DocumentHandle::open(pdf.path(), crate::action::notifier(&ctx));
    repaints.wait_until("ready", || doc.status() != DocStatus::Loading);
    assert_eq!(doc.status(), DocStatus::Ready);
    // The views are dark: the cache hands that to the document.
    doc.set_page_colors(PageColors::Dark);
    let clipboard = Arc::new(KeepingClipboard::default());
    let params = JobParams {
        page: 0,
        region: Rect::new(0.0, 0.0, 100.0, 100.0),
        scale_milli: 1000,
        doc_name: "capture-colors".to_string(),
        can_save: false,
        always_save: None,
    };
    let event = capture::run_job(&doc, clipboard.as_ref(), &params);
    assert!(matches!(event, Event::Captured(_)), "{event:?}");
    let image = clipboard.0.lock().expect("lock").clone().expect("copied");
    // The corner is the page's own white, not the dark background.
    assert_eq!(&image.rgb[..3], &[255, 255, 255]);
    assert_eq!(doc.page_colors(), PageColors::Dark, "the views stay dark");
}
