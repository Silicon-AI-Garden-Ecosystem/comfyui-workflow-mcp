//! Running is one submission and one directory of artifacts:
//! the handler answers with the directory, the files actually present and any errors,
//! while the caller knows what it sent and the artifacts carry the values.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rmcp::model::CallToolResult;
use serde_json::{Map, Value as Json};

use crate::config::{self, Messages, fill};
use crate::core::comfy::Client;
use crate::core::discovery;
use crate::core::execution;
use crate::core::home;
use crate::core::output::{run_failure, run_success};
use crate::core::recipe;

pub(crate) struct RunRequest {
    pub(crate) host_name: Option<String>,
    pub(crate) workflow_name: Option<String>,
    pub(crate) recipe_file: Option<String>,
    pub(crate) params: Option<Map<String, Json>>,
    pub(crate) output_path: Option<String>,
    pub(crate) timeout_seconds: Option<u64>,
}

pub(crate) async fn execute(request: RunRequest) -> CallToolResult {
    let RunRequest {
        host_name,
        workflow_name,
        recipe_file,
        params: explicit_params,
        output_path,
        timeout_seconds: explicit_timeout,
    } = request;

    let loaded = match config::load() {
        Ok(loaded) => loaded,
        Err(err) => return run_failure(vec![err], None, "\n"),
    };

    let messages = &loaded.setting.messages;
    let recipe = match recipe_file.as_deref() {
        Some(raw) => match recipe::load(raw) {
            Ok(recipe) => recipe,
            Err(err) => {
                return run_failure(
                    vec![err.render(messages)],
                    None,
                    &messages.run.multiple_separator,
                );
            }
        },
        None => recipe::Recipe::default(),
    };
    let recipe::Recipe {
        host_name: recipe_host,
        workflow_name: recipe_workflow,
        params: recipe_params,
        output_path: recipe_output,
        timeout_seconds: recipe_timeout,
    } = recipe;

    let (host_name, workflow_name) =
        match (host_name.or(recipe_host), workflow_name.or(recipe_workflow)) {
            (Some(host_name), Some(workflow_name)) => (host_name, workflow_name),
            (host_name, workflow_name) => {
                let mut errors = Vec::new();
                if host_name.is_none() {
                    errors.push(missing_arg("host_name", messages));
                }
                if workflow_name.is_none() {
                    errors.push(missing_arg("workflow_name", messages));
                }
                return run_failure(errors, None, &messages.run.multiple_separator);
            }
        };

    let Some(host) = loaded.workflows.host(&host_name) else {
        return preflight_failure(
            vec![discovery::unknown_host(
                &loaded.workflows,
                &host_name,
                messages,
            )],
            messages,
        );
    };
    let Some(workflow) = loaded.workflows.get(&host_name, &workflow_name) else {
        return preflight_failure(
            vec![discovery::unknown_workflow(
                &loaded.workflows,
                &host_name,
                &workflow_name,
                messages,
            )],
            messages,
        );
    };

    // The TLS backend follows the URL scheme,
    // so the client is rebuilt with the configuration:
    // a run takes tens of seconds, which makes this negligible.
    let client = match Client::new(&host.base_url) {
        Ok(client) => client,
        Err(err) => return preflight_failure(vec![err.render(messages)], messages),
    };

    let root = match output_root(
        output_path.as_deref().or(recipe_output.as_deref()),
        &loaded.setting.paths.output_dir,
        &home::dir(),
        messages,
    ) {
        Ok(root) => root,
        Err(err) => return preflight_failure(vec![err], messages),
    };

    let timeout_seconds = match explicit_timeout.or(recipe_timeout) {
        None => loaded.setting.timings.timeout_seconds,
        Some(0) => {
            return preflight_failure(
                vec![fill(
                    &messages.tools.timeout_must_be_positive,
                    &[("value", "0")],
                )],
                messages,
            );
        }
        Some(seconds) => seconds,
    };
    let timeout = Duration::from_secs(timeout_seconds);
    let poll_interval = Duration::from_millis(loaded.setting.timings.poll_interval_ms);
    let params = recipe::merge_params(&recipe_params, explicit_params.as_ref());

    tracing::info!(
        host = %workflow.host,
        workflow = %workflow.name,
        "run"
    );
    match execution::execute(
        &client,
        workflow,
        &params,
        &root,
        timeout,
        poll_interval,
        messages,
    )
    .await
    {
        Ok(output) => run_success(&output),
        Err(failure) => run_failure(
            failure.render_errors(messages),
            failure.output(),
            &messages.run.multiple_separator,
        ),
    }
}

fn preflight_failure(errors: Vec<String>, messages: &Messages) -> CallToolResult {
    run_failure(errors, None, &messages.run.multiple_separator)
}

fn missing_arg(key: &str, messages: &Messages) -> String {
    fill(&messages.tools.missing_arg, &[("key", key)])
}

// Only an absolute path or `~/` is accepted:
// the server's cwd is chosen by whoever spawned it,
// so a relative path would land somewhere different for every agent.
fn output_root(
    raw: Option<&str>,
    default_root: &Path,
    home: &Path,
    messages: &Messages,
) -> Result<PathBuf, String> {
    let Some(raw) = raw else {
        return Ok(default_root.to_path_buf());
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(messages.tools.output_path_empty.clone());
    }

    let path = home::expand_tilde(raw, home);

    if !path.is_absolute() {
        return Err(fill(
            &messages.tools.output_path_not_absolute,
            &[("raw", raw)],
        ));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::output_root;
    use crate::config::builtin;
    use std::path::{Path, PathBuf};

    #[test]
    fn absolute_output_path_is_kept() {
        assert_eq!(
            output_root(
                Some("/data/out"),
                Path::new("/cfg/out"),
                Path::new("/home/u"),
                builtin()
            )
            .unwrap(),
            PathBuf::from("/data/out")
        );
    }

    #[test]
    fn tilde_expands_to_home() {
        assert_eq!(
            output_root(
                Some("~/images"),
                Path::new("/cfg/out"),
                Path::new("/home/u"),
                builtin()
            )
            .unwrap(),
            PathBuf::from("/home/u/images")
        );
        assert_eq!(
            output_root(
                Some("~"),
                Path::new("/cfg/out"),
                Path::new("/home/u"),
                builtin()
            )
            .unwrap(),
            PathBuf::from("/home/u")
        );
        assert!(
            output_root(
                Some("~x"),
                Path::new("/cfg/out"),
                Path::new("/home/u"),
                builtin()
            )
            .is_err()
        );
    }

    #[test]
    fn relative_and_empty_are_rejected() {
        for raw in ["out", "", "   "] {
            assert!(
                output_root(
                    Some(raw),
                    Path::new("/cfg/out"),
                    Path::new("/home/u"),
                    builtin()
                )
                .is_err()
            );
        }
    }

    #[test]
    fn omitting_the_override_falls_back_to_the_configured_root() {
        assert_eq!(
            output_root(None, Path::new("/cfg/out"), Path::new("/home/u"), builtin()).unwrap(),
            PathBuf::from("/cfg/out")
        );
        assert_eq!(
            output_root(
                Some("/other"),
                Path::new("/cfg/out"),
                Path::new("/home/u"),
                builtin()
            )
            .unwrap(),
            PathBuf::from("/other")
        );
    }
}
