//! One run is one directory of artifacts,
//! and the path of that directory is the whole answer.
//! The server keeps no queue, no lock and no run state:
//! ComfyUI serializes its own queue,
//! and a second scheduler could only ever disagree with it.

use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value as Json};

use crate::config::Workflow;
use crate::core::comfy::{self, Client};
use crate::core::error::{ComfyError, ParamError, Stage};
use crate::core::messages::{Messages, builtin, fill};
use crate::core::output;
use crate::core::overrides;

mod upload;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(crate) enum RunError {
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
    fn io(path: impl Into<PathBuf>, err: impl ToString) -> Self {
        Self::Io {
            path: path.into(),
            detail: err.to_string(),
        }
    }

    /// Every branch defers to `[messages]`,
    /// the legacy `Display` below uses the builtin copy,
    /// so logs and the tests that predate the table keep their exact wording.
    pub(crate) fn render(&self, messages: &Messages) -> String {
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

/// Only the directory comes back,
/// a drawn value stays in the artifacts, not in the response.
pub(crate) async fn execute(
    client: &Client,
    workflow: &Workflow,
    params: Option<&Map<String, Json>>,
    root: &Path,
    timeout: Duration,
    poll_interval: Duration,
    messages: &Messages,
) -> Result<PathBuf, RunError> {
    let deadline = Instant::now() + timeout;

    let overrides::Resolved {
        json: mut prompt,
        files,
    } = overrides::resolve(
        &workflow.manifest,
        &workflow.json,
        params,
        &mut overrides::os_rng(),
    )?;

    // Uploads run before the run directory exists:
    // a missing or unreadable local file must not leave an empty directory behind.
    let names = phase(
        deadline,
        timeout,
        &messages.run.stage_upload,
        upload::upload_files(client, &files, messages),
    )
    .await?;
    overrides::apply_files(&mut prompt, &names).map_err(RunError::MissingField)?;

    // Unique within one process only, so a nanosecond timestamp replaces a uuid.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let client_id = format!("comfyui-workflow-mcp-{nanos:x}");

    // The server picks the path and writes the workflow before the submit:
    // ComfyUI's history disappears on restart,
    // and a rejected submit must leave the evidence behind.
    // One directory per host and workflow:
    // two hosts may well have a workflow of the same name, and their artifacts must not mix.
    let host_root = root.join(&workflow.host);
    let dir = output::create_run_dir(&host_root, &workflow.name, SystemTime::now())
        .map_err(|err| RunError::io(host_root.clone(), err))?;
    write_workflow(&dir, &prompt)?;

    let submitted = match phase(
        deadline,
        timeout,
        &messages.run.stage_submit,
        client.submit(&prompt, &client_id),
    )
    .await
    {
        Ok(submitted) => submitted,
        Err(err) => {
            tracing::warn!(dir = %dir.display(), error = %err, "submit failed");
            return Err(err);
        }
    };
    tracing::info!(
        workflow = %workflow.name,
        prompt_id = %submitted.prompt_id,
        client_id = %client_id,
        dir = %dir.display(),
        "submitted prompt"
    );

    let entry = poll(
        client,
        &submitted.prompt_id,
        deadline,
        timeout,
        poll_interval,
    )
    .await?;

    let remote = comfy::collect_files(&entry.outputs);
    tracing::info!(
        prompt_id = %submitted.prompt_id,
        files = remote.len(),
        "execution finished"
    );

    let payloads = download_files(client, &remote, deadline, timeout, messages).await?;
    let written = write_files(&dir, payloads).map_err(|err| RunError::io(dir.clone(), err))?;
    tracing::info!(
        dir = %dir.display(),
        written = written,
        "run directory ready"
    );

    let dir = std::fs::canonicalize(&dir).map_err(|err| RunError::io(dir.clone(), err))?;
    Ok(dir)
}

async fn download_files(
    client: &Client,
    remote: &[comfy::RemoteFile],
    deadline: Instant,
    timeout: Duration,
    messages: &Messages,
) -> Result<Vec<(String, Vec<u8>)>, RunError> {
    let mut payloads = Vec::with_capacity(remote.len());
    for file in remote {
        let bytes = phase(
            deadline,
            timeout,
            &messages.run.stage_download,
            client.download(file),
        )
        .await?;
        tracing::info!(
            filename = %file.filename,
            subfolder = %file.subfolder,
            kind = file.kind.as_str(),
            bytes = bytes.len(),
            "downloaded file"
        );
        payloads.push((file.filename.clone(), bytes));
    }
    Ok(payloads)
}

async fn poll(
    client: &Client,
    prompt_id: &str,
    deadline: Instant,
    timeout: Duration,
    interval: Duration,
) -> Result<comfy::HistoryEntry, ComfyError> {
    let mut attempt = 0u32;

    loop {
        attempt += 1;
        if let Some(entry) = client.history(prompt_id).await? {
            let has_outputs = entry
                .outputs
                .as_object()
                .is_some_and(|outputs| !outputs.is_empty());
            // ComfyUI can fill `outputs` before it marks the entry successful: both signals are watched.
            if has_outputs || entry.status.status_str == "success" {
                return Ok(entry);
            }
            if entry.status.status_str == "error" {
                let detail = entry.status.execution_error().unwrap_or_else(|| {
                    let fallback = serde_json::json!({
                        "status_str": entry.status.status_str,
                        "completed": entry.status.completed,
                        "messages": entry.status.messages,
                    });
                    serde_json::to_string_pretty(&fallback)
                        .unwrap_or_else(|_| entry.status.status_str.clone())
                });
                // ComfyUI's own text is passed through verbatim: rewording would hide the detail.
                return Err(ComfyError::Raw {
                    stage: Stage::Execution,
                    detail,
                });
            }
        }

        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(ComfyError::Timeout {
                prompt_id: prompt_id.to_string(),
                seconds: timeout.as_secs(),
            });
        }
        tracing::debug!(prompt_id, attempt, "still running, polling again");
        tokio::time::sleep(interval.min(remaining)).await;
    }
}

// Every network phase shares one deadline:
// the configured limit is a promise about the whole run,
// not about the polling loop alone.
async fn phase<T, E>(
    deadline: Instant,
    timeout: Duration,
    stage: &str,
    future: impl Future<Output = Result<T, E>>,
) -> Result<T, RunError>
where
    E: Into<RunError>,
{
    let remaining = deadline.saturating_duration_since(Instant::now());
    match tokio::time::timeout(remaining, future).await {
        Ok(result) => result.map_err(Into::into),
        Err(_) => Err(RunError::Timeout {
            stage: stage.to_string(),
            seconds: timeout.as_secs(),
        }),
    }
}

fn write_workflow(dir: &Path, prompt: &Json) -> Result<(), RunError> {
    let path = dir.join("workflow.json");
    let bytes = serde_json::to_vec_pretty(prompt).map_err(|err| RunError::io(path.clone(), err))?;
    std::fs::write(&path, bytes).map_err(|err| RunError::io(path, err))
}

fn write_files(dir: &Path, files: Vec<(String, Vec<u8>)>) -> std::io::Result<usize> {
    let count = files.len();
    for (index, (filename, bytes)) in files.into_iter().enumerate() {
        let ext = output::extension_of(&filename);
        // `create_new`: a collision must not silently overwrite an earlier run.
        output::write_slot(dir, index, &ext, &bytes)?;
    }
    Ok(count)
}
