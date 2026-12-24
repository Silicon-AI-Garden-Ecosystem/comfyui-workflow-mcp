//! Discovery answers stay small and point to the next step with a hint:
//! a model needs one narrow fact at a time, not a manual up front.

use rmcp::model::CallToolResult;
use serde_json::{Map, Value as Json, json};

use crate::config::{self, Descriptions, Messages, Param, ParamType, Workflow, Workflows, fill};
use crate::core::output::{fail, text};

pub(crate) fn list_hosts() -> CallToolResult {
    let loaded = match config::load() {
        Ok(loaded) => loaded,
        Err(err) => return fail(err),
    };
    text(hosts(&loaded.workflows, &loaded.setting.descriptions))
}

pub(crate) fn list_workflows(host_name: &str) -> CallToolResult {
    let loaded = match config::load() {
        Ok(loaded) => loaded,
        Err(err) => return fail(err),
    };
    let workflows = &loaded.workflows;
    if workflows.host(host_name).is_none() {
        return fail(unknown_host(workflows, host_name, &loaded.setting.messages));
    }
    text(host_workflows(
        workflows,
        host_name,
        &loaded.setting.descriptions,
    ))
}

pub(crate) fn get_workflow_params(host_name: &str, workflow_name: &str) -> CallToolResult {
    let loaded = match config::load() {
        Ok(loaded) => loaded,
        Err(err) => return fail(err),
    };
    let workflows = &loaded.workflows;
    let messages = &loaded.setting.messages;
    if workflows.host(host_name).is_none() {
        return fail(unknown_host(workflows, host_name, messages));
    }
    let Some(workflow) = workflows.get(host_name, workflow_name) else {
        return fail(unknown_workflow(
            workflows,
            host_name,
            workflow_name,
            messages,
        ));
    };
    text(workflow_params(workflow))
}

// An unknown name lists every available name:
// the number of hosts and workflows is single digit,
// so listing them beats fuzzy matching, which would quietly run a different workflow.
pub(super) fn unknown_host(workflows: &Workflows, name: &str, messages: &Messages) -> String {
    let names: Vec<&str> = workflows
        .hosts()
        .iter()
        .map(|host| host.name.as_str())
        .collect();
    if names.is_empty() {
        return fill(
            &messages.tools.unknown_host_without_hosts,
            &[("name", name)],
        );
    }
    fill(
        &messages.tools.unknown_host,
        &[
            ("name", name),
            ("names", &names.join(&messages.list_separator)),
        ],
    )
}

pub(super) fn unknown_workflow(
    workflows: &Workflows,
    host: &str,
    name: &str,
    messages: &Messages,
) -> String {
    let names = workflows.names_of(host);
    if names.is_empty() {
        return fill(
            &messages.tools.unknown_workflow_without_workflows,
            &[("name", name), ("host", host)],
        );
    }
    fill(
        &messages.tools.unknown_workflow,
        &[
            ("name", name),
            ("host", host),
            ("names", &names.join(&messages.list_separator)),
        ],
    )
}

// Only the name and the human description:
// a host may carry a token or an internal address,
// and the model has no use for either.
fn hosts(workflows: &Workflows, descriptions: &Descriptions) -> String {
    let items: Vec<Json> = workflows
        .hosts()
        .iter()
        .map(|host| {
            json!({
                "name": host.name,
                "description": host.description,
            })
        })
        .collect();

    json!({
        "hosts": items,
        "hint": descriptions.hint_hosts,
    })
    .to_string()
}

fn host_workflows(workflows: &Workflows, host: &str, descriptions: &Descriptions) -> String {
    let items: Vec<Json> = workflows
        .of_host(host)
        .into_iter()
        .map(|workflow| {
            json!({
                "name": workflow.name,
                "description": workflow.description,
            })
        })
        .collect();

    json!({
        "host": host,
        "workflows": items,
        "hint": descriptions.hint_workflows,
    })
    .to_string()
}

// The top level is the parameter map itself:
// callers already know the host and workflow, and wrapper fields would only add noise.
fn workflow_params(workflow: &Workflow) -> String {
    let params: Map<String, Json> = workflow
        .manifest
        .params
        .iter()
        .map(|(name, param)| (name.clone(), param_json(param)))
        .collect();

    Json::Object(params).to_string()
}

fn param_json(param: &Param) -> Json {
    let mut object = Map::new();
    object.insert("type".to_string(), Json::from(param.ty.as_str()));

    // The wording never mentions random:
    // a model cannot ask for randomness, it can only omit a parameter.
    // The three "what if omitted" variants are mutually exclusive.
    if param.required() {
        object.insert("required".to_string(), Json::Bool(true));
    } else if param.hooks.is_empty()
        && let Some(default) = &param.default
    {
        object.insert("default".to_string(), default.clone());
    } else {
        // The default is the marker that the hook fires on,
        // not a value the model should copy:
        // dropping the input is the template's business, not an argument.
        object.insert("optional".to_string(), Json::Bool(true));
    }

    if let Some((min, max)) = param.range {
        // Integer bounds are rendered as integers, float bounds keep their fraction:
        // the numbers the model copies must be the numbers the workflow declared.
        let bounds = match param.ty {
            ParamType::Float => json!([min, max]),
            _ => json!([min as i64, max as i64]),
        };
        object.insert("range".to_string(), bounds);
    }
    if let Some(values) = &param.values {
        object.insert(
            "enum".to_string(),
            Json::Array(values.iter().map(|v| Json::from(v.as_str())).collect()),
        );
    }
    if let Some(description) = &param.description {
        object.insert("description".to_string(), Json::from(description.as_str()));
    }

    Json::Object(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Param;

    fn param(ty: ParamType) -> Param {
        Param {
            target: vec!["1".to_string(), "inputs".to_string(), "x".to_string()],
            ty,
            default: None,
            random: false,
            range: None,
            values: None,
            description: None,
            hooks: Vec::new(),
        }
    }

    #[test]
    fn a_random_parameter_is_optional_and_keeps_its_range() {
        let mut p = param(ParamType::Integer);
        p.random = true;
        p.range = Some((0.0, 9007199254740991.0));
        let json = param_json(&p);
        assert_eq!(json["range"], json!([0i64, 9_007_199_254_740_991i64]));
        assert_eq!(json["optional"], json!(true));
        // The word "random" is not for the model:
        // it cannot ask for randomness, it can only omit a parameter.
        assert!(json.get("random").is_none());
    }

    #[test]
    fn float_range_keeps_fraction() {
        let mut p = param(ParamType::Float);
        p.default = Some(json!(8.0));
        p.range = Some((1.0, 30.0));
        let json = param_json(&p);
        // The text we send must match the TOML, whatever the client renders.
        assert_eq!(json["default"], json!(8.0));
        assert_eq!(json["range"], json!([1.0, 30.0]));
    }

    #[test]
    fn no_default_means_required() {
        let json = param_json(&param(ParamType::String));
        assert_eq!(json["required"], json!(true));
        assert!(json.get("optional").is_none());
        assert!(json.get("default").is_none());
    }
}
