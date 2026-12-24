//! One run is one directory of artifacts:
//! the result records that directory and the files actually present there,
//! and failures keep the same directory listing when it already exists.
//! The server names the directory so the artifacts land somewhere predictable.
//! The stamp is a hand-rolled UTC civil date:
//! the machine's timezone must not change the layout,
//! and a nix-built binary should not carry a time dependency.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::Messages;
use crate::core::error::{ComfyError, ParamError, RunError};
use crate::core::recipe;

pub(super) const WORKFLOW_NAME: &str = "workflow.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RunOutput {
    pub(super) dir: PathBuf,
    pub(super) files: Vec<String>,
}

impl RunOutput {
    /// The directory is the source of truth for artifacts:
    /// listing what is actually there keeps success and partial failures consistent.
    pub(super) fn from_dir(dir: &Path) -> Self {
        // Listing is best-effort so an unreadable directory cannot hide the run's original error.
        let mut files: Vec<String> = fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_ok_and(|ty| ty.is_file()))
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|left, right| {
            let rank = |name: &str| match name {
                name if name == recipe::SNAPSHOT_NAME => 0,
                WORKFLOW_NAME => 1,
                _ => 2,
            };
            rank(left).cmp(&rank(right)).then_with(|| left.cmp(right))
        });
        Self {
            dir: dir.to_path_buf(),
            files,
        }
    }
}

#[derive(Debug)]
pub(super) struct RunFailure {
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

    pub(super) fn render_errors(&self, messages: &Messages) -> Vec<String> {
        self.error.render_errors(messages)
    }

    pub(super) fn output(&self) -> Option<&RunOutput> {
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

    #[test]
    fn run_output_lists_actual_files_with_metadata_first() {
        let root = tempfile::tempdir().unwrap();
        for name in ["1.png", "workflow.json", "0.png", "recipe.json"] {
            fs::write(root.path().join(name), b"x").unwrap();
        }

        assert_eq!(
            RunOutput::from_dir(root.path()).files,
            vec![
                "recipe.json".to_string(),
                "workflow.json".to_string(),
                "0.png".to_string(),
                "1.png".to_string()
            ]
        );
    }
}
