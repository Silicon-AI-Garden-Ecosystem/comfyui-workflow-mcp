//! MCP results carry both readable text and structured content:
//! the text block keeps output/errors usable by content-only clients,
//! while structured content exposes the sparse `output_dir`, `files`, and `errors` fields.
//! Absent fields mean no directory, no files, or no errors.

use rmcp::model::{CallToolResult, ContentBlock, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value as Json;

use crate::core::result::RunOutput;

pub(crate) fn text(body: impl Into<String>) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(body.into())])
}

pub(crate) fn fail(body: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(body.into())])
}

pub(crate) fn run_success(output: &RunOutput) -> CallToolResult {
    with_structured(text(output.dir.display().to_string()), Some(output), &[])
}

pub(crate) fn run_failure(
    errors: Vec<String>,
    output: Option<&RunOutput>,
    separator: &str,
) -> CallToolResult {
    let message = errors.join(separator);
    with_structured(fail(message), output, &errors)
}

pub(crate) fn with_run_output_schema(tool: Tool) -> Tool {
    tool.with_output_schema::<RunOutputSchema>()
}

// Schema-only mirror: the derive reads the field names, runtime code never constructs them.
// Every field is optional because failures may happen before a directory or files exist.
#[allow(dead_code)]
#[derive(JsonSchema)]
struct RunOutputSchema {
    /// Absolute path of the run directory when it exists.
    #[schemars(with = "String")]
    #[serde(skip_serializing_if = "Option::is_none")]
    output_dir: Option<String>,
    /// File names actually present in `output_dir`, including metadata files when written.
    #[schemars(with = "Vec<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<Vec<String>>,
    /// Agent-readable errors rendered from configured templates; absent on success.
    #[schemars(with = "Vec<String>")]
    #[serde(skip_serializing_if = "Option::is_none")]
    errors: Option<Vec<String>>,
}

#[derive(Serialize)]
struct StructuredRun<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    output_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<&'a [String]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errors: Option<&'a [String]>,
}

fn with_structured(
    mut result: CallToolResult,
    output: Option<&RunOutput>,
    errors: &[String],
) -> CallToolResult {
    result.structured_content = Some(structured(output, errors));
    result
}

fn structured(output: Option<&RunOutput>, errors: &[String]) -> Json {
    let files = output
        .map(|output| output.files.as_slice())
        .filter(|files| !files.is_empty());
    serde_json::to_value(StructuredRun {
        output_dir: output.map(|output| output.dir.display().to_string()),
        files,
        errors: (!errors.is_empty()).then_some(errors),
    })
    .expect("run output is serializable")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn output(files: &[&str]) -> RunOutput {
        RunOutput {
            dir: PathBuf::from("/tmp/out"),
            files: files.iter().map(|name| (*name).to_string()).collect(),
        }
    }

    #[test]
    fn run_success_keeps_text_and_adds_sparse_structured_content() {
        let result = run_success(&output(&["recipe.json", "workflow.json", "0.png"]));
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "/tmp/out");
        assert_eq!(value["isError"], false);
        assert_eq!(
            value["structuredContent"],
            serde_json::json!({
                "output_dir": "/tmp/out",
                "files": ["recipe.json", "workflow.json", "0.png"]
            })
        );
        assert!(value["structuredContent"].get("errors").is_none());
    }

    #[test]
    fn run_failure_without_output_has_only_errors() {
        let result = run_failure(vec!["boom".to_string()], None, "\n");
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "boom");
        assert_eq!(value["isError"], true);
        assert_eq!(
            value["structuredContent"],
            serde_json::json!({ "errors": ["boom"] })
        );
        assert!(value["structuredContent"].get("output_dir").is_none());
        assert!(value["structuredContent"].get("files").is_none());
    }

    #[test]
    fn run_failure_with_output_omits_empty_files() {
        let empty = output(&[]);
        let result = run_failure(
            vec!["first".to_string(), "second".to_string()],
            Some(&empty),
            " | ",
        );
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "first | second");
        assert_eq!(value["isError"], true);
        assert_eq!(
            value["structuredContent"],
            serde_json::json!({
                "output_dir": "/tmp/out",
                "errors": ["first", "second"]
            })
        );
    }

    #[test]
    fn run_failure_with_output_keeps_present_files_and_errors() {
        let result = run_failure(
            vec!["download failed".to_string()],
            Some(&output(&["recipe.json", "workflow.json", "0.png"])),
            "\n",
        );
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(value["content"][0]["text"], "download failed");
        assert_eq!(value["isError"], true);
        assert_eq!(
            value["structuredContent"],
            serde_json::json!({
                "output_dir": "/tmp/out",
                "files": ["recipe.json", "workflow.json", "0.png"],
                "errors": ["download failed"]
            })
        );
    }

    #[test]
    fn run_success_with_empty_directory_omits_files_and_errors() {
        let result = run_success(&output(&[]));
        let value = serde_json::to_value(result).unwrap();

        assert_eq!(
            value["structuredContent"],
            serde_json::json!({ "output_dir": "/tmp/out" })
        );
    }
}
