# Assay

[English README](README.md)

**Assay** 是一个基于 Rust 单二进制与 React 19（`@yiminlab/voyage`）构建的本地 LLM 请求回放、Prompt Diff 审阅（支持后台零阻塞翻译）与运行记录工作台，同时原生支持 MCP App 侧栏嵌入。

## 核心特性

- **单二进制共享内核**：CLI（`assay`）、本地浏览器 HTTP/SSE 工作台（`assay gui`）与原生 stdio MCP App 服务（`assay mcp`）共享同一套 Rust 内核与 SQLite WAL 存储。
- **原生 MCP App（零 `iframe` 代理）**：直接嵌入 Antigravity 等 MCP Apps 宿主侧栏，支持按对话（`conversation_id`）隔离实验标签、自动同步明暗主题，并支持通过左侧 `+` 按钮对多处 Diff 改动累积批注后，经 `updateModelContext` 一键「加入对话」。
- **窄屏优先极简审阅界面**：`< 640px` 侧栏宽度下自动进入聚焦模式——单行极简顶栏 + Prompt 与工具 Schema 统一分块的中文字级 Diff（默认同时展示英文原文，支持逐块说明与源码链接）+ 顶部紧凑可滚动运行区（场景×候选矩阵在上、批次列表在下）与自动定位到「本次回放输出」的实时结果。
- **后台零阻塞预热翻译**：创建 Candidate 时立即落库返回，后台异步仅翻译变更 hunk 并按内容哈希缓存至 SQLite，既不拖累主任务，又保证打开侧栏即可秒看译文。
- **彻底解耦的 Provider 契约**：代码零私有域名与凭证硬编码。通过本机 `~/.config/assay/config.toml` 配置外部日志源、推理目标解析器与翻译模型（示例见 [examples/config.example.toml](examples/config.example.toml)）。

## 快速开始

```bash
# 1. 安装前端依赖并构建单二进制
make install-web
make build

# 2. 运行全套验证门禁
make check

# 3. 安装至 ~/.local/bin/assay
make install
```

## 常用命令

```bash
# 轻量一次性重放（本地 JSON 或已配置的外部日志源）
assay replay request.json --target openai --body-set temperature=0 --dry-run

# 导入基线请求建立实验
assay import request.json --title "优化工具选择提示词" --conversation-id <id>

# 创建候选版本（自动触发后台非阻塞翻译）
assay candidate create <exp_id> --label v1 --instructions-file prompt.txt --rationale "明确兜底条件"

# 执行对照回放与多轮工具回执续接
assay run <exp_id> --candidate v1 --target openai
assay continue <exp_id> <run_id> --tool-results results.json --context-patch patch.json

# 启动本地浏览器 GUI 或原生 stdio MCP 服务
assay gui
assay mcp
```

## Agent Skill

仓库自带零私有耦合的中英文通用 Skill：[skills/assay/SKILL.zh-CN.md](skills/assay/SKILL.zh-CN.md) / [skills/assay/SKILL.md](skills/assay/SKILL.md)。

## 开源协议

[MIT](LICENSE)
