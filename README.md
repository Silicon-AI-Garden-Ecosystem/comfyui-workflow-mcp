# comfyui-workflow-mcp

<p align="center">
  <a href="README.md"><strong>English</strong></a> |
  <a href="docs/zh-cn/README.md"><strong>简体中文</strong></a>
</p>

`comfyui-workflow-mcp` is a ComfyUI MCP (stdio) server designed to be friendly to both humans and AI agents. It exposes available ComfyUI hosts, workflows, and parameter requirements as tools so callers can inspect them before running a workflow, including uploading files, submitting jobs, waiting for completion, and downloading results. Configuration, errors, and run artifacts are kept clear and inspectable, making troubleshooting easy for humans and rule-based tool calls easy for agents.

## Available tools

| Tool | Purpose |
| --- | --- |
| `list_hosts` | List configured ComfyUI hosts |
| `list_workflows` | List workflows on a host |
| `get_workflow_params` | Show which parameters a workflow requires and their formats |
| `run` | Run a workflow and return the run directory, generated files, and errors |

## Highlights

- **Change configuration or add workflows without restarting**: The server keeps no runtime state and reloads configuration and the host list and rescans workflow directories on every call, so changes take effect on the next call (`log_level` and `paths.logs_dir` require a restart).
- **Clear, one-shot parameter validation**: Every parameter maps to an exact value in the workflow JSON instead of relying on fragile or duplicated node titles. Missing parameters, unknown parameters, and type/range/enum errors are all returned at once; failed validation does not create an empty directory first.
- **Complete, inspectable run records**: After parameter validation and local file preparation, each run is placed in its own timestamped directory containing the effective input snapshot `recipe.json`, the parsed `workflow.json` that is actually submitted, and the output files. Within a single run, identical files are uploaded only once, and output files are numbered in order.
- **Friendly to both humans and agents**: Tools have focused responsibilities and clear result structures; `run` returns `output_dir`, the files actually present in `files`, and `errors`, omitting empty fields and never listing files that failed to download.
- **Controllable network operations**: Each run shares one overall timeout from upload through polling and download. Upload, polling, and download stages retry retryable transient transport/HTTP errors up to 4 attempts; submission and responses already parsed into a JSON error body are not retried. ComfyUI error content is preserved as much as possible (JSON errors are formatted, while non-JSON HTTP responses are capped at 500 bytes) for easier diagnosis.
- **Parameter reuse**: Pass a JSON template via `recipe_file`, or reuse a previous run's `recipe.json` and change only the necessary parameters; merged values are still validated against the workflow.
- **Clear logs for troubleshooting**: stdout carries only MCP protocol messages, while logs are written to both stderr and `<logs_dir>/server.log`; configuration or workflow errors include filenames and line numbers. Nix flake and Home Manager are supported.

## Installation

Currently, only Nix environments are supported (installed via a Nix flake or the Home Manager module); no other installation method is provided yet.

### Nix flake (Home Manager)

The project provides `packages`, `apps`, `overlays.default`, and `homeModules.default`. First add the `comfyui-workflow-mcp` input to your flake's `inputs`:

```nix
inputs = {
  comfyui-workflow-mcp.url = "github:Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp";
};
```

Then enable it in your Home Manager module:

```nix
{
  imports = [ inputs.comfyui-workflow-mcp.homeModules.default ];

  nixpkgs.overlays = [ inputs.comfyui-workflow-mcp.overlays.default ];

  programs.comfyui-workflow-mcp = {
    enable = true;
    settings = {
      log_level = "info";
      paths = {
        env_file = "/run/secrets/comfyui-workflow-mcp.toml";
      };
      timings = {
        timeout_seconds = 300;
        poll_interval_ms = 1000;
      };
    };
  };
}
```

Notes:

- The module reads `comfyui-workflow-mcp` from `pkgs` by default. If the current `pkgs` does not apply this project's overlay, either set `nixpkgs.overlays = [ inputs.comfyui-workflow-mcp.overlays.default ]` as in the example above, or skip the overlay and set
  `programs.comfyui-workflow-mcp.package = inputs.comfyui-workflow-mcp.packages.<system>.default;` directly (`<system>` must be replaced with the current system, such as `x86_64-linux`). With standalone Home Manager, you can also apply the overlay via `pkgs = import nixpkgs { overlays = [ ... ]; }`.
- `settings` is written to `$XDG_CONFIG_HOME/comfyui-workflow-mcp/config.toml`; when `settings = {}`, the file is not created and the server uses built-in defaults directly.
- Once enabled, `comfyui-workflow-mcp` appears in the `bin/` directory of the Home Manager profile.
- You can also start the server with `nix run github:Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp`; it communicates with MCP clients over stdio, so running it directly in a terminal only waits for protocol input and it should be configured in an MCP client. Supported systems are currently `x86_64-linux`, `aarch64-linux`, and `aarch64-darwin`.

### Configuring an MCP client

The server communicates with clients over stdio and accepts no command-line arguments. Point the client's launch command at the installed `comfyui-workflow-mcp` binary:

```json
{
  "mcpServers": {
    "comfyui-workflow-mcp": {
      "command": "/home/you/.nix-profile/bin/comfyui-workflow-mcp"
    }
  }
}
```

The example path `/home/you/.nix-profile/bin/comfyui-workflow-mcp` is common for standalone Home Manager; use the actual path reported by `which comfyui-workflow-mcp` after installation. NixOS with Home Manager typically installs it in the system profile.

MCP client configuration formats vary slightly; consult your client's documentation. The client uses stdout as the JSON-RPC channel, while stderr carries runtime logs.

## Configuration

The server stores configuration, the host list, workflows, the output root, and logs under XDG directories by default, and each location can be customized: the main configuration is `config.toml`, ComfyUI hosts are listed in `env.toml`, and workflows live under `<workflows_dir>/<host>/`.

For default paths and details on `config.toml`, `env.toml`, workflow and hook configuration, `recipe_file`, run artifacts, and troubleshooting, see [Configuration and operations](docs/en-us/config.md).

## Skill for agents

The project includes a [comfyui-workflow-mcp skill](.agents/skills/comfyui-workflow-mcp/SKILL.md), and we recommend installing it in your agent. Once installed, the agent can query, run, and add workflows more accurately when using this MCP, reducing repeated trial and error while improving success rates and overall efficiency.

You can install it with the `skills` CLI (`-g` installs it at the user level for all projects):

```bash
npx skills add -g Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp
```

You can also copy or link `.agents/skills/comfyui-workflow-mcp` into your agent's skills directory.
