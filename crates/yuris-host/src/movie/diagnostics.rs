use std::collections::HashSet;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::FailureClass;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    /// Different issues. Probing, decoding, measuring and rewinding read the
    /// same bytes and count an issue once. Saturates at 4,096.
    pub total: u64,
    /// First 64 issues.
    pub issues: Vec<MovieIssue>,
    pub video_failure: Option<String>,
    pub audio_failure: Option<String>,
}

/// Issues told apart by place and text: a fixed bound for damaged input.
const LIMIT: usize = 4096;

#[derive(Default)]
struct Issues {
    data: MovieDiagnostics,
    seen: HashSet<(MovieStream, u64, String)>,
}

#[derive(Clone, Default)]
pub(super) struct Diagnostics(Arc<Mutex<Issues>>, Arc<AtomicBool>);
impl Diagnostics {
    pub fn record(
        &self,
        stream: MovieStream,
        offset: u64,
        class: FailureClass,
        error: impl std::fmt::Display,
    ) {
        // A bounded probe deliberately closes its parser channels before EOF.
        // Their incomplete tails are pending discovery, not file damage. What
        // is damage is read again later.
        if self.1.load(Ordering::Acquire) {
            return;
        }
        let message: String = error.to_string().chars().take(256).collect();
        let mut issues = self.0.lock().unwrap();
        if issues.seen.len() == LIMIT || !issues.seen.insert((stream, offset, message.clone())) {
            return;
        }
        let data = &mut issues.data;
        data.total += 1;
        if data.issues.len() < 64 {
            data.issues.push(MovieIssue {
                stream,
                offset,
                class,
                message,
            });
        }
    }
    pub fn probing_stop(&self, stopped: bool) {
        self.1.store(stopped, Ordering::Release);
    }
    pub fn unavailable(&self, video: bool, reason: &str) {
        let data = &mut self.0.lock().unwrap().data;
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
        self.0.lock().unwrap().data.clone()
    }
}
