---
name: comfyui-workflow-mcp
description: Use comfyui-workflow-mcp to discover or run ComfyUI workflows. Use when you need to call ComfyUI to generate or edit images/audio/video, or add/debug workflows.
---

# ComfyUI Workflow MCP

## Execution workflow

1. **Discover a host** — call `list_hosts()`.
   - Host names are exact and case-sensitive. Use only names returned by the tool.
   - If no host matches the request, ask the user which host to use; do not guess.
2. **Discover a workflow** — call `list_workflows({ host_name })`.
   - Use only workflow names returned for that host.
3. **Read the parameter schema** — call `get_workflow_params({ host_name, workflow_name })`.
   - The result is a map from parameter name to schema. Read it before calling `run`; never assume parameter names from another workflow.
   - Schema fields:
     - `required: true`: the parameter must be supplied.
     - `optional: true`: the parameter may be omitted; omission uses the manifest's omitted-value behavior.
     - `default`: value used when omitted; an explicit value overrides it.
     - `range`: closed numeric interval `[min, max]`.
     - `enum`: allowed string values.
     - `type`: `string`, `integer`, `float`, `boolean`, or `file`.
     - `description`: parameter meaning and constraints from the workflow author.
4. **Build valid arguments**:
   - Omit optional parameters unless an override is needed. In particular, omit a random seed to randomize it; never pass a string such as `"random"`.
   - To pin a random seed, pass an integer within its `range` (including `0`).
   - For `file` parameters, pass an absolute path or a path starting with `~/` to an existing regular file with an extension. Pass only the path; do not read or encode the file contents yourself.
   - `output_path` is an optional output root (absolute or `~/`), not the final run directory. It must be non-empty; the server creates it if missing and creates a timestamped run directory under it.
   - `timeout_seconds` must be a positive integer.
   - To avoid repeating stable arguments or to iterate on a previous run, consider `recipe_file`: an optional JSON file you can write yourself or reuse from an earlier run's `output_dir/recipe.json`. A run writes its effective inputs to `output_dir/recipe.json` once the run directory is created. For a simple one-off call, explicit arguments are usually clearer.
5. **Run the workflow** — call `run(...)`:

   ```json
   {
     "host_name": "<host_name>",
     "workflow_name": "<workflow_name>",
     "params": {
       "prompt": "a red apple on a wooden table"
     }
   }
   ```

   Pass only keys listed by `get_workflow_params`; unknown keys are rejected.

6. **Check the `run` result**:
   - Success: `isError` is false and `structuredContent.output_dir` is present. `structuredContent.files` is the authoritative list of files in that directory.
   - Failure: `isError` is true and `structuredContent.errors` contains one or more messages.
   - Treat `isError` as the success/failure signal.

## Errors and recovery

- Preflight failures return errors without creating a run directory or submitting to ComfyUI. Read every entry in `errors` and fix all of them before retrying with the corrected call.
- Do not retry an identical failing call.
- Partial failures may still return `output_dir` and existing `files`; do not delete them or rerun unless the user asks.

## References

- [Recipes: Reusable Run Inputs](./references/recipes.md): read before using `recipe_file`, writing or editing a recipe, or diagnosing recipe behavior.
- [Exploring ComfyUI and Adding Workflows](./references/adding-workflows.md): read before adding, importing, exploring, or debugging a workflow, or when no existing workflow fits.
