use std::fmt;
use std::path::Path;

/// A startup failure, anchored at a location the reader can open (`file:line`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LoadError {
    pub(super) at: String,
    pub(super) message: String,
}

impl LoadError {
    pub(super) fn new(at: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            at: at.into(),
            message: message.into(),
        }
    }

    pub(super) fn at_file(path: &Path) -> String {
        path.display().to_string()
    }

    pub(super) fn at_line(path: &Path, line: usize) -> String {
        format!("{}:{}", path.display(), line)
    }
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.at, self.message)
    }
}

impl std::error::Error for LoadError {}
