use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::task::JoinSet;

use crate::core::comfy::{self, Client};
use crate::core::error::ComfyError;
use crate::core::messages::{Messages, fill};
use crate::core::output;
use crate::core::retry::with_retry;

use super::RunError;

// Four downloads in flight hide network latency without flooding a local ComfyUI.
const DOWNLOAD_CONCURRENCY: usize = 4;

enum DownloadError {
    Comfy(ComfyError),
    Io(String),
    Timeout,
}

impl DownloadError {
    fn retryable(&self) -> bool {
        matches!(self, Self::Comfy(err) if err.retryable())
    }

    fn detail(&self, messages: &Messages) -> Option<String> {
        match self {
            Self::Comfy(err) => Some(err.render(messages)),
            Self::Io(detail) => Some(detail.clone()),
            Self::Timeout => None,
        }
    }
}

pub(super) async fn download_files(
    client: &Client,
    remote: &[comfy::RemoteFile],
    dir: &Path,
    deadline: Instant,
    timeout: Duration,
    messages: &Messages,
) -> Result<usize, RunError> {
    let slots: Vec<(&comfy::RemoteFile, PathBuf)> = remote
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let ext = output::extension_of(&file.filename);
            (file, output::slot_path(dir, index, &ext))
        })
        .collect();

    let mut written = 0usize;
    let mut failures = Vec::new();

    for window in slots.chunks(DOWNLOAD_CONCURRENCY) {
        let mut tasks = JoinSet::new();
        for (file, path) in window {
            let client = client.clone();
            let file = (*file).clone();
            let path = path.clone();
            tasks.spawn(async move {
                let result = download_one(&client, &file, &path, deadline).await;
                (path, result)
            });
        }

        let mut timed_out = false;
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((_path, Ok(()))) => written += 1,
                Ok((path, Err(err))) => match err.detail(messages) {
                    Some(detail) => {
                        let name = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        failures.push(fill(
                            &messages.run.download_failed,
                            &[
                                ("name", &name),
                                ("path", &path.display().to_string()),
                                ("detail", &detail),
                            ],
                        ));
                    }
                    None => timed_out = true,
                },
                Err(err) => failures.push(err.to_string()),
            }
        }

        if timed_out {
            return Err(RunError::Timeout {
                stage: messages.run.stage_download.clone(),
                seconds: timeout.as_secs(),
            });
        }
        if !failures.is_empty() {
            return Err(RunError::Multiple(failures));
        }
    }

    Ok(written)
}

async fn download_one(
    client: &Client,
    file: &comfy::RemoteFile,
    target: &Path,
    deadline: Instant,
) -> Result<(), DownloadError> {
    let result = with_retry(deadline, DownloadError::retryable, || {
        download_attempt(client, file, target, deadline)
    })
    .await;

    match result {
        Ok(bytes) => {
            tracing::info!(
                filename = %file.filename,
                subfolder = %file.subfolder,
                kind = file.kind.as_str(),
                bytes,
                "downloaded file"
            );
            Ok(())
        }
        Err(err) => {
            let timed_out = err.retryable() && Instant::now() >= deadline;
            remove_failed(target).await;
            if timed_out {
                Err(DownloadError::Timeout)
            } else {
                Err(err)
            }
        }
    }
}

async fn download_attempt(
    client: &Client,
    file: &comfy::RemoteFile,
    target: &Path,
    deadline: Instant,
) -> Result<u64, DownloadError> {
    let remaining = remaining_time(deadline)?;
    let mut response = tokio::time::timeout(remaining, client.download_response(file))
        .await
        .map_err(|_| DownloadError::Timeout)?
        .map_err(DownloadError::Comfy)?;

    // The run directory is new and each slot is unique; truncating lets a retry
    // reuse the same target even if an earlier cleanup could not remove its partial file.
    let remaining = remaining_time(deadline)?;
    let mut output = tokio::time::timeout(
        remaining,
        tokio::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(target),
    )
    .await
    .map_err(|_| DownloadError::Timeout)?
    .map_err(|err| DownloadError::Io(err.to_string()))?;

    let result = stream_to_file(&mut response, &mut output, deadline).await;
    drop(output);
    if result.is_err() {
        remove_failed(target).await;
    }
    result
}

async fn stream_to_file(
    response: &mut comfy::DownloadResponse,
    file: &mut tokio::fs::File,
    deadline: Instant,
) -> Result<u64, DownloadError> {
    let mut bytes = 0u64;
    loop {
        let remaining = remaining_time(deadline)?;
        let chunk = tokio::time::timeout(remaining, response.chunk())
            .await
            .map_err(|_| DownloadError::Timeout)?
            .map_err(DownloadError::Comfy)?;
        let Some(chunk) = chunk else {
            break;
        };
        let remaining = remaining_time(deadline)?;
        tokio::time::timeout(remaining, file.write_all(&chunk))
            .await
            .map_err(|_| DownloadError::Timeout)?
            .map_err(|err| DownloadError::Io(err.to_string()))?;
        bytes += chunk.len() as u64;
    }

    let remaining = remaining_time(deadline)?;
    tokio::time::timeout(remaining, file.flush())
        .await
        .map_err(|_| DownloadError::Timeout)?
        .map_err(|err| DownloadError::Io(err.to_string()))?;
    Ok(bytes)
}

fn remaining_time(deadline: Instant) -> Result<Duration, DownloadError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err(DownloadError::Timeout)
    } else {
        Ok(remaining)
    }
}

async fn remove_failed(path: &Path) {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "failed to remove partial output");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tempfile::TempDir;

    use super::*;
    use crate::core::comfy::{RemoteFile, RemoteKind};
    use crate::core::messages::builtin;
    use crate::core::test_support;

    fn remote(filename: &str) -> RemoteFile {
        RemoteFile {
            filename: filename.to_string(),
            subfolder: String::new(),
            kind: RemoteKind::Output,
        }
    }

    #[tokio::test]
    async fn downloads_stream_to_slots_concurrently() {
        let (addr, server) = test_support::spawn_server(2, |request| {
            if request.contains("filename=a.png") {
                test_support::response("200 OK", b"first")
            } else {
                test_support::response("200 OK", b"second")
            }
        });
        let dir = TempDir::new().unwrap();
        let client = Client::new(&format!("http://{addr}")).unwrap();
        let remote = vec![remote("a.png"), remote("b.png")];

        let written = download_files(
            &client,
            &remote,
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            builtin(),
        )
        .await
        .unwrap();

        assert_eq!(written, 2);
        assert_eq!(std::fs::read(dir.path().join("0.png")).unwrap(), b"first");
        assert_eq!(std::fs::read(dir.path().join("1.png")).unwrap(), b"second");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn a_failed_download_is_removed_and_named_in_the_error() {
        let requests = AtomicUsize::new(0);
        let (addr, server) = test_support::spawn_server(2, move |_request| {
            let index = requests.fetch_add(1, Ordering::SeqCst);
            if index == 0 {
                let mut response =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n".to_vec();
                response.extend_from_slice(b"part");
                response
            } else {
                test_support::response("404 Not Found", b"")
            }
        });
        let dir = TempDir::new().unwrap();
        let client = Client::new(&format!("http://{addr}")).unwrap();
        let mut messages = builtin().clone();
        messages.run.download_failed = "CUSTOM {name} | {path} | {detail}".to_string();

        let err = download_files(
            &client,
            &[remote("bad.png")],
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            &messages,
        )
        .await
        .unwrap_err();

        let text = err.render(&messages);
        let expected = dir.path().join("0.png");
        assert!(text.starts_with("CUSTOM 0.png | "), "{text}");
        assert!(text.contains(&expected.display().to_string()), "{text}");
        assert!(text.contains("no such output file"), "{text}");
        assert!(!expected.exists(), "partial output must be removed");
        server.join().unwrap();
    }

    #[tokio::test]
    async fn partial_failure_keeps_successful_outputs() {
        let (addr, server) = test_support::spawn_server(2, |request| {
            if request.contains("filename=good.png") {
                test_support::response("200 OK", b"good")
            } else {
                test_support::response("404 Not Found", b"")
            }
        });
        let dir = TempDir::new().unwrap();
        let client = Client::new(&format!("http://{addr}")).unwrap();
        let remote = vec![remote("bad.png"), remote("good.png")];

        let err = download_files(
            &client,
            &remote,
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            builtin(),
        )
        .await
        .unwrap_err();

        let text = err.render(builtin());
        assert!(text.contains("0.png"), "{text}");
        assert!(!dir.path().join("0.png").exists());
        assert_eq!(std::fs::read(dir.path().join("1.png")).unwrap(), b"good");
        server.join().unwrap();
    }
}
