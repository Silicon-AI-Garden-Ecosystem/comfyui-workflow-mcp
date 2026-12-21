use toml::Spanned;

use super::*;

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
