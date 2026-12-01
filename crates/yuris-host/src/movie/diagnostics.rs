use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::FailureClass;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovieStream {
    Container,
    Video,
    Audio,
}

#[derive(Clone, Debug)]
pub struct MovieIssue {
    pub stream: MovieStream,
    /// Container byte offset for Container, elementary byte offset otherwise.
    pub offset: u64,
    pub class: FailureClass,
    pub message: String,
}

#[derive(Clone, Debug, Default)]
pub struct MovieDiagnostics {
    pub total: u64,
    /// First 64 issues. The total continues counting without growing storage.
    pub issues: Vec<MovieIssue>,
    pub video_failure: Option<String>,
    pub audio_failure: Option<String>,
}

#[derive(Clone, Default)]
pub(super) struct Diagnostics(Arc<Mutex<MovieDiagnostics>>, Arc<AtomicBool>);
impl Diagnostics {
    pub fn record(
        &self,
        stream: MovieStream,
        offset: u64,
        class: FailureClass,
        error: impl std::fmt::Display,
    ) {
        // A bounded probe deliberately closes its parser channels before EOF.
        // Their incomplete tails are pending discovery, not file damage.
        if class == FailureClass::Fatal && self.1.load(Ordering::Acquire) {
            return;
        }
        let mut data = self.0.lock().unwrap();
        data.total = data.total.saturating_add(1);
        if data.issues.len() < 64 {
            data.issues.push(MovieIssue {
                stream,
                offset,
                class,
                message: error.to_string().chars().take(256).collect(),
            });
        }
    }
    pub fn probing_stop(&self, stopped: bool) {
        self.1.store(stopped, Ordering::Release);
    }
    pub fn unavailable(&self, video: bool, reason: &str) {
        let mut data = self.0.lock().unwrap();
        let slot = if video {
            &mut data.video_failure
        } else {
            &mut data.audio_failure
        };
        if slot.is_none() {
            *slot = Some(reason.chars().take(256).collect());
        }
    }
    pub fn snapshot(&self) -> MovieDiagnostics {
        self.0.lock().unwrap().clone()
    }
}
