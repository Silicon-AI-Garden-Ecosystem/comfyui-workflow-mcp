# Exploring ComfyUI and Adding Workflows

## 1. Prefer an exported workflow JSON, then locate files

Before exploring remote nodes or reconstructing a graph, ask whether the user already has a workflow JSON exported from ComfyUI Web via **Export (API)**, or can export one. If provided, use it as the workflow file and write the matching `.toml` manifest. If no export is available, explore the remote state read-only as described below.

To locate configuration files, use `[paths].env_file` and `[paths].workflows_dir` from `$XDG_CONFIG_HOME/comfyui-workflow-mcp/config.toml` (default `~/.config/...`); if absent, use `${XDG_DATA_HOME:-~/.local/share}/comfyui-workflow-mcp/env.toml` and `.../workflows`. A user `config.toml` overrides built-in defaults. `env.toml` lists hosts as `[[hosts]]` with exact `name`, `description`, and `base_url`; a user `env.toml` replaces the built-in host list, while a missing file uses the built-in `local` host at `http://127.0.0.1:8188`. Do not rewrite unrelated settings.

### Remote exploration (read-only)

Use the configured `base_url` from `env.toml` (scheme `http` or `https`, no query/fragment; preserve any path prefix when resolving API paths):

- `GET system_stats` — check reachability and ComfyUI version.
- `GET object_info` or `GET object_info/{node_class}` — inspect exact node classes and input names/types/defaults/constraints; do not rely on memory or UI labels.
- `GET queue` / `GET history` — read-only state checks when needed.
- Never call `POST /prompt`, `/upload/image`, or other mutating endpoints to explore.

The exported API-format JSON maps node IDs to objects:

```json
{
  "10": { "class_type": "CLIPTextEncode", "inputs": { "text": "placeholder prompt" } }
}
```

Inspect the actual JSON the user provides; verify node classes and input keys with `object_info` when needed, keep links as arrays `[node_id, output_index]`, and target only scalar leaves—not link arrays or objects.

## 2. Create the workflow pair

Each workflow uses two files with the same stem:

```text
<workflows_dir>/<host>/<workflow_name>.json
<workflows_dir>/<host>/<workflow_name>.toml
```

If you have file-write permission, create or update these files directly. Otherwise, ask the user to place them under the host directory, or provide the contents for the user to save; do not write outside the configured workflows directory. The host directory must match a configured host exactly, the workflow name must be a single path component (no `/`, control characters, or leading/trailing whitespace), a flat `.json`/`.toml` directly under `workflows_dir` is invalid, hidden files are ignored, and every JSON needs a matching TOML (and vice versa). Use an existing valid pair under `<workflows_dir>/<host>/` as a structural example if available.

```toml
description = "What this workflow does; appears in list_workflows."

[params.prompt]
description = "Positive prompt."
target = ["10", "inputs", "text"]
type = "string"

[params.seed]
description = "Seed; omit to randomize."
target = ["12", "inputs", "seed"]
type = "integer"
default = "random"
range = [0, 9007199254740991]

[params.image_2]
description = "Optional second reference image."
target = ["475", "inputs", "image"]
type = "file"
default = ""

[[params.image_2.hook]]
when = "default"
remove = [["459:474", "inputs", "images.image_2"]]
set = [{ target = ["459:468", "inputs", "switch"], value = false }]
```

Manifest rules:

- Keys are strict: top-level `description` (required, non-empty) and `[params.<name>]` (optional map); each parameter accepts `target`, `type`, optional `description`, `default`, `range`, `enum`, and `hook`. Unknown keys fail with file/line errors.
- `target` is a non-empty array of non-empty string segments addressing a leaf scalar in the workflow JSON (number, string, or boolean); missing paths, arrays, objects, and null are invalid.
- `type` is `string`, `integer`, `float`, `boolean`, or `file`, and must match the JSON value at `target`. `float` accepts integer JSON numbers; `file` targets a string scalar placeholder. Omitting a `file` parameter with `default = ""` skips upload and does not clear the workflow JSON field (hooks can still modify it); non-empty defaults are local file paths uploaded before submission.
- There is no `required` field: a parameter with neither `default` nor `default = "random"` is required; either makes it optional. A default must match the type and any `range`/`enum`. `range = [min, max]` is a closed numeric interval (`integer` bounds are integers within ±`9007199254740991`); `enum` is string-only. `default = "random"` requires `range` or `enum` and is not allowed for file parameters.
- Hooks (`[[params.<name>.hook]]`) modify the workflow JSON when their `when` condition matches and require a `default`. Hook keys are strict; use `when = "default"`, which triggers when the parameter is omitted from the run input (`params`/recipe); a supplied value, even equal to the default, counts as supplied and does not trigger it. `remove` lists path-segment arrays to delete keys; `set` lists `{ target = [...], value = <scalar> }` objects. Each hook requires at least one `remove` or `set`; either key may be omitted. All hook paths must exist in the original JSON; a hook cannot touch its own parameter's target, a `set` cannot live inside its own `remove` path, and a hook cannot touch a path containing another parameter's target.

Because `default = ""` leaves the original JSON field untouched, optional files commonly pair it with a `when = "default"` hook that removes the link key and flips a switch; keep conflicting `remove`/`set` changes in separate hooks.

## 3. Validate the new workflow

1. Save both files in the host directory.
2. Call `list_workflows` for the host; the workflow should appear with its description. The server reloads workflows on every MCP call, so no restart is required. Then call `get_workflow_params` and confirm the returned schema matches the manifest.
3. If it does not appear or parameters differ, read `stderr` or `<logs_dir>/server.log` (default `${XDG_STATE_HOME:-~/.local/state}/comfyui-workflow-mcp/logs/server.log`). Invalid pairs are skipped and logged with file/line details.

Do not run an expensive workflow just to validate files: `get_workflow_params` proves the pair parsed and validated. After the structure is correct, ask the user or use `run` with minimal valid arguments only when execution is intended. Do not delete or overwrite existing workflows without user approval.
