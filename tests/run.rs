mod common;

use common::*;

#[test]
fn run_schema_and_early_rejections() {
    let list_only = session(&[INIT, LIST]);
    let run = tool(&list_only, "run");

    let output_schema = &run["outputSchema"];
    assert_eq!(output_schema["properties"]["output_dir"]["type"], "string");
    assert_eq!(output_schema["properties"]["files"]["type"], "array");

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
    let recipe_file = &run["inputSchema"]["properties"]["recipe_file"];
    assert_eq!(recipe_file["type"], serde_json::json!(["string", "null"]));
    assert!(
        recipe_file["description"]
            .as_str()
            .unwrap()
            .contains("recipe.json")
    );
    let params = &run["inputSchema"]["properties"]["params"];
    assert!(
        params["description"]
            .as_str()
            .unwrap()
            .contains("merge recursively")
    );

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

    // Zero would mean "time out immediately", which is never what the caller wants.
    let response = session.responses.iter().find(|r| r["id"] == 4).unwrap();
    assert_eq!(response["result"]["isError"], true);
    assert!(
        text_of(response).contains("timeout_seconds must be greater than 0"),
        "{}",
        text_of(response)
    );
}

#[test]
fn error_text_comes_from_the_config() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    append_to_config(
        dir.path(),
        "[messages.params]\nmissing = \"MISSING: {list}\"\n\n[messages.tools]\nworkflow_name_needs_host = \"NEED HOST\"\n",
    );

    let run = call(
        3,
        "run",
        serde_json::json!({ "host_name": "local", "workflow_name": "image_sdxl_simple", "params": {} }),
    );
    let search = call(
        4,
        "search",
        serde_json::json!({ "workflow_name": "image_sdxl_simple" }),
    );
    let session = session_in(dir.path(), &[INIT, LIST, &run, &search]);

    let run = session.responses.iter().find(|r| r["id"] == 3).unwrap();
    assert_eq!(run["result"]["isError"], true);
    assert!(
        text_of(run).starts_with("MISSING: prompt"),
        "unexpected text: {}",
        text_of(run)
    );

    let search = session.responses.iter().find(|r| r["id"] == 4).unwrap();
    assert_eq!(text_of(search), "NEED HOST");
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
        serde_json::json!([{ "name": "0.png" }])
    );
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
        serde_json::json!([{ "name": "0.png" }])
    );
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
    let files = structured["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0], serde_json::json!({ "name": "0.png" }));
    assert_eq!(files[1]["name"], "1.png");
    let error = files[1]["error"].as_str().unwrap();
    assert!(!error.is_empty());

    assert!(std::path::Path::new(output_dir).join("0.png").exists());
    assert!(!std::path::Path::new(output_dir).join("1.png").exists());

    let text = text_of(response);
    assert!(text.contains(output_dir), "{text}");
    assert!(text.contains("1.png"), "{text}");
    assert!(text.contains("no such output file"), "{text}");
}
