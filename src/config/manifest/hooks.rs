use std::collections::BTreeMap;
use std::path::Path;

use toml::Spanned;

use super::parse::{RawHook, Source, path_segments};
use super::{Hook, HookSet, HookWhen, Param, is_leaf_scalar, json_kind, pointer};
use crate::config::error::LoadError;

pub(super) fn parse_hooks(
    src: &Source<'_>,
    name: &str,
    raw: &[Spanned<RawHook>],
) -> Result<Vec<Hook>, LoadError> {
    let mut hooks = Vec::with_capacity(raw.len());
    for raw_hook in raw {
        let hook = raw_hook.get_ref();
        if hook.when.get_ref() != "default" {
            return Err(src.at(
                hook.when.span(),
                format!(
                    "params.{name}.hook.when = \"{}\" is not supported; expected \"default\"",
                    hook.when.get_ref()
                ),
            ));
        }
        if hook.remove.is_empty() && hook.set.is_empty() {
            return Err(src.at(
                raw_hook.span(),
                format!("params.{name}.hook needs remove or set"),
            ));
        }
        let mut remove = Vec::with_capacity(hook.remove.len());
        for path in &hook.remove {
            remove.push(path_segments(src, name, "hook.remove", path)?);
        }
        let mut set = Vec::with_capacity(hook.set.len());
        for entry in &hook.set {
            let entry = entry.get_ref();
            let target = path_segments(src, name, "hook.set", &entry.target)?;
            if !is_leaf_scalar(entry.value.get_ref()) {
                return Err(src.at(
                    entry.value.span(),
                    format!(
                        "params.{name}.hook.set value must be a scalar (got {})",
                        json_kind(entry.value.get_ref())
                    ),
                ));
            }
            set.push(HookSet {
                target,
                value: entry.value.get_ref().clone(),
            });
        }
        hooks.push(Hook {
            when: HookWhen::Default,
            remove,
            set,
        });
    }
    Ok(hooks)
}

// A hook may not touch a parameter's own target,
// and a `set` may not live inside a path the same hook removes:
// both would make the outcome depend on the order the edits happen to run in.
pub(super) fn validate_hook_targets(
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
