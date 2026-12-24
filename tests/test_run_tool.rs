mod common;

use common::*;

#[test]
fn run_schema_and_early_rejections() {
    let list_only = session(&[INIT, LIST]);
    let run = tool(&list_only, "run");

    let output_schema = &run["outputSchema"];
    assert_eq!(output_schema["properties"]["output_dir"]["type"], "string");
    assert_eq!(output_schema["properties"]["files"]["type"], "array");
    assert_eq!(
        output_schema["properties"]["files"]["items"]["type"],
        "string"
    );
    assert_eq!(output_schema["properties"]["errors"]["type"], "array");
    assert_eq!(
        output_schema["properties"]["errors"]["items"]["type"],
        "string"
    );
    for field in ["output_dir", "files", "errors"] {
        assert!(
            output_schema["properties"][field]["description"].is_string(),
            "{output_schema}"
        );
    }
    let output_required = output_schema["required"].as_array();
    assert!(
        output_required.is_none_or(|required| required.is_empty()),
        "{output_schema}"
    );

    let output_path = &run["inputSchema"]["properties"]["output_path"];
    assert_eq!(output_path["type"], serde_json::json!(["string", "null"]));
    assert!(
        output_path["description"]
            .as_str()
            .unwrap()
            .contains("root directory")
    );

    let timeout = &run["inputSchema"]["properties"]["timeout_seconds"];
    assert!(timeout.is_object(), "{timeout}");
    assert!(
        timeout["description"]
            .as_str()
            .unwrap()
            .contains("greater than 0")
    );

    // A recipe file can supply both names, so no run argument is required up front.
    let required = required_fields(run);
    for name in [
        "host_name",
        "workflow_name",
        "recipe_file",
        "params",
        "output_path",
        "timeout_seconds",
    ] {
        assert!(!required.contains(&name.to_string()), "{required:?}");
    }
    assert!(
        run["description"]
            .as_str()
            .unwrap()
            .contains("override recipe fields")
    );
    assert!(
        run["description"]
            .as_str()
            .unwrap()
            .contains("files actually present")
    );
    let recipe_file = &run["inputSchema"]["properties"]["recipe_file"];
    assert_eq!(recipe_file["type"], serde_json::json!(["string", "null"]));
    assert!(
        recipe_file["description"]
            .as_str()
            .unwrap()
            .contains("recipe.json")
    );
    let params = &run["inputSchema"]["properties"]["params"];
    let params_description = params["description"].as_str().unwrap();
    assert!(params_description.contains("merge recursively"));
    assert!(params_description.contains("starting with ~/"));

    // Both rejections happen during validation, so no live ComfyUI is needed.
    let relative = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "output_path": "relative/out",
        }),
    );
    let zero = call(
        4,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "timeout_seconds": 0,
            "params": { "prompt": "x" },
        }),
    );
    let session = session(&[INIT, &relative, &zero]);

    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();
    assert_eq!(response["result"]["isError"], true);
    assert!(
        text_of(response).contains("must be absolute"),
        "{}",
        text_of(response)
    );
    assert_eq!(
        response["result"]["structuredContent"],
        serde_json::json!({ "errors": [text_of(response)] })
    );

    // Zero would mean "time out immediately", which is never what the caller wants.
    let response = session.responses.iter().find(|r| r["id"] == 4).unwrap();
    assert_eq!(response["result"]["isError"], true);
    assert!(
        text_of(response).contains("timeout_seconds must be greater than 0"),
        "{}",
        text_of(response)
    );
    assert_eq!(
        response["result"]["structuredContent"],
        serde_json::json!({ "errors": [text_of(response)] })
    );
}

#[test]
fn error_text_comes_from_the_config() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    append_to_config(
        dir.path(),
        "[messages.params]\nmissing = \"MISSING: {list}\"\n\n[messages.tools]\nunknown_host = \"UNKNOWN HOST {name}\"\n",
    );

    let run = call(
        3,
        "run",
        serde_json::json!({ "host_name": "local", "workflow_name": "image_sdxl_simple", "params": {} }),
    );
    let list = call(
        4,
        "list_workflows",
        serde_json::json!({ "host_name": "nope" }),
    );
    let session = session_in(dir.path(), &[INIT, LIST, &run, &list]);

    let run = session.responses.iter().find(|r| r["id"] == 3).unwrap();
    assert_eq!(run["result"]["isError"], true);
    assert!(
        text_of(run).starts_with("MISSING: prompt"),
        "unexpected text: {}",
        text_of(run)
    );
    assert_eq!(
        run["result"]["structuredContent"],
        serde_json::json!({ "errors": [text_of(run)] })
    );

    let list = session.responses.iter().find(|r| r["id"] == 4).unwrap();
    assert_eq!(text_of(list), "UNKNOWN HOST nope");
}

#[test]
fn run_returns_structured_outputs() {
    let history = history_body(&[("good.png", "output")]);
    let (addr, server) = spawn_http_server(3, move |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/prompt") => (200, br#"{"prompt_id":"p1","node_errors":{}}"#.to_vec()),
            ("GET", "/history/p1") => (200, history.clone()),
            ("GET", path) if path.contains("filename=good.png") => (200, b"good".to_vec()),
            _ => (404, Vec::new()),
        }
    });
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_host_url(dir.path(), &format!("http://{addr}"));
    let run = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], false);
    let structured = &response["result"]["structuredContent"];
    let output_dir = structured["output_dir"].as_str().unwrap();
    assert_eq!(text_of(response), output_dir);
    assert_eq!(
        structured["files"],
        serde_json::json!(["recipe.json", "workflow.json", "0.png"])
    );
    assert!(structured.get("errors").is_none(), "{structured}");
    let output_dir = std::path::Path::new(output_dir);
    assert_eq!(std::fs::read(output_dir.join("0.png")).unwrap(), b"good");
    let recipe: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output_dir.join("recipe.json")).unwrap()).unwrap();
    assert_eq!(
        recipe,
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
            "output_path": dir.path().join("out").display().to_string(),
            "timeout_seconds": 5
        })
    );
    assert!(output_dir.join("workflow.json").exists());
}

#[test]
fn run_accepts_base_url_with_trailing_slash() {
    let history = history_body(&[("good.png", "output")]);
    let (addr, server) = spawn_http_server(3, move |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/prompt") => (200, br#"{"prompt_id":"p1","node_errors":{}}"#.to_vec()),
            ("GET", "/history/p1") => (200, history.clone()),
            ("GET", path) if path.contains("filename=good.png") => (200, b"good".to_vec()),
            _ => (404, Vec::new()),
        }
    });
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_host_url(dir.path(), &format!("http://{addr}/"));
    let run = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], false);
    let structured = &response["result"]["structuredContent"];
    assert_eq!(
        structured["files"],
        serde_json::json!(["recipe.json", "workflow.json", "0.png"])
    );
    assert!(structured.get("errors").is_none(), "{structured}");
}

#[test]
fn partial_download_failure_returns_structured_files_and_error_text() {
    let history = history_body(&[("good.png", "output"), ("bad.png", "output")]);
    let (addr, server) = spawn_http_server(4, move |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/prompt") => (200, br#"{"prompt_id":"p1","node_errors":{}}"#.to_vec()),
            ("GET", "/history/p1") => (200, history.clone()),
            ("GET", path) if path.contains("filename=good.png") => (200, b"good".to_vec()),
            ("GET", path) if path.contains("filename=bad.png") => (404, Vec::new()),
            _ => (404, Vec::new()),
        }
    });
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_host_url(dir.path(), &format!("http://{addr}"));
    let run = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], true);
    let structured = &response["result"]["structuredContent"];
    let output_dir = structured["output_dir"].as_str().unwrap();
    assert_eq!(
        structured["files"],
        serde_json::json!(["recipe.json", "workflow.json", "0.png"])
    );
    let errors = structured["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
    let error = errors[0].as_str().unwrap();
    assert!(!error.is_empty());
    assert!(error.contains("1.png"), "{error}");

    let path = std::path::Path::new(output_dir);
    assert!(path.join("0.png").exists());
    assert!(!path.join("1.png").exists());
    assert!(path.join("recipe.json").exists());
    assert!(path.join("workflow.json").exists());

    let text = text_of(response);
    assert!(text.contains(output_dir), "{text}");
    assert!(text.contains("1.png"), "{text}");
    assert!(text.contains("no such output file"), "{text}");
    assert_eq!(structured["errors"], serde_json::json!([text]));
}

#[test]
fn multiple_errors_use_configured_templates_and_separator() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    append_to_config(
        dir.path(),
        "[messages.run]\nmultiple_separator = \" || \"\n\n[messages.params]\ntype_mismatch = \"BAD {param} {expected} {got}\"\n",
    );
    let run = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x", "height": 9000, "width": "wide" }
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], true);
    let expected = serde_json::json!([
        "parameter \"height\" is out of range [256, 1536]: 9000",
        "BAD width integer string"
    ]);
    let structured = &response["result"]["structuredContent"];
    assert_eq!(structured["errors"], expected);
    assert_eq!(
        text_of(response),
        "parameter \"height\" is out of range [256, 1536]: 9000 || BAD width integer string"
    );
}

#[test]
fn multiple_parameter_errors_are_returned_together_without_a_directory() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    let run = call(
        3,
        "run",
        serde_json::json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "executor": 1, "width": "wide", "height": 9000 }
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], true);
    let structured = &response["result"]["structuredContent"];
    assert!(structured.get("output_dir").is_none(), "{structured}");
    assert!(structured.get("files").is_none(), "{structured}");
    let errors = structured["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 4, "{errors:?}");
    let errors: Vec<&str> = errors.iter().map(|error| error.as_str().unwrap()).collect();
    assert!(errors[0].contains("unknown parameter") && errors[0].contains("executor"));
    assert!(errors[1].contains("missing required parameters") && errors[1].contains("prompt"));
    assert!(errors[2].contains("height") && errors[2].contains("out of range"));
    assert!(errors[3].contains("width") && errors[3].contains("expects integer"));
    assert_eq!(text_of(response), errors.join("\n"));
    assert_eq!(
        std::fs::read_dir(dir.path().join("out")).unwrap().count(),
        0
    );
}
