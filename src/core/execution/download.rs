use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::task::JoinSet;

use crate::core::comfy::{self, Client};
use crate::core::error::ComfyError;
use crate::core::messages::{Messages, fill};
use crate::core::result::{OutputFile, RunError, extension_of, slot_path};
use crate::core::retry::with_retry;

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

#[derive(Debug)]
pub(super) struct DownloadFailure {
    pub(super) error: RunError,
    pub(super) files: Vec<OutputFile>,
}

struct Slot {
    file: comfy::RemoteFile,
    name: String,
    path: PathBuf,
}

pub(super) async fn download_files(
    client: &Client,
    remote: &[comfy::RemoteFile],
    dir: &Path,
    deadline: Instant,
    timeout: Duration,
    messages: &Messages,
) -> Result<Vec<OutputFile>, DownloadFailure> {
    let slots: Vec<Slot> = remote
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let ext = extension_of(&file.filename);
            let path = slot_path(dir, index, &ext);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            Slot {
                file: file.clone(),
                name,
                path,
            }
        })
        .collect();

    let timeout_detail = RunError::Timeout {
        stage: messages.run.stage_download.clone(),
        seconds: timeout.as_secs(),
    }
    .render(messages);
    let mut outcomes: Vec<Option<Result<(), String>>> = (0..slots.len()).map(|_| None).collect();
    let mut stop_detail: Option<String> = None;

    for start in (0..slots.len()).step_by(DOWNLOAD_CONCURRENCY) {
        if stop_detail.is_some() {
            break;
        }
        let end = (start + DOWNLOAD_CONCURRENCY).min(slots.len());
        let mut tasks = JoinSet::new();
        for (index, slot) in slots.iter().enumerate().take(end).skip(start) {
            let client = client.clone();
            let file = slot.file.clone();
            let path = slot.path.clone();
            tasks.spawn(async move {
                let result = download_one(&client, &file, &path, deadline).await;
                (index, result)
            });
        }

        let mut timed_out = false;
        let mut failed = false;
        let mut join_error: Option<String> = None;
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((index, Ok(()))) => outcomes[index] = Some(Ok(())),
                Ok((index, Err(err))) => {
                    if matches!(err, DownloadError::Timeout) {
                        timed_out = true;
                    }
                    let detail = err
                        .detail(messages)
                        .unwrap_or_else(|| timeout_detail.clone());
                    outcomes[index] = Some(Err(detail));
                    failed = true;
                }
                Err(err) => {
                    failed = true;
                    join_error.get_or_insert_with(|| err.to_string());
                }
            }
        }

        if failed {
            stop_detail = Some(join_error.unwrap_or_else(|| {
                if timed_out {
                    timeout_detail.clone()
                } else {
                    messages.run.download_skipped.clone()
                }
            }));
        }
    }

    let mut files = Vec::with_capacity(slots.len());
    let mut failures = Vec::new();
    for (index, slot) in slots.iter().enumerate() {
        let error = match outcomes[index].take() {
            Some(Ok(())) => None,
            Some(Err(detail)) => Some(detail),
            None => Some(
                stop_detail
                    .clone()
                    .unwrap_or_else(|| messages.run.download_skipped.clone()),
            ),
        };
        if let Some(detail) = &error {
            failures.push(fill(
                &messages.run.download_failed,
                &[
                    ("name", &slot.name),
                    ("path", &slot.path.display().to_string()),
                    ("detail", detail),
                ],
            ));
        }
        files.push(OutputFile {
            name: slot.name.clone(),
            error,
        });
    }

    if failures.is_empty() {
        Ok(files)
    } else {
        Err(DownloadFailure {
            error: RunError::Multiple(failures),
            files,
        })
    }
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

        let files = download_files(
            &client,
            &remote,
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            builtin(),
        )
        .await
        .unwrap();

        assert_eq!(
            files,
            vec![
                OutputFile {
                    name: "0.png".to_string(),
                    error: None,
                },
                OutputFile {
                    name: "1.png".to_string(),
                    error: None,
                },
            ]
        );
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

        let failure = download_files(
            &client,
            &[remote("bad.png")],
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            &messages,
        )
        .await
        .unwrap_err();

        let text = failure.error.render(&messages);
        let expected = dir.path().join("0.png");
        assert!(text.starts_with("CUSTOM 0.png | "), "{text}");
        assert!(text.contains(&expected.display().to_string()), "{text}");
        assert!(text.contains("no such output file"), "{text}");
        assert!(!expected.exists(), "partial output must be removed");
        assert_eq!(failure.files.len(), 1);
        assert_eq!(failure.files[0].name, "0.png");
        let detail = failure.files[0]
            .error
            .as_deref()
            .expect("failed output must carry an error");
        assert!(!detail.is_empty());
        assert!(detail.contains("no such output file"), "{detail}");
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

        let failure = download_files(
            &client,
            &remote,
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            builtin(),
        )
        .await
        .unwrap_err();

        let text = failure.error.render(builtin());
        assert!(text.contains("0.png"), "{text}");
        assert!(!dir.path().join("0.png").exists());
        assert_eq!(std::fs::read(dir.path().join("1.png")).unwrap(), b"good");
        assert_eq!(failure.files.len(), 2);
        assert_eq!(failure.files[0].name, "0.png");
        assert!(failure.files[0].error.is_some());
        assert_eq!(
            failure.files[1],
            OutputFile {
                name: "1.png".to_string(),
                error: None,
            }
        );
        server.join().unwrap();
    }

    #[tokio::test]
    async fn failure_keeps_unstarted_outputs_as_failed() {
        let (addr, server) = test_support::spawn_server(4, |request| {
            if request.contains("filename=bad.png") {
                test_support::response("404 Not Found", b"")
            } else {
                test_support::response("200 OK", b"ok")
            }
        });
        let dir = TempDir::new().unwrap();
        let client = Client::new(&format!("http://{addr}")).unwrap();
        let remote = vec![
            remote("bad.png"),
            remote("a.png"),
            remote("b.png"),
            remote("c.png"),
            remote("d.png"),
        ];

        let failure = download_files(
            &client,
            &remote,
            dir.path(),
            Instant::now() + Duration::from_secs(5),
            Duration::from_secs(5),
            builtin(),
        )
        .await
        .unwrap_err();

        assert_eq!(failure.files.len(), 5);
        assert!(failure.files[0].error.is_some());
        for file in &failure.files[1..4] {
            assert_eq!(file.error, None);
        }
        let skipped = failure.files[4]
            .error
            .as_deref()
            .expect("unstarted output must carry an error");
        assert_eq!(skipped, builtin().run.download_skipped);
        assert!(!dir.path().join("4.png").exists());
        let text = failure.error.render(builtin());
        assert!(text.contains("4.png"), "{text}");
        assert!(text.contains(&builtin().run.download_skipped), "{text}");
        server.join().unwrap();
    }
}
