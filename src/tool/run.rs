use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;
use serde_json::{Map, Value as Json};

use crate::config::Descriptions;
use crate::core::output::with_run_output_schema;
use crate::core::run_workflow::{self, RunRequest};

use super::{Server, args_schema};

#[derive(Debug, Deserialize, JsonSchema)]
struct RunArgs {
    #[serde(default)]
    host_name: Option<String>,
    #[serde(default)]
    workflow_name: Option<String>,
    #[serde(default)]
    recipe_file: Option<String>,
    #[serde(default)]
    params: Option<Map<String, Json>>,
    #[serde(default)]
    output_path: Option<String>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
}

impl From<RunArgs> for RunRequest {
    fn from(args: RunArgs) -> Self {
        Self {
            host_name: args.host_name,
            workflow_name: args.workflow_name,
            recipe_file: args.recipe_file,
            params: args.params,
            output_path: args.output_path,
            timeout_seconds: args.timeout_seconds,
        }
    }
}

#[tool_router(router = run_router, vis = "pub(super)")]
impl Server {
    #[tool]
    async fn run(
        &self,
        Parameters(args): Parameters<RunArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(run_workflow::execute(args.into()).await)
    }
}

pub(super) fn tool(descriptions: &Descriptions) -> Tool {
    with_run_output_schema(Tool::new(
        "run",
        descriptions.run_tool.clone(),
        args_schema::<RunArgs>(&[
            ("host_name", &descriptions.host_name_arg),
            ("workflow_name", &descriptions.workflow_name_arg),
            ("params", &descriptions.params_arg),
            ("recipe_file", &descriptions.recipe_file_arg),
            ("output_path", &descriptions.output_path_arg),
            ("timeout_seconds", &descriptions.timeout_seconds_arg),
        ]),
    ))
}
