//! The tool surface is four thin MCP wrappers:
//! three discovery tools with one job each, and `run` with one entry point.
//! Their behavior lives in `core`; this layer only owns tool names, argument schemas and routing.
//! The server holds no state either,
//! so every call re-reads the configuration and rescans the workflows directory.

mod get_workflow_params;
mod list_hosts;
mod list_workflows;
mod run;

use std::process::ExitCode;

use rmcp::handler::server::common::schema_for_input;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{ListToolsResult, PaginatedRequestParams};
use rmcp::schemars::JsonSchema;
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool_handler, transport::stdio};
use serde_json::Value as Json;

use crate::config;

pub(crate) async fn serve() -> ExitCode {
    let server = Server;

    // `stdio()` and not `stdio_pipes()`:
    // it works on Windows too and needs no pipe of our own.
    // stdout carries protocol only, so every log line goes to stderr.
    match server.serve(stdio()).await {
        Ok(service) => match service.waiting().await {
            Ok(_) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("MCP session error: {err}");
                ExitCode::FAILURE
            }
        },
        Err(err) => {
            eprintln!("failed to start the MCP server: {err}");
            ExitCode::FAILURE
        }
    }
}

struct Server;

fn router() -> ToolRouter<Server> {
    let mut router = Server::list_hosts_router();
    router.merge(Server::list_workflows_router());
    router.merge(Server::get_workflow_params_router());
    router.merge(Server::run_router());
    router
}

#[tool_handler(name = "comfyui-workflow-mcp", router = router())]
impl ServerHandler for Server {
    // Hand-written because the wording is configuration:
    // the tool descriptions and the parameter help are injected from `[descriptions]`,
    // so they can be tuned without recompiling.
    // A broken configuration falls back to the built-in text,
    // read from the same `sim/config.toml`.
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let loaded = config::load().ok();
        let descriptions = match &loaded {
            Some(loaded) => &loaded.setting.descriptions,
            None => config::builtin_descriptions(),
        };

        // Sorted by name, like the macro-generated list:
        // repeated calls must hand the client the same order.
        let mut tools = vec![
            list_hosts::tool(descriptions),
            list_workflows::tool(descriptions),
            get_workflow_params::tool(descriptions),
            run::tool(descriptions),
        ];
        tools.sort_by(|a, b| a.name.cmp(&b.name));

        Ok(ListToolsResult {
            tools,
            ..Default::default()
        })
    }
}

fn args_schema<T: JsonSchema + std::any::Any>(
    properties: &[(&str, &str)],
) -> serde_json::Map<String, Json> {
    let Ok(schema) = schema_for_input::<Parameters<T>>() else {
        return serde_json::Map::new();
    };
    let mut schema = (*schema).clone();
    for (name, description) in properties {
        if let Some(field) = schema
            .get_mut("properties")
            .and_then(Json::as_object_mut)
            .and_then(|properties| properties.get_mut(*name))
            .and_then(Json::as_object_mut)
        {
            field.insert("description".to_string(), Json::from(*description));
        }
    }
    schema
}
