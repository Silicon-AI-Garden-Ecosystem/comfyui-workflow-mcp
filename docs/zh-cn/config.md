# 配置与运维

安装完成后，可以按下面的说明配置主机、工作流、输出根目录和日志。完整的默认配置见仓库中的 [sim/config.toml](../../sim/config.toml) 和 [sim/env.toml](../../sim/env.toml)。

## 默认路径

如果没有设置 `XDG_*` 环境变量，各类文件默认放在：

| 用途 | 默认路径 |
| --- | --- |
| 主配置 | `${XDG_CONFIG_HOME:-~/.config}/comfyui-workflow-mcp/config.toml` |
| 主机列表 | `${XDG_DATA_HOME:-~/.local/share}/comfyui-workflow-mcp/env.toml` |
| 工作流目录 | `${XDG_DATA_HOME:-~/.local/share}/comfyui-workflow-mcp/workflows` |
| 输出根目录 | `${XDG_CACHE_HOME:-~/.cache}/comfyui-workflow-mcp/output` |
| 日志目录 | `${XDG_STATE_HOME:-~/.local/state}/comfyui-workflow-mcp/logs` |

主配置和 `env.toml` 允许不存在；不存在时会使用内置默认值（例如默认连接本机的 `http://127.0.0.1:8188`）。

## 主配置 `config.toml`

`config.toml` 只需要写想修改的项，其余部分会沿用内置默认值；嵌套配置会按层合并。路径支持：

- `${变量名}` 和 `${变量名:-默认值}`；
- `~/` 开头的路径；
- 相对路径：相对于声明这个配置项的 `config.toml` 所在目录解析。

未定义的环境变量、未知配置项或类型错误都会直接报错。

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

- `[descriptions]` 用来定制展示给 agent 的工具/参数说明和下一步提示；`[messages]` 用来定制校验和运行错误的文案模板。完整键名以 `sim/config.toml` 为准。
- `timeout_seconds` 是一次运行的总时限，覆盖上传、提交、轮询和下载；`run` 调用里的 `timeout_seconds` 可以覆盖它，但必须是大于 0 的整数。
- 配置、主机列表和工作流会在每次工具调用时重新读取；`log_level` 和 `paths.logs_dir` 只在程序启动时生效，修改后需要重启。

## 主机列表 `env.toml`

没有 `env.toml` 时，默认只有一个名为 `local` 的主机，地址是 `http://127.0.0.1:8188`。一旦创建了 `env.toml`，程序就只使用文件里的主机，不会自动附加内置的 `local`。

```toml
[[hosts]]
name = "local"
description = "本机 ComfyUI"
base_url = "http://127.0.0.1:8188"
```

- `name` 会用作目录名，必须是单个路径名称且不能重复；空名、`.`、`..`、`/`、NUL/控制字符、首尾空白以及超过 255 字节的名称都会被拒绝。
- `description` 必填，会显示在 `list_hosts` 的结果里。
- `base_url` 只支持 `http` 或 `https`，不能带 `?query` 或 `#fragment`；可以带路径前缀，末尾无论是否有 `/` 都会规范化为保留一个尾部 `/`。
- 三个字段都必填；未知字段会报错，主机名区分大小写。

## 工作流

工作流按主机分目录存放，每个工作流由一对同名文件组成：

```text
<workflows_dir>/<host>/<workflow_name>.json   # ComfyUI API 格式的 workflow JSON
<workflows_dir>/<host>/<workflow_name>.toml   # 描述和参数配置
```

- 建议从 ComfyUI 网页端使用「导出（API）」得到 workflow JSON：API 格式的节点和输入结构更直观，后续编写 `.toml` 会更方便。拿到 JSON 后补一份同名 `.toml` 即可。
- `.toml` 必须有非空的 `description`，用 `[params.<name>]` 声明参数。`target` 精确指向 workflow JSON 中某个可填写的值，`type` 可以是 `string`、`integer`、`float`、`boolean` 或 `file`，还可以使用 `default`、`range`、`enum`、`default = "random"` 和 `hook`。
- 没有 `default` 且不是 `default = "random"` 的参数是必填项；`default = "random"` 需要配合 `range`（数值）或 `enum`（字符串），调用方省略该参数时每次重新随机。
- `file` 参数可以写空字符串 `default = ""`：省略该参数时不上传文件，参数本身也不会改写 workflow JSON 中对应字段的现有值；通常需要配合 `when = "default"` 的 hook 删除字段或修改连线/开关。
- 两个文件必须成对出现。写错的工作流会记录到日志并从可用列表中跳过，不会影响其他工作流。

## 可复用参数 `recipe_file`

`run` 支持传入一个可选的 JSON 文件 `recipe_file`，用来保存常用参数，避免每次都重复填写。

### 文件怎么写

允许的顶层字段只有 `host_name`、`workflow_name`、`params`、`output_path`、`timeout_seconds`：

- 不允许未知字段，也不允许在 recipe 里再嵌套 `recipe_file`；显式写 `null` 会按类型错误处理。
- `recipe_file` 的路径必须是绝对路径或以 `~/` 开头；文件必须是 UTF-8 编码的 JSON 对象、普通文件，且不超过 1 MiB。

### 优先级与合并规则

- 优先级从高到低是：本次 `run` 的显式参数 > recipe 中的字段 > 配置默认值。
- `params` 两边都是对象时会递归合并；数组和标量由显式参数整体替换。
- 合并完成后，再按工作流定义校验参数。

### 每次运行会留下什么

创建运行目录后，无论是否使用 `recipe_file`，服务器都会把本次有效输入写进运行目录的 `recipe.json`，包括：`host_name`、`workflow_name`、合并后的 `params`（本地文件保留原路径，不记录上传后的文件名）、实际的 `output_path` 根目录和 `timeout_seconds`。

`recipe.json` 不包含工作流默认值、随机抽到的值（如 seed）、hook 修改结果或上传后的文件名，这些记录在 `workflow.json` 中。复用上次的 `recipe.json` 时，明确写出的键算作已提供，缺失的键仍然保持缺失，因此默认值、随机和 hook 会按下一次实际传入的内容重新处理。如果需要固定随机 seed，请在 recipe 或显式参数里写入整数 seed。

运行目录结构如下：

```text
<output_root>/<host>/<workflow>/<UTC YYYYMMDD-HHMMSS>[-2|-3|...]
```

同一秒内发生多次运行时会追加 `-2`、`-3` 等后缀。运行目录里通常有：

- `recipe.json`：本次有效输入的快照；
- `workflow.json`：解析后的 ComfyUI 提交内容，包含默认值、随机值、hook 修改结果和上传后的文件名；
- 输出文件：按顺序命名为 `0.<ext>`、`1.<ext>` 等；下载失败的文件会被删除，不保留半成品。

`run` 成功时返回 `structuredContent: { "output_dir": "...", "files": [...] }`，`files` 是运行目录中实际存在的文件名（`recipe.json`、`workflow.json` 排在前面，其余按名称排序）。失败时返回 `isError: true` 和 `errors: string[]`；如果运行目录已经创建，还会返回实际的 `output_dir`，目录中已有文件时也会返回 `files`（没有文件时省略该字段）。参数校验或本地文件准备失败时不会创建运行目录。运行产物不会自动清理，请按需归档或删除。

## 日志与排障

- stdout 只输出 MCP 协议消息；日志同时写到 stderr 和 `<logs_dir>/server.log`，不包含终端颜色控制符。
- 启动时会记录配置、主机和工作流扫描结果；运行中会记录提交、完成、下载文件和运行目录；加载失败的工作流会带上文件名和行号写入日志。
- 日志目录无法打开时，会退化为只写 stderr；启动时会检查输出根目录（`paths.output_dir`）是否可写，不可写则退出。
- 排查问题时优先查看 stderr 或 `<logs_dir>/server.log`。日志文件采用追加方式写入，不会自动轮转，长期运行可以配合系统日志轮转。
