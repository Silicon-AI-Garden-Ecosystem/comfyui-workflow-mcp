use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, Tool};
use rmcp::schemars;
use rmcp::schemars::JsonSchema;
use rmcp::{ErrorData, tool, tool_router};
use serde::Deserialize;

use crate::config::Descriptions;
use crate::core::list_hosts as core_list_hosts;

use super::{Server, args_schema};

#[derive(Debug, Deserialize, JsonSchema)]
struct ListHostsArgs {}

#[tool_router(router = list_hosts_router, vis = "pub(super)")]
impl Server {
    #[tool]
    async fn list_hosts(
        &self,
        Parameters(_args): Parameters<ListHostsArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(core_list_hosts())
    }
}

pub(super) fn tool(descriptions: &Descriptions) -> Tool {
    Tool::new(
        "list_hosts",
        descriptions.list_hosts_tool.clone(),
        args_schema::<ListHostsArgs>(&[]),
    )
}
