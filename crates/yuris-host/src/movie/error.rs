use std::{fmt, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureClass {
    /// Input was consumed. The next call resumes at a later access unit.
    Recoverable,
    /// No further input is read until rewind. Subsequent calls return None.
    Fatal,
}

#[derive(Debug)]
pub struct DecodeError {
    pub class: FailureClass,
    source: io::Error,
}

impl DecodeError {
    pub(super) fn new(class: FailureClass, source: io::Error) -> Self {
        Self { class, source }
    }
    pub fn kind(&self) -> io::ErrorKind {
        self.source.kind()
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source.fmt(f)
    }
}
impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}
impl From<DecodeError> for io::Error {
    fn from(error: DecodeError) -> Self {
        Self::new(error.kind(), error)
    }
}
