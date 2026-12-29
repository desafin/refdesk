use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use refdesk_core::{
    TranslateBackend, TranslateConfig, TranslateError, TranslateKind, TranslateRequest,
};

use super::BackendFactory;

/// One step of a fed answer.
pub enum Feed {
    Piece(String),
    End,
}

/// What the backends of one test share.
pub struct Inner {
    /// The model of the backend and the request, in the order asked.
    pub requests: Vec<(String, TranslateRequest)>,
    /// The models warmed up, in order.
    pub warm_ups: Vec<String>,
    /// The models released, in order.
    pub releases: Vec<String>,
    /// Requests that saw their cancel flag.
    pub cancelled: usize,
    /// `translate` waits for pieces from `feed` instead of answering at once.
    pub manual: bool,
    pub feed: VecDeque<Feed>,
    /// `translate` fails with this.
    pub fail: Option<TranslateError>,
    /// `warm_up` fails with this.
    pub warm_error: Option<TranslateError>,
    /// `warm_up` waits until this is false.
    pub warm_hold: bool,
    /// What `models` gives; `models_hold` makes it wait.
    pub models: Result<Vec<String>, TranslateError>,
    pub models_hold: bool,
    pub list_calls: usize,
}

pub struct Log {
    inner: Mutex<Inner>,
    cv: Condvar,
}

impl Log {
    pub fn new() -> Arc<Log> {
        Arc::new(Log {
            inner: Mutex::new(Inner {
                requests: Vec::new(),
                warm_ups: Vec::new(),
                releases: Vec::new(),
                cancelled: 0,
                manual: false,
                feed: VecDeque::new(),
                fail: None,
                warm_error: None,
                warm_hold: false,
                models: Ok(vec!["translategemma:4b".into(), "qwen2.5:7b".into()]),
                models_hold: false,
                list_calls: 0,
            }),
            cv: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    /// Changes the script and wakes waiting backends.
    pub fn set(&self, f: impl FnOnce(&mut Inner)) {
        f(&mut self.lock());
        self.cv.notify_all();
    }

    /// Reads the record.
    pub fn get<R>(&self, f: impl FnOnce(&Inner) -> R) -> R {
        f(&self.lock())
    }

    /// Waits (on the condition variable, never by sleeping) until `done` holds.
    pub fn wait(&self, what: &str, done: impl Fn(&Inner) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut guard = self.lock();
        while !done(&guard) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for {what}");
            guard = self.cv.wait_timeout(guard, left).unwrap().0;
        }
    }

    pub fn requests(&self) -> Vec<(String, TranslateRequest)> {
        self.get(|i| i.requests.clone())
    }

    pub fn feed(&self, piece: &str) {
        self.set(|i| i.feed.push_back(Feed::Piece(piece.to_string())));
    }

    pub fn end(&self) {
        self.set(|i| i.feed.push_back(Feed::End));
    }
}

/// The scripted answer: "뜻[word]" for a word, "번역[text]" for a passage.
pub fn answer(req: &TranslateRequest) -> String {
    match req.kind {
        TranslateKind::Word { .. } => format!("뜻[{}]", req.text),
        TranslateKind::Passage => format!("번역[{}]", req.text),
    }
}

pub struct Fake {
    model: String,
    log: Arc<Log>,
}

impl Fake {
    /// Waits for `stop` or the cancel flag, re-checking every few milliseconds (a wait on
    /// the condition variable, which every change of the script also ends).
    fn hold(&self, cancel: &AtomicBool, stop: impl Fn(&Inner) -> bool) -> bool {
        let mut guard = self.log.lock();
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return false;
            }
            if stop(&guard) {
                return true;
            }
            guard = self
                .log
                .cv
                .wait_timeout(guard, Duration::from_millis(5))
                .unwrap()
                .0;
        }
    }
}

impl TranslateBackend for Fake {
    fn translate(
        &self,
        req: &TranslateRequest,
        cancel: &AtomicBool,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<(), TranslateError> {
        let manual = {
            let mut i = self.log.lock();
            i.requests.push((self.model.clone(), req.clone()));
            if let Some(e) = i.fail.clone() {
                drop(i);
                self.log.cv.notify_all();
                return Err(e);
            }
            i.manual
        };
        self.log.cv.notify_all();
        if !manual {
            on_text(&answer(req));
            return Ok(());
        }
        loop {
            if !self.hold(cancel, |i| !i.feed.is_empty()) {
                self.log.set(|i| i.cancelled += 1);
                return Err(TranslateError::Cancelled);
            }
            let step = self.log.lock().feed.pop_front();
            match step {
                Some(Feed::Piece(p)) => on_text(&p),
                Some(Feed::End) => return Ok(()),
                None => {}
            }
        }
    }

    fn warm_up(&self, cancel: &AtomicBool) -> Result<(), TranslateError> {
        self.log.set(|i| i.warm_ups.push(self.model.clone()));
        if !self.hold(cancel, |i| !i.warm_hold) {
            return Err(TranslateError::Cancelled);
        }
        match self.log.get(|i| i.warm_error.clone()) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn models(&self, cancel: &AtomicBool) -> Result<Vec<String>, TranslateError> {
        self.log.set(|i| i.list_calls += 1);
        if !self.hold(cancel, |i| !i.models_hold) {
            return Err(TranslateError::Cancelled);
        }
        self.log.get(|i| i.models.clone())
    }

    fn identity(&self) -> String {
        format!("{}|ko", self.model)
    }

    fn release(&self) {
        self.log.set(|i| i.releases.push(self.model.clone()));
    }
}

/// Backends that share `log`, one per configuration (named after its model).
pub fn factory(log: &Arc<Log>) -> BackendFactory {
    let log = Arc::clone(log);
    Arc::new(move |c: &TranslateConfig| {
        Arc::new(Fake {
            model: c.model.clone(),
            log: Arc::clone(&log),
        }) as Arc<dyn TranslateBackend>
    })
}
