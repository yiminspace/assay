use std::path::{Path, PathBuf};
use std::time::SystemTime;

use assay_core::{
    AdoptionStatus, AssayConfig, AssayError, AssayPaths, Result, ReviewComment, ReviewIntent,
    new_id, now_iso,
};
use assay_store::AssayStore;
use assay_translate::{queue_experiment_hunks, translate_experiment_now};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::{build_review_handoff, compact_detail_for_mcp};

pub const APP_URI: &str = "ui://assay/app.html";
static MCP_APP_HTML: &str = include_str!("../../../web/dist-mcp/index.html");

pub struct McpServer {
    store: AssayStore,
    config: AssayConfig,
    mcp_app_html_path: PathBuf,
    mcp_app_html_exe_mtime: Option<SystemTime>,
}

impl McpServer {
    pub fn new(store: AssayStore, config: AssayConfig) -> Self {
        let mcp_app_html_path = AssayPaths::resolve(None, None)
            .data_dir
            .join("mcp-app.html");
        let mcp_app_html_exe_mtime = std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        Self {
            store,
            config,
            mcp_app_html_path,
            mcp_app_html_exe_mtime,
        }
    }

    pub fn with_mcp_app_html_path(mut self, path: PathBuf) -> Self {
        self.mcp_app_html_path = path;
        self
    }

    pub fn with_mcp_app_html_exe_mtime(mut self, exe_mtime: Option<SystemTime>) -> Self {
        self.mcp_app_html_exe_mtime = exe_mtime;
        self
    }

    fn resolve_mcp_app_html(&self) -> String {
        let env_override = std::env::var("ASSAY_MCP_APP_HTML").ok();
        Self::resolve_mcp_app_html_from(
            env_override.as_deref(),
            &self.mcp_app_html_path,
            self.mcp_app_html_exe_mtime,
        )
    }

    fn resolve_mcp_app_html_from(
        env_override: Option<&str>,
        disk_path: &Path,
        exe_mtime: Option<SystemTime>,
    ) -> String {
        if let Some(override_path) = env_override.map(str::trim).filter(|p| !p.is_empty())
            && let Ok(html) = std::fs::read_to_string(override_path)
            && !html.trim().is_empty()
        {
            return html;
        }
        if let Ok(meta) = std::fs::metadata(disk_path) {
            let is_fresh = match (exe_mtime, meta.modified().ok()) {
                (Some(bin_t), Some(disk_t)) => disk_t >= bin_t,
                _ => true,
            };
            if is_fresh
                && let Ok(html) = std::fs::read_to_string(disk_path)
                && !html.trim().is_empty()
            {
                return html;
            }
        }
        MCP_APP_HTML.to_string()
    }

    pub async fn run_stdio(&self) -> Result<()> {
        let stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        let mut lines = BufReader::new(stdin).lines();

        while let Some(line) = lines.next_line().await? {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let req: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(err) => {
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("parse error: {err}") }
                    });
                    write_json_line(&mut stdout, &resp).await?;
                    continue;
                }
            };

            if let Some(resp) = self.handle_request(&req).await {
                write_json_line(&mut stdout, &resp).await?;
            }
        }
        Ok(())
    }

    pub async fn handle_request(&self, req: &Value) -> Option<Value> {
        let method = req
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = req.get("id").cloned();

        // Notifications have no id and expect no response
        if id.is_none() || method.starts_with("notifications/") {
            return None;
        }
        let id = id.unwrap_or(Value::Null);
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": {
                    "name": "assay",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "tools": {},
                    "resources": {}
                }
            })),
            "ping" => Ok(json!({})),
            "resources/list" => Ok(self.list_resources()),
            "resources/read" => self.read_resource(&params),
            "tools/list" => Ok(self.list_tools()),
            "tools/call" => self.call_tool(&params).await,
            other => Err(AssayError::NotFound(format!("unknown method: {other}"))),
        };

        let envelope = match result {
            Ok(val) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": val
            }),
            Err(err) => {
                let code = match err {
                    AssayError::NotFound(_) => -32601,
                    AssayError::Validation(_) => -32602,
                    _ => -32000,
                };
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": code, "message": err.to_string() }
                })
            }
        };
        Some(envelope)
    }

    fn list_resources(&self) -> Value {
        json!({
            "resources": [
                {
                    "uri": APP_URI,
                    "name": "Assay",
                    "description": "Assay prompt diff, translation, and replay review panel",
                    "mimeType": "text/html;profile=mcp-app",
                    "_meta": {
                        "ui": {
                            "prefersBorder": false
                        }
                    }
                }
            ]
        })
    }

    fn read_resource(&self, params: &Value) -> Result<Value> {
        let uri = params
            .get("uri")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if uri != APP_URI {
            return Err(AssayError::NotFound(format!("unknown resource '{uri}'")));
        }
        let html = self.resolve_mcp_app_html();
        Ok(json!({
            "contents": [
                {
                    "uri": APP_URI,
                    "mimeType": "text/html;profile=mcp-app",
                    "text": html,
                    "_meta": {
                        "ui": {
                            "prefersBorder": false
                        }
                    }
                }
            ]
        }))
    }

    fn list_tools(&self) -> Value {
        json!({
            "tools": [
                {
                    "name": "open_assay",
                    "title": "Assay",
                    "description": "Open Assay in the side panel or full-page view. Optionally pass experiment_id and conversation_id to bind the experiment to the current conversation and jump directly to it.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "experiment_id": {
                                "type": "string",
                                "description": "Optional experiment ID to bind and focus."
                            },
                            "conversation_id": {
                                "type": "string",
                                "description": "Optional current conversation ID to isolate pinned experiments."
                            },
                            "tab": {
                                "type": "string",
                                "enum": ["diff", "runs"],
                                "description": "Optional initial tab ('diff' or 'runs')."
                            }
                        },
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": {
                            "resourceUri": APP_URI
                        },
                        "com.google.antigravity/ui": {
                            "entrypoints": [
                                { "type": "aux_pane", "title": "Assay" },
                                { "type": "global", "title": "Assay" }
                            ]
                        }
                    }
                },
                {
                    "name": "assay_get_state",
                    "title": "Get Assay state",
                    "description": "Return conversation-scoped (or recent) experiments and active experiment detail.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "conversation_id": { "type": "string" },
                            "experiment_id": { "type": "string" }
                        },
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_get_experiment",
                    "title": "Get Assay experiment detail",
                    "description": "Fetch diff hunks, translations, runs, and reviews for one experiment.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "experiment_id": { "type": "string" }
                        },
                        "required": ["experiment_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_retry_translation",
                    "title": "Retry Assay translation",
                    "description": "Translate pending or failed diff hunks for an experiment.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "experiment_id": { "type": "string" },
                            "force": { "type": "boolean" }
                        },
                        "required": ["experiment_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_save_review",
                    "title": "Save Assay inline review comment",
                    "description": "Persist an inline review comment and return structured chat handoff text.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "experiment_id": { "type": "string" },
                            "candidate_id": { "type": "string" },
                            "hunk_id": { "type": "string" },
                            "quote_en": { "type": "string" },
                            "quote_zh": { "type": "string" },
                            "body": { "type": "string" },
                            "intent": { "type": "string", "enum": ["comment", "changes"] },
                            "dispatched_to": { "type": "string" }
                        },
                        "required": ["experiment_id", "candidate_id", "hunk_id", "body"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_delete_review",
                    "title": "Delete Assay inline review comment",
                    "description": "Delete a saved inline review comment and return updated experiment detail.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "review_id": { "type": "string" }
                        },
                        "required": ["review_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_get_run",
                    "title": "Get Assay run detail and messages",
                    "description": "Fetch full conversation messages, assertions, continuations, and raw JSON for one run.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "run_id": { "type": "string" }
                        },
                        "required": ["run_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_unpin_experiment",
                    "title": "Unpin experiment from conversation",
                    "description": "Remove an experiment pill from a conversation's Assay bar.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "conversation_id": { "type": "string" },
                            "experiment_id": { "type": "string" }
                        },
                        "required": ["conversation_id", "experiment_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                },
                {
                    "name": "assay_set_adoption",
                    "title": "Set experiment adoption status or adopted candidate",
                    "description": "Mark a candidate as the adopted (promotable) node for an experiment, or mark an experiment as discarded/active.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "experiment_id": { "type": "string" },
                            "status": { "type": "string", "enum": ["active", "discarded"] },
                            "adopted_candidate_id": { "type": "string" },
                            "conversation_id": { "type": "string" }
                        },
                        "required": ["experiment_id"],
                        "additionalProperties": false
                    },
                    "_meta": {
                        "ui": { "visibility": ["app"] }
                    }
                }
            ]
        })
    }

    async fn call_tool(&self, params: &Value) -> Result<Value> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("missing tool name".into()))?;
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        match name {
            "open_assay" => self.tool_open_assay(&args).await,
            "assay_get_state" => self.tool_get_state(&args).await,
            "assay_get_experiment" => self.tool_get_experiment(&args).await,
            "assay_retry_translation" => self.tool_retry_translation(&args).await,
            "assay_save_review" => self.tool_save_review(&args),
            "assay_delete_review" => self.tool_delete_review(&args),
            "assay_get_run" => self.tool_get_run(&args),
            "assay_unpin_experiment" => self.tool_unpin_experiment(&args),
            "assay_set_adoption" => self.tool_set_adoption(&args),
            other => Err(AssayError::NotFound(format!("unknown tool '{other}'"))),
        }
    }

    async fn tool_open_assay(&self, args: &Value) -> Result<Value> {
        let conv_id = args
            .get("conversation_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let exp_id = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let tab = args
            .get("tab")
            .and_then(Value::as_str)
            .unwrap_or("diff")
            .to_string();

        if let (Some(c), Some(e)) = (conv_id.as_deref(), exp_id.as_deref()) {
            let _ = self.store.pin_experiment_to_conversation(c, e);
        }

        // Strictly scope to this conversation when conversation_id is present;
        // never mix experiments from other chats.
        let experiments = self.store.list_experiments(conv_id.as_deref(), 40)?;

        let active_id = exp_id.or_else(|| experiments.first().map(|e| e.id.clone()));

        let detail = if let Some(ref eid) = active_id {
            match self.store.get_experiment_detail(eid) {
                Ok(d) => {
                    self.spawn_pending_translation_if_needed(eid, &d);
                    Some(compact_detail_for_mcp(d))
                }
                Err(_) => None,
            }
        } else {
            None
        };

        let text = match &detail {
            Some(d) => format!(
                "Opened Assay panel for '{}' ({}) — {} candidate(s), {} run(s).",
                d.experiment.title,
                d.experiment.id,
                d.candidates.len(),
                d.runs.len()
            ),
            None => format!(
                "Opened Assay panel ({} experiment(s) available).",
                experiments.len()
            ),
        };

        Ok(json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": {
                "conversation_id": conv_id,
                "tab": tab,
                "active_experiment_id": active_id,
                "experiments": experiments,
                "detail": detail,
                "translation_configured": self.config.translate.is_some()
            }
        }))
    }

    async fn tool_get_state(&self, args: &Value) -> Result<Value> {
        let conv_id = args
            .get("conversation_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let exp_id = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let experiments = self.store.list_experiments(conv_id.as_deref(), 40)?;
        let target_id = exp_id
            .map(ToString::to_string)
            .or_else(|| experiments.first().map(|e| e.id.clone()));
        let detail = if let Some(ref eid) = target_id {
            self.store.get_experiment_detail(eid).ok().map(|d| {
                self.spawn_pending_translation_if_needed(eid, &d);
                compact_detail_for_mcp(d)
            })
        } else {
            None
        };
        Ok(json!({
            "content": [{ "type": "text", "text": "ok" }],
            "structuredContent": {
                "conversation_id": conv_id,
                "active_experiment_id": target_id,
                "experiments": experiments,
                "detail": detail,
                "translation_configured": self.config.translate.is_some()
            }
        }))
    }

    async fn tool_get_experiment(&self, args: &Value) -> Result<Value> {
        let eid = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("experiment_id is required".into()))?;
        let d = self.store.get_experiment_detail(eid)?;
        self.spawn_pending_translation_if_needed(eid, &d);
        let detail = compact_detail_for_mcp(d);
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Loaded {eid}") }],
            "structuredContent": {
                "detail": detail,
                "translation_configured": self.config.translate.is_some()
            }
        }))
    }

    async fn tool_retry_translation(&self, args: &Value) -> Result<Value> {
        let eid = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("experiment_id is required".into()))?;
        let force = args.get("force").and_then(Value::as_bool).unwrap_or(true);
        let Some(tcfg) = self.config.translate.clone() else {
            return Err(AssayError::Config(
                "translation model is not configured in config.toml".to_string(),
            ));
        };
        let _ = queue_experiment_hunks(&self.store, eid, &tcfg.model, force);
        let store = self.store.clone();
        let exp_id = eid.to_string();
        tokio::spawn(async move {
            let _ = translate_experiment_now(&store, &tcfg, &exp_id, force).await;
        });
        let detail = compact_detail_for_mcp(self.store.get_experiment_detail(eid)?);
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Queued translation retry for {eid}") }],
            "structuredContent": {
                "detail": detail,
                "translation_configured": true
            }
        }))
    }

    fn tool_save_review(&self, args: &Value) -> Result<Value> {
        let eid = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("experiment_id is required".into()))?;
        let candidate_id = args
            .get("candidate_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("candidate_id is required".into()))?;
        let hunk_id = args
            .get("hunk_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("hunk_id is required".into()))?;
        let body = args
            .get("body")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| AssayError::Validation("review body cannot be empty".into()))?;
        let intent = match args.get("intent").and_then(Value::as_str) {
            Some("changes") => ReviewIntent::Changes,
            _ => ReviewIntent::Comment,
        };
        let exp = self.store.get_experiment(eid)?;
        let cand_label = self
            .store
            .list_candidates(eid)?
            .into_iter()
            .find(|c| c.id == candidate_id || c.label == candidate_id)
            .map(|c| c.label)
            .unwrap_or_else(|| candidate_id.to_string());

        let review = ReviewComment {
            id: new_id("rev"),
            experiment_id: eid.to_string(),
            candidate_id: candidate_id.to_string(),
            hunk_id: hunk_id.to_string(),
            quote_en: args
                .get("quote_en")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            quote_zh: args
                .get("quote_zh")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            body: body.to_string(),
            intent,
            dispatched_to: args
                .get("dispatched_to")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            created_at: now_iso(),
        };
        self.store.insert_review(&review)?;
        let handoff_text = build_review_handoff(&exp.title, &cand_label, &review);
        let detail = compact_detail_for_mcp(self.store.get_experiment_detail(eid)?);
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Saved review {}", review.id) }],
            "structuredContent": {
                "review": review,
                "handoff_text": handoff_text,
                "detail": detail
            }
        }))
    }

    fn tool_delete_review(&self, args: &Value) -> Result<Value> {
        let review_id = args
            .get("review_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("review_id is required".into()))?;
        let exp_id = self.store.delete_review(review_id)?;
        let detail = match exp_id {
            Some(ref eid) => Some(compact_detail_for_mcp(
                self.store.get_experiment_detail(eid)?,
            )),
            None => None,
        };
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Deleted review {review_id}") }],
            "structuredContent": {
                "deleted": exp_id.is_some(),
                "detail": detail
            }
        }))
    }

    fn tool_get_run(&self, args: &Value) -> Result<Value> {
        let run_id = args
            .get("run_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("run_id is required".into()))?;
        let detail = self.store.get_run_detail(run_id)?;
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Loaded run {run_id}") }],
            "structuredContent": { "detail": detail }
        }))
    }

    fn tool_unpin_experiment(&self, args: &Value) -> Result<Value> {
        let conv_id = args
            .get("conversation_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("conversation_id is required".into()))?;
        let eid = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("experiment_id is required".into()))?;
        self.store
            .unpin_experiment_from_conversation(conv_id, eid)?;
        let experiments = self.store.list_experiments(Some(conv_id), 40)?;
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Unpinned {eid}") }],
            "structuredContent": { "experiments": experiments }
        }))
    }

    fn tool_set_adoption(&self, args: &Value) -> Result<Value> {
        let eid = args
            .get("experiment_id")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("experiment_id is required".into()))?;
        let status = match args.get("status").and_then(Value::as_str) {
            Some("discarded") => Some(AdoptionStatus::Discarded),
            Some("active") => Some(AdoptionStatus::Active),
            Some(other) => {
                return Err(AssayError::Validation(format!(
                    "invalid adoption status '{other}'"
                )));
            }
            None => None,
        };
        let adopted_arg = args
            .get("adopted_candidate_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Some(s.to_string()));
        let (next_status, next_adopted) =
            self.store
                .set_experiment_adoption(eid, status, adopted_arg)?;
        let detail = compact_detail_for_mcp(self.store.get_experiment_detail(eid)?);
        let conv_id = args
            .get("conversation_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let experiments = self.store.list_experiments(conv_id, 40)?;
        Ok(json!({
            "content": [{ "type": "text", "text": format!("Updated adoption for {eid}") }],
            "structuredContent": {
                "adoption_status": next_status,
                "adopted_candidate_id": next_adopted,
                "detail": detail,
                "experiments": experiments
            }
        }))
    }

    fn spawn_pending_translation_if_needed(
        &self,
        experiment_id: &str,
        detail: &assay_core::ExperimentDetail,
    ) {
        let has_pending = detail.diffs.iter().any(|d| {
            d.pending_translations > 0
                || d.baseline_diff
                    .as_ref()
                    .is_some_and(|b| b.pending_translations > 0)
        });
        if has_pending && let Some(tcfg) = self.config.translate.clone() {
            let store = self.store.clone();
            let eid = experiment_id.to_string();
            tokio::spawn(async move {
                let _ = translate_experiment_now(&store, &tcfg, &eid, false).await;
            });
        }
    }
}

async fn write_json_line(stdout: &mut tokio::io::Stdout, val: &Value) -> Result<()> {
    let mut line = serde_json::to_string(val)?;
    line.push('\n');
    stdout.write_all(line.as_bytes()).await?;
    stdout.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assay_core::{ApiKind, Candidate, CandidatePatch, CanonicalRequest, Experiment};
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    #[tokio::test]
    async fn mcp_protocol_roundtrip_and_review_handoff() {
        let dir = tempdir().unwrap();
        let store = AssayStore::open(dir.path().join("assay.db")).unwrap();
        let exp_id = new_id("exp");
        store
            .insert_experiment(&Experiment {
                id: exp_id.clone(),
                title: "Check fallback prompt".into(),
                conversation_id: Some("conv_abc".into()),
                labels: BTreeMap::new(),
                source: json!({"kind": "file"}),
                baseline: CanonicalRequest {
                    api_kind: ApiKind::Responses,
                    model: "gpt-test".into(),
                    body: json!({"model": "gpt-test", "instructions": "Old instruction", "input": []}),
                    headers: BTreeMap::new(),
                    source_ref: None,
                    source_kind: Some("file".into()),
                },
                created_at: now_iso(),
                updated_at: now_iso(),
            })
            .unwrap();
        let cand_id = new_id("cand");
        store
            .insert_candidate(&Candidate {
                id: cand_id.clone(),
                experiment_id: exp_id.clone(),
                label: "v1".into(),
                parent_id: None,
                patch: CandidatePatch {
                    instructions: Some("New instruction".into()),
                    ..Default::default()
                },
                rationale: "Tighten fallback".into(),
                created_at: now_iso(),
            })
            .unwrap();

        let mcp = McpServer::new(store, AssayConfig::default());
        let init = mcp
            .handle_request(
                &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
            )
            .await
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "assay");

        let tools = mcp
            .handle_request(
                &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
            )
            .await
            .unwrap();
        assert_eq!(
            tools["result"]["tools"][0]["_meta"]["ui"]["resourceUri"],
            APP_URI
        );

        let opened = mcp
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "open_assay",
                    "arguments": { "experiment_id": exp_id, "conversation_id": "conv_abc" }
                }
            }))
            .await
            .unwrap();
        assert_eq!(
            opened["result"]["structuredContent"]["active_experiment_id"],
            exp_id
        );

        let rev = mcp
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "assay_save_review",
                    "arguments": {
                        "experiment_id": exp_id,
                        "candidate_id": cand_id,
                        "hunk_id": "hunk_1",
                        "quote_zh": "新指令",
                        "body": "这里语气可以再明确一点",
                        "intent": "changes",
                        "dispatched_to": "send_message"
                    }
                }
            }))
            .await
            .unwrap();
        let handoff = rev["result"]["structuredContent"]["handoff_text"]
            .as_str()
            .unwrap();
        assert!(handoff.contains("[Assay 评论]"));
        assert!(handoff.contains("这里语气可以再明确一点"));
    }

    #[tokio::test]
    async fn mcp_get_state_without_conversation_id_does_not_bleed_across_conversations() {
        let dir = tempdir().unwrap();
        let store = AssayStore::open(dir.path().join("assay.db")).unwrap();

        let make_exp = |title: &str, conv: &str| {
            let id = new_id("exp");
            store
                .insert_experiment(&Experiment {
                    id: id.clone(),
                    title: title.into(),
                    conversation_id: Some(conv.into()),
                    labels: BTreeMap::new(),
                    source: json!({"kind": "file"}),
                    baseline: CanonicalRequest {
                        api_kind: ApiKind::Responses,
                        model: "gpt-test".into(),
                        body: json!({"model": "gpt-test", "instructions": "Base", "input": []}),
                        headers: BTreeMap::new(),
                        source_ref: None,
                        source_kind: Some("file".into()),
                    },
                    created_at: now_iso(),
                    updated_at: now_iso(),
                })
                .unwrap();
            id
        };

        let exp_alpha = make_exp("Alpha conversation experiment", "conv_alpha");
        let exp_beta = make_exp("Beta conversation experiment", "conv_beta");

        let mcp = McpServer::new(store, AssayConfig::default());

        // Conversation beta opens Assay on the shared MCP process
        let open_beta = mcp
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "open_assay",
                    "arguments": { "experiment_id": exp_beta, "conversation_id": "conv_beta" }
                }
            }))
            .await
            .unwrap();
        assert_eq!(
            open_beta["result"]["structuredContent"]["conversation_id"],
            "conv_beta"
        );
        assert_eq!(
            open_beta["result"]["structuredContent"]["experiments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // An unscoped assay_get_state call from another pane must NOT inherit conv_beta
        let unscoped = mcp
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 11,
                "method": "tools/call",
                "params": {
                    "name": "assay_get_state",
                    "arguments": {}
                }
            }))
            .await
            .unwrap();
        assert!(
            unscoped["result"]["structuredContent"]["conversation_id"].is_null(),
            "unscoped assay_get_state must not inherit another chat's conversation_id"
        );
        let all_ids: Vec<&str> = unscoped["result"]["structuredContent"]["experiments"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["id"].as_str())
            .collect();
        assert!(all_ids.contains(&exp_alpha.as_str()));
        assert!(all_ids.contains(&exp_beta.as_str()));

        // Explicit conversation_id scoping still returns only conv_alpha
        let scoped_alpha = mcp
            .handle_request(&json!({
                "jsonrpc": "2.0",
                "id": 12,
                "method": "tools/call",
                "params": {
                    "name": "assay_get_state",
                    "arguments": { "conversation_id": "conv_alpha" }
                }
            }))
            .await
            .unwrap();
        assert_eq!(
            scoped_alpha["result"]["structuredContent"]["conversation_id"],
            "conv_alpha"
        );
        let alpha_exps = scoped_alpha["result"]["structuredContent"]["experiments"]
            .as_array()
            .unwrap();
        assert_eq!(alpha_exps.len(), 1);
        assert_eq!(alpha_exps[0]["id"], exp_alpha);
    }

    #[tokio::test]
    async fn read_resource_prefers_disk_mcp_app_html_for_hot_reload() {
        let dir = std::env::temp_dir().join(format!("assay-mcp-hot-reload-{}", new_id("t")));
        std::fs::create_dir_all(&dir).unwrap();
        let html_path = dir.join("mcp-app.html");
        let past_exe = Some(SystemTime::UNIX_EPOCH);
        let future_exe = Some(SystemTime::now() + std::time::Duration::from_secs(3600));

        // Missing file -> embedded fallback
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(None, &html_path, past_exe),
            MCP_APP_HTML
        );

        // Fresh disk file (mtime >= exe_mtime) -> disk v1
        std::fs::write(&html_path, "<html><body>assay-v1</body></html>").unwrap();
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(None, &html_path, past_exe),
            "<html><body>assay-v1</body></html>"
        );

        // Stale disk file (mtime < exe_mtime) -> safely falls back to embedded HTML
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(None, &html_path, future_exe),
            MCP_APP_HTML
        );

        // Explicit env override always wins even when exe_mtime is newer
        let override_path = dir.join("override.html");
        std::fs::write(&override_path, "<html><body>override</body></html>").unwrap();
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(override_path.to_str(), &html_path, future_exe),
            "<html><body>override</body></html>"
        );

        // Atomic rename to v2 -> immediately visible
        let tmp = dir.join("mcp-app.html.new");
        std::fs::write(&tmp, "<html><body>assay-v2</body></html>").unwrap();
        std::fs::rename(&tmp, &html_path).unwrap();
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(None, &html_path, past_exe),
            "<html><body>assay-v2</body></html>"
        );

        // Whitespace-only file -> safe embedded fallback
        std::fs::write(&html_path, "   \n").unwrap();
        assert_eq!(
            McpServer::resolve_mcp_app_html_from(None, &html_path, past_exe),
            MCP_APP_HTML
        );

        // Also exercise resources/read end-to-end when ASSAY_MCP_APP_HTML is unset
        if std::env::var_os("ASSAY_MCP_APP_HTML").is_none() {
            let store = AssayStore::open(dir.join("assay.db")).unwrap();
            let mcp = McpServer::new(store, AssayConfig::default())
                .with_mcp_app_html_path(html_path.clone())
                .with_mcp_app_html_exe_mtime(past_exe);
            std::fs::write(&html_path, "<html><body>assay-e2e</body></html>").unwrap();
            let resp = mcp
                .handle_request(&json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "resources/read",
                    "params": { "uri": APP_URI }
                }))
                .await
                .unwrap();
            assert_eq!(
                resp["result"]["contents"][0]["text"],
                "<html><body>assay-e2e</body></html>"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
