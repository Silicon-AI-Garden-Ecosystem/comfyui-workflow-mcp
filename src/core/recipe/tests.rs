use super::*;
use crate::config::builtin;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

fn write(dir: &TempDir, name: &str, body: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    fs::write(&path, body).unwrap();
    path
}

fn raw(map: Json) -> Map<String, Json> {
    map.as_object().unwrap().clone()
}

#[test]
fn a_full_recipe_is_parsed() {
    let dir = TempDir::new().unwrap();
    let path = write(
        &dir,
        "recipe.json",
        br#"{
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": { "prompt": "x" },
            "output_path": "~/out",
            "timeout_seconds": 12
        }"#,
    );

    let recipe = load_in(path.to_str().unwrap(), dir.path()).unwrap();

    assert_eq!(recipe.host_name.as_deref(), Some("local"));
    assert_eq!(recipe.workflow_name.as_deref(), Some("image_sdxl_simple"));
    assert_eq!(recipe.params["prompt"], json!("x"));
    assert_eq!(recipe.output_path.as_deref(), Some("~/out"));
    assert_eq!(recipe.timeout_seconds, Some(12));
}

#[test]
fn an_empty_recipe_is_valid_and_all_fields_are_optional() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "recipe.json", b"{}");

    let recipe = load_in(path.to_str().unwrap(), dir.path()).unwrap();

    assert_eq!(recipe, Recipe::default());
}

#[test]
fn tilde_resolves_against_home() {
    let dir = TempDir::new().unwrap();
    write(&dir, "recipe.json", b"{}");

    let recipe = load_in("~/recipe.json", dir.path()).unwrap();

    assert_eq!(recipe, Recipe::default());
}

#[test]
fn a_relative_path_is_rejected() {
    let dir = TempDir::new().unwrap();
    let err = load_in("recipe.json", dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::NotAbsolute { .. }));
    assert!(
        err.render(builtin())
            .contains("recipe_file must be absolute")
    );
}

#[test]
fn a_missing_file_names_the_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing.json");
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::NotFound { .. }));
    assert!(err.render(builtin()).contains(&path.display().to_string()));
}

#[test]
fn a_directory_is_not_a_recipe_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("folder.json");
    fs::create_dir(&path).unwrap();
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::NotAFile { .. }));
    assert!(err.render(builtin()).contains("regular file"));
}

#[test]
fn an_oversized_recipe_is_rejected() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "recipe.json", &vec![b' '; MAX_BYTES as usize + 1]);
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::TooLarge { .. }));
    let message = err.render(builtin());
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(message.contains(&MAX_BYTES.to_string()), "{message}");
}

#[test]
fn invalid_utf8_is_rejected_with_the_path() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "recipe.json", &[0xff, 0xfe]);
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::Invalid { .. }));
    let message = err.render(builtin());
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(message.contains("UTF-8"), "{message}");
}

#[test]
fn invalid_json_names_the_path_and_position() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "recipe.json", b"{");
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::Invalid { .. }));
    let message = err.render(builtin());
    assert!(message.contains(&path.display().to_string()), "{message}");
    assert!(message.contains("line 1"), "{message}");
}

#[test]
fn unknown_fields_are_rejected_including_a_nested_recipe_file() {
    let dir = TempDir::new().unwrap();
    for body in [br#"{"extra":1}"#.as_slice(), br#"{"recipe_file":"x"}"#] {
        let path = write(&dir, "recipe.json", body);
        let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();
        let message = err.render(builtin());
        assert!(message.contains("unknown field"), "{message}");
        assert!(
            message.contains("recipe_file") || message.contains("extra"),
            "{message}"
        );
    }
}

#[test]
fn explicit_null_is_a_type_error_not_an_omission() {
    let dir = TempDir::new().unwrap();
    for field in [
        "host_name",
        "workflow_name",
        "params",
        "output_path",
        "timeout_seconds",
    ] {
        let path = write(
            &dir,
            "recipe.json",
            format!(r#"{{"{field}": null}}"#).as_bytes(),
        );
        let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();
        let message = err.render(builtin());
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(message.contains("invalid type: null"), "{message}");
    }
}

#[test]
fn wrong_field_types_are_rejected() {
    let dir = TempDir::new().unwrap();
    let path = write(&dir, "recipe.json", br#"{"timeout_seconds": -1}"#);
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();

    assert!(matches!(err, RecipeError::Invalid { .. }));
    assert!(err.render(builtin()).contains("invalid value"));

    let path = write(&dir, "recipe.json", br#"{"params": []}"#);
    let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();
    assert!(matches!(err, RecipeError::Invalid { .. }), "{err:?}");
}

#[test]
fn a_non_object_document_is_rejected() {
    let dir = TempDir::new().unwrap();
    for body in [b"[]".as_slice(), b"null".as_slice(), b"\"text\"".as_slice()] {
        let path = write(&dir, "recipe.json", body);
        let err = load_in(path.to_str().unwrap(), dir.path()).unwrap_err();
        assert!(matches!(err, RecipeError::Invalid { .. }), "{err:?}");
        let message = err.render(builtin());
        assert!(message.contains(&path.display().to_string()), "{message}");
        assert!(message.contains("invalid recipe file"), "{message}");
    }
}

#[test]
fn a_snapshot_can_be_loaded_as_the_next_runs_recipe() {
    let dir = TempDir::new().unwrap();
    let params = raw(json!({"prompt": "from snapshot", "width": 768}));
    let bytes = snapshot_json(
        "local",
        "image_sdxl_simple",
        &params,
        Path::new("/out/root"),
        7,
    )
    .unwrap();
    let path = write(&dir, "recipe.json", &bytes);

    let recipe = load_in(path.to_str().unwrap(), dir.path()).unwrap();
    assert_eq!(
        recipe,
        Recipe {
            host_name: Some("local".to_string()),
            workflow_name: Some("image_sdxl_simple".to_string()),
            params: params.clone(),
            output_path: Some("/out/root".to_string()),
            timeout_seconds: Some(7),
        }
    );

    let overrides = raw(json!({"prompt": "explicit"}));
    let merged = merge_params(&recipe.params, Some(&overrides));
    assert_eq!(merged["prompt"], json!("explicit"));
    assert_eq!(merged["width"], json!(768));
}

#[test]
fn params_merge_keeps_recipe_only_keys_and_lets_explicit_values_win() {
    let base = raw(json!({
        "prompt": "recipe",
        "negative_prompt": "negative",
        "width": 1024
    }));
    let overrides = raw(json!({
        "prompt": "explicit",
        "width": 768
    }));

    let merged = merge_params(&base, Some(&overrides));

    assert_eq!(
        merged,
        raw(json!({
            "prompt": "explicit",
            "negative_prompt": "negative",
            "width": 768
        }))
    );
}

#[test]
fn params_merge_recurses_into_objects_and_replaces_arrays_and_scalars() {
    let base = raw(json!({
        "nested": {"a": 1, "b": 2},
        "list": [1, 2],
        "scalar": "base"
    }));
    let overrides = raw(json!({
        "nested": {"b": 3, "c": 4},
        "list": [9],
        "scalar": 7
    }));

    let merged = merge_params(&base, Some(&overrides));

    assert_eq!(
        merged,
        raw(json!({
            "nested": {"a": 1, "b": 3, "c": 4},
            "list": [9],
            "scalar": 7
        }))
    );
}

#[test]
fn an_empty_object_keeps_the_recipe_object_and_null_is_not_a_delete() {
    let base = raw(json!({"nested": {"a": 1}, "remove_me": 2}));
    let overrides = raw(json!({"nested": {}, "remove_me": null}));

    let merged = merge_params(&base, Some(&overrides));

    assert_eq!(merged["nested"], json!({"a": 1}));
    assert_eq!(merged["remove_me"], json!(null));
    assert!(merged.contains_key("remove_me"));
}

#[test]
fn snapshot_contains_only_effective_run_inputs() {
    let params = raw(json!({"prompt": "x", "width": 768}));
    let bytes = snapshot_json(
        "local",
        "image_sdxl_simple",
        &params,
        Path::new("/out"),
        300,
    )
    .unwrap();
    let value: Json = serde_json::from_slice(&bytes).unwrap();

    assert_eq!(
        value,
        json!({
            "host_name": "local",
            "workflow_name": "image_sdxl_simple",
            "params": {"prompt": "x", "width": 768},
            "output_path": "/out",
            "timeout_seconds": 300
        })
    );
}
