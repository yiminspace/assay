use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use assay_core::{
    ApiKind, AssayConfig, AssayError, AssertionOutcome, AssertionSpec, CandidatePatch,
    CanonicalRequest, ResponseSummary, Result, SourceProviderConfig, TargetProviderConfig,
    apply_candidate_patch, evaluate_assertions, extract_response_summary, normalize_source_json,
    redact_secrets,
};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone)]
pub struct ResolvedTarget {
    pub name: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub timeout_seconds: u64,
    pub observe_source: Option<String>,
    pub observe_profile: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DynamicTargetResponse {
    base_url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    observe_profile: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ReplayOptions {
    pub path_override: Option<String>,
    pub stream: bool,
    pub dry_run: bool,
    pub retries: usize,
    pub retry_delay_ms: u64,
    pub extra_headers: BTreeMap<String, String>,
    pub extra_metadata: BTreeMap<String, Value>,
    pub patch: CandidatePatch,
    pub assertions: Vec<AssertionSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayExecution {
    pub status: String,
    pub status_code: Option<u16>,
    pub latency_ms: u64,
    pub request_url: String,
    pub request_body: Value,
    pub response_body: Value,
    pub summary: ResponseSummary,
    pub assertions: Vec<AssertionOutcome>,
    pub error: Option<String>,
    pub observer_url: Option<String>,
}

/// Fetch raw JSON from a local file path or a configured external source provider command.
pub fn fetch_source_request(
    cfg: &AssayConfig,
    input: &str,
    source_override: Option<&str>,
    profile_override: Option<&str>,
) -> Result<(CanonicalRequest, Value, Option<String>)> {
    if source_override.is_none() && Path::new(input).is_file() {
        let text = fs::read_to_string(input)?;
        let raw: Value = serde_json::from_str(&text)?;
        let req = normalize_source_json(&raw, Some(input.to_string()))?;
        return Ok((req, json!({"kind": "file", "ref": input}), None));
    }

    let (source_name, provider): (&str, &SourceProviderConfig) = if let Some(name) = source_override
    {
        let prov = cfg.sources.get(name).ok_or_else(|| {
            AssayError::Config(format!("source provider '{name}' not configured"))
        })?;
        (name, prov)
    } else if let Some(matched) = cfg.match_source_for_url(input) {
        matched
    } else if cfg.sources.len() == 1 {
        let (k, v) = cfg.sources.iter().next().expect("single source");
        (k.as_str(), v)
    } else {
        return Err(AssayError::Validation(format!(
            "cannot resolve source for '{input}': file not found and no matching [sources.*] provider configured"
        )));
    };

    let profile = profile_override
        .or(provider.default_profile.as_deref())
        .unwrap_or("");
    let argv = substitute_argv(
        &provider.fetch_command,
        &[("ref", input), ("profile", profile)],
    );
    let raw_out = run_external_command(&argv, &[])?;
    let raw_json: Value = serde_json::from_str(&raw_out).map_err(|e| {
        AssayError::Provider(format!(
            "source provider '{source_name}' did not emit valid JSON: {e}"
        ))
    })?;
    let req = normalize_source_json(&raw_json, Some(input.to_string()))?;
    let meta = json!({
        "kind": "source_provider",
        "source": source_name,
        "profile": profile,
        "ref": input,
    });
    Ok((req, meta, Some(source_name.to_string())))
}

/// Resolve an observer URL via configured `link_command` or `session_link_command`.
pub fn resolve_observer_url(
    cfg: &AssayConfig,
    source_name: Option<&str>,
    profile_override: Option<&str>,
    log_id: Option<&str>,
    session_id: Option<&str>,
) -> Option<String> {
    let provider = source_name
        .and_then(|n| cfg.sources.get(n))
        .or_else(|| cfg.sources.values().next())?;
    let profile = profile_override
        .or(provider.default_profile.as_deref())
        .unwrap_or("");

    let template = if log_id.is_some() && provider.link_command.is_some() {
        provider.link_command.as_ref()
    } else if session_id.is_some() && provider.session_link_command.is_some() {
        provider.session_link_command.as_ref()
    } else {
        None
    }?;

    let argv = substitute_argv(
        template,
        &[
            ("profile", profile),
            ("log_id", log_id.unwrap_or("")),
            ("session_id", session_id.unwrap_or("")),
        ],
    );
    let out = run_external_command(&argv, &[]).ok()?;
    let trimmed = out.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Some(trimmed.lines().next().unwrap_or(trimmed).trim().to_string())
    } else {
        None
    }
}

/// Resolve inference target from named `[targets.<name>]` or explicit CLI flags.
pub fn resolve_target(
    cfg: &AssayConfig,
    target_name: Option<&str>,
    explicit_base_url: Option<&str>,
    explicit_api_key: Option<&str>,
    explicit_api_key_env: Option<&str>,
) -> Result<ResolvedTarget> {
    if let Some(base_url) = explicit_base_url {
        let api_key = if let Some(k) = explicit_api_key {
            Some(k.to_string())
        } else if let Some(env_name) = explicit_api_key_env {
            Some(std::env::var(env_name).map_err(|_| {
                AssayError::Config(format!("target env var '{env_name}' is not set"))
            })?)
        } else {
            None
        };
        return Ok(ResolvedTarget {
            name: target_name.unwrap_or("explicit").to_string(),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            headers: BTreeMap::new(),
            timeout_seconds: 120,
            observe_source: None,
            observe_profile: None,
        });
    }

    let name = target_name.ok_or_else(|| {
        AssayError::Config("specify --target <name> or --base-url <url>".to_string())
    })?;
    let tcfg: &TargetProviderConfig = cfg
        .targets
        .get(name)
        .ok_or_else(|| AssayError::Config(format!("target '{name}' not found in config.toml")))?;

    if let Some(cmd) = &tcfg.resolve_command {
        let out = run_external_command(cmd, &[])?;
        let dyn_res: DynamicTargetResponse = serde_json::from_str(&out).map_err(|e| {
            AssayError::Provider(format!(
                "target '{name}' resolve_command emitted invalid JSON: {e}"
            ))
        })?;
        let mut headers = tcfg.default_headers.clone();
        headers.extend(dyn_res.headers);
        return Ok(ResolvedTarget {
            name: name.to_string(),
            base_url: dyn_res.base_url.trim_end_matches('/').to_string(),
            api_key: dyn_res.api_key,
            headers,
            timeout_seconds: tcfg.timeout_seconds,
            observe_source: tcfg.observe_source.clone(),
            observe_profile: dyn_res
                .observe_profile
                .or_else(|| tcfg.observe_profile.clone()),
        });
    }

    let base_url = tcfg
        .base_url
        .as_deref()
        .ok_or_else(|| AssayError::Config(format!("target '{name}' missing base_url")))?
        .trim_end_matches('/')
        .to_string();

    let api_key =
        if let Some(k) = explicit_api_key {
            Some(k.to_string())
        } else if let Some(env_name) = explicit_api_key_env.or(tcfg.api_key_env.as_deref()) {
            Some(std::env::var(env_name).map_err(|_| {
                AssayError::Config(format!("target env var '{env_name}' is not set"))
            })?)
        } else if let Some(cmd) = &tcfg.credential_command {
            let out = run_external_command(cmd, &[])?;
            Some(out.trim_end_matches(['\r', '\n']).to_string())
        } else {
            None
        };

    Ok(ResolvedTarget {
        name: name.to_string(),
        base_url,
        api_key,
        headers: tcfg.default_headers.clone(),
        timeout_seconds: tcfg.timeout_seconds,
        observe_source: tcfg.observe_source.clone(),
        observe_profile: tcfg.observe_profile.clone(),
    })
}

/// Append tool results (and optional context patch) onto a parent run's request for continuation.
pub fn build_continuation_request(
    parent_kind: ApiKind,
    parent_request: &Value,
    parent_response: &Value,
    tool_results: &Value,
    context_patch: Option<&Value>,
) -> Result<CanonicalRequest> {
    let mut body = parent_request.clone();
    let obj = body
        .as_object_mut()
        .ok_or_else(|| AssayError::Validation("parent request must be a JSON object".into()))?;

    let results_arr = tool_results
        .as_array()
        .ok_or_else(|| AssayError::Validation("tool_results must be a JSON array".into()))?;

    match parent_kind {
        ApiKind::Responses => {
            let input = obj
                .entry("input")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| AssayError::Validation("request.input must be an array".into()))?;
            if let Some(output_items) = parent_response.get("output").and_then(Value::as_array) {
                for item in output_items {
                    input.push(item.clone());
                }
            }
            for res in results_arr {
                if res.get("type").and_then(Value::as_str) == Some("function_call_output") {
                    input.push(res.clone());
                } else {
                    let call_id = res.get("call_id").and_then(Value::as_str).ok_or_else(|| {
                        AssayError::Validation(
                            "each Responses tool result requires 'call_id'".into(),
                        )
                    })?;
                    let output = match res.get("output") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => serde_json::to_string(other)?,
                        None => String::new(),
                    };
                    input.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": output
                    }));
                }
            }
        }
        ApiKind::Chat => {
            let messages = obj
                .entry("messages")
                .or_insert_with(|| Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| {
                    AssayError::Validation("request.messages must be an array".into())
                })?;
            if let Some(assistant_msg) = parent_response.pointer("/choices/0/message") {
                messages.push(assistant_msg.clone());
            }
            for res in results_arr {
                if res.get("role").and_then(Value::as_str) == Some("tool") {
                    messages.push(res.clone());
                } else {
                    let call_id = res
                        .get("tool_call_id")
                        .or_else(|| res.get("call_id"))
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            AssayError::Validation(
                                "each Chat tool result requires 'tool_call_id' or 'call_id'".into(),
                            )
                        })?;
                    let content = match res.get("content").or_else(|| res.get("output")) {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => serde_json::to_string(other)?,
                        None => String::new(),
                    };
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call_id,
                        "content": content
                    }));
                }
            }
        }
    }

    if let Some(patch_obj) = context_patch.and_then(Value::as_object) {
        for (k, v) in patch_obj {
            obj.insert(k.clone(), v.clone());
        }
    }

    let model = obj
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();

    Ok(CanonicalRequest {
        api_kind: parent_kind,
        model,
        body,
        headers: BTreeMap::new(),
        source_ref: None,
        source_kind: Some("continuation".to_string()),
    })
}

pub async fn execute_replay(
    base_request: &CanonicalRequest,
    target: &ResolvedTarget,
    options: &ReplayOptions,
) -> Result<ReplayExecution> {
    let mut effective_patch = options.patch.clone();
    for (k, v) in &options.extra_headers {
        effective_patch.headers.insert(k.clone(), v.clone());
    }
    for (k, v) in &options.extra_metadata {
        effective_patch.metadata.insert(k.clone(), v.clone());
    }

    let mut req = apply_candidate_patch(base_request, &effective_patch)?;
    if let Some(obj) = req.body.as_object_mut() {
        obj.insert("stream".to_string(), Value::Bool(options.stream));
    }

    let path = options
        .path_override
        .as_deref()
        .unwrap_or_else(|| req.api_kind.default_path());
    let url = join_base_and_path(&target.base_url, path);

    if options.dry_run {
        return Ok(ReplayExecution {
            status: "dry_run".to_string(),
            status_code: None,
            latency_ms: 0,
            request_url: url,
            request_body: req.body,
            response_body: Value::Null,
            summary: ResponseSummary::default(),
            assertions: Vec::new(),
            error: None,
            observer_url: None,
        });
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(target.timeout_seconds))
        .build()
        .map_err(|e| AssayError::Http(e.to_string()))?;

    let secrets: Vec<String> = target.api_key.iter().cloned().collect();
    let max_attempts = options.retries.max(1);
    let mut last_error: Option<String> = None;
    let mut last_status_code: Option<u16> = None;
    let mut last_resp_body = Value::Null;
    let started = Instant::now();

    for attempt in 1..=max_attempts {
        let mut builder = client.post(&url).json(&req.body);
        if let Some(key) = &target.api_key
            && !key.is_empty()
        {
            builder = builder.bearer_auth(key);
        }
        for (k, v) in &target.headers {
            builder = builder.header(k, v);
        }
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }

        match builder.send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                last_status_code = Some(code);
                let ok = resp.status().is_success();
                let parsed = if options.stream && ok {
                    consume_sse_response(resp, req.api_kind).await
                } else {
                    match resp.text().await {
                        Ok(txt) => {
                            serde_json::from_str(&txt).unwrap_or_else(|_| json!({"raw": txt}))
                        }
                        Err(e) => json!({"error": redact_secrets(&e.to_string(), &secrets)}),
                    }
                };
                last_resp_body = parsed;
                if ok {
                    let latency_ms = started.elapsed().as_millis() as u64;
                    let summary = extract_response_summary(&last_resp_body, req.api_kind);
                    let assertions =
                        evaluate_assertions(&options.assertions, true, &summary, &last_resp_body);
                    let status = if assertions.iter().all(|a| a.passed) {
                        "passed"
                    } else {
                        "failed"
                    };
                    return Ok(ReplayExecution {
                        status: status.to_string(),
                        status_code: Some(code),
                        latency_ms,
                        request_url: url,
                        request_body: req.body,
                        response_body: last_resp_body,
                        summary,
                        assertions,
                        error: None,
                        observer_url: None,
                    });
                }
                last_error = Some(format!(
                    "HTTP {code}: {}",
                    redact_secrets(
                        &last_resp_body
                            .to_string()
                            .chars()
                            .take(400)
                            .collect::<String>(),
                        &secrets
                    )
                ));
            }
            Err(err) => {
                last_error = Some(redact_secrets(&err.to_string(), &secrets));
            }
        }

        if attempt < max_attempts && options.retry_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(options.retry_delay_ms)).await;
        }
    }

    let latency_ms = started.elapsed().as_millis() as u64;
    let summary = ResponseSummary::default();
    let assertions = evaluate_assertions(&options.assertions, false, &summary, &last_resp_body);
    Ok(ReplayExecution {
        status: "error".to_string(),
        status_code: last_status_code,
        latency_ms,
        request_url: url,
        request_body: req.body,
        response_body: last_resp_body,
        summary,
        assertions,
        error: last_error,
        observer_url: None,
    })
}

async fn consume_sse_response(resp: reqwest::Response, kind: ApiKind) -> Value {
    let mut stream = resp.bytes_stream();
    let mut buffer = String::new();
    let mut final_response: Option<Value> = None;
    let mut delta_text = String::new();
    let mut chat_tool_calls: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut resp_id: Option<String> = None;

    while let Some(chunk) = stream.next().await {
        let Ok(bytes) = chunk else {
            break;
        };
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim_end_matches('\r').to_string();
            buffer.drain(..=pos);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let trimmed = data.trim();
            if trimmed.is_empty() || trimmed == "[DONE]" {
                continue;
            }
            let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if let Some(id) = ev.get("id").and_then(Value::as_str) {
                resp_id = Some(id.to_string());
            }
            match kind {
                ApiKind::Responses => {
                    if let Some(r) = ev.get("response")
                        && matches!(
                            ev.get("type").and_then(Value::as_str),
                            Some("response.completed" | "response.incomplete" | "response.failed")
                        )
                    {
                        final_response = Some(r.clone());
                    }
                    if ev.get("type").and_then(Value::as_str) == Some("response.output_text.delta")
                        && let Some(d) = ev.get("delta").and_then(Value::as_str)
                    {
                        delta_text.push_str(d);
                    }
                }
                ApiKind::Chat => {
                    if let Some(delta) = ev.pointer("/choices/0/delta") {
                        if let Some(c) = delta.get("content").and_then(Value::as_str) {
                            delta_text.push_str(c);
                        }
                        if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                            for tc in tcs {
                                let idx =
                                    tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                                let entry = chat_tool_calls.entry(idx).or_default();
                                if let Some(id) = tc.get("id").and_then(Value::as_str) {
                                    entry.0 = id.to_string();
                                }
                                if let Some(name) =
                                    tc.pointer("/function/name").and_then(Value::as_str)
                                {
                                    entry.1.push_str(name);
                                }
                                if let Some(args) =
                                    tc.pointer("/function/arguments").and_then(Value::as_str)
                                {
                                    entry.2.push_str(args);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(r) = final_response {
        return r;
    }

    match kind {
        ApiKind::Responses => json!({
            "id": resp_id,
            "status": "completed",
            "output_text": delta_text,
            "output": []
        }),
        ApiKind::Chat => {
            let mut msg = Map::new();
            msg.insert("role".into(), Value::String("assistant".into()));
            msg.insert("content".into(), Value::String(delta_text));
            if !chat_tool_calls.is_empty() {
                let calls: Vec<Value> = chat_tool_calls
                    .into_values()
                    .map(|(id, name, arguments)| {
                        json!({
                            "id": id,
                            "type": "function",
                            "function": { "name": name, "arguments": arguments }
                        })
                    })
                    .collect();
                msg.insert("tool_calls".into(), Value::Array(calls));
            }
            json!({
                "id": resp_id,
                "choices": [{
                    "index": 0,
                    "finish_reason": "stop",
                    "message": Value::Object(msg)
                }]
            })
        }
    }
}

fn join_base_and_path(base: &str, path: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") && path.starts_with("/v1/") {
        format!("{base}{}", &path[3..])
    } else if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    }
}

fn substitute_argv(template: &[String], vars: &[(&str, &str)]) -> Vec<String> {
    let mut out = Vec::with_capacity(template.len());
    let mut i = 0;
    while i < template.len() {
        let mut arg = template[i].clone();
        let mut had_empty_var = false;
        for (k, v) in vars {
            let needle = format!("{{{k}}}");
            if arg.contains(&needle) {
                if v.is_empty() && arg == needle {
                    had_empty_var = true;
                }
                arg = arg.replace(&needle, v);
            }
        }
        // Skip flag + empty placeholder pair like `["--profile", "{profile}"]` when profile is empty
        if had_empty_var
            && out
                .last()
                .is_some_and(|prev: &String| prev.starts_with("--"))
        {
            out.pop();
        } else if !had_empty_var {
            out.push(arg);
        }
        i += 1;
    }
    out
}

fn run_external_command(argv: &[String], secrets: &[String]) -> Result<String> {
    if argv.is_empty() {
        return Err(AssayError::Config("external command is empty".into()));
    }
    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| AssayError::Provider(format!("failed to execute '{}': {e}", argv[0])))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AssayError::Provider(format!(
            "command '{}' exited with {}: {}",
            argv[0],
            output.status,
            redact_secrets(stderr.trim(), secrets)
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| AssayError::Provider(format!("command '{}' output not UTF-8", argv[0])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, routing::post};
    use tokio::net::TcpListener;

    #[test]
    fn joins_base_and_v1_path_without_duplicating_v1() {
        assert_eq!(
            join_base_and_path("https://api.example.com/v1", "/v1/responses"),
            "https://api.example.com/v1/responses"
        );
        assert_eq!(
            join_base_and_path("https://api.example.com/gateway", "/v1/responses"),
            "https://api.example.com/gateway/v1/responses"
        );
    }

    #[tokio::test]
    async fn replays_responses_request_and_evaluates_assertions() {
        let app = Router::new().route(
            "/v1/responses",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["model"], "gpt-test");
                Json(json!({
                    "id": "resp_ok",
                    "status": "completed",
                    "usage": {"input_tokens": 50, "output_tokens": 10, "total_tokens": 60},
                    "output": [
                        {"type": "function_call", "call_id": "call_a", "name": "check_status", "arguments": "{\"scope\":\"lock\"}"}
                    ]
                }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let req = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({"model": "gpt-test", "instructions": "Check status first.", "input": [{"role": "user", "content": "Open"}]}),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: Some("request".into()),
        };
        let target = ResolvedTarget {
            name: "mock".into(),
            base_url: format!("http://{addr}"),
            api_key: None,
            headers: BTreeMap::new(),
            timeout_seconds: 10,
            observe_source: None,
            observe_profile: None,
        };
        let opts = ReplayOptions {
            assertions: vec![AssertionSpec::ToolCalled {
                name: "check_status".into(),
            }],
            ..Default::default()
        };
        let exec = execute_replay(&req, &target, &opts).await.unwrap();
        assert_eq!(exec.status, "passed");
        assert_eq!(exec.summary.tool_calls[0].name, "check_status");
    }
}
