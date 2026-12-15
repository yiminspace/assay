---
name: assay
description: 回放 LLM 请求（兼容 Responses 与 Chat Completions）、创建提示词候选并生成后台缓存的中文 Diff、执行多轮工具续接回放，并将实验直接绑定至原生 MCP App 侧栏审阅面板。
---

# Assay

所有 LLM 请求回放、Prompt 对照实验、Diff 查看与审阅均通过已安装的 `assay` CLI 完成（参数速查 `assay --help` / `assay <子命令> --help`）。

## 标准工作流

1. **轻量一次性回放**：直接从本地 JSON 或已配置的外部日志源重放：
   ```bash
   assay replay <ref_or_file> [--source <name>] [--profile <profile>] [--target <target>] \
     [--header KEY=VAL] [--metadata KEY=VAL] [--body-set PATH=VAL] [--body-del PATH] \
     [--input-text "..."] [--conversation-id <conv_id>]
   ```
   发真实请求前可先加 `--dry-run` 核对构造的请求体。

2. **结构化 Prompt 对照实验**：
   ```bash
   assay import <ref_or_file> --title "<简短中文标题>" [--conversation-id <conv_id>]
   assay candidate create <exp_id> --label v1 --instructions-file prompt.txt \
     [--target-file <path>] [--pr-url <github_pr_url>] [--hunk-file <KEY=PATH>] \
     --rationale "<简明改动理由>"
   assay scenario create <exp_id> --label s1 --assert-tool-called <tool_name>
   assay run <exp_id> --candidate baseline --target <target>
   assay run <exp_id> --candidate v1 --target <target>
   ```
   创建候选后命令会立即返回，变更 hunk 会在后台异步翻译并按哈希缓存，不阻塞主任务。当单个候选跨越多个源码文件时，可传 `--pr-url` 与可重复的 `--hunk-file`，Diff 界面会自动按文件折叠分组并生成可点击的 GitHub PR `#diff-<sha256>` 锚点链接。

3. **多轮工具续接**：
   ```bash
   assay continue <exp_id> <parent_run_id> --tool-results results.json [--context-patch patch.json] --rationale "<回执来源说明>"
   ```
   模型返回的工具调用仅作回放证据记录，不会被实际执行。

4. **绑定到当前对话侧栏（MCP App）**：
   当 `assay` MCP 服务可用时，创建或更新实验后顺手调用 `open_assay(experiment_id=<exp_id>, conversation_id=<当前对话ID>)`，自动在用户右侧栏打开并绑定至当前对话。

## 约束

- 不伪造工具回执，不将模型返回的 tool_call 表述为真实执行结果。
- 不输出或明文保存密钥；凭证仅通过 `~/.config/assay/config.toml` 的 `api_key_env` 或 `credential_command` 引用。
- Candidate 说明保持精炼（1–2 句），写清问题、预期改动与影响。
