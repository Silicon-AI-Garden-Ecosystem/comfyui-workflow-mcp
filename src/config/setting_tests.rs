use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use toml::Value;

use super::builtin::CONFIG_TOML;
use super::setting::{LogLevel, Setting, load_with};

fn write_config(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("comfyui-workflow-mcp").join("config.toml");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

fn no_vars(_name: &str) -> Option<String> {
    None
}

fn builtin_raw() -> Value {
    toml::from_str(CONFIG_TOML).unwrap()
}

fn builtin_setting(home: &Path) -> Setting {
    load_with(&home.join("missing.toml"), home, &no_vars).unwrap()
}

#[test]
fn builtin_paths_are_absolute_and_fully_expanded() {
    let home = TempDir::new().unwrap();
    let config = builtin_setting(home.path());

    for path in [
        &config.paths.env_file,
        &config.paths.logs_dir,
        &config.paths.output_dir,
        &config.paths.workflows_dir,
    ] {
        assert!(path.is_absolute(), "{path:?} is not absolute");
        assert!(
            !path.to_string_lossy().contains("${"),
            "{path:?} still has a placeholder"
        );
    }
}

#[test]
fn builtin_paths_follow_the_variables_the_file_names() {
    let home = TempDir::new().unwrap();
    let data = home.path().join("data");
    let cache = home.path().join("cache");
    let state = home.path().join("state");
    let vars = |name: &str| match name {
        "XDG_DATA_HOME" => Some(data.display().to_string()),
        "XDG_CACHE_HOME" => Some(cache.display().to_string()),
        "XDG_STATE_HOME" => Some(state.display().to_string()),
        _ => None,
    };
    let config = load_with(&home.path().join("missing.toml"), home.path(), &vars).unwrap();
    let raw = builtin_raw();

    let pairs = [
        (
            "workflows_dir",
            &config.paths.workflows_dir,
            "XDG_DATA_HOME",
            &data,
        ),
        (
            "output_dir",
            &config.paths.output_dir,
            "XDG_CACHE_HOME",
            &cache,
        ),
        ("logs_dir", &config.paths.logs_dir, "XDG_STATE_HOME", &state),
    ];
    for (key, path, variable, expected) in pairs {
        let template = raw["paths"][key].as_str().unwrap();
        if template.contains(variable) {
            assert!(
                path.starts_with(expected),
                "{key} should start with {variable}"
            );
        }
    }
}

#[test]
fn missing_user_file_gives_the_builtin() {
    let home = TempDir::new().unwrap();
    let empty = write_config(home.path(), "");
    let missing = home
        .path()
        .join("comfyui-workflow-mcp")
        .join("nothing.toml");

    let from_missing = load_with(&missing, home.path(), &no_vars).unwrap();
    let from_empty = load_with(&empty, home.path(), &no_vars).unwrap();

    assert_eq!(from_missing, from_empty);
}

#[test]
fn user_file_overrides_only_what_it_sets() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "log_level = \"debug\"\n");
    let config = load_with(&file, home.path(), &no_vars).unwrap();
    let builtin = builtin_setting(home.path());

    assert_eq!(config.log_level, LogLevel::Debug);
    assert_eq!(config.paths, builtin.paths);
    assert_eq!(config.timings, builtin.timings);
    assert_eq!(config.descriptions, builtin.descriptions);
}

#[test]
fn relative_path_resolves_against_the_declaring_file() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "[paths]\noutput_dir = \"out\"\n");
    let config = load_with(&file, home.path(), &no_vars).unwrap();

    assert_eq!(config.paths.output_dir, file.parent().unwrap().join("out"));
}

#[test]
fn tilde_resolves_to_home() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "[paths]\noutput_dir = \"~/pics\"\n");
    let config = load_with(&file, home.path(), &no_vars).unwrap();

    assert_eq!(config.paths.output_dir, home.path().join("pics"));
}

#[test]
fn variable_is_expanded() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "[paths]\noutput_dir = \"${A_VAR}/out\"\n");
    let vars = |name: &str| match name {
        "A_VAR" => Some("/tmp/a-var".to_string()),
        _ => None,
    };
    let config = load_with(&file, home.path(), &vars).unwrap();

    assert_eq!(config.paths.output_dir, PathBuf::from("/tmp/a-var/out"));
}

#[test]
fn undefined_variable_is_rejected() {
    let home = TempDir::new().unwrap();
    let file = write_config(
        home.path(),
        "[paths]\noutput_dir = \"${NO_SUCH_VAR}/out\"\n",
    );
    let error = load_with(&file, home.path(), &no_vars).unwrap_err();

    assert!(error.contains("NO_SUCH_VAR"), "{error}");
}

#[test]
fn variable_default_is_used_when_unset() {
    let home = TempDir::new().unwrap();
    let file = write_config(
        home.path(),
        "[paths]\noutput_dir = \"${NO_SUCH_VAR:-fallback}\"\n",
    );
    let config = load_with(&file, home.path(), &no_vars).unwrap();

    assert_eq!(
        config.paths.output_dir,
        file.parent().unwrap().join("fallback")
    );
}

#[test]
fn variable_wins_over_its_default() {
    let home = TempDir::new().unwrap();
    let file = write_config(
        home.path(),
        "[paths]\noutput_dir = \"${A_VAR:-fallback}\"\n",
    );
    let vars = |name: &str| match name {
        "A_VAR" => Some("/tmp/a-var".to_string()),
        _ => None,
    };
    let config = load_with(&file, home.path(), &vars).unwrap();

    assert_eq!(config.paths.output_dir, PathBuf::from("/tmp/a-var"));
}

#[test]
fn unknown_key_is_rejected() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "nope = 1\n");
    let error = load_with(&file, home.path(), &no_vars).unwrap_err();

    assert!(error.contains("nope"), "{error}");
}

#[test]
fn invalid_log_level_is_rejected() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "log_level = \"verbose\"\n");
    let error = load_with(&file, home.path(), &no_vars).unwrap_err();

    assert!(error.contains("verbose"), "{error}");
    assert!(error.contains("unknown variant"), "{error}");
}

#[test]
fn broken_toml_is_rejected() {
    let home = TempDir::new().unwrap();
    let file = write_config(home.path(), "log_level = \n");
    let error = load_with(&file, home.path(), &no_vars).unwrap_err();

    assert!(error.contains(&file.display().to_string()), "{error}");
}
