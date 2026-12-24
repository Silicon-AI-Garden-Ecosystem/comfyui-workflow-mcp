use serde_json::Value as Json;

mod common;

use common::*;

#[test]
fn tools_list_exposes_three_discovery_tools_and_run() {
    let session = session(&[INIT, LIST]);
    let response = session.responses.iter().find(|r| r["id"] == 2).unwrap();
    let names: Vec<&str> = response["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();

    assert_eq!(
        names,
        ["get_workflow_params", "list_hosts", "list_workflows", "run"]
    );
}

#[test]
fn discovery_tool_schemas_require_their_arguments() {
    let session = session(&[INIT, LIST]);

    let hosts = tool(&session, "list_hosts");
    assert!(required_fields(hosts).is_empty(), "{hosts}");

    let workflows = tool(&session, "list_workflows");
    assert_eq!(required_fields(workflows), vec!["host_name".to_string()]);
    assert!(
        workflows["inputSchema"]["properties"]["host_name"]["description"]
            .as_str()
            .unwrap()
            .contains("case-sensitive"),
        "{workflows}"
    );

    let params = tool(&session, "get_workflow_params");
    let required = required_fields(params);
    assert_eq!(required.len(), 2, "{params}");
    assert!(
        required.contains(&"host_name".to_string())
            && required.contains(&"workflow_name".to_string()),
        "{params}"
    );
}

#[test]
fn list_hosts_lists_names_and_descriptions() {
    let list = call(3, "list_hosts", serde_json::json!({}));
    let session = session(&[INIT, &list]);

    let body = body_of(&session, 3);
    let hosts = body["hosts"].as_array().unwrap();
    assert_eq!(hosts.len(), 1, "{body}");
    assert_eq!(hosts[0]["name"], "local");
    assert_eq!(hosts[0]["description"], "test host");
    // The address is not part of the answer: a host may point at something private.
    assert!(hosts[0].get("base_url").is_none(), "{body}");
    assert!(
        body["hint"].as_str().unwrap().contains("list_workflows"),
        "{body}"
    );
}

#[test]
fn list_workflows_lists_names_and_descriptions() {
    let list = call(
        3,
        "list_workflows",
        serde_json::json!({ "host_name": "local" }),
    );
    let session = session(&[INIT, &list]);

    let body = body_of(&session, 3);
    assert_eq!(body["host"], "local");
    let items = body["workflows"].as_array().unwrap();
    assert!(!items.is_empty(), "{body}");
    assert!(
        body["hint"]
            .as_str()
            .unwrap()
            .contains("get_workflow_params"),
        "{body}"
    );

    let names: Vec<&str> = items
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"image_sdxl_simple"), "{body}");
    let item = items
        .iter()
        .find(|item| item["name"] == "image_sdxl_simple")
        .unwrap();
    assert!(
        item["description"]
            .as_str()
            .is_some_and(|text| !text.is_empty()),
        "{body}"
    );
}

#[test]
fn get_workflow_params_returns_the_parameter_map_at_top_level() {
    let params = call(
        3,
        "get_workflow_params",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
        }),
    );
    let session = session(&[INIT, &params]);

    let body = body_of(&session, 3);
    for wrapper in ["params", "host", "name", "description"] {
        assert!(body.get(wrapper).is_none(), "{body}");
    }
    assert_eq!(body["prompt"]["required"], true);
    // A parameter with a default carries it; the value itself belongs to the workflow,
    // not to the test.
    assert!(body["width"].get("default").is_some(), "{body}");
    // `random` looks like `optional` to the model; the server draws the value for this run.
    assert!(body["seed"].get("random").is_none());
    assert_eq!(body["seed"]["optional"], true);
}

#[test]
fn file_parameters_are_shown_as_file_type() {
    let params = call(
        3,
        "get_workflow_params",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_qwen_image_2_1_image_edit",
        }),
    );
    let session = session(&[INIT, &params]);

    let body = body_of(&session, 3);
    let params = body.as_object().unwrap();
    let files: Vec<_> = params
        .iter()
        .filter(|(_, param)| param["type"] == "file")
        .collect();

    assert!(!files.is_empty(), "{body}");
    for (name, param) in &files {
        assert_eq!(param["type"], "file", "{name}: {body}");
    }
    // A hook makes a parameter optional without giving it a default value:
    // the workflow drops the input instead of filling it in.
    assert_eq!(body["image_1"]["required"], true, "{body}");
    assert_eq!(body["image_2"]["optional"], true, "{body}");
    assert!(body["image_2"].get("default").is_none(), "{body}");
}

#[test]
fn unknown_names_list_every_alternative() {
    let workflows = call(
        3,
        "list_workflows",
        serde_json::json!({ "host_name": "local" }),
    );
    let bad_host = call(
        4,
        "list_workflows",
        serde_json::json!({ "host_name": "nope" }),
    );
    let bad_params_host = call(
        5,
        "get_workflow_params",
        serde_json::json!({ "host_name": "nope", "workflow_name": "x" }),
    );
    let bad_workflow = call(
        6,
        "get_workflow_params",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simpl",
        }),
    );
    let session = session(&[INIT, &workflows, &bad_host, &bad_params_host, &bad_workflow]);

    let listed = body_of(&session, 3);
    let available: Vec<&str> = listed["workflows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert!(!available.is_empty());

    for id in [4, 5] {
        let response = session.responses.iter().find(|r| r["id"] == id).unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert!(
            text_of(response).contains("unknown host \"nope\""),
            "{}",
            text_of(response)
        );
    }

    let response = session.responses.iter().find(|r| r["id"] == 6).unwrap();
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(
        text.contains("unknown workflow \"image_sdxl_simpl\""),
        "{text}"
    );
    for name in available {
        assert!(text.contains(name), "{text} must list {name}");
    }
}

#[test]
fn tool_text_comes_from_the_config() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config_extra(dir.path(), "list_hosts_tool = \"CUSTOM HOSTS\"\n");

    let hosts = call(3, "list_hosts", serde_json::json!({}));
    let params = call(
        4,
        "get_workflow_params",
        serde_json::json!({ "host_name": "local", "workflow_name": "image_sdxl_simple" }),
    );
    let session = session_in(dir.path(), &[INIT, LIST, &hosts, &params]);

    assert_eq!(tool(&session, "list_hosts")["description"], "CUSTOM HOSTS");
    assert!(
        tool(&session, "get_workflow_params")["description"]
            .as_str()
            .unwrap()
            .contains("parameter")
    );

    // Keys that were not overridden keep the built-in text.
    let run: &Json = tool(&session, "run");
    assert!(
        run["description"]
            .as_str()
            .unwrap()
            .contains("files actually present")
    );

    let detail: Json = body_of(&session, 4);
    assert_eq!(detail["prompt"]["required"], true);
}
