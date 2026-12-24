use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use toml::Value;

use super::builtin::CONFIG_TOML;
use super::messages::Messages;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Paths {
    pub(crate) env_file: PathBuf,
    pub(crate) logs_dir: PathBuf,
    pub(crate) output_dir: PathBuf,
    pub(crate) workflows_dir: PathBuf,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Timings {
    pub(crate) timeout_seconds: u64,
    pub(crate) poll_interval_ms: u64,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Descriptions {
    pub(crate) list_hosts_tool: String,
    pub(crate) list_workflows_tool: String,
    pub(crate) get_workflow_params_tool: String,
    pub(crate) run_tool: String,
    pub(crate) host_name_arg: String,
    pub(crate) workflow_name_arg: String,
    pub(crate) params_arg: String,
    pub(crate) output_path_arg: String,
    pub(crate) timeout_seconds_arg: String,
    pub(crate) recipe_file_arg: String,
    pub(crate) hint_hosts: String,
    pub(crate) hint_workflows: String,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setting {
    pub(crate) log_level: LogLevel,
    pub(crate) paths: Paths,
    pub(crate) timings: Timings,
    pub(crate) descriptions: Descriptions,
    pub(crate) messages: Messages,
}

pub(super) fn load() -> Result<Setting, String> {
    let home = home_dir()?;
    let config_file = user_config_path(&home);
    load_with(&config_file, &home, &|name| env::var(name).ok())
}

pub(super) fn load_with(
    config_file: &Path,
    home: &Path,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Result<Setting, String> {
    let builtin = expand_paths(
        parse_toml(CONFIG_TOML, "sim/config.toml")?,
        home,
        home,
        vars,
    )?;
    build(builtin.clone(), "sim/config.toml")?;

    let user = match fs::read_to_string(config_file) {
        Ok(text) => {
            let base = config_file.parent().unwrap_or(home);
            expand_paths(
                parse_toml(&text, &config_file.display().to_string())?,
                base,
                home,
                vars,
            )?
        }
        Err(err) if err.kind() == ErrorKind::NotFound => Value::Table(Default::default()),
        Err(err) => return Err(format!("{}: {err}", config_file.display())),
    };

    build(merge(user, builtin), &config_file.display().to_string())
}

fn user_config_path(home: &Path) -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| home.join(".config"));
    base.join("comfyui-workflow-mcp/config.toml")
}

fn parse_toml(text: &str, file: &str) -> Result<Value, String> {
    toml::from_str(text).map_err(|err| format!("{file}: {err}"))
}

fn build(value: Value, file: &str) -> Result<Setting, String> {
    value.try_into().map_err(|err| format!("{file}: {err}"))
}

fn merge(user: Value, builtin: Value) -> Value {
    match (user, builtin) {
        (Value::Table(mut user), Value::Table(builtin)) => {
            for (key, value) in builtin {
                let merged = match user.remove(&key) {
                    Some(existing) => merge(existing, value),
                    None => value,
                };
                user.insert(key, merged);
            }
            Value::Table(user)
        }
        (user, _) => user,
    }
}

fn expand_paths(
    value: Value,
    base: &Path,
    home: &Path,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Result<Value, String> {
    let mut table = match value {
        Value::Table(table) => table,
        _ => return Err("expected a table".to_string()),
    };
    if let Some(paths) = table.get_mut("paths").and_then(Value::as_table_mut) {
        for (key, value) in paths.iter_mut() {
            if let Some(text) = value.as_str() {
                let expanded = expand_path(text, base, home, vars)
                    .map_err(|err| format!("paths.{key}: {err}"))?;
                *value = Value::String(expanded.to_string_lossy().into_owned());
            }
        }
    }
    Ok(Value::Table(table))
}

fn expand_path(
    raw: &str,
    base: &Path,
    home: &Path,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Result<PathBuf, String> {
    let text = expand_vars(raw, vars)?;
    let text = match text.strip_prefix("~/") {
        Some(rest) => home.join(rest).to_string_lossy().into_owned(),
        None => text,
    };
    let path = PathBuf::from(text);
    Ok(if path.is_absolute() {
        path
    } else {
        base.join(path)
    })
}

fn expand_vars(raw: &str, vars: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| format!("unterminated ${{ in {raw:?}"))?;
        let expr = &after[..end];
        let (name, fallback) = match expr.split_once(":-") {
            Some((name, fallback)) => (name, Some(fallback)),
            None => (expr, None),
        };
        match vars(name).or_else(|| fallback.map(str::to_string)) {
            Some(value) => out.push_str(&value),
            None => return Err(format!("undefined variable {name} in {raw:?}")),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn home_dir() -> Result<PathBuf, String> {
    env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| !home.as_os_str().is_empty())
        .ok_or_else(|| "HOME is not set".to_string())
}
