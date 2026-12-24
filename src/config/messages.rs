//! Every word the model reads lives in `[messages]`, next to the descriptions:
//! the same configuration that names the tools also owns their failures.
//! Nothing here is a default — `builtin()` reads the compiled-in `sim/config.toml`,
//! so the file stays the only source.

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Messages {
    pub(crate) list_separator: String,
    pub(crate) params: ParamMessages,
    pub(crate) files: FileMessages,
    pub(crate) recipe: RecipeMessages,
    pub(crate) comfy: ComfyMessages,
    pub(crate) run: RunMessages,
    pub(crate) tools: ToolMessages,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParamMessages {
    pub(crate) missing: String,
    pub(crate) missing_with_description: String,
    pub(crate) missing_bare: String,
    pub(crate) unknown: String,
    pub(crate) quoted: String,
    pub(crate) type_mismatch: String,
    pub(crate) out_of_range: String,
    pub(crate) not_in_enum: String,
    pub(crate) bad_target: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileMessages {
    pub(crate) not_absolute: String,
    pub(crate) no_extension: String,
    pub(crate) not_found: String,
    pub(crate) not_a_file: String,
    pub(crate) read: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecipeMessages {
    pub(crate) not_absolute: String,
    pub(crate) not_found: String,
    pub(crate) not_a_file: String,
    pub(crate) read: String,
    pub(crate) too_large: String,
    pub(crate) invalid: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ComfyMessages {
    pub(crate) transport: String,
    pub(crate) timeout: String,
    pub(crate) raw: String,
    pub(crate) http_status: String,
    pub(crate) missing_file: String,
    pub(crate) stage_submit: String,
    pub(crate) stage_execution: String,
    pub(crate) stage_download: String,
    pub(crate) stage_upload: String,
    pub(crate) stage_check: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunMessages {
    pub(crate) timeout: String,
    pub(crate) stage_upload: String,
    pub(crate) stage_submit: String,
    pub(crate) stage_download: String,
    pub(crate) missing_field: String,
    pub(crate) io: String,
    pub(crate) download_failed: String,
    pub(crate) download_skipped: String,
    pub(crate) missing_upload_name: String,
    pub(crate) multiple_separator: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolMessages {
    pub(crate) unknown_host: String,
    pub(crate) unknown_host_without_hosts: String,
    pub(crate) unknown_workflow: String,
    pub(crate) unknown_workflow_without_workflows: String,
    pub(crate) workflow_name_needs_host: String,
    pub(crate) output_path_empty: String,
    pub(crate) output_path_not_absolute: String,
    pub(crate) timeout_must_be_positive: String,
    pub(crate) missing_arg: String,
}

/// Replaces `{name}` with the matching argument and leaves unknown placeholders untouched:
/// a typo must be visible in the answer, not silently deleted.
pub(crate) fn fill(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = &after[..end];
        match args.iter().find(|(name, _)| *name == key) {
            Some((_, value)) => out.push_str(value),
            None => {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

pub(crate) fn builtin() -> &'static Messages {
    super::builtin_messages()
}

#[cfg(test)]
mod tests {
    use super::{builtin, fill};

    #[test]
    fn every_placeholder_is_replaced() {
        assert_eq!(
            fill("a {one} b {two} c", &[("one", "1"), ("two", "2")]),
            "a 1 b 2 c"
        );
    }

    #[test]
    fn an_unknown_placeholder_stays_visible() {
        assert_eq!(fill("x {missing} y", &[]), "x {missing} y");
    }

    #[test]
    fn the_builtin_table_parses() {
        assert!(
            builtin()
                .tools
                .workflow_name_needs_host
                .contains("host_name")
        );
    }
}
