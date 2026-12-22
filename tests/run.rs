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

    // A defaults file may supply any of them, so none can be marked required up front.
    let required = required_fields(run);
    for name in [
        "host_name",
        "workflow_name",
        "output_path",
        "timeout_seconds",
    ] {
        assert!(!required.contains(&name.to_string()), "{required:?}");
    }
    for name in ["host_name", "workflow_name"] {
        let description = run["inputSchema"]["properties"][name]["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("default args file"), "{description}");
    }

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
fn run_needs_host_and_workflow() {
    let without_file = session(&[INIT, &call(3, "run", serde_json::json!({ "params": {} }))]);
    let response = without_file
        .responses
        .iter()
        .find(|r| r["id"] == 3)
        .unwrap();
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("host_name is required"), "{text}");
    assert!(text.contains("default_args.toml"), "{text}");

    // A partial defaults file fills only what it names.
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_defaults(dir.path(), "host_name = \"local\"\n");
    let partial = session_in(
        dir.path(),
        &[INIT, &call(3, "run", serde_json::json!({ "params": {} }))],
    );
    let response = partial.responses.iter().find(|r| r["id"] == 3).unwrap();
    assert_eq!(response["result"]["isError"], true);
    assert!(
        text_of(response).contains("workflow_name is required"),
        "{}",
        text_of(response)
    );
}

#[test]
fn run_resolves_host_and_workflow_from_the_defaults_file() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    let workflow = first_builtin_workflow();
    write_defaults(
        dir.path(),
        &format!("host_name = \"local\"\nworkflow_name = \"{workflow}\"\n"),
    );

    let run = call(3, "run", serde_json::json!({ "params": {} }));
    let session = session_in(dir.path(), &[INIT, &run]);
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();
    let text = text_of(response);

    assert_eq!(response["result"]["isError"], true);
    assert!(!text.contains("is required"), "{text}");
    assert!(
        session.stderr.contains("host_defaulted=true"),
        "{}",
        session.stderr
    );
    assert!(
        session.stderr.contains("workflow_defaulted=true"),
        "{}",
        session.stderr
    );
}

#[test]
fn a_broken_defaults_file_only_fails_calls_that_need_it() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_defaults(dir.path(), "hostname = \"local\"\n");

    let needs_it = call(3, "run", serde_json::json!({ "params": {} }));
    let session = session_in(dir.path(), &[INIT, &needs_it]);
    let response = session.responses.iter().find(|r| r["id"] == 3).unwrap();

    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("default_args.toml"), "{text}");
    assert!(text.contains("unknown field"), "{text}");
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

fn write_host_url(dir: &std::path::Path, base_url: &str) {
    std::fs::write(
        dir.join("env.toml"),
        format!(
            "[[hosts]]\nname = \"local\"\ndescription = \"test host\"\nbase_url = \"{base_url}\"\n"
        ),
    )
    .unwrap();
}

fn history_body(files: &[(&str, &str)]) -> Vec<u8> {
    let images: Vec<serde_json::Value> = files
        .iter()
        .map(|(filename, kind)| {
            serde_json::json!({
                "filename": filename,
                "subfolder": "",
                "type": kind,
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "p1": {
            "outputs": { "7": { "images": images } },
            "status": { "status_str": "success", "completed": true, "messages": [] }
        }
    }))
    .unwrap()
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
    assert_eq!(
        std::fs::read(std::path::Path::new(output_dir).join("0.png")).unwrap(),
        b"good"
    );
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
