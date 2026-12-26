//! A recipe is a reusable input template:
//! keep the effective inputs from one run and change only the few fields or params needed next time.
//! Explicit arguments override its fields, its params are merged with explicit params,
//! and the effective values are written to `recipe.json`.
//! Only supplied inputs are recorded, never manifest defaults, random draws or hook edits:
//! omitted params stay absent so defaults and random draws can be re-applied on reuse,
//! and hooks can evaluate what the next run actually supplies as trigger modes expand.
//! A param present in the recipe counts as supplied rather than omitted.
//! The resolved prompt for submission stays in `workflow.json`.

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value as Json};

use crate::config::{Messages, fill};
use crate::core::home;

// Large enough for any realistic workflow input, small enough that a mistaken file cannot
// be loaded into memory without bound.
const MAX_BYTES: u64 = 1024 * 1024;
pub(super) const SNAPSHOT_NAME: &str = "recipe.json";

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Recipe {
    pub(super) host_name: Option<String>,
    pub(super) workflow_name: Option<String>,
    pub(super) params: Map<String, Json>,
    pub(super) output_path: Option<String>,
    pub(super) timeout_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RecipeError {
    NotAbsolute { raw: String },
    NotFound { path: String },
    NotAFile { path: String },
    Read { path: String, detail: String },
    TooLarge { path: String },
    Invalid { path: String, detail: String },
}

impl RecipeError {
    pub(super) fn render(&self, messages: &Messages) -> String {
        let recipe = &messages.recipe;
        match self {
            Self::NotAbsolute { raw } => fill(&recipe.not_absolute, &[("raw", raw)]),
            Self::NotFound { path } => fill(&recipe.not_found, &[("path", path)]),
            Self::NotAFile { path } => fill(&recipe.not_a_file, &[("path", path)]),
            Self::Read { path, detail } => {
                fill(&recipe.read, &[("path", path), ("detail", detail)])
            }
            Self::TooLarge { path } => fill(
                &recipe.too_large,
                &[("path", path), ("limit", &MAX_BYTES.to_string())],
            ),
            Self::Invalid { path, detail } => {
                fill(&recipe.invalid, &[("path", path), ("detail", detail)])
            }
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecipe {
    #[serde(default, deserialize_with = "present")]
    host_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    workflow_name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    params: Option<Map<String, Json>>,
    #[serde(default, deserialize_with = "present")]
    output_path: Option<String>,
    #[serde(default, deserialize_with = "present")]
    timeout_seconds: Option<u64>,
}

// Absence is handled by `default`; parsing the field's own type keeps an explicit null an error
// instead of silently treating it as an omitted field.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl From<RawRecipe> for Recipe {
    fn from(raw: RawRecipe) -> Self {
        Self {
            host_name: raw.host_name,
            workflow_name: raw.workflow_name,
            params: raw.params.unwrap_or_default(),
            output_path: raw.output_path,
            timeout_seconds: raw.timeout_seconds,
        }
    }
}

pub(super) fn load(raw: &str) -> Result<Recipe, RecipeError> {
    load_in(raw, &home::dir())
}

fn load_in(raw: &str, home: &Path) -> Result<Recipe, RecipeError> {
    let path = home::local_path(raw, home).ok_or_else(|| RecipeError::NotAbsolute {
        raw: raw.to_string(),
    })?;

    let path_text = path.display().to_string();
    let metadata = std::fs::metadata(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => RecipeError::NotFound {
            path: path_text.clone(),
        },
        _ => RecipeError::Read {
            path: path_text.clone(),
            detail: err.to_string(),
        },
    })?;
    if !metadata.is_file() {
        return Err(RecipeError::NotAFile { path: path_text });
    }
    if metadata.len() > MAX_BYTES {
        return Err(RecipeError::TooLarge { path: path_text });
    }

    let bytes = std::fs::read(&path).map_err(|err| RecipeError::Read {
        path: path_text.clone(),
        detail: err.to_string(),
    })?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(RecipeError::TooLarge { path: path_text });
    }
    let text = std::str::from_utf8(&bytes).map_err(|err| RecipeError::Invalid {
        path: path_text.clone(),
        detail: format!("not valid UTF-8: {err}"),
    })?;
    // Serde also accepts a JSON sequence for a struct, so objectness is checked explicitly.
    if !text.trim_start().starts_with('{') {
        return Err(RecipeError::Invalid {
            path: path_text,
            detail: "expected a JSON object".to_string(),
        });
    }
    let raw: RawRecipe = serde_json::from_str(text).map_err(|err| RecipeError::Invalid {
        path: path_text,
        detail: err.to_string(),
    })?;
    Ok(raw.into())
}

pub(super) fn merge_params(
    base: &Map<String, Json>,
    overrides: Option<&Map<String, Json>>,
) -> Map<String, Json> {
    let mut merged = base.clone();
    if let Some(overrides) = overrides {
        merge_object(&mut merged, overrides);
    }
    merged
}

// Objects merge recursively; arrays, scalars and null replace the whole value.
// An empty override object therefore keeps the existing object instead of deleting it.
fn merge_object(base: &mut Map<String, Json>, overrides: &Map<String, Json>) {
    for (key, value) in overrides {
        if let (Some(existing), Some(incoming)) = (
            base.get_mut(key).and_then(Json::as_object_mut),
            value.as_object(),
        ) {
            merge_object(existing, incoming);
        } else {
            base.insert(key.clone(), value.clone());
        }
    }
}

#[derive(Serialize)]
struct Snapshot<'a> {
    host_name: &'a str,
    workflow_name: &'a str,
    params: &'a Map<String, Json>,
    output_path: String,
    timeout_seconds: u64,
}

pub(super) fn snapshot_json(
    host_name: &str,
    workflow_name: &str,
    params: &Map<String, Json>,
    output_path: &Path,
    timeout_seconds: u64,
) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec_pretty(&Snapshot {
        host_name,
        workflow_name,
        params,
        output_path: output_path.display().to_string(),
        timeout_seconds,
    })
}

#[cfg(test)]
mod tests;
