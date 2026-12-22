//! Running is one submission and one directory of artifacts:
//! the tool answers with the directory and each expected output's status,
//! while the caller knows what it sent and the artifacts carry the values.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::config::{self, Descriptions};
use crate::core::comfy::Client;
use crate::core::execution;
use crate::core::home;
use crate::core::messages::{Messages, fill};
use crate::core::output::{fail, run_failure, run_success, with_run_output_schema};

use super::{Server, args_schema, unknown_host, unknown_workflow};

#[derive(Debug, Deserialize, JsonSchema)]
struct RunArgs {
    #[serde(default)]
    host_name: Option<String>,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    params: Option<Map<String, Json>>,
    #[serde(default)]
    output_path: Option<String>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
}

#[tool_router(router = run_router, vis = "pub(super)")]
impl Server {
    #[tool]
    async fn run(
        &self,
        Parameters(args): Parameters<RunArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let loaded = match config::load() {
            Ok(loaded) => loaded,
            Err(err) => return Ok(fail(err)),
        };

        let messages = &loaded.setting.messages;
        let default_path = loaded.setting.paths.default_args_file.display().to_string();
        let defaults = match &loaded.default_args {
            Ok(defaults) => Some(defaults),
            Err(err) if args.host_name.is_some() && args.workflow_name.is_some() => {
                tracing::warn!(error = err.as_str(), "default args ignored");
                None
            }
            Err(err) => return Ok(fail(err.clone())),
        };

        let (host_name, host_defaulted) = match resolve_arg(
            args.host_name,
            defaults.and_then(|d| d.host_name.clone()),
            "host_name",
            &default_path,
            messages,
        ) {
            Ok(resolved) => resolved,
            Err(message) => return Ok(fail(message)),
        };

        let (workflow_name, workflow_defaulted) = match resolve_arg(
            args.workflow_name,
            defaults.and_then(|d| d.workflow_name.clone()),
            "workflow_name",
            &default_path,
            messages,
        ) {
            Ok(resolved) => resolved,
            Err(message) => return Ok(fail(message)),
        };

        let Some(host) = loaded.workflows.host(&host_name) else {
            let mut message = unknown_host(&loaded.workflows, &host_name, messages);
            message.push_str(&from_defaults_note(host_defaulted, &default_path, messages));
            return Ok(fail(message));
        };
        let Some(workflow) = loaded.workflows.get(&host_name, &workflow_name) else {
            let mut message =
                unknown_workflow(&loaded.workflows, &host_name, &workflow_name, messages);
            message.push_str(&from_defaults_note(
                workflow_defaulted,
                &default_path,
                messages,
            ));
            return Ok(fail(message));
        };

        // The TLS backend follows the URL scheme,
        // so the client is rebuilt with the configuration:
        // a run takes tens of seconds, which makes this negligible.
        let client = match Client::new(&host.base_url) {
            Ok(client) => client,
            Err(err) => return Ok(fail(err.render(messages))),
        };

        let output_path = args
            .output_path
            .as_deref()
            .or_else(|| defaults.and_then(|d| d.output_path.as_deref()));
        let root = match output_root(
            output_path,
            &loaded.setting.paths.output_dir,
            &home::dir(),
            messages,
        ) {
            Ok(root) => root,
            Err(err) => return Ok(fail(err)),
        };

        let requested_timeout = args
            .timeout_seconds
            .or_else(|| defaults.and_then(|d| d.timeout_seconds));
        let timeout_seconds = match requested_timeout {
            None => loaded.setting.timings.timeout_seconds,
            Some(0) => {
                return Ok(fail(fill(
                    &messages.tools.timeout_must_be_positive,
                    &[("value", "0")],
                )));
            }
            Some(seconds) => seconds,
        };
        let timeout = Duration::from_secs(timeout_seconds);
        let poll_interval = Duration::from_millis(loaded.setting.timings.poll_interval_ms);

        tracing::info!(
            host = %workflow.host,
            workflow = %workflow.name,
            host_defaulted,
            workflow_defaulted,
            "run"
        );
        match execution::execute(
            &client,
            workflow,
            args.params.as_ref(),
            &root,
            timeout,
            poll_interval,
            messages,
        )
        .await
        {
            Ok(output) => Ok(run_success(&output)),
            Err(failure) => Ok(run_failure(failure.render(messages), failure.output())),
        }
    }
}

fn resolve_arg(
    value: Option<String>,
    fallback: Option<String>,
    key: &str,
    default_path: &str,
    messages: &Messages,
) -> Result<(String, bool), String> {
    let defaulted = value.is_none();
    value
        .or(fallback)
        .map(|value| (value, defaulted))
        .ok_or_else(|| {
            fill(
                &messages.tools.missing_arg,
                &[("key", key), ("path", default_path)],
            )
        })
}

fn from_defaults_note(defaulted: bool, default_path: &str, messages: &Messages) -> String {
    if defaulted {
        fill(&messages.tools.from_defaults, &[("path", default_path)])
    } else {
        String::new()
    }
}

pub(super) fn tool(descriptions: &Descriptions) -> Tool {
    let host_arg = format!(
        "{} {}",
        descriptions.host_name_arg, descriptions.default_args_note
    );
    let workflow_arg = format!(
        "{} {}",
        descriptions.workflow_name_arg, descriptions.default_args_note
    );
    with_run_output_schema(Tool::new(
        "run",
        descriptions.run_tool.clone(),
        args_schema::<RunArgs>(&[
            ("host_name", host_arg.as_str()),
            ("workflow_name", workflow_arg.as_str()),
            ("output_path", &descriptions.output_path_arg),
            ("timeout_seconds", &descriptions.timeout_seconds_arg),
        ]),
    ))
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
    use crate::core::messages::builtin;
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
