# Assay

**代码未动，效果先行。** 基于 Rust 单二进制与 React 19（`@yiminlab/voyage` GitHub 主题）构建的 LLM 请求回放、后台零阻塞中文 Diff 审阅与多轮工具续接工作台，原生支持 MCP App 侧栏嵌入。

[![CI 状态](https://github.com/yiminspace/assay/actions/workflows/ci.yml/badge.svg?branch=main&event=push)](https://github.com/yiminspace/assay/actions/workflows/ci.yml?query=branch%3Amain+event%3Apush)
[![原生 Rust](https://img.shields.io/badge/Rust-native-2563eb)](Cargo.toml)
[![MCP App](https://img.shields.io/badge/MCP-Native%20App-3fb950)](crates/assay-server/src/mcp.rs)
[![MIT 协议](https://img.shields.io/badge/license-MIT-green)](LICENSE)

[官网](https://yiminspace.github.io/assay/zh.html) · [快速开始](#quickstart) · [整体架构](#architecture) · [MCP App 插件](#mcp-app) · [多轮工具续接](#continuation) · [外部配置契约](#providers) · [English](README.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/gui-diff-light.png">
  <img src="site/assets/gui-diff-dark.png" alt="Assay 宽屏双语 Prompt 与工具 Schema Diff 审阅工作台（Voyage GitHub 主题）">
</picture>

## 核心特性

- **单二进制共享内核**：CLI（`assay`）、本地浏览器 HTTP/SSE 工作台（`assay gui`）与原生 stdio MCP App 服务（`assay mcp`）编译为同一可执行文件，共享 Rust 核心逻辑与 SQLite WAL 存储。
- **原生 MCP App（零 `iframe` 代理）**：直接嵌入 Antigravity 等 MCP Apps 宿主侧栏，支持按对话（`conversation_id`）隔离实验标签、自动同步明暗主题，并支持在多处 Diff 左侧点击 `+` 累积批注，经 `updateModelContext` 批量回流至当前对话上下文。
- **后台零阻塞预热翻译**：创建 Candidate 立刻落库返回，后台独立 worker 仅异步翻译变更 hunk 并按内容哈希缓存至 SQLite，既不阻塞主任务，又保证打开侧栏即可秒看译文。
- **纯净的多轮工具续接**：纯回放、不代执行带副作用的真实业务工具，原生兼容 OpenAI Responses 与 Chat Completions，以 `parent_run_id` 链式记录任意多轮轨迹并支持显式断言。
- **彻底解耦的 Provider 契约**：仓库零私有域名与明文凭证硬编码。通过本机 `~/.config/assay/config.toml` 的外部命令契约自由对接任意线上日志平台、动态推理目标与翻译模型（示例见 [examples/config.example.toml](examples/config.example.toml)）。

<a id="architecture"></a>

## 整体架构

Assay 采用**「共享内核 + 单二进制 + 三种运行形态」**架构。同一套 React 19 前端在构建期产出两个包，直接嵌入 Rust 二进制：

```text
                ┌──────────────────┐
                │   apps/assay     │  统一二进制入口（CLI / HTTP+SSE / MCP stdio / 后台翻译 worker）
                └────────┬─────────┘
                         │
        ┌────────────────┼────────────────┐
        ▼                ▼                ▼
  assay-replay    assay-translate    assay-server
 (LLM 回放/续接)   (异步 hunk 翻译)   (HTTP/SSE + MCP)
        │                │            ▲         ▲
        └────────┬───────┘            │         │ 编译期嵌入
                 ▼                    │         │
            assay-store          web/dist   web/dist-mcp
          (SQLite WAL 持久化)    (普通 SPA)  (单文件 MCP App)
                 │
                 ▼
            assay-core
   (数据模型、Diff、断言、配置解析)
```

| 层级 | 路径 | 职责说明 |
| --- | --- | --- |
| 领域核心 | [crates/assay-core](crates/assay-core/src/lib.rs) | 实验/候选/场景/运行/评论模型、Prompt 与多行工具 Schema Diff（含 `parent_id` 继承链）、断言校验及 `config.toml` 配置模型。 |
| 持久化 | [crates/assay-store](crates/assay-store/src/lib.rs) | 基于 SQLite WAL 存储实验、会话钉选关系、运行快照、行内评论与按内容哈希缓存的译文。 |
| 回放引擎 | [crates/assay-replay](crates/assay-replay/src/lib.rs) | 兼容 Responses / Chat Completions 的请求回放、多轮工具续接拼装及外部日志源/目标命令调用。 |
| 异步翻译 | [crates/assay-translate](crates/assay-translate/src/lib.rs) | 非阻塞后台翻译 worker，仅翻译变更 hunk 并做质量校验与哈希缓存。 |
| 服务层 | [crates/assay-server](crates/assay-server/src/lib.rs) | 本地回环 Axum HTTP/SSE 服务（`include_dir!` 嵌入 SPA）与 stdio JSON-RPC 2.0 MCP App 服务（`include_str!` 嵌入单文件 HTML）。 |
| 前端桥接 | [web/src/lib/transport.ts](web/src/lib/transport.ts) | 统一 `AssayTransport` 抽象，按构建目标自动切换 `HttpTransport`（浏览器）与 `McpAppTransport`（`@modelcontextprotocol/ext-apps`）。 |

<a id="mcp-app"></a>

## 原生 MCP App 插件与 Agent Skill 闭环

Assay 刻意把**重操作（写入/回放）交给 CLI**，把**可视化审阅与反馈交给 MCP App**，避免几十个工具污染模型上下文：

1. **插件注册**：在 Antigravity / MCP Apps 客户端的 `mcp_config.json` 中注册 stdio 服务：
   ```json
   {
     "mcpServers": {
       "assay": {
         "command": "assay",
         "args": ["mcp"]
       }
     }
   }
   ```
2. **协议分层（[crates/assay-server/src/mcp.rs](crates/assay-server/src/mcp.rs)）**：
   - **UI 资源**：通过 `resources/read` 暴露 `ui://assay/app.html`（`mimeType: "text/html;profile=mcp-app"`），返回编译期嵌入的单文件 HTML（`web/dist-mcp/index.html`），零外部依赖。
   - **仅 1 个面向模型的工具**：`open_assay(experiment_id, conversation_id, tab)` 负责将实验钉选至当前对话、剥离初始载荷中的大体积原始请求/响应体，并声明 `com.google.antigravity/ui` 入口（`aux_pane` 右侧栏与 `global` 全局视图）。
   - **7 个仅 App 内部工具（`_meta.ui.visibility: ["app"]`）**：`assay_get_state`、`assay_get_experiment`、`assay_get_run`、`assay_retry_translation`、`assay_save_review`、`assay_delete_review`、`assay_unpin_experiment` 仅供侧栏前端直接读写本地 SQLite，不暴露给模型。
3. **与 Agent Skill 的 4 步闭环（[skills/assay/SKILL.zh-CN.md](skills/assay/SKILL.zh-CN.md)）**：
   - **第 1 步**：Agent 在终端执行 `assay import` / `assay candidate create` / `assay run` 写入 SQLite（后台自动异步翻译）。
   - **第 2 步**：Agent 调用 `open_assay(experiment_id, conversation_id)` 将实验绑定至当前对话并自动拉起右侧栏。
   - **第 3 步**：你在侧栏查看中英对照 Diff，在任意改动块左侧点击 `+` 写下行内审阅评论。
   - **第 4 步**：多条评论经 `app.updateModelContext(...)` 批量累积至当前对话上下文（含实验 ID、候选、块定位与中英文原文引用），下一轮只需一句话让 Agent 按评论迭代即可。

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/mcp-panel-light.png">
  <img src="site/assets/mcp-panel-dark.png" width="390" alt="Assay 窄屏 MCP App 侧栏视图，展示中文字级高亮 Diff 与行内批注">
</picture>

<a id="continuation"></a>

## 多轮工具续接原理

Assay 坚持**纯回放、不代执行真实业务工具**（模型返回的 `tool_call` 仅作为回放证据记录）。当需要验证拿到工具回执后模型下一轮的行为时，执行 `assay continue`：

```bash
assay continue <exp_id> <parent_run_id> \
  --tool-results results.json \
  [--context-patch patch.json] \
  --rationale "tool_result: total=$680.00, delivered=12d ago" \
  --assert-tool-called request_manager_approval \
  --assert-tool-not-called issue_refund
```

核心逻辑位于 `build_continuation_request`（[crates/assay-replay/src/lib.rs](crates/assay-replay/src/lib.rs)）：

- **Responses API**：将父轮 `parent_response.output` 与本次工具回执（自动规范化为 `type: "function_call_output"`）无损追加至 `request.input` 末尾。
- **Chat Completions API**：将父轮 `parent_response.choices[0].message` 与本次工具回执（`role: "tool"`）追加至 `request.messages` 末尾。
- **可选 `--context-patch`**：将指定 JSON 顶层字段覆盖合并到新一轮请求体（例如调整 `temperature`、`tool_choice` 或动态上下文）。
- **任意深度链式续接**：每轮续接均作为完整 `RunRecord` 以 `parent_run_id` 关联落库，在 Runs 视图中通过**二维「场景 × 候选」通过率矩阵表**与**可点击的 Turn 1 → Turn 2 → Turn 3 时间线**直观呈现。

<picture>
  <source media="(prefers-color-scheme: light)" srcset="site/assets/gui-runs-light.png">
  <img src="site/assets/gui-runs-dark.png" alt="Assay 运行记录视图：场景×候选通过率矩阵与 3 轮可点击工具续接时间线">
</picture>

<a id="providers"></a>

## 解耦的外部日志源与目标配置契约

Assay 通过用户本机的 `~/.config/assay/config.toml` 接入外部日志系统、动态推理网关与翻译模型（完整示例见 [examples/config.example.toml](examples/config.example.toml)）。凭证仅通过 `api_key_env` 或 `credential_command` 动态获取，绝不保存明文密钥。

```toml
[sources.custom-logs]
url_patterns = ["https://logs.example.com/*"]
fetch_command = ["my-log-cli", "get", "{ref}", "--profile", "{profile}", "--format", "json"]
link_command = ["my-log-cli", "link", "--profile", "{profile}", "--log-id", "{log_id}"]
session_link_command = ["my-log-cli", "link", "--profile", "{profile}", "--session", "{session_id}"]
session_header = "x-trace-session-id"
default_replay_session_id = "00000000-0000-4000-8000-000000000000"

[targets.dynamic-dev]
# 输出 JSON：{"base_url": "...", "api_key": "...", "headers": {...}}
resolve_command = ["/usr/local/bin/my-env-helper", "resolve", "--env", "dev", "--json"]
observe_source = "custom-logs"
observe_profile = "dev"
timeout_seconds = 120
```

联动链路如下：
1. 执行 `assay import <日志URL或ID>` 时，自动按 `url_patterns`（或默认源）命中 `[sources.*]`，调用 `fetch_command` 拉取 JSON 并规范化入库。
2. 执行 `assay run <exp_id> --target dynamic-dev` 时，调用 `resolve_command` 获取最新地址与凭证，按 `observe_source` 自动注入 `session_header` 将回放流量归集至独立 replay session，并在回放后调用 `link_command` / `session_link_command` 生成可点击的 `observer_url` 存库展示。

<a id="quickstart"></a>

## 快速开始

在 macOS 或 Linux（`arm64` / `x86_64`）上一行安装原生单二进制（无需本地 Rust 或 Node.js 工具链）：

```sh
curl -fsSL https://yiminspace.github.io/assay/install.sh | sh
```

安装器会将 `assay` 安装到 `~/.local/bin`，并支持通过 `assay update` 从 GitHub Releases 自动或手动升级。指定版本、校验和及自动发布说明见 [docs/install.md](docs/install.md)。

如需从源码构建安装：

```bash
make install-web && make build
make check
make install
```

### 常用命令

```bash
# 轻量一次性重放（本地 JSON 或已配置的外部日志源）
assay replay request.json --target openai --body-set temperature=0 --dry-run

# 导入基线请求并绑定当前对话
assay import request.json --title "优化退款策略提示词" --conversation-id <id>

# 基于上一候选创建链式候选版本（自动触发后台非阻塞翻译）
assay candidate create <exp_id> --parent <v1_id> --label v2 \
  --instructions-file prompt.txt --rationale "退款前强制先查单"

# 执行对照回放与多轮工具回执续接
assay run <exp_id> --candidate v2 --target openai
assay continue <exp_id> <run_id> --tool-results results.json --context-patch patch.json

# 启动本地浏览器工作台或原生 stdio MCP 服务
assay gui
assay mcp
```

### 本地交互式演示与开发调试

```bash
# 使用丰富的合成演示数据启动本地 assay gui（含 3 个实验、矩阵与 3 轮续接链）
python3 scripts/site_screenshots.py --serve

# 运行 Playwright 浏览器、视觉几何与 MCP App 桥接验证
make test-browser

# 开发 UI 时免重编 Rust，直接热指单文件 MCP App HTML
ASSAY_MCP_APP_HTML="$PWD/web/dist-mcp/index.html" assay mcp
```

## Agent Skill

仓库自带零私有耦合的中英文通用 Skill：[skills/assay/SKILL.zh-CN.md](skills/assay/SKILL.zh-CN.md) / [skills/assay/SKILL.md](skills/assay/SKILL.md)。

## 开源协议

[MIT](LICENSE)
