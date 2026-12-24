use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;

use crate::config::Descriptions;
use crate::core::get_workflow_params as core_get_workflow_params;

use super::{Server, args_schema};

#[derive(Debug, Deserialize, JsonSchema)]
struct GetWorkflowParamsArgs {
    host_name: String,
    workflow_name: String,
}

#[tool_router(router = get_workflow_params_router, vis = "pub(super)")]
impl Server {
    #[tool]
    async fn get_workflow_params(
        &self,
        Parameters(args): Parameters<GetWorkflowParamsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(core_get_workflow_params(
            &args.host_name,
            &args.workflow_name,
        ))
    }
}

pub(super) fn tool(descriptions: &Descriptions) -> Tool {
    Tool::new(
        "get_workflow_params",
        descriptions.get_workflow_params_tool.clone(),
        args_schema::<GetWorkflowParamsArgs>(&[
            ("host_name", &descriptions.host_name_arg),
            ("workflow_name", &descriptions.workflow_name_arg),
        ]),
    )
}
