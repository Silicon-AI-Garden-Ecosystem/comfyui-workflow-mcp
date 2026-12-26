# Recipes: Reusable Run Inputs

## Reuse a previous run

`output_dir/recipe.json` contains:

- `host_name` and `workflow_name`
- merged `params` (local file paths are retained, not uploaded names)
- effective `output_path` root
- effective `timeout_seconds`

It does not contain manifest defaults, random draws, hook edits, or uploaded names; those are in the same directory's `workflow.json`.

Pass that file as `recipe_file` and supply only what changes:

```json
{
  "recipe_file": "/abs/path/to/output_dir/recipe.json",
  "params": { "prompt": "a new prompt" }
}
```

- Top-level precedence: explicit `run` arguments > recipe fields > configured defaults. Explicit `params` override matching recipe params; object values merge recursively, while arrays and scalars replace the recipe value. An empty object keeps the existing object; `null` is invalid anywhere in a recipe and is not a delete.
- A key present in the recipe counts as supplied. Keys absent from both explicit arguments and the recipe stay omitted, so manifest defaults, random draws, and `when = "default"` hooks apply again.
- A randomized seed is not stored in `recipe.json`; to reproduce a run, read the integer seed from that run's `workflow.json` and add it to explicit `params` or a custom recipe.
- To stop supplying a recipe key (for example an optional file path), use a recipe without that key or omit `recipe_file` and pass explicit `params`; there is no delete sentinel.
- File paths remain local to the server machine and must still exist at that path on the next run; changed file contents are uploaded again. Recipes are portable across machines only when those paths and host/workflow names exist there.

## Write a custom recipe

If you have file-write permission, write the JSON file; otherwise ask the user to create or provide it.

```json
{
  "host_name": "<host_name>",
  "workflow_name": "<workflow_name>",
  "params": {
    "prompt": "a red apple on a wooden table"
  },
  "output_path": "~/comfy-output",
  "timeout_seconds": 300
}
```

Rules:

- A recipe must be a UTF-8 JSON object, no larger than 1 MiB, at an absolute path or under `~/`.
- Allowed top-level keys are exactly `host_name`, `workflow_name`, `params`, `output_path`, and `timeout_seconds`. All are optional in the file, but the merged run still needs `host_name` and `workflow_name` from either the recipe or explicit arguments.
- Do not include unknown keys or a nested `recipe_file`.
- `params` must be an object; `output_path` and `timeout_seconds` follow the `run` argument rules.
- The merged result is validated against the workflow schema after recipe and explicit arguments are combined.

## Recipe errors

Check the recipe path and format rules above. Do not pass a run's `workflow.json` as `recipe_file`; it is the resolved prompt graph, not the recipe schema.
