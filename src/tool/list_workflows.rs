use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;

use crate::config::Descriptions;
use crate::core::list_workflows as core_list_workflows;

use super::{Server, args_schema};

#[derive(Debug, Deserialize, JsonSchema)]
struct ListWorkflowsArgs {
    host_name: String,
}

#[tool_router(router = list_workflows_router, vis = "pub(super)")]
impl Server {
    #[tool]
    async fn list_workflows(
        &self,
        Parameters(args): Parameters<ListWorkflowsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(core_list_workflows(&args.host_name))
    }
}

pub(super) fn tool(descriptions: &Descriptions) -> Tool {
    Tool::new(
        "list_workflows",
        descriptions.list_workflows_tool.clone(),
        args_schema::<ListWorkflowsArgs>(&[("host_name", &descriptions.host_name_arg)]),
    )
}
