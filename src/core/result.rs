//! One run is one directory of artifacts:
//! the result records that directory and every expected output,
//! and failures keep the same context when downloads only partly succeed.
//! The server names the directory so the artifacts land somewhere predictable.
//! The stamp is a hand-rolled UTC civil date:
//! the machine's timezone must not change the layout,
//! and a nix-built binary should not carry a time dependency.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::core::error::{ComfyError, ParamError};
use crate::core::messages::{Messages, builtin, fill};

#[derive(Debug)]
pub(super) enum RunError {
    Params(ParamError),
    Comfy(ComfyError),
    /// Independent failures: pre-flight checks report all of them at once, not the first.
    Multiple(Vec<String>),
    /// The whole run is bounded by one deadline:
    /// a stalled connection must not outlive the configured limit,
    /// just because it is not the polling loop.
    Timeout {
        stage: String,
        seconds: u64,
    },
    /// The workflow JSON lost a field the manifest pointed at,
    /// which can only happen if the file changed after it was loaded.
    MissingField(String),
    Io {
        path: PathBuf,
        detail: String,
    },
}

impl RunError {
    pub(super) fn io(path: impl Into<PathBuf>, err: impl ToString) -> Self {
        Self::Io {
            path: path.into(),
            detail: err.to_string(),
        }
    }

    /// Every branch defers to `[messages]`,
    /// the legacy `Display` below uses the builtin copy,
    /// so logs and the tests that predate the table keep their exact wording.
    pub(super) fn render(&self, messages: &Messages) -> String {
        let run = &messages.run;
        match self {
            Self::Params(err) => err.render(messages),
            Self::Comfy(err) => err.render(messages),
            Self::Multiple(items) => items.join(&run.multiple_separator),
            Self::Timeout { stage, seconds } => fill(
                &run.timeout,
                &[("seconds", &seconds.to_string()), ("stage", stage)],
            ),
            Self::MissingField(pointer) => fill(&run.missing_field, &[("pointer", pointer)]),
            Self::Io { path, detail } => fill(
                &run.io,
                &[("path", &path.display().to_string()), ("detail", detail)],
            ),
        }
    }
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(builtin()))
    }
}

impl From<ParamError> for RunError {
    fn from(value: ParamError) -> Self {
        Self::Params(value)
    }
}

impl From<ComfyError> for RunError {
    fn from(value: ComfyError) -> Self {
        Self::Comfy(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct OutputFile {
    pub(super) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunOutput {
    pub(super) dir: PathBuf,
    pub(super) files: Vec<OutputFile>,
}

#[derive(Debug)]
pub(crate) struct RunFailure {
    error: RunError,
    output: Option<RunOutput>,
}

impl RunFailure {
    fn new(error: RunError) -> Self {
        Self {
            error,
            output: None,
        }
    }

    pub(super) fn with_output(error: RunError, output: RunOutput) -> Self {
        Self {
            error,
            output: Some(output),
        }
    }

    pub(crate) fn render(&self, messages: &Messages) -> String {
        self.error.render(messages)
    }

    pub(crate) fn output(&self) -> Option<&RunOutput> {
        self.output.as_ref()
    }
}

impl From<RunError> for RunFailure {
    fn from(error: RunError) -> Self {
        Self::new(error)
    }
}

impl From<ParamError> for RunFailure {
    fn from(value: ParamError) -> Self {
        Self::new(value.into())
    }
}

impl From<ComfyError> for RunFailure {
    fn from(value: ComfyError) -> Self {
        Self::new(value.into())
    }
}

fn utc_stamp(now: SystemTime) -> String {
    let secs = now
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

// Howard Hinnant's public-domain algorithm; the constants are the published ones.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub(super) fn create_run_dir(root: &Path, name: &str, now: SystemTime) -> io::Result<PathBuf> {
    let base = root.join(name);
    fs::create_dir_all(&base)?;
    let stamp = utc_stamp(now);
    for attempt in 1..=10_000u32 {
        let dir = if attempt == 1 {
            base.join(&stamp)
        } else {
            base.join(format!("{stamp}-{attempt}"))
        };
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(
        "too many run directories within one second",
    ))
}

/// Fixed by index so a failed download can remove and retry one slot
/// without rescanning the directory or touching other outputs.
pub(super) fn slot_path(dir: &Path, index: usize, ext: &str) -> PathBuf {
    let ext = ext.trim_start_matches('.');
    let ext = if ext.is_empty() { "bin" } else { ext };
    dir.join(format!("{index}.{ext}"))
}

pub(super) fn extension_of(filename: &str) -> String {
    Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "png".to_string())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn stamp_is_utc() {
        // 2026-10-23T14:23:31Z
        assert_eq!(utc_stamp(at(1_792_765_411)), "20261023-142331");
        assert_eq!(utc_stamp(at(0)), "19700101-000000");
        // leap day, February 29
        assert_eq!(utc_stamp(at(1_709_164_800)), "20240229-000000");
    }

    #[test]
    fn run_dir_collides_by_suffix() {
        let root = tempfile::tempdir().unwrap();
        let now = at(1_792_765_411);
        let a = create_run_dir(root.path(), "sdxl", now).unwrap();
        let b = create_run_dir(root.path(), "sdxl", now).unwrap();
        assert!(a.ends_with("20261023-142331"));
        assert!(b.ends_with("20261023-142331-2"));
        assert_ne!(a, b);
    }

    #[test]
    fn slot_path_is_index_dot_extension() {
        let dir = Path::new("/tmp/run");
        assert_eq!(slot_path(dir, 0, "png"), dir.join("0.png"));
        assert_eq!(slot_path(dir, 12, ".mp4"), dir.join("12.mp4"));
        assert_eq!(slot_path(dir, 3, ""), dir.join("3.bin"));
    }

    #[test]
    fn extension_from_filename() {
        assert_eq!(extension_of("ComfyUI_00001_.PNG"), "png");
        assert_eq!(extension_of("clip.mp4"), "mp4");
        assert_eq!(extension_of("no-extension"), "png");
    }
}
