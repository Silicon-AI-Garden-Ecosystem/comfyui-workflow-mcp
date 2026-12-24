mod common;

use common::*;
use serde_json::{Value as Json, json};
use std::path::Path;

fn response_for(session: &Session, id: u64) -> &Json {
    session
        .responses
        .iter()
        .find(|response| response["id"] == id)
        .expect("response for the requested id")
}

#[test]
fn recipe_file_merges_with_explicit_arguments_before_snapshotting() {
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

    let recipe_path = dir.path().join("run-recipe.json");
    let recipe_output = dir.path().join("recipe-out");
    let explicit_output = dir.path().join("explicit-out");
    let recipe = json!({
        "host_name": "missing-host",
        "workflow_name": "image_qwen_image_2_1_t2i",
        "params": {
            "prompt": "from recipe",
            "negative_prompt": "recipe negative",
            "width": "a stale type that the explicit value repairs"
        },
        "output_path": recipe_output.display().to_string(),
        "timeout_seconds": 30
    });
    std::fs::write(&recipe_path, serde_json::to_vec_pretty(&recipe).unwrap()).unwrap();

    let run = call(
        3,
        "run",
        json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "recipe_file": recipe_path.display().to_string(),
            "params": { "prompt": "from explicit", "width": 1024 },
            "output_path": explicit_output.display().to_string(),
            "timeout_seconds": 7
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();

    let response = response_for(&session, 3);
    assert_eq!(
        response["result"]["isError"],
        false,
        "{}",
        text_of(response)
    );
    let output_dir = response["result"]["structuredContent"]["output_dir"]
        .as_str()
        .unwrap();
    assert_eq!(
        response["result"]["structuredContent"]["files"],
        json!(["recipe.json", "workflow.json", "0.png"])
    );
    assert!(
        response["result"]["structuredContent"]
            .get("errors")
            .is_none()
    );
    let output_dir = Path::new(output_dir);
    assert!(
        output_dir.starts_with(&explicit_output),
        "{}",
        output_dir.display()
    );

    let snapshot: Json =
        serde_json::from_slice(&std::fs::read(output_dir.join("recipe.json")).unwrap()).unwrap();
    assert_eq!(
        snapshot,
        json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": {
                "prompt": "from explicit",
                "negative_prompt": "recipe negative",
                "width": 1024
            },
            "output_path": explicit_output.display().to_string(),
            "timeout_seconds": 7
        })
    );

    let workflow: Json =
        serde_json::from_slice(&std::fs::read(output_dir.join("workflow.json")).unwrap()).unwrap();
    let rendered = workflow.to_string();
    assert!(rendered.contains("\"seed\":"), "{rendered}");
    assert!(rendered.contains("\"width\":1024"), "{rendered}");
}

#[test]
fn missing_arguments_and_bad_recipe_files_fail_without_a_run_directory() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    let recipe_path = dir.path().join("bad-recipe.json");
    std::fs::write(&recipe_path, br#"{"host_name": null}"#).unwrap();

    let missing = call(3, "run", json!({}));
    let bad_recipe = call(
        4,
        "run",
        json!({ "recipe_file": recipe_path.display().to_string() }),
    );
    let session = session_in(dir.path(), &[INIT, &missing, &bad_recipe]);

    let response = response_for(&session, 3);
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("host_name is required"), "{text}");
    assert!(text.contains("workflow_name is required"), "{text}");
    assert!(text.contains("recipe_file"), "{text}");
    let structured = &response["result"]["structuredContent"];
    assert!(structured.get("output_dir").is_none(), "{structured}");
    assert!(structured.get("files").is_none(), "{structured}");
    let errors = structured["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 2, "{errors:?}");
    let joined = errors
        .iter()
        .map(|error| error.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(text, joined);

    let response = response_for(&session, 4);
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("invalid recipe file"), "{text}");
    assert!(text.contains(&recipe_path.display().to_string()), "{text}");
    assert!(text.contains("null"), "{text}");
    let structured = &response["result"]["structuredContent"];
    assert!(structured.get("output_dir").is_none(), "{structured}");
    assert!(structured.get("files").is_none(), "{structured}");
    assert_eq!(structured["errors"], json!([text]));
    // Startup creates the configured output root; no run directory may be added under it.
    assert_eq!(
        std::fs::read_dir(dir.path().join("out")).unwrap().count(),
        0
    );
}

#[test]
fn local_file_failure_happens_before_the_run_directory_exists() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    let missing = dir.path().join("missing.png");
    let run = call(
        3,
        "run",
        json!({
            "host_name": "local",
            "workflow_name": "image_qwen_image_2_1_image_edit",
            "params": { "prompt": "x", "image_1": missing.display().to_string() }
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);

    let response = response_for(&session, 3);
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("file not found"), "{text}");
    assert!(text.contains(&missing.display().to_string()), "{text}");
    assert_eq!(
        response["result"]["structuredContent"],
        json!({ "errors": [text] })
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("out")).unwrap().count(),
        0
    );
}

#[test]
fn upload_failure_keeps_recipe_json_without_workflow_json() {
    let (addr, server) = spawn_http_server(2, |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("HEAD", _) => (404, Vec::new()),
            ("POST", "/upload/image") => (400, Vec::new()),
            _ => (404, Vec::new()),
        }
    });
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_host_url(dir.path(), &format!("http://{addr}"));
    let image = dir.path().join("input.png");
    std::fs::write(&image, b"image bytes").unwrap();

    let run = call(
        3,
        "run",
        json!({
            "host_name": "local",
            "workflow_name": "image_qwen_image_2_1_image_edit",
            "params": {
                "prompt": "x",
                "image_1": image.display().to_string()
            }
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();

    let response = response_for(&session, 3);
    assert_eq!(response["result"]["isError"], true);
    let structured = &response["result"]["structuredContent"];
    let output_dir = Path::new(structured["output_dir"].as_str().unwrap());
    assert_eq!(structured["files"], json!(["recipe.json"]));
    let errors = structured["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].as_str().unwrap().contains("upload"), "{errors:?}");
    assert!(output_dir.join("recipe.json").exists());
    assert!(!output_dir.join("workflow.json").exists());

    let snapshot: Json =
        serde_json::from_slice(&std::fs::read(output_dir.join("recipe.json")).unwrap()).unwrap();
    assert_eq!(snapshot["params"]["image_1"], image.display().to_string());
}

#[test]
fn submit_failure_keeps_recipe_and_workflow_json() {
    let (addr, server) = spawn_http_server(1, |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/prompt") => (400, b"{}".to_vec()),
            _ => (404, Vec::new()),
        }
    });
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    write_host_url(dir.path(), &format!("http://{addr}"));

    let run = call(
        3,
        "run",
        json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" }
        }),
    );
    let session = session_in(dir.path(), &[INIT, &run]);
    server.join().unwrap();

    let response = response_for(&session, 3);
    assert_eq!(response["result"]["isError"], true);
    let structured = &response["result"]["structuredContent"];
    let output_dir = Path::new(structured["output_dir"].as_str().unwrap());
    assert_eq!(structured["files"], json!(["recipe.json", "workflow.json"]));
    let errors = structured["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].as_str().unwrap().contains("submit failed"),
        "{errors:?}"
    );
    assert!(output_dir.join("recipe.json").exists());
    assert!(output_dir.join("workflow.json").exists());
}

#[test]
fn repeated_recipe_runs_get_distinct_directories() {
    let history = history_body(&[("good.png", "output")]);
    let (addr, server) = spawn_http_server(6, move |request| {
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
    let recipe_path = dir.path().join("recipe.json");
    std::fs::write(
        &recipe_path,
        br#"{
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" }
        }"#,
    )
    .unwrap();

    let first = call(
        3,
        "run",
        json!({ "recipe_file": recipe_path.display().to_string() }),
    );
    let second = call(
        4,
        "run",
        json!({ "recipe_file": recipe_path.display().to_string() }),
    );
    let session = session_in(dir.path(), &[INIT, &first, &second]);
    server.join().unwrap();

    let first = response_for(&session, 3);
    let second = response_for(&session, 4);
    assert_eq!(first["result"]["isError"], false, "{}", text_of(first));
    assert_eq!(second["result"]["isError"], false, "{}", text_of(second));
    let first_dir = first["result"]["structuredContent"]["output_dir"]
        .as_str()
        .unwrap();
    let second_dir = second["result"]["structuredContent"]["output_dir"]
        .as_str()
        .unwrap();
    assert_ne!(first_dir, second_dir);
    let first_snapshot: Json =
        serde_json::from_slice(&std::fs::read(Path::new(first_dir).join("recipe.json")).unwrap())
            .unwrap();
    let second_snapshot: Json =
        serde_json::from_slice(&std::fs::read(Path::new(second_dir).join("recipe.json")).unwrap())
            .unwrap();
    assert_eq!(first_snapshot, second_snapshot);
    assert_eq!(
        first_snapshot,
        json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
            "output_path": dir.path().join("out").display().to_string(),
            "timeout_seconds": 5
        })
    );
}

#[test]
fn recipe_scalar_values_are_validated_after_merge() {
    let dir = tempfile::TempDir::new().unwrap();
    write_config(dir.path());
    let relative = dir.path().join("relative.json");
    std::fs::write(
        &relative,
        br#"{
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "output_path": "relative/out"
        }"#,
    )
    .unwrap();
    let zero = dir.path().join("zero-timeout.json");
    std::fs::write(
        &zero,
        br#"{
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "timeout_seconds": 0
        }"#,
    )
    .unwrap();

    let relative_run = call(
        3,
        "run",
        json!({ "recipe_file": relative.display().to_string() }),
    );
    let zero_run = call(
        4,
        "run",
        json!({ "recipe_file": zero.display().to_string() }),
    );
    let session = session_in(dir.path(), &[INIT, &relative_run, &zero_run]);

    let response = response_for(&session, 3);
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(text.contains("output_path must be absolute"), "{text}");
    assert!(text.contains("relative/out"), "{text}");
    assert_eq!(
        response["result"]["structuredContent"],
        json!({ "errors": [text] })
    );

    let response = response_for(&session, 4);
    assert_eq!(response["result"]["isError"], true);
    let text = text_of(response);
    assert!(
        text.contains("timeout_seconds must be greater than 0"),
        "{text}"
    );
    assert!(text.contains("0"), "{text}");
    assert_eq!(
        response["result"]["structuredContent"],
        json!({ "errors": [text] })
    );
    assert_eq!(
        std::fs::read_dir(dir.path().join("out")).unwrap().count(),
        0
    );
}
