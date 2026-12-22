//! One run is one directory of artifacts,
//! and the result carries that directory plus each expected output.
//! The server keeps no queue, no lock and no run state:
//! ComfyUI serializes its own queue,
//! and a second scheduler could only ever disagree with it.

use std::future::Future;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value as Json};

use crate::config::{Messages, Workflow};
use crate::core::comfy::{self, Client};
use crate::core::error::{ComfyError, RunError, Stage};
use crate::core::overrides;
use crate::core::result::{RunFailure, RunOutput, create_run_dir};

mod download;
mod upload;

/// Returns the directory and every expected output:
/// drawn values stay in the artifacts, not in the response.
pub(crate) async fn execute(
    client: &Client,
    workflow: &Workflow,
    params: Option<&Map<String, Json>>,
    root: &Path,
    timeout: Duration,
    poll_interval: Duration,
    messages: &Messages,
) -> Result<RunOutput, RunFailure> {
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
    let names = match phase(
        deadline,
        timeout,
        &messages.run.stage_upload,
        upload::upload_files(client, &files, deadline, messages),
    )
    .await
    {
        Ok(names) => names,
        Err(err @ RunError::Timeout { .. }) => return Err(err.into()),
        Err(_) if Instant::now() >= deadline => {
            return Err(RunError::Timeout {
                stage: messages.run.stage_upload.clone(),
                seconds: timeout.as_secs(),
            }
            .into());
        }
        Err(err) => return Err(err.into()),
    };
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
    let dir = create_run_dir(&host_root, &workflow.name, SystemTime::now())
        .map_err(|err| RunError::io(host_root.clone(), err))?;
    let dir = std::fs::canonicalize(&dir).map_err(|err| RunError::io(dir.clone(), err))?;
    if let Err(err) = write_workflow(&dir, &prompt) {
        return Err(RunFailure::with_output(
            err,
            RunOutput {
                dir: dir.clone(),
                files: Vec::new(),
            },
        ));
    }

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
            return Err(RunFailure::with_output(
                err,
                RunOutput {
                    dir: dir.clone(),
                    files: Vec::new(),
                },
            ));
        }
    };
    tracing::info!(
        workflow = %workflow.name,
        prompt_id = %submitted.prompt_id,
        client_id = %client_id,
        dir = %dir.display(),
        "submitted prompt"
    );

    let entry = match poll(
        client,
        &submitted.prompt_id,
        deadline,
        timeout,
        poll_interval,
    )
    .await
    {
        Ok(entry) => entry,
        Err(err) => {
            return Err(RunFailure::with_output(
                err.into(),
                RunOutput {
                    dir: dir.clone(),
                    files: Vec::new(),
                },
            ));
        }
    };

    let remote = comfy::collect_files(&entry.outputs);
    tracing::info!(
        prompt_id = %submitted.prompt_id,
        files = remote.len(),
        "execution finished"
    );

    let files =
        match download::download_files(client, &remote, &dir, deadline, timeout, messages).await {
            Ok(files) => files,
            Err(failure) => {
                return Err(RunFailure::with_output(
                    failure.error,
                    RunOutput {
                        dir: dir.clone(),
                        files: failure.files,
                    },
                ));
            }
        };
    let written = files.iter().filter(|file| file.error.is_none()).count();
    tracing::info!(
        dir = %dir.display(),
        written,
        total = files.len(),
        "run directory ready"
    );

    Ok(RunOutput { dir, files })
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
        let history = match client.history(prompt_id, deadline).await {
            Ok(history) => history,
            Err(err) => {
                if Instant::now() >= deadline {
                    return Err(ComfyError::Timeout {
                        prompt_id: prompt_id.to_string(),
                        seconds: timeout.as_secs(),
                    });
                }
                return Err(err);
            }
        };
        if let Some(entry) = history {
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

#[cfg(test)]
mod tests {
    use std::future::pending;
    use std::time::{Duration, Instant};

    use crate::config::builtin;
    use crate::core::error::RunError;

    use super::phase;

    #[tokio::test]
    async fn a_phase_past_the_deadline_names_the_stage() {
        let messages = builtin();
        let err = phase::<(), RunError>(
            Instant::now(),
            Duration::from_secs(300),
            &messages.run.stage_upload,
            pending(),
        )
        .await
        .unwrap_err();

        assert_eq!(
            err.to_string(),
            "timed out after 300s while uploading files"
        );
    }
}
