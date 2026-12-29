use super::fake::FakeDisk;
use super::*;

use crate::action::scroll_tests::ScratchDir;
use crate::views::test_support::{Repaints, watch_repaints};

const DELAY: Duration = Duration::from_secs(2);

/// A text in one file (or two), with a revision that counts its changes.
struct Text {
    files: Vec<PathBuf>,
    text: String,
    revision: u64,
    saved: u64,
    /// Encoding fails.
    broken: bool,
}

impl Text {
    fn set(&mut self, text: &str) {
        self.text = text.to_owned();
        self.revision += 1;
    }
}

impl Store for Text {
    type Revision = u64;

    fn revision(&self) -> u64 {
        self.revision
    }

    fn dirty(&self) -> bool {
        self.revision != self.saved
    }

    fn files(&mut self) -> io::Result<Vec<FileBytes>> {
        if self.broken {
            return Err(io::Error::other("cannot encode (a test)"));
        }
        Ok(self
            .files
            .iter()
            .map(|f| (f.clone(), self.text.clone().into_bytes()))
            .collect())
    }

    fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }
}

struct Rig {
    ctx: egui::Context,
    repaints: Repaints,
    disk: Arc<FakeDisk>,
    save: DelayedSave<u64>,
    text: Text,
    time: f64,
    _dir: ScratchDir,
}

impl Rig {
    fn new(name: &str) -> Rig {
        let dir = ScratchDir::new(name);
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        let disk = FakeDisk::new();
        let mut save = DelayedSave::new("test-save", DELAY);
        save.set_write(disk.write_fn());
        let mut rig = Rig {
            ctx,
            repaints,
            disk,
            save,
            text: Text {
                files: vec![dir.0.join("text.json")],
                text: String::new(),
                revision: 0,
                saved: 0,
                broken: false,
            },
            time: 0.0,
            _dir: dir,
        };
        // egui asks for a few frames of its own at the start.
        for _ in 0..5 {
            rig.frame(0.0);
        }
        rig
    }

    /// A frame `later` seconds after the last: what the save did, and how long the app may sleep.
    fn frame(&mut self, later: f64) -> (SaveStep, Duration) {
        self.time += later;
        let input = egui::RawInput {
            time: Some(self.time),
            ..Default::default()
        };
        let mut step = SaveStep::Idle;
        let output = self.ctx.run_ui(input, |ui| {
            step = self.save.tick(&mut self.text, ui.ctx(), self.time);
        });
        let sleep = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        output.drop_without_applying_deltas();
        (step, sleep)
    }

    /// Runs frames, one per repaint request and none in between, until the write has ended. The
    /// clock stands still.
    fn until_written(&mut self) {
        let deadline = std::time::Instant::now() + crate::views::test_support::TIMEOUT;
        while self.save.is_writing() {
            self.repaints.wait_one("the end of the write", deadline);
            self.frame(0.0);
        }
    }

    fn on_disk(&self) -> Option<String> {
        std::fs::read_to_string(&self.text.files[0]).ok()
    }

    /// The texts of the writes that began, in order.
    fn begun(&self) -> Vec<String> {
        self.disk
            .begun()
            .into_iter()
            .map(|(_, b)| String::from_utf8(b).expect("utf-8"))
            .collect()
    }
}

#[test]
fn a_run_of_changes_is_written_once_on_a_thread_after_the_delay() {
    let mut rig = Rig::new("persist-once");
    assert_eq!(rig.frame(5.0), (SaveStep::Idle, Duration::MAX));
    rig.text.set("a");
    let (step, sleep) = rig.frame(0.0);
    assert_eq!(step, SaveStep::Wait(DELAY));
    assert!(sleep <= DELAY, "a quiet screen wakes for the save");
    rig.text.set("ab");
    assert_eq!(rig.frame(1.5).0, SaveStep::Wait(DELAY));
    assert!(matches!(rig.frame(1.5).0, SaveStep::Wait(_)));
    assert!(rig.disk.begun().is_empty());
    assert_eq!(rig.frame(0.5).0, SaveStep::Write);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("ab"));
    assert!(!rig.text.dirty());
    assert_eq!(rig.frame(10.0).0, SaveStep::Idle);
    assert_eq!(rig.begun(), ["ab"]);
    assert_eq!(rig.disk.threads(), [Some("test-save".to_owned())]);
}

#[test]
fn a_change_during_a_write_is_written_after_it_and_never_before() {
    let mut rig = Rig::new("persist-order");
    rig.disk.hold();
    rig.text.set("old");
    rig.frame(0.0);
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.text.set("new");
    // The delay passes many times over while the first write is still going on.
    for _ in 0..10 {
        assert_eq!(rig.frame(3.0).0, SaveStep::Idle);
    }
    assert_eq!(rig.on_disk(), None);
    rig.disk.release();
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("old"));
    assert!(rig.text.dirty(), "only the old text is saved");
    assert_eq!(rig.frame(1.0).0, SaveStep::Wait(Duration::from_secs(1)));
    assert_eq!(rig.frame(1.0).0, SaveStep::Write);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("new"));
    assert!(!rig.text.dirty());
    assert_eq!(rig.begun(), ["old", "new"]);
    assert_eq!(rig.disk.most_active(), 1);
}

#[test]
fn frames_are_not_run_to_see_whether_a_write_has_ended() {
    let mut rig = Rig::new("persist-quiet");
    rig.disk.hold();
    rig.text.set("a");
    rig.frame(0.0);
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.text.set("ab");
    // The frame the write begins in may be followed by others for reasons of egui's own.
    for _ in 0..3 {
        rig.frame(0.1);
    }
    assert_eq!(rig.frame(0.1), (SaveStep::Idle, Duration::MAX));
    // The end of the write wakes the app by itself: `until_written` runs no frame before that.
    rig.disk.release();
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("a"));
}

#[test]
fn a_write_that_keeps_failing_is_tried_once_per_delay() {
    let mut rig = Rig::new("persist-retry");
    rig.disk.fail(3);
    rig.text.set("a");
    rig.frame(0.0);
    for n in 1..=3 {
        assert_eq!(rig.frame(2.0).0, SaveStep::Write);
        rig.until_written();
        assert!(rig.text.dirty(), "a failed write saves nothing");
        assert_eq!(rig.begun().len(), n);
        // Frames that come for other reasons do not try again early, and none is asked for.
        for _ in 0..4 {
            rig.frame(0.1);
        }
        let (step, sleep) = rig.frame(0.1);
        assert!(matches!(step, SaveStep::Wait(_)), "{step:?}");
        assert!(sleep > Duration::from_secs(1), "{sleep:?}");
    }
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("a"));
    assert!(!rig.text.dirty());
    assert_eq!(rig.frame(10.0).0, SaveStep::Idle);
}

#[test]
fn a_write_that_panics_and_content_that_cannot_be_encoded_are_failures() {
    let mut rig = Rig::new("persist-panic");
    rig.save
        .set_write(Arc::new(|_, _| panic!("on purpose (a test)")));
    rig.text.set("a");
    rig.frame(0.0);
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.until_written();
    assert!(rig.text.dirty() && rig.save.has_failed());

    rig.save.set_write(rig.disk.write_fn());
    rig.text.broken = true;
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    assert!(!rig.save.is_writing() && rig.save.has_failed());
    assert_eq!(rig.frame(0.0).0, SaveStep::Wait(DELAY));

    rig.text.broken = false;
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("a"));
}

#[test]
fn at_exit_a_failed_write_is_made_good_and_a_saved_store_is_left_alone() {
    let mut rig = Rig::new("persist-exit");
    rig.disk.fail(1);
    rig.text.set("a");
    rig.frame(0.0);
    rig.frame(2.0);
    rig.until_written();
    assert_eq!(rig.on_disk(), None);
    assert!(rig.save.save_now(&mut rig.text));
    assert_eq!(rig.on_disk().as_deref(), Some("a"));
    assert!(rig.save.save_now(&mut rig.text), "nothing to do");
    assert_eq!(rig.begun(), ["a", "a"]);

    rig.text.set("b");
    rig.disk.fail(1);
    assert!(!rig.save.save_now(&mut rig.text), "says that it failed");
    assert!(rig.text.dirty());
}

#[test]
fn at_exit_the_write_in_progress_ends_before_the_last_one() {
    let mut rig = Rig::new("persist-exit-running");
    rig.disk.hold();
    rig.text.set("old");
    rig.frame(0.0);
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.text.set("new");
    let disk = Arc::clone(&rig.disk);
    // `save_now` waits for the held write, so something else has to let it go.
    let helper = std::thread::spawn(move || disk.release());
    assert!(rig.save.save_now(&mut rig.text));
    helper.join().expect("the helper");
    assert_eq!(rig.on_disk().as_deref(), Some("new"));
    assert_eq!(rig.begun(), ["old", "new"]);
    assert_eq!(rig.disk.most_active(), 1);
}

#[test]
fn content_changed_back_after_a_half_failed_write_is_written_again() {
    let mut rig = Rig::new("persist-half");
    let second = rig.text.files[0].with_file_name("second.json");
    rig.text.files.push(second.clone());
    let gate = rig.disk.write_fn();
    let bad = second.clone();
    rig.save.set_write(Arc::new(move |path, bytes| {
        if path == bad {
            return Err(io::Error::other("only this file (a test)"));
        }
        gate(path, bytes)
    }));
    rig.text.set("b");
    rig.frame(0.0);
    rig.frame(2.0);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some("b"), "one file was written");
    // Back to what was saved last (nothing): the store sees no difference, the disk has one.
    rig.text.text.clear();
    rig.text.revision = rig.text.saved;
    assert!(!rig.text.dirty());
    rig.save.set_write(rig.disk.write_fn());
    rig.frame(0.0);
    assert_eq!(rig.frame(2.0).0, SaveStep::Write);
    rig.until_written();
    assert_eq!(rig.on_disk().as_deref(), Some(""));
    assert_eq!(std::fs::read_to_string(&second).expect("written"), "");
}
