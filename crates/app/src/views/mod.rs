//! Tab contents: the PDF view, the texture cache it draws from, the page preloader, the
//! comparison view and the start page.

pub mod copy_text;
pub mod diff_view;
pub mod help;
pub mod highlights;
pub mod links;
pub mod pdf_view;
pub mod preload;
pub mod selection;
pub mod start_page;
pub mod textures;

/// Helpers for tests that wait on document workers without sleeping.
#[cfg(test)]
pub mod test_support {
    use std::cell::RefCell;
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::sync::{Mutex, RwLock};
    use std::time::{Duration, Instant};

    /// Deadline for anything a worker does. Far above what a slow machine needs.
    pub const TIMEOUT: Duration = Duration::from_secs(60);

    /// Held for writing by a test that changes the process-wide Markdown line length and checks
    /// a layout made with it. An app that starts in another test meanwhile waits for it
    /// ([`crate::action::apply_markdown_line_length`]) instead of putting the setting back.
    pub static MARKDOWN_LINE_LENGTH: RwLock<()> = RwLock::new(());

    /// Repaint requests of an egui context, as a channel. Documents opened through `dispatch`
    /// request a repaint whenever they have something new.
    ///
    /// A wait ends when eframe would run the next frame, and not sooner:
    /// - a request for a repaint now ends it at once;
    /// - a request for a repaint later (`request_repaint_after`: the timer of a notice, a
    ///   debounce, a poll) ends it when its delay has passed, in real time. Taking it as a
    ///   request for now made a test run frames back to back while it waited, and a test clock
    ///   that moves with every frame then ran out timers the app had set in seconds (WP-108);
    /// - a request after which two passes have ended is dropped, as eframe drops it: the second
    ///   of them started after it, saw what was posted before it and asked again for what it
    ///   still needed.
    ///
    /// So a worker that forgets to request a repaint after it posted its result still makes the
    /// wait time out, unless a timer of the app would have woken the real app too.
    pub struct Repaints {
        rx: Receiver<Request>,
        ctx: egui::Context,
        /// Requests for a repaint later that are still in force: when, and the pass.
        later: RefCell<Vec<Request>>,
    }

    /// One call of the repaint callback.
    #[derive(Clone, Copy, Debug)]
    struct Request {
        viewport: egui::ViewportId,
        /// When the repaint is due (`None`: never).
        at: Option<Instant>,
        /// Passes completed when it was made.
        pass: u64,
    }

    /// Starts listening to the repaint requests of `ctx`.
    pub fn watch_repaints(ctx: &egui::Context) -> Repaints {
        let (tx, rx) = mpsc::channel();
        // `Sender` is not `Sync`; the callback must be.
        let tx = Mutex::new(tx);
        // Called with the context locked: it must not call back into it.
        ctx.set_request_repaint_callback(move |info| {
            let request = Request {
                viewport: info.viewport_id,
                at: Instant::now().checked_add(info.delay),
                pass: info.current_cumulative_pass_nr,
            };
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(request);
            }
        });
        Repaints {
            rx,
            ctx: ctx.clone(),
            later: RefCell::new(Vec::new()),
        }
    }

    impl Repaints {
        /// Calls `check` until it returns true, re-checking after every repaint request.
        /// Panics after [`TIMEOUT`].
        pub fn wait_until(&self, what: &str, mut check: impl FnMut() -> bool) {
            let deadline = Instant::now() + TIMEOUT;
            while !check() {
                self.wait_one(what, deadline);
            }
        }

        /// Blocks until eframe would run the next frame (see [`Repaints`]). Panics at `deadline`.
        pub fn wait_one(&self, what: &str, deadline: Instant) {
            loop {
                let now = Instant::now();
                let left = deadline.saturating_duration_since(now);
                // Repaint requests that keep coming must not keep a wait alive past its deadline.
                assert!(!left.is_zero(), "timed out waiting for {what}");
                let mut later = self.later.borrow_mut();
                later.retain(|r| self.current(r));
                if let Some(i) = later.iter().position(|r| r.at.is_some_and(|at| at <= now)) {
                    later.swap_remove(i);
                    return;
                }
                let next = later.iter().filter_map(|r| r.at).min();
                drop(later);
                let wait = next.map_or(left, |at| left.min(at.saturating_duration_since(now)));
                match self.rx.recv_timeout(wait) {
                    Ok(r) if !self.current(&r) => {}
                    Ok(r) if r.at.is_some_and(|at| at <= Instant::now()) => return,
                    Ok(r) => self.later.borrow_mut().push(r),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => panic!("repaint channel closed"),
                }
            }
        }

        /// Whether eframe still acts on `r` (`run.rs`, `UserEvent::RequestRepaint`): at most one
        /// pass has ended since it was made.
        fn current(&self, r: &Request) -> bool {
            let passes = self.ctx.cumulative_pass_nr_for(r.viewport);
            passes <= r.pass + 1
        }
    }

    mod tests {
        use super::*;

        fn pass(ctx: &egui::Context) {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
        }

        /// A context and its requests after the passes egui asks for at the start.
        fn settled() -> (egui::Context, Repaints) {
            let ctx = egui::Context::default();
            let repaints = watch_repaints(&ctx);
            for _ in 0..10 {
                pass(&ctx);
            }
            while repaints.rx.try_recv().is_ok() {}
            (ctx, repaints)
        }

        fn soon() -> Instant {
            Instant::now() + Duration::from_millis(200)
        }

        /// The notice timer of a capture (six seconds) must not wake a test that waits for the
        /// save: frames run back to back, and a clock that moves with every frame then runs the
        /// notice out before the save lands (the Windows failure of WP-108).
        #[test]
        #[should_panic(expected = "timed out waiting for a timer")]
        fn a_request_for_later_does_not_wake_a_wait_before_its_time() {
            let (ctx, repaints) = settled();
            ctx.request_repaint_after(Duration::from_secs(6));
            repaints.wait_one("a timer", soon());
        }

        #[test]
        fn a_request_for_later_wakes_a_wait_when_its_time_comes() {
            let (ctx, repaints) = settled();
            let started = Instant::now();
            ctx.request_repaint_after(Duration::from_millis(50));
            repaints.wait_one("a timer", started + TIMEOUT);
            assert!(started.elapsed() >= Duration::from_millis(50));
        }

        /// egui calls back only when a request makes the next repaint come sooner: a worker's
        /// request for now after a timer still does.
        #[test]
        fn a_worker_wakes_a_wait_that_a_timer_is_set_for() {
            let (ctx, repaints) = settled();
            ctx.request_repaint_after(Duration::from_secs(6));
            let worker = ctx.clone();
            std::thread::spawn(move || worker.request_repaint())
                .join()
                .expect("worker");
            repaints.wait_one("the worker", Instant::now() + TIMEOUT);
        }

        /// egui merges a second request made before the next pass (no callback), and the pass
        /// asks again at its start: one frame per callback sees everything posted before a
        /// request.
        #[test]
        fn a_request_egui_merges_comes_back_with_the_next_pass() {
            let (ctx, repaints) = settled();
            ctx.request_repaint();
            repaints.wait_one("the first", Instant::now() + TIMEOUT);
            ctx.request_repaint();
            assert!(repaints.rx.try_recv().is_err(), "merged");
            pass(&ctx);
            repaints.wait_one("the pass", Instant::now() + TIMEOUT);
        }

        /// A request after which two passes ended: the second one started after it.
        #[test]
        #[should_panic(expected = "timed out waiting for an old request")]
        fn a_request_two_passes_old_does_not_wake_a_wait() {
            let (ctx, repaints) = settled();
            ctx.request_repaint_after(Duration::from_millis(1));
            pass(&ctx);
            pass(&ctx);
            std::thread::sleep(Duration::from_millis(5));
            // The passes above asked for nothing; the timer belongs to the first one.
            repaints.wait_one("an old request", soon());
        }
    }
}
