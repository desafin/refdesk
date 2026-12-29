//! When to write a file whose content changes in small steps (`docs/ARCHITECTURE.md` §5.16).
//!
//! [`SaveTimer`] only decides; the app makes the bytes and writes them on a thread. One timer
//! belongs to one store (a file, or files that are written together).

use std::time::Duration;

/// What the save timer decided for this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SaveStep {
    /// Nothing to do now: nothing to save, or a write is in progress (its end is the next thing
    /// that matters).
    Idle,
    /// Something is not saved; save after this long unless it changes again.
    Wait(Duration),
    /// Write now.
    Write,
}

/// Decides when to save: a fixed delay after the last change, once for a run of changes, one
/// write at a time, and again after a write that failed. Times are seconds on any monotonic
/// scale.
#[derive(Clone, Debug)]
pub struct SaveTimer {
    delay: Duration,
    /// When the delay began.
    since: Option<f64>,
    /// A write is in progress.
    writing: bool,
}

impl SaveTimer {
    /// A timer that waits `delay` after the last change.
    pub fn new(delay: Duration) -> SaveTimer {
        SaveTimer {
            delay,
            since: None,
            writing: false,
        }
    }

    /// `dirty`: the state differs from what is on disk. `changed`: it changed since the last
    /// call, so the delay starts over.
    ///
    /// While a write is in progress this is always [`SaveStep::Idle`]; what changed meanwhile
    /// waits a whole delay after the write ended.
    pub fn step(&mut self, dirty: bool, changed: bool, now: f64) -> SaveStep {
        if self.writing {
            return SaveStep::Idle;
        }
        if !dirty {
            self.since = None;
            return SaveStep::Idle;
        }
        if changed || self.since.is_none() {
            self.since = Some(now);
        }
        let elapsed = now - self.since.unwrap_or(now);
        let delay = self.delay.as_secs_f64();
        if elapsed >= delay {
            SaveStep::Write
        } else {
            SaveStep::Wait(Duration::from_secs_f64(delay - elapsed))
        }
    }

    /// A write began.
    pub fn write_started(&mut self) {
        self.writing = true;
        self.since = None;
    }

    /// The write ended. When it failed the state is still not saved: try again after another
    /// delay.
    pub fn write_finished(&mut self, ok: bool, now: f64) {
        self.writing = false;
        self.since = (!ok).then_some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DELAY: Duration = Duration::from_secs(2);

    #[test]
    fn a_run_of_changes_is_written_once_two_seconds_after_the_last() {
        let mut timer = SaveTimer::new(DELAY);
        assert_eq!(timer.step(true, true, 10.0), SaveStep::Wait(DELAY));
        assert_eq!(
            timer.step(true, false, 11.0),
            SaveStep::Wait(Duration::from_secs(1))
        );
        // Another change starts the wait over: a run of changes is saved once.
        assert_eq!(timer.step(true, true, 11.5), SaveStep::Wait(DELAY));
        assert!(matches!(timer.step(true, false, 13.4), SaveStep::Wait(_)));
        assert_eq!(timer.step(true, false, 13.5), SaveStep::Write);
        timer.write_started();
        timer.write_finished(true, 13.6);
        assert_eq!(timer.step(false, false, 14.0), SaveStep::Idle);
    }

    #[test]
    fn nothing_happens_without_a_difference() {
        let mut timer = SaveTimer::new(DELAY);
        for t in 0..100 {
            assert_eq!(timer.step(false, t % 7 == 0, f64::from(t)), SaveStep::Idle);
        }
        // Changed and changed back before the delay: nothing to save.
        assert!(matches!(timer.step(true, true, 200.0), SaveStep::Wait(_)));
        assert_eq!(timer.step(false, true, 201.0), SaveStep::Idle);
        assert_eq!(timer.step(false, false, 205.0), SaveStep::Idle);
        // The next change waits a whole delay of its own.
        assert_eq!(timer.step(true, true, 206.0), SaveStep::Wait(DELAY));
    }

    #[test]
    fn no_second_write_is_asked_for_while_one_is_in_progress() {
        let mut timer = SaveTimer::new(DELAY);
        timer.step(true, true, 0.0);
        assert_eq!(timer.step(true, false, 2.0), SaveStep::Write);
        timer.write_started();
        // Still not saved, and changed again, for as long as the write takes.
        for t in 2..60 {
            assert_eq!(
                timer.step(true, t % 5 == 0, f64::from(t)),
                SaveStep::Idle,
                "at {t}"
            );
        }
    }

    #[test]
    fn a_change_during_a_write_is_written_after_it_and_after_the_delay() {
        let mut timer = SaveTimer::new(DELAY);
        timer.step(true, true, 0.0);
        assert_eq!(timer.step(true, false, 2.0), SaveStep::Write);
        timer.write_started();
        assert_eq!(timer.step(true, true, 2.5), SaveStep::Idle);
        timer.write_finished(true, 9.0);
        assert_eq!(timer.step(true, false, 9.0), SaveStep::Wait(DELAY));
        assert!(matches!(timer.step(true, false, 10.9), SaveStep::Wait(_)));
        assert_eq!(timer.step(true, false, 11.0), SaveStep::Write);
    }

    #[test]
    fn a_failed_write_is_tried_again_after_the_delay_each_time() {
        let mut timer = SaveTimer::new(DELAY);
        timer.step(true, true, 300.0);
        assert_eq!(timer.step(true, false, 302.0), SaveStep::Write);
        // A thousand looks between two tries make no more tries.
        let (mut writes, mut now) = (0, 302.0);
        while writes < 5 {
            timer.write_started();
            timer.write_finished(false, now);
            let failed_at = now;
            assert_eq!(timer.step(true, false, now), SaveStep::Wait(DELAY));
            for i in 1..1000 {
                let t = failed_at + 1.999 * f64::from(i) / 1000.0;
                assert!(matches!(timer.step(true, false, t), SaveStep::Wait(_)));
            }
            now = failed_at + 2.0;
            assert_eq!(timer.step(true, false, now), SaveStep::Write);
            writes += 1;
        }
    }

    #[test]
    fn a_change_after_a_failure_starts_the_delay_over() {
        let mut timer = SaveTimer::new(DELAY);
        timer.step(true, true, 0.0);
        assert_eq!(timer.step(true, false, 2.0), SaveStep::Write);
        timer.write_started();
        timer.write_finished(false, 2.0);
        assert_eq!(timer.step(true, true, 3.0), SaveStep::Wait(DELAY));
        assert_eq!(timer.step(true, false, 5.0), SaveStep::Write);
    }
}
