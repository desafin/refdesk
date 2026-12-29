//! Writing what the app remembers (`docs/ARCHITECTURE.md` §5.16).
//!
//! [`DelayedSave`] is the one way content that changes in small steps gets to disk: the session
//! with the document records, the marks, and the translation cache. `SaveTimer` (core) decides
//! when; the bytes are made on the UI thread and written on a [`Background`] thread. Each store
//! tells what it holds through [`Store`].
//!
//! `prefs.json` is written at once when a setting is picked: [`save_prefs`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use refdesk_core::{SaveStep, SaveTimer, atomic_write};

use crate::state::AppState;
use crate::task::{Background, Poll};

/// Writes the bytes of one file. The app uses [`atomic_write`]; tests put in one that fails or
/// waits.
pub type WriteFn = Arc<dyn Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync>;

/// A file and what goes into it.
pub type FileBytes = (PathBuf, Vec<u8>);

/// What a [`DelayedSave`] saves: content in memory, and what is known about the disk.
pub trait Store {
    /// Tells one content from another.
    type Revision: Clone + PartialEq;

    /// The content now.
    fn revision(&self) -> Self::Revision;

    /// Whether the content differs from what was last [marked saved](Store::mark_saved).
    fn dirty(&self) -> bool;

    /// The files of the content, written together. May bring the content up to date first, so
    /// [`Store::revision`] is asked for after this.
    fn files(&mut self) -> io::Result<Vec<FileBytes>>;

    /// The content of `revision` is on disk.
    fn mark_saved(&mut self, revision: Self::Revision);
}

/// Writes one [`Store`] a while after it last changed, one write at a time, again when a write
/// failed, and at exit.
pub struct DelayedSave<R> {
    /// The name of the writing thread.
    thread: &'static str,
    timer: SaveTimer,
    write: WriteFn,
    /// The write in progress and the content it writes. One write at a time, so an older one
    /// never lands after a newer one.
    running: Option<(R, Background<bool>)>,
    /// The content at the last tick.
    seen: Option<R>,
    /// The last write failed: what the files hold is not known, whatever the store says (one
    /// file of two may have been written).
    failed: bool,
    /// The time of the last tick.
    now: f64,
    /// How many writes began.
    #[cfg(test)]
    pub writes: u32,
}

impl<R: Clone + PartialEq> DelayedSave<R> {
    /// Saves `delay` after the last change, on a thread called `thread`.
    pub fn new(thread: &'static str, delay: Duration) -> DelayedSave<R> {
        DelayedSave {
            thread,
            timer: SaveTimer::new(delay),
            write: Arc::new(atomic_write),
            running: None,
            seen: None,
            failed: false,
            now: 0.0,
            #[cfg(test)]
            writes: 0,
        }
    }

    /// Replaces the function that writes a file.
    #[cfg(test)]
    pub fn set_write(&mut self, write: WriteFn) {
        self.write = write;
    }

    /// Whether a write is in progress, as of the last tick.
    #[cfg(test)]
    pub fn is_writing(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the last write failed.
    #[cfg(test)]
    pub fn has_failed(&self) -> bool {
        self.failed
    }

    /// Once per frame at time `now` (seconds): takes the end of a write, and starts one when it
    /// is due. Asks `ctx` for the frame a pending save needs, so that a quiet screen does not
    /// hold it back; while a write runs it asks for none, because the end of the write does.
    pub fn tick(
        &mut self,
        store: &mut impl Store<Revision = R>,
        ctx: &egui::Context,
        now: f64,
    ) -> SaveStep {
        self.now = now;
        if let Some((revision, mut task)) = self.running.take() {
            match task.poll() {
                Poll::Running => self.running = Some((revision, task)),
                Poll::Done(ok) => self.finished(store, revision, ok),
                Poll::Gone => self.finished(store, revision, false),
            }
        }
        let revision = store.revision();
        let changed = self.seen.as_ref() != Some(&revision);
        self.seen = Some(revision);
        let step = self.timer.step(store.dirty() || self.failed, changed, now);
        match step {
            SaveStep::Idle => {}
            SaveStep::Wait(left) => ctx.request_repaint_after(left),
            SaveStep::Write => self.start(store, ctx),
        }
        step
    }

    /// Makes the bytes here and writes them on a thread, so that what changes from now on is
    /// left for the next write.
    fn start(&mut self, store: &mut impl Store<Revision = R>, ctx: &egui::Context) {
        let files = store.files();
        let revision = store.revision();
        self.seen = Some(revision.clone());
        self.write_started();
        match files {
            Ok(files) => {
                let write = Arc::clone(&self.write);
                let task =
                    Background::spawn(self.thread, ctx, move || write_files(&*write, &files));
                self.running = Some((revision, task));
            }
            Err(e) => {
                log::warn!("{}: cannot encode: {e}", self.thread);
                self.finished(store, revision, false);
                // The next frame begins the wait for another try.
                ctx.request_repaint();
            }
        }
    }

    fn write_started(&mut self) {
        self.timer.write_started();
        #[cfg(test)]
        {
            self.writes += 1;
        }
    }

    /// A write of the content of `revision` ended. What changed during it is not saved.
    fn finished(&mut self, store: &mut impl Store<Revision = R>, revision: R, ok: bool) {
        self.timer.write_finished(ok, self.now);
        self.failed = !ok;
        if ok {
            store.mark_saved(revision);
        }
    }

    /// Waits for the write in progress and takes its end.
    pub fn wait_for_writer(&mut self, store: &mut impl Store<Revision = R>) {
        if let Some((revision, task)) = self.running.take() {
            let ok = task.join().unwrap_or(false);
            self.finished(store, revision, ok);
        }
    }

    /// At exit: waits for the write in progress, then writes here and now what the disk does not
    /// have. Returns whether everything is on disk.
    pub fn save_now(&mut self, store: &mut impl Store<Revision = R>) -> bool {
        self.wait_for_writer(store);
        if !store.dirty() && !self.failed {
            return true;
        }
        let files = store.files();
        let revision = store.revision();
        self.write_started();
        let ok = match files {
            Ok(files) => write_files(&*self.write, &files),
            Err(e) => {
                log::warn!("{}: cannot encode: {e}", self.thread);
                false
            }
        };
        self.finished(store, revision, ok);
        ok
    }
}

/// Writes every file, also after one that failed; logs what failed. Returns whether all were
/// written.
fn write_files(write: &dyn Fn(&Path, &[u8]) -> io::Result<()>, files: &[FileBytes]) -> bool {
    let mut ok = true;
    for (path, bytes) in files {
        if let Err(e) = write(path, bytes) {
            log::warn!("could not save {}: {e}", path.display());
            ok = false;
        }
    }
    ok
}

/// Writes `prefs.json` when there is a place for it. A failed save is only logged: the change
/// still applies until exit.
pub fn save_prefs(state: &AppState) {
    if let Some(paths) = &state.paths
        && let Err(err) = state.prefs.save(&paths.prefs_file())
    {
        log::warn!("could not save {}: {err}", paths.prefs_file().display());
    }
}

/// A disk for tests that fails or holds writes on demand and remembers them.
#[cfg(test)]
pub(crate) mod fake;

#[cfg(test)]
mod tests;
