# comfyui-workflow-mcp

<p align="center">
  <a href="../../README.md"><strong>English</strong></a> |
  <a href="README.md"><strong>简体中文</strong></a>
</p>

`comfyui-workflow-mcp` 是一个对人类和 AI agent 都友好的 ComfyUI MCP（stdio）服务器。它把可用的 ComfyUI 主机、工作流和参数要求暴露成工具，调用方可以先查询再运行，并完成上传、提交、等待和结果下载。配置、报错和产物都尽量做得清楚可查，既方便人类排查维护，也方便 agent 按规则调用。

## 提供的工具

| 工具 | 用途 |
| --- | --- |
| `list_hosts` | 列出已配置的 ComfyUI 主机 |
| `list_workflows` | 列出某个主机上的工作流 |
| `get_workflow_params` | 查看某个工作流需要填写哪些参数、格式是什么 |
| `run` | 运行工作流，返回运行目录、实际生成的文件和错误信息 |

## 项目优势

- **改配置、加工作流不用重启**：服务器不保存运行状态，每次调用都会重新读取配置、主机列表并扫描工作流目录，修改后下一次调用就能生效（`log_level` 和 `paths.logs_dir` 需要重启）。
- **参数校验清楚、一次到位**：每个参数都精确对应 workflow JSON 里的一个值，不依赖容易重复的节点标题；缺参、未知参数、类型/范围/枚举错误会一次全部返回，校验不通过时不会先创建一个空目录。
- **运行记录完整可查**：通过参数校验和本地文件准备后，运行会放进单独的时间戳目录，里面保存有效的输入快照 `recipe.json`、解析后真正提交的 `workflow.json` 和输出文件；同一次运行中，相同内容的文件只上传一次，输出文件按顺序命名。
- **对人类和 agent 都友好**：工具职责单一，结果结构清楚；`run` 返回 `output_dir`、实际存在的 `files` 和 `errors`，没有内容的字段会省略，不会把没下载成功的文件列出来。
- **网络操作可控**：一次运行从上传、提交、轮询到下载共用一个总超时；上传、轮询、下载等阶段会对可重试的传输/HTTP 瞬时错误最多尝试 4 次（提交阶段及已解析为 JSON 错误体的响应不重试）；ComfyUI 返回的错误内容会尽量保留（JSON 错误会格式化展示，非 JSON HTTP 响应最多保留 500 字节），方便定位。
- **支持复用参数**：可以用 `recipe_file` 传入一个 JSON 模板，也可以直接复用上次运行生成的 `recipe.json`，只改动需要变化的参数；合并后仍会按工作流要求校验。
- **日志清楚，方便排障**：stdout 只输出 MCP 协议消息，日志同时写到 stderr 和 `<logs_dir>/server.log`；配置或工作流写错时会带文件名和行号；支持 Nix flake 与 Home Manager。

## 安装

目前仅支持 Nix 环境（通过 Nix flake 安装，或使用 Home Manager 模块），暂不提供其他安装方式。

### Nix flake（Home Manager）

项目提供 `packages`、`apps`、`overlays.default` 和 `homeModules.default`。先在 flake 的 `inputs` 中引入 `comfyui-workflow-mcp`：

```nix
inputs = {
  comfyui-workflow-mcp.url = "github:Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp";
};
```

然后在 Home Manager 模块里启用：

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

说明：

- 模块默认从 `pkgs` 读取 `comfyui-workflow-mcp`；如果当前 `pkgs` 没有应用本项目 overlay，需要像上面的示例那样设置 `nixpkgs.overlays = [ inputs.comfyui-workflow-mcp.overlays.default ]`，或者不引入 overlay，直接指定
  `programs.comfyui-workflow-mcp.package = inputs.comfyui-workflow-mcp.packages.<system>.default;`（`<system>` 需替换为当前系统，如 `x86_64-linux`）。使用 standalone Home Manager 时，也可以通过 `pkgs = import nixpkgs { overlays = [ ... ]; }` 引入 overlay。
- `settings` 会写入 `$XDG_CONFIG_HOME/comfyui-workflow-mcp/config.toml`；`settings = {}` 时不会生成该文件，服务器直接使用内置默认值。
- 启用后，`comfyui-workflow-mcp` 会出现在 Home Manager profile 的 `bin/` 目录中。
- 也可以用 `nix run github:Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp` 启动服务器；它通过 stdio 与 MCP 客户端通信，直接在终端运行只会等待协议输入，需要配置到 MCP 客户端中使用。目前支持 `x86_64-linux`、`aarch64-linux` 和 `aarch64-darwin`。

### 配置 MCP 客户端

服务器通过 stdio 和客户端通信，不接受命令行参数。在客户端配置里把启动命令指向安装好的 `comfyui-workflow-mcp` 即可：

```json
{
  "mcpServers": {
    "comfyui-workflow-mcp": {
      "command": "/home/you/.nix-profile/bin/comfyui-workflow-mcp"
    }
  }
}
```

示例中的 `/home/you/.nix-profile/bin/comfyui-workflow-mcp` 是 standalone Home Manager 的常见路径；实际路径以安装后 `which comfyui-workflow-mcp` 的输出为准，NixOS + Home Manager 通常在系统 profile 中。

不同 MCP 客户端的配置格式可能略有不同，请以客户端文档为准。客户端会把 stdout 当作 JSON-RPC 通信通道，stderr 里是运行日志。

## 配置

服务器默认把配置、主机列表、工作流、输出根目录和日志放在 XDG 目录下，也都可以按需修改：主配置是 `config.toml`，ComfyUI 主机列在 `env.toml`，工作流按 `<workflows_dir>/<host>/` 存放。

默认路径、`config.toml` 和 `env.toml` 的写法、工作流与 hook 配置、`recipe_file`、运行产物以及日志排查，请见 [配置与运维](config.md)。

## 给 agent 的 skill

项目附带一个 [comfyui-workflow-mcp skill](../../.agents/skills/comfyui-workflow-mcp/SKILL.md)，推荐安装到你的 agent 中。安装后，agent 调用本 MCP 时能更准确地完成查询、运行和新增工作流等操作，减少反复试错，提高成功率和整体使用效率。

可以使用 `skills` CLI 安装（`-g` 表示安装到用户级，供所有项目使用）：

```bash
npx skills add -g Silicon-AI-Garden-Ecosystem/comfyui-workflow-mcp
```

也可以将 `.agents/skills/comfyui-workflow-mcp` 复制或链接到 agent 的 skills 目录。
