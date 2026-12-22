use std::ops::Range;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value as Json;
use toml::Spanned;

use super::*;
use crate::config::error::LoadError;

mod hooks;
mod param;

use param::parse_param;

impl Manifest {
    pub(crate) fn parse(text: &str, path: &Path) -> Result<Self, LoadError> {
        let src = Source::new(text, path);
        let raw: RawManifest = toml::from_str(text).map_err(|err| match err.span() {
            Some(span) => src.at(span, err.message()),
            None => LoadError::new(LoadError::at_file(path), err.message()),
        })?;

        if raw.description.get_ref().trim().is_empty() {
            return Err(src.at(raw.description.span(), "description must not be empty"));
        }

        let mut params = BTreeMap::new();
        for (name, raw_param) in &raw.params {
            params.insert(name.clone(), parse_param(&src, name, raw_param)?);
        }

        validate_hook_targets(&params, src.path)?;

        Ok(Self {
            description: raw.description.get_ref().clone(),
            params,
        })
    }
}

// A hook may not touch a parameter's own target,
// and a `set` may not live inside a path the same hook removes:
// both would make the outcome depend on the order the edits happen to run in.
fn validate_hook_targets(
    params: &BTreeMap<String, Param>,
    config_path: &Path,
) -> Result<(), LoadError> {
    for (name, param) in params {
        for hook in &param.hooks {
            for removed in &hook.remove {
                for set in &hook.set {
                    if set.target.starts_with(removed.as_slice()) {
                        return Err(LoadError::new(
                            LoadError::at_file(config_path),
                            format!(
                                "params.{name}.hook sets {} inside the removed {}; split them into two hooks",
                                pointer(&set.target),
                                pointer(removed)
                            ),
                        ));
                    }
                }
            }
            let touched = hook.remove.iter().chain(hook.set.iter().map(|s| &s.target));
            for touched_path in touched {
                if let Some((other, _)) = params
                    .iter()
                    .find(|(_, p)| p.target.starts_with(touched_path.as_slice()))
                {
                    return Err(LoadError::new(
                        LoadError::at_file(config_path),
                        format!(
                            "params.{name}.hook touches {} which contains params.{other}'s target",
                            pointer(touched_path)
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
}

struct Source<'a> {
    path: &'a Path,
    starts: Vec<usize>,
}

impl<'a> Source<'a> {
    fn new(text: &'a str, path: &'a Path) -> Self {
        let mut starts = vec![0];
        starts.extend(
            text.bytes()
                .enumerate()
                .filter(|(_, b)| *b == b'\n')
                .map(|(i, _)| i + 1),
        );
        Self { path, starts }
    }

    fn line(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }

    fn at(&self, span: impl Into<Range<usize>>, message: impl Into<String>) -> LoadError {
        let span = span.into();
        LoadError::new(
            LoadError::at_line(self.path, self.line(span.start)),
            message,
        )
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    description: Spanned<String>,
    #[serde(default)]
    params: BTreeMap<String, Spanned<RawParam>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawParam {
    target: Spanned<Vec<Spanned<String>>>,
    #[serde(rename = "type")]
    ty: Spanned<String>,
    #[serde(default)]
    default: Option<Spanned<Json>>,
    #[serde(default)]
    range: Option<Spanned<Vec<Spanned<Json>>>>,
    #[serde(default, rename = "enum")]
    values: Option<Spanned<Vec<Spanned<Json>>>>,
    #[serde(default)]
    description: Option<Spanned<String>>,
    #[serde(default)]
    hook: Vec<Spanned<RawHook>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHook {
    when: Spanned<String>,
    #[serde(default)]
    remove: Vec<Spanned<Vec<Spanned<String>>>>,
    #[serde(default)]
    set: Vec<Spanned<RawHookSet>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHookSet {
    target: Spanned<Vec<Spanned<String>>>,
    value: Spanned<Json>,
}

fn path_segments(
    src: &Source<'_>,
    name: &str,
    field: &str,
    segments: &Spanned<Vec<Spanned<String>>>,
) -> Result<Vec<String>, LoadError> {
    if segments.get_ref().is_empty() {
        return Err(src.at(
            segments.span(),
            format!("params.{name}.{field} must not be empty"),
        ));
    }
    let mut out = Vec::with_capacity(segments.get_ref().len());
    for segment in segments.get_ref() {
        if segment.get_ref().is_empty() {
            return Err(src.at(
                segment.span(),
                format!("params.{name}.{field} contains an empty path segment"),
            ));
        }
        out.push(segment.get_ref().clone());
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
