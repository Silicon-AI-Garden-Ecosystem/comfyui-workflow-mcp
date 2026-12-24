//! `HOME` is the one environment variable still read for paths:
//! a model names files as `~/...`,
//! and config expansion has already turned every configured path into an absolute one before it gets here.

use std::path::{Path, PathBuf};

fn expand_tilde(raw: &str, home: &Path) -> PathBuf {
    if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    }
}

// Input paths resolve only from an absolute path or `~/`:
// the server's cwd is set by its spawner, not by the caller.
pub(super) fn local_path(raw: &str, home: &Path) -> Option<PathBuf> {
    let path = expand_tilde(raw, home);
    path.is_absolute().then_some(path)
}

pub(super) fn dir() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}
