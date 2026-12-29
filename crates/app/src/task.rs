//! Work on a thread whose result the UI thread takes in a later frame (`docs/ARCHITECTURE.md`
//! §5.16).
//!
//! [`Background`] is for a task given once with one result. The thread puts the result down
//! first and asks for a new frame after that (§8), so the frame it wakes finds the result.

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// What has become of a [`Background`] task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll<T> {
    /// No result yet.
    Running,
    /// The result. Given once.
    Done(T),
    /// No result will come: the thread did not start, the work panicked, or the result was
    /// already taken.
    Gone,
}

/// A task on its own thread. Dropping it does not wait: the thread runs to its end and the
/// result is thrown away.
#[derive(Debug)]
pub struct Background<T> {
    slot: Arc<Mutex<Poll<T>>>,
    /// The error when the thread could not be started.
    thread: io::Result<JoinHandle<()>>,
}

/// Runs when the thread ends, by returning or by a panic in the work: without a result the slot
/// says so, and either way a frame comes to look.
struct End<T> {
    slot: Arc<Mutex<Poll<T>>>,
    ctx: egui::Context,
}

impl<T> Drop for End<T> {
    fn drop(&mut self) {
        {
            let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*slot, Poll::Running) {
                *slot = Poll::Gone;
            }
        }
        self.ctx.request_repaint();
    }
}

impl<T: Send + 'static> Background<T> {
    /// Runs `work` on a thread called `name`. When it ends, the result is put down and then
    /// `ctx` is asked for a new frame.
    pub fn spawn(
        name: &str,
        ctx: &egui::Context,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Background<T> {
        let builder = std::thread::Builder::new().name(name.into());
        Background::spawn_with(name, builder, ctx, work)
    }

    fn spawn_with(
        name: &str,
        builder: std::thread::Builder,
        ctx: &egui::Context,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Background<T> {
        let slot = Arc::new(Mutex::new(Poll::Running));
        // When the thread does not start, the closure is dropped here and `end` with it, which
        // reports the task as gone and asks for the frame that sees it.
        let end = End {
            slot: Arc::clone(&slot),
            ctx: ctx.clone(),
        };
        let thread = builder.spawn(move || {
            let end = end;
            let result = work();
            *end.slot.lock().unwrap_or_else(PoisonError::into_inner) = Poll::Done(result);
        });
        if let Err(e) = &thread {
            log::warn!("could not start the {name} thread: {e}");
        }
        Background { slot, thread }
    }

    /// Takes the result if it is there. Never waits.
    pub fn poll(&mut self) -> Poll<T> {
        take(&self.slot)
    }

    /// Why the thread could not be started; `None` when it was. The task is [`Poll::Gone`] then:
    /// this is for telling the user.
    pub fn start_error(&self) -> Option<&io::Error> {
        self.thread.as_ref().err()
    }

    /// Waits for the end of the task and takes its result. Only for the end of the app (R-1).
    pub fn join(self) -> Option<T> {
        let Background { slot, thread } = self;
        if let Ok(thread) = thread {
            // A panic was reported by the panic hook; it leaves no result.
            let _ = thread.join();
        }
        match take(&slot) {
            Poll::Done(result) => Some(result),
            Poll::Running | Poll::Gone => None,
        }
    }
}

fn take<T>(slot: &Mutex<Poll<T>>) -> Poll<T> {
    let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
    match *slot {
        Poll::Running => Poll::Running,
        Poll::Done(_) | Poll::Gone => std::mem::replace(&mut *slot, Poll::Gone),
    }
}

/// Takes the results that are there, in the order the tasks were given, and removes the tasks
/// that are over, with or without a result. Never waits.
pub fn take_finished<T: Send + 'static>(tasks: &mut Vec<Background<T>>) -> Vec<T> {
    let mut results = Vec::new();
    tasks.retain_mut(|task| match task.poll() {
        Poll::Running => true,
        Poll::Done(result) => {
            results.push(result);
            false
        }
        Poll::Gone => false,
    });
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    use crate::views::test_support::{Repaints, watch_repaints};

    fn watched() -> (egui::Context, Repaints) {
        let ctx = egui::Context::default();
        let repaints = watch_repaints(&ctx);
        (ctx, repaints)
    }

    /// Runs an empty frame before each look, like the app, and looks once per repaint request.
    fn poll_until_over<T: Send + 'static>(
        ctx: &egui::Context,
        repaints: &Repaints,
        task: &mut Background<T>,
    ) -> Poll<T> {
        let mut last = Poll::Running;
        repaints.wait_until("the end of the task", || {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            last = task.poll();
            !matches!(last, Poll::Running)
        });
        last
    }

    #[test]
    fn a_result_comes_once_and_wakes_the_app() {
        let (ctx, repaints) = watched();
        let (go, wait) = mpsc::channel::<()>();
        let mut task = Background::spawn("test-task", &ctx, move || {
            let _ = wait.recv();
            std::thread::current().name().map(str::to_owned)
        });
        assert_eq!(task.poll(), Poll::Running, "does not wait");
        assert!(task.start_error().is_none());
        go.send(()).expect("the thread waits");
        assert_eq!(
            poll_until_over(&ctx, &repaints, &mut task),
            Poll::Done(Some("test-task".to_owned()))
        );
        assert_eq!(task.poll(), Poll::Gone, "the result is given once");
        assert_eq!(task.join(), None);
    }

    #[test]
    fn work_that_panics_is_gone_and_wakes_the_app() {
        let (ctx, repaints) = watched();
        let mut task: Background<u32> =
            Background::spawn("test-panic", &ctx, || panic!("on purpose (a test)"));
        assert_eq!(poll_until_over(&ctx, &repaints, &mut task), Poll::Gone);
        assert!(task.start_error().is_none(), "it did start");
        assert_eq!(task.join(), None);
    }

    #[test]
    fn a_thread_that_cannot_start_is_gone_and_wakes_the_app() {
        let (ctx, repaints) = watched();
        // No system gives a thread a stack this large.
        let builder = std::thread::Builder::new().stack_size(usize::MAX / 4);
        let mut task = Background::spawn_with("test-start", builder, &ctx, || 1);
        assert!(task.start_error().is_some());
        assert_eq!(poll_until_over(&ctx, &repaints, &mut task), Poll::Gone);
        assert_eq!(task.join(), None);
    }

    /// The order of §8: whoever is woken by the request finds the result. The callback runs
    /// inside `request_repaint`, so nothing the thread does afterwards can help it.
    #[test]
    fn the_result_is_there_before_the_app_is_woken() {
        type Task = Background<u32>;
        let ctx = egui::Context::default();
        let task: Arc<Mutex<Option<Task>>> = Arc::default();
        let (seen, woken) = mpsc::channel();
        let (slot, seen) = (Arc::clone(&task), Mutex::new(seen));
        ctx.set_request_repaint_callback(move |_| {
            if let Some(task) = slot.lock().expect("lock").as_mut() {
                let _ = seen.lock().expect("lock").send(task.poll());
            }
        });
        let (go, wait) = mpsc::channel::<()>();
        *task.lock().expect("lock") = Some(Background::spawn("test-order", &ctx, move || {
            let _ = wait.recv();
            5
        }));
        go.send(()).expect("the thread waits");
        let first = woken.recv_timeout(crate::views::test_support::TIMEOUT);
        assert_eq!(first.expect("a request"), Poll::Done(5));
    }

    #[test]
    fn finished_tasks_are_taken_in_their_order_and_the_others_stay() {
        let (ctx, repaints) = watched();
        let (go, wait) = mpsc::channel::<()>();
        let mut tasks = vec![
            Background::spawn("test-a", &ctx, || 1),
            Background::spawn("test-b", &ctx, move || {
                let _ = wait.recv();
                2
            }),
            Background::spawn("test-c", &ctx, || panic!("on purpose (a test)")),
            Background::spawn("test-d", &ctx, || 4),
        ];
        // The first and the last end in any order; both results are waited for in place.
        repaints.wait_until("the threads that do not wait", || {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            [0, 2, 3].into_iter().all(|i| {
                let slot = tasks[i].slot.lock().expect("lock");
                !matches!(*slot, Poll::Running)
            })
        });
        assert_eq!(take_finished(&mut tasks), [1, 4]);
        assert_eq!(tasks.len(), 1, "the panicked one is removed too");
        assert_eq!(take_finished(&mut tasks), Vec::<i32>::new());
        go.send(()).expect("the thread waits");
        repaints.wait_until("the last one", || {
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .drop_without_applying_deltas();
            take_finished(&mut tasks) == [2]
        });
        assert!(tasks.is_empty());
    }

    #[test]
    fn join_waits_for_the_result() {
        let ctx = egui::Context::default();
        let (go, wait) = mpsc::channel::<()>();
        let task = Background::spawn("test-join", &ctx, move || {
            let _ = wait.recv();
            7
        });
        go.send(()).expect("the thread waits");
        assert_eq!(task.join(), Some(7));
    }

    #[test]
    fn dropping_a_task_neither_waits_nor_stops_it() {
        let ctx = egui::Context::default();
        let (go, wait) = mpsc::channel::<()>();
        let (done, ended) = mpsc::channel::<()>();
        // This returns although the work cannot end before `go`.
        drop(Background::spawn("test-drop", &ctx, move || {
            let _ = wait.recv();
            let _ = done.send(());
        }));
        go.send(()).expect("the thread still waits");
        ended
            .recv_timeout(crate::views::test_support::TIMEOUT)
            .expect("the work ran to its end");
    }
}
