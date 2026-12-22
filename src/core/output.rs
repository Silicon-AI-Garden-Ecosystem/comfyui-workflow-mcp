//! MCP results carry both text and structured content:
//! legacy clients read only the text block,
//! while newer clients can read `structuredContent`.
//! Keeping both paths here makes the fallback explicit and keeps it in sync.

use rmcp::model::{CallToolResult, ContentBlock, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value as Json;

use crate::core::result::{OutputFile, RunOutput};

pub(crate) fn text(body: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(body.into())])
}

pub(crate) fn fail(body: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(body.into())])
}

pub(crate) fn run_success(output: &RunOutput) -> CallToolResult {
    with_structured(text(output.dir.display().to_string()), output)
}

pub(crate) fn run_failure(
    message: impl Into<String>,
    output: Option<&RunOutput>,
) -> CallToolResult {
    let result = fail(message);
    match output {
        Some(output) => with_structured(result, output),
        None => result,
    }
}

pub(crate) fn with_run_output_schema(tool: Tool) -> Tool {
    tool.with_output_schema::<RunOutputSchema>()
}

// Schema-only mirrors: the derive reads the field names, runtime code never constructs them.
#[allow(dead_code)]
#[derive(JsonSchema)]
struct RunOutputSchema {
    output_dir: String,
    files: Vec<RunFileSchema>,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
struct RunFileSchema {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct StructuredRun<'a> {
    output_dir: String,
    files: &'a [OutputFile],
}

fn with_structured(mut result: CallToolResult, output: &RunOutput) -> CallToolResult {
    result.structured_content = Some(structured(output));
    result
}

fn structured(output: &RunOutput) -> Json {
    serde_json::to_value(StructuredRun {
        output_dir: output.dir.display().to_string(),
        files: &output.files,
    })
    .expect("run output is serializable")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn output() -> RunOutput {
        RunOutput {
            dir: PathBuf::from("/tmp/out"),
            files: vec![
                OutputFile {
                    name: "0.png".to_string(),
                    error: None,
                },
                OutputFile {
                    name: "1.png".to_string(),
                    error: Some("download failed".to_string()),
                },
            ],
        }
    }

    #[test]
    fn run_success_keeps_text_and_adds_structured_content() {
        let result = run_success(&output());
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "/tmp/out");
        assert_eq!(value["isError"], false);
        assert_eq!(
            value["structuredContent"],
            serde_json::json!({
                "output_dir": "/tmp/out",
                "files": [
                    { "name": "0.png" },
                    { "name": "1.png", "error": "download failed" }
                ]
            })
        );
    }

    #[test]
    fn run_failure_without_output_has_only_text() {
        let result = run_failure("boom", None);
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "boom");
        assert_eq!(value["isError"], true);
        assert!(value.get("structuredContent").is_none());
    }

    #[test]
    fn run_failure_with_output_keeps_text_and_structured_content() {
        let result = run_failure("boom", Some(&output()));
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "boom");
        assert_eq!(value["isError"], true);
        assert_eq!(
            value["structuredContent"]["files"],
            serde_json::json!([
                { "name": "0.png" },
                { "name": "1.png", "error": "download failed" }
            ])
        );
    }
}
