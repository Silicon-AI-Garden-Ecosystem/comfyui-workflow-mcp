# Configuration and operations

After installation, the following sections describe how to configure hosts, workflows, the output root, and logs. For the full default configuration, see [sim/config.toml](../../sim/config.toml) and [sim/env.toml](../../sim/env.toml) in the repository.

## Default paths

If the `XDG_*` environment variables are not set, files are stored at the following default locations:

| Purpose | Default path |
| --- | --- |
| Main configuration | `${XDG_CONFIG_HOME:-~/.config}/comfyui-workflow-mcp/config.toml` |
| Host list | `${XDG_DATA_HOME:-~/.local/share}/comfyui-workflow-mcp/env.toml` |
| Workflow directory | `${XDG_DATA_HOME:-~/.local/share}/comfyui-workflow-mcp/workflows` |
| Output root | `${XDG_CACHE_HOME:-~/.cache}/comfyui-workflow-mcp/output` |
| Log directory | `${XDG_STATE_HOME:-~/.local/state}/comfyui-workflow-mcp/logs` |

`config.toml` and `env.toml` are optional; when absent, built-in defaults are used (for example, the server connects to the local `http://127.0.0.1:8188` by default).

## Main configuration `config.toml`

`config.toml` only needs the values you want to override; all other values use the built-in defaults. Nested settings are merged by level. Paths support:

- `${VARIABLE}` and `${VARIABLE:-default}`;
- paths starting with `~/`;
- relative paths: resolved relative to the directory containing the `config.toml` that declares the setting.

Undefined environment variables, unknown settings, and type errors fail with an error.

```toml
log_level = "info" # trace / debug / info / warn / error

[paths]
env_file = "~/.local/share/comfyui-workflow-mcp/env.toml"
logs_dir = "~/.local/state/comfyui-workflow-mcp/logs"
output_dir = "~/.cache/comfyui-workflow-mcp/output"
workflows_dir = "~/.local/share/comfyui-workflow-mcp/workflows"

[timings]
timeout_seconds = 300
poll_interval_ms = 1000
```

- `[descriptions]` customizes tool/parameter descriptions and next-step hints shown to agents; `[messages]` customizes message templates for validation and run errors. See `sim/config.toml` for the complete set of keys.
- `timeout_seconds` is the total time limit for one run, covering upload, submission, polling, and download; `timeout_seconds` in a `run` call can override it, but it must be an integer greater than 0.
- Configuration, the host list, and workflows are re-read on every tool call; `log_level` and `paths.logs_dir` only take effect at startup, so restart after changing them.

## Host list `env.toml`

If `env.toml` does not exist, there is only one default host named `local` at `http://127.0.0.1:8188`. Once `env.toml` is created, the program uses only the hosts in that file and does not automatically add the built-in `local` host.

```toml
[[hosts]]
name = "local"
description = "Local ComfyUI"
base_url = "http://127.0.0.1:8188"
```

- `name` is used as a directory name; it must be a single path component and must be unique. Empty names, `.`, `..`, `/`, NUL/control characters, leading/trailing whitespace, and names longer than 255 bytes are rejected.
- `description` is required and is shown in `list_hosts` results.
- `base_url` supports only `http` or `https` and must not include `?query` or `#fragment`. It may include a path prefix; trailing slashes are normalized to exactly one trailing `/`, whether or not the input has one.
- All three fields are required; unknown fields fail with an error, and host names are case-sensitive.

## Workflows

Workflows are stored in per-host directories, with each workflow consisting of a pair of files with the same name:

```text
<workflows_dir>/<host>/<workflow_name>.json   # ComfyUI API-format workflow JSON
<workflows_dir>/<host>/<workflow_name>.toml   # description and parameter schema
```

- We recommend exporting the workflow JSON from the ComfyUI web UI using "Export (API)": the API-format node and input structure is more intuitive and makes the `.toml` easier to write. After exporting, add a `.toml` file with the same name.
- The `.toml` file must have a non-empty `description` and declare parameters using `[params.<name>]`. `target` points precisely to a fillable value in the workflow JSON; `type` can be `string`, `integer`, `float`, `boolean`, or `file`; `default`, `range`, `enum`, `default = "random"`, and `hook` are also supported.
- Parameters without `default` that are not `default = "random"` are required. `default = "random"` requires `range` (numeric) or `enum` (string), and re-randomizes each time the caller omits the parameter.
- A `file` parameter can use the empty string `default = ""`: when omitted, no file is uploaded, and the parameter itself does not rewrite the existing value in the workflow JSON; it is usually paired with a `when = "default"` hook to remove fields or modify links or switches.
- Both files must exist as a pair. Broken workflows are logged and skipped from the available list without affecting other workflows.

## Reusable parameters `recipe_file`

`run` accepts an optional JSON file `recipe_file` for storing frequently used parameters so you do not need to repeat them every time.

### File format

The allowed top-level fields are only `host_name`, `workflow_name`, `params`, `output_path`, and `timeout_seconds`:

- Unknown fields are rejected, and `recipe_file` cannot be nested inside a recipe; an explicit `null` is treated as a type error.
- The `recipe_file` path must be absolute or start with `~/`; the file must be a regular, UTF-8-encoded JSON object no larger than 1 MiB.

### Precedence and merging

- Precedence from highest to lowest: explicit arguments in the current `run` call > fields in the recipe > configured defaults.
- When `params` is an object on both sides, objects are merged recursively; arrays and scalars are replaced entirely by the explicit argument.
- After merging, parameters are validated against the workflow definition.

### What each run leaves behind

After the run directory is created, regardless of whether `recipe_file` is used, the server writes the effective inputs for this run to `recipe.json` in the run directory, including: `host_name`, `workflow_name`, merged `params` (local files keep their original paths; uploaded filenames are not recorded), the resolved `output_path` root, and `timeout_seconds`.

`recipe.json` does not include workflow defaults, randomly selected values (such as seed), hook modifications, or uploaded filenames; these are recorded in `workflow.json`. When reusing a previous `recipe.json`, keys explicitly present count as supplied, while missing keys stay missing, so defaults, random values, and hooks are reprocessed based on what is actually passed in the next run. To pin a random seed, put an integer seed in the recipe or explicit arguments.

The run directory structure is:

```text
<output_root>/<host>/<workflow>/<UTC YYYYMMDD-HHMMSS>[-2|-3|...]
```

If multiple runs occur within the same second, suffixes such as `-2` and `-3` are appended. A run directory typically contains:

- `recipe.json`: a snapshot of the effective inputs for this run;
- `workflow.json`: the parsed ComfyUI submission payload, including defaults, random values, hook modifications, and uploaded filenames;
- output files: named sequentially `0.<ext>`, `1.<ext>`, etc.; files that fail to download are deleted, so no partial files are kept.

`run` returns `structuredContent: { "output_dir": "...", "files": [...] }` on success, where `files` lists the files actually present in the run directory (`recipe.json` and `workflow.json` come first, and the rest are sorted by name). On failure it returns `isError: true` and `errors: string[]`; if the run directory has already been created, it also returns the actual `output_dir`, and if the directory already contains files it also returns `files` (the field is omitted when there are no files). Parameter validation or local file preparation failures do not create a run directory. Run artifacts are not cleaned up automatically; archive or delete them as needed.

## Logs and troubleshooting

- stdout carries only MCP protocol messages; logs are written to both stderr and `<logs_dir>/server.log` and contain no terminal color escape codes.
- Startup logs configuration, hosts, and workflow scan results; during a run, the server logs submissions, completions, downloaded files, and the run directory; workflows that fail to load are logged with filename and line number.
- If the log directory cannot be opened, logging falls back to stderr only; at startup the output root (`paths.output_dir`) is checked for writability, and the server exits if it is not writable.
- When troubleshooting, check stderr or `<logs_dir>/server.log` first. Log files are appended and are not rotated automatically; use system log rotation for long-running deployments.
