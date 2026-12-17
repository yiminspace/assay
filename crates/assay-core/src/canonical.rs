use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::error::{AssayError, Result};
use crate::models::{
    ApiKind, Candidate, CandidatePatch, CanonicalRequest, DecisionAnswerSummary,
    DecisionProbability, ResponseSummary, RunMessageItem, ToolCallSummary, UsageSummary,
};

const RESPONSES_PARAM_KEYS: &[&str] = &[
    "include",
    "instructions",
    "reasoning",
    "tool_choice",
    "tools",
    "max_output_tokens",
    "max_tool_calls",
    "temperature",
    "top_p",
    "metadata",
    "text",
    "parallel_tool_calls",
];

pub fn normalize_source_json(raw: &Value, source_ref: Option<String>) -> Result<CanonicalRequest> {
    let obj = raw
        .as_object()
        .ok_or_else(|| AssayError::Validation("source JSON must be an object".to_string()))?;

    // Unwrap nested baseline/request if present (e.g. generic exported envelopes)
    if let Some(inner) = obj.get("request").and_then(Value::as_object)
        && inner.contains_key("model")
        && (inner.contains_key("input")
            || inner.contains_key("messages")
            || inner.contains_key("questions"))
    {
        return normalize_source_json(&Value::Object(inner.clone()), source_ref);
    }

    // 0. Direct Decisions API request (`model` + `questions` + (`input` | `state` | `messages`))
    if obj.contains_key("questions")
        && obj.contains_key("model")
        && (obj.contains_key("input") || obj.contains_key("state") || obj.contains_key("messages"))
    {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("request.model must be a string".to_string()))?
            .to_string();
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Decisions,
            model,
            body: raw.clone(),
            headers: Default::default(),
            source_ref,
            source_kind: Some("request".to_string()),
        });
    }

    // 1. Direct OpenAI Responses request
    if obj.contains_key("input") && obj.contains_key("model") {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("request.model must be a string".to_string()))?
            .to_string();
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Responses,
            model,
            body: raw.clone(),
            headers: Default::default(),
            source_ref,
            source_kind: Some("request".to_string()),
        });
    }

    // 2. Direct OpenAI Chat Completions request
    if obj.contains_key("messages") && obj.contains_key("model") {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("request.model must be a string".to_string()))?
            .to_string();
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Chat,
            model,
            body: raw.clone(),
            headers: Default::default(),
            source_ref,
            source_kind: Some("request".to_string()),
        });
    }

    // 2.5. Log export for Decisions API (`object == "decisions"` or `params` is a list of decision questions)
    let is_decision_log = obj.get("object").and_then(Value::as_str) == Some("decisions")
        || obj
            .get("params")
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                !arr.is_empty()
                    && arr.iter().any(|item| {
                        item.is_object()
                            && (item.get("instructions").is_some() || item.get("choices").is_some())
                    })
            });
    if is_decision_log {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("decision log missing model".to_string()))?
            .to_string();
        let questions = obj
            .get("questions")
            .filter(|v| v.is_array() || v.is_object())
            .or_else(|| obj.get("params").filter(|v| v.is_array() || v.is_object()))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let raw_history = obj
            .get("responses_input_history")
            .or_else(|| obj.get("input_history"))
            .and_then(Value::as_array);
        let input_items: Vec<Value> = raw_history
            .map(|hist| hist.iter().map(normalize_decision_input_item).collect())
            .unwrap_or_default();
        let mut body = Map::new();
        body.insert("model".to_string(), Value::String(model.clone()));
        body.insert("input".to_string(), Value::Array(input_items));
        body.insert("questions".to_string(), questions);
        if let Some(meta) = obj.get("metadata")
            && meta.is_object()
        {
            body.insert("metadata".to_string(), meta.clone());
        }
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Decisions,
            model,
            body: Value::Object(body),
            headers: Default::default(),
            source_ref,
            source_kind: Some("log".to_string()),
        });
    }

    // 3. Log export with responses_input_history (Responses API)
    if let Some(history) = obj.get("responses_input_history").and_then(Value::as_array)
        && !history.is_empty()
    {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("log missing model".to_string()))?
            .to_string();
        let params = obj
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut body = Map::new();
        body.insert("model".to_string(), Value::String(model.clone()));
        body.insert("input".to_string(), Value::Array(history.clone()));
        for key in RESPONSES_PARAM_KEYS {
            if let Some(val) = params.get(*key)
                && !val.is_null()
            {
                body.insert((*key).to_string(), val.clone());
            }
        }
        if !body.contains_key("tools")
            && let Some(tools) = obj.get("tools")
            && !tools.is_null()
        {
            body.insert("tools".to_string(), tools.clone());
        }
        if !body.contains_key("metadata")
            && let Some(meta) = obj.get("metadata")
            && meta.is_object()
        {
            body.insert("metadata".to_string(), meta.clone());
        }
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Responses,
            model,
            body: Value::Object(body),
            headers: Default::default(),
            source_ref,
            source_kind: Some("log".to_string()),
        });
    }

    // 4. Log export with input_history (Chat Completions API)
    if let Some(history) = obj.get("input_history").and_then(Value::as_array)
        && !history.is_empty()
    {
        let model = obj
            .get("model")
            .and_then(Value::as_str)
            .ok_or_else(|| AssayError::Validation("log missing model".to_string()))?
            .to_string();
        let mut body = obj
            .get("params")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        body.insert("model".to_string(), Value::String(model.clone()));
        body.insert("messages".to_string(), Value::Array(history.clone()));
        if !body.contains_key("tools")
            && let Some(tools) = obj.get("tools")
            && !tools.is_null()
        {
            body.insert("tools".to_string(), tools.clone());
        }
        return Ok(CanonicalRequest {
            api_kind: ApiKind::Chat,
            model,
            body: Value::Object(body),
            headers: Default::default(),
            source_ref,
            source_kind: Some("log".to_string()),
        });
    }

    Err(AssayError::Validation(
        "source JSON must contain (model + input/messages/questions) or (model + responses_input_history/input_history)"
            .to_string(),
    ))
}

fn normalize_decision_input_item(entry: &Value) -> Value {
    let Some(obj) = entry.as_object() else {
        return entry.clone();
    };
    let mut out = obj.clone();
    if let Some(Value::String(text)) = obj.get("content") {
        out.insert(
            "content".to_string(),
            json!([{"type": "input_text", "text": text}]),
        );
    }
    Value::Object(out)
}

pub fn apply_candidate_patch(
    base: &CanonicalRequest,
    patch: &CandidatePatch,
) -> Result<CanonicalRequest> {
    let mut next = base.clone();

    if let Some(instructions) = &patch.instructions {
        set_prompt_text(&mut next, instructions)?;
    }

    if !patch.instructions_replace.is_empty() {
        apply_instructions_replace(&mut next, &patch.instructions_replace);
    }

    if let Some(input_text) = &patch.input_text {
        replace_first_user_text(&mut next, input_text);
    }

    for (path, val) in &patch.body_set {
        set_dot_path(&mut next.body, path, val.clone())?;
    }

    for path in &patch.body_del {
        delete_dot_path(&mut next.body, path);
    }

    if !patch.metadata.is_empty() && next.api_kind == ApiKind::Responses {
        let obj = next
            .body
            .as_object_mut()
            .ok_or_else(|| AssayError::Validation("request body must be an object".to_string()))?;
        let meta = obj
            .entry("metadata")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(meta_obj) = meta.as_object_mut() {
            for (k, v) in &patch.metadata {
                meta_obj.insert(k.clone(), v.clone());
            }
        }
    }

    for (k, v) in &patch.headers {
        next.headers.insert(k.clone(), v.clone());
    }

    if let Some(model) = next.body.get("model").and_then(Value::as_str) {
        next.model = model.to_string();
    }

    Ok(next)
}

/// Resolve the effective base request for a candidate by applying any ancestor
/// candidate patches (`parent_id` chain) in root-to-parent order on top of
/// `baseline`. Returns `(parent_request, direct_parent_label)`.
pub fn resolve_candidate_base_request(
    baseline: &CanonicalRequest,
    candidates: &[Candidate],
    candidate: &Candidate,
) -> Result<(CanonicalRequest, Option<String>)> {
    let Some(mut cur_ref) = candidate
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok((baseline.clone(), None));
    };

    let mut visited = HashSet::new();
    visited.insert(candidate.id.clone());
    let mut chain: Vec<&Candidate> = Vec::new();
    let mut direct_parent_label: Option<String> = None;

    loop {
        let parent = candidates
            .iter()
            .find(|c| c.id == cur_ref)
            .or_else(|| candidates.iter().find(|c| c.label == cur_ref))
            .ok_or_else(|| {
                AssayError::NotFound(format!("parent candidate '{cur_ref}' not found"))
            })?;
        if !visited.insert(parent.id.clone()) {
            return Err(AssayError::Validation(format!(
                "cycle detected in candidate parent chain at '{}'",
                parent.id
            )));
        }
        if direct_parent_label.is_none() {
            direct_parent_label = Some(parent.label.clone());
        }
        chain.push(parent);
        match parent
            .parent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(next_ref) => cur_ref = next_ref,
            None => break,
        }
    }

    chain.reverse();
    let mut req = baseline.clone();
    for anc in chain {
        req = apply_candidate_patch(&req, &anc.patch)?;
    }
    Ok((req, direct_parent_label))
}

pub fn extract_prompt_text(req: &CanonicalRequest) -> String {
    match req.api_kind {
        ApiKind::Responses => req
            .body
            .get("instructions")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ApiKind::Chat => {
            let mut parts = Vec::new();
            if let Some(messages) = req.body.get("messages").and_then(Value::as_array) {
                for msg in messages {
                    let role = msg.get("role").and_then(Value::as_str).unwrap_or_default();
                    if matches!(role, "system" | "developer")
                        && let Some(content) = msg.get("content")
                    {
                        parts.push(flatten_message_content(content));
                    }
                }
            }
            parts.join("\n\n")
        }
        ApiKind::Decisions => extract_decision_instructions(&req.body),
    }
}

fn extract_decision_instructions(body: &Value) -> String {
    if let Some(arr) = body.get("questions").and_then(Value::as_array) {
        let items: Vec<(String, String)> = arr
            .iter()
            .enumerate()
            .filter_map(|(i, q)| {
                let inst = q.get("instructions").and_then(Value::as_str)?;
                let name = q
                    .get("name")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("question_{}", i + 1));
                Some((name, inst.to_string()))
            })
            .collect();
        return join_decision_instructions(&items);
    }
    if let Some(map) = body.get("questions").and_then(Value::as_object) {
        let items: Vec<(String, String)> = map
            .iter()
            .filter_map(|(name, q)| {
                let inst = q.get("instructions").and_then(Value::as_str)?;
                Some((name.clone(), inst.to_string()))
            })
            .collect();
        return join_decision_instructions(&items);
    }
    body.get("instructions")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn join_decision_instructions(items: &[(String, String)]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].1.clone(),
        _ => items
            .iter()
            .map(|(name, inst)| format!("### {name}\n{inst}"))
            .collect::<Vec<_>>()
            .join("\n\n"),
    }
}

fn parse_named_decision_sections(text: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("### ") {
            let name = rest.trim();
            if !name.is_empty() {
                sections.push((name.to_string(), Vec::new()));
                continue;
            }
        }
        if let Some((_, body)) = sections.last_mut() {
            body.push(line);
        }
    }
    sections
        .into_iter()
        .map(|(name, lines)| (name, lines.join("\n").trim().to_string()))
        .collect()
}

pub fn set_prompt_text(req: &mut CanonicalRequest, text: &str) -> Result<()> {
    let obj = req
        .body
        .as_object_mut()
        .ok_or_else(|| AssayError::Validation("request body must be an object".to_string()))?;
    match req.api_kind {
        ApiKind::Responses => {
            obj.insert("instructions".to_string(), Value::String(text.to_string()));
        }
        ApiKind::Chat => {
            let messages = obj
                .entry("messages")
                .or_insert_with(|| Value::Array(Vec::new()));
            let arr = messages
                .as_array_mut()
                .ok_or_else(|| AssayError::Validation("messages must be an array".to_string()))?;
            if let Some(first_sys) = arr.iter_mut().find(|m| {
                matches!(
                    m.get("role").and_then(Value::as_str),
                    Some("system" | "developer")
                )
            }) {
                if let Some(mobj) = first_sys.as_object_mut() {
                    mobj.insert("content".to_string(), Value::String(text.to_string()));
                }
            } else {
                arr.insert(0, json!({"role": "system", "content": text}));
            }
        }
        ApiKind::Decisions => {
            if let Some(questions) = obj.get_mut("questions") {
                if let Some(arr) = questions.as_array_mut() {
                    if arr.len() <= 1 {
                        if let Some(first) = arr.first_mut().and_then(Value::as_object_mut) {
                            first.insert(
                                "instructions".to_string(),
                                Value::String(text.to_string()),
                            );
                        } else {
                            arr.push(
                                json!({"type": "choice", "name": "decision", "instructions": text}),
                            );
                        }
                    } else {
                        let parsed = parse_named_decision_sections(text);
                        if parsed.is_empty() {
                            if let Some(first) = arr.first_mut().and_then(Value::as_object_mut) {
                                first.insert(
                                    "instructions".to_string(),
                                    Value::String(text.to_string()),
                                );
                            }
                        } else {
                            for (name, inst) in parsed {
                                if let Some(target) = arr.iter_mut().find(|q| {
                                    q.get("name").and_then(Value::as_str) == Some(name.as_str())
                                }) && let Some(qobj) = target.as_object_mut()
                                {
                                    qobj.insert("instructions".to_string(), Value::String(inst));
                                }
                            }
                        }
                    }
                } else if let Some(map) = questions.as_object_mut() {
                    if map.len() <= 1 {
                        if let Some((_, first)) = map.iter_mut().next()
                            && let Some(qobj) = first.as_object_mut()
                        {
                            qobj.insert(
                                "instructions".to_string(),
                                Value::String(text.to_string()),
                            );
                        }
                    } else {
                        let parsed = parse_named_decision_sections(text);
                        for (name, inst) in parsed {
                            if let Some(qobj) = map.get_mut(&name).and_then(Value::as_object_mut) {
                                qobj.insert("instructions".to_string(), Value::String(inst));
                            }
                        }
                    }
                }
            } else {
                obj.insert("instructions".to_string(), Value::String(text.to_string()));
            }
        }
    }
    Ok(())
}

fn apply_replacements_to_str(input: &str, pairs: &[(String, String)]) -> Option<String> {
    let mut current = input.to_string();
    let mut changed = false;
    for (from, to) in pairs {
        if !from.is_empty() && current.contains(from.as_str()) {
            current = current.replace(from, to);
            changed = true;
        }
    }
    changed.then_some(current)
}

fn apply_instructions_replace(req: &mut CanonicalRequest, pairs: &[(String, String)]) {
    match req.api_kind {
        ApiKind::Responses => {
            if let Some(existing) = req.body.get("instructions").and_then(Value::as_str)
                && let Some(updated) = apply_replacements_to_str(existing, pairs)
                && let Some(obj) = req.body.as_object_mut()
            {
                obj.insert("instructions".to_string(), Value::String(updated));
            }
        }
        ApiKind::Chat => {
            let Some(messages) = req.body.get_mut("messages").and_then(Value::as_array_mut) else {
                return;
            };
            for msg in messages.iter_mut() {
                let is_sys = matches!(
                    msg.get("role").and_then(Value::as_str),
                    Some("system" | "developer")
                );
                if !is_sys {
                    continue;
                }
                if let Some(content) = msg.get_mut("content") {
                    if let Some(s) = content.as_str() {
                        if let Some(updated) = apply_replacements_to_str(s, pairs) {
                            *content = Value::String(updated);
                        }
                    } else if let Some(parts) = content.as_array_mut() {
                        for part in parts.iter_mut() {
                            if let Some(text) = part.get("text").and_then(Value::as_str)
                                && let Some(updated) = apply_replacements_to_str(text, pairs)
                                && let Some(pobj) = part.as_object_mut()
                            {
                                pobj.insert("text".to_string(), Value::String(updated));
                            }
                        }
                    }
                }
            }
        }
        ApiKind::Decisions => {
            if let Some(questions) = req.body.get_mut("questions") {
                if let Some(arr) = questions.as_array_mut() {
                    for q in arr.iter_mut() {
                        if let Some(existing) = q.get("instructions").and_then(Value::as_str)
                            && let Some(updated) = apply_replacements_to_str(existing, pairs)
                            && let Some(qobj) = q.as_object_mut()
                        {
                            qobj.insert("instructions".to_string(), Value::String(updated));
                        }
                    }
                } else if let Some(map) = questions.as_object_mut() {
                    for q in map.values_mut() {
                        if let Some(existing) = q.get("instructions").and_then(Value::as_str)
                            && let Some(updated) = apply_replacements_to_str(existing, pairs)
                            && let Some(qobj) = q.as_object_mut()
                        {
                            qobj.insert("instructions".to_string(), Value::String(updated));
                        }
                    }
                }
            }
        }
    }
}

fn replace_first_user_text(req: &mut CanonicalRequest, text: &str) {
    if req.api_kind == ApiKind::Decisions
        && req.body.get("state").is_some_and(Value::is_string)
        && let Some(obj) = req.body.as_object_mut()
    {
        obj.insert("state".to_string(), Value::String(text.to_string()));
        return;
    }
    let key = match req.api_kind {
        ApiKind::Responses => "input",
        ApiKind::Chat => "messages",
        ApiKind::Decisions => {
            if req.body.get("input").is_some_and(Value::is_array) {
                "input"
            } else {
                "messages"
            }
        }
    };
    let Some(items) = req.body.get_mut(key).and_then(Value::as_array_mut) else {
        return;
    };
    for item in items.iter_mut() {
        let is_user = item.get("role").and_then(Value::as_str) == Some("user");
        if !is_user {
            continue;
        }
        if let Some(content) = item.get_mut("content") {
            if content.is_string() {
                *content = Value::String(text.to_string());
                return;
            }
            if let Some(parts) = content.as_array_mut() {
                for part in parts.iter_mut() {
                    if let Some(pobj) = part.as_object_mut()
                        && pobj.contains_key("text")
                    {
                        pobj.insert("text".to_string(), Value::String(text.to_string()));
                        return;
                    }
                }
            }
        }
    }
}

pub fn set_dot_path(target: &mut Value, path: &str, value: Value) -> Result<()> {
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Err(AssayError::Validation(
            "body_set path cannot be empty".to_string(),
        ));
    }
    let mut cursor = target;
    for seg in &segments[..segments.len() - 1] {
        let array_idx = seg
            .parse::<usize>()
            .ok()
            .filter(|&i| cursor.as_array().is_some_and(|a| i < a.len()));
        if let Some(idx) = array_idx {
            cursor = &mut cursor.as_array_mut().expect("array verified")[idx];
            continue;
        }
        if !cursor.is_object() {
            *cursor = Value::Object(Map::new());
        }
        let obj = cursor.as_object_mut().expect("object ensured");
        cursor = obj
            .entry((*seg).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    let last = segments[segments.len() - 1];
    let last_idx = last
        .parse::<usize>()
        .ok()
        .filter(|&i| cursor.as_array().is_some_and(|a| i < a.len()));
    if let Some(idx) = last_idx {
        cursor.as_array_mut().expect("array verified")[idx] = value;
        return Ok(());
    }
    if !cursor.is_object() {
        *cursor = Value::Object(Map::new());
    }
    cursor
        .as_object_mut()
        .expect("object ensured")
        .insert(last.to_string(), value);
    Ok(())
}

pub fn delete_dot_path(target: &mut Value, path: &str) {
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return;
    }
    let mut cursor = target;
    for seg in &segments[..segments.len() - 1] {
        let next = match cursor {
            Value::Array(arr) => seg.parse::<usize>().ok().and_then(|idx| arr.get_mut(idx)),
            Value::Object(obj) => obj.get_mut(*seg),
            _ => None,
        };
        let Some(next) = next else {
            return;
        };
        cursor = next;
    }
    let last = segments[segments.len() - 1];
    match cursor {
        Value::Array(arr) => {
            if let Ok(idx) = last.parse::<usize>()
                && idx < arr.len()
            {
                arr.remove(idx);
            }
        }
        Value::Object(obj) => {
            obj.remove(last);
        }
        _ => {}
    }
}

pub fn parse_cli_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_string()))
}

pub fn flatten_message_content(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| {
                if let Some(s) = item.as_str() {
                    Some(s.to_string())
                } else {
                    item.get("text")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

pub fn extract_response_summary(resp: &Value, kind: ApiKind) -> ResponseSummary {
    let mut out = ResponseSummary {
        response_id: resp
            .get("id")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        ..Default::default()
    };

    if let Some(usage) = resp.get("usage").and_then(Value::as_object) {
        out.usage = UsageSummary {
            input_tokens: usage
                .get("input_tokens")
                .or_else(|| usage.get("prompt_tokens"))
                .and_then(Value::as_u64),
            output_tokens: usage
                .get("output_tokens")
                .or_else(|| usage.get("completion_tokens"))
                .and_then(Value::as_u64),
            total_tokens: usage.get("total_tokens").and_then(Value::as_u64),
        };
    }

    match kind {
        ApiKind::Responses => {
            out.finish_reason = resp
                .get("status")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let mut texts = Vec::new();
            let has_top_output_text = resp
                .get("output_text")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty());
            if has_top_output_text
                && let Some(output_text) = resp.get("output_text").and_then(Value::as_str)
            {
                texts.push(output_text.to_string());
            }
            if let Some(items) = resp.get("output").and_then(Value::as_array) {
                for item in items {
                    let typ = item.get("type").and_then(Value::as_str).unwrap_or_default();
                    if typ == "function_call" {
                        let name = item
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_string();
                        let call_id = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        let raw_args = item.get("arguments").cloned().unwrap_or(Value::Null);
                        let arguments = match raw_args {
                            Value::String(s) => {
                                serde_json::from_str(&s).unwrap_or(Value::String(s))
                            }
                            other => other,
                        };
                        out.tool_calls.push(ToolCallSummary {
                            name,
                            call_id,
                            arguments,
                        });
                    } else if typ == "message"
                        && !has_top_output_text
                        && let Some(content) = item.get("content")
                    {
                        let flat = flatten_message_content(content);
                        if !flat.is_empty() {
                            texts.push(flat);
                        }
                    }
                }
            }
            out.text = texts.join("\n").trim().to_string();
        }
        ApiKind::Chat => {
            if let Some(choice) = resp
                .get("choices")
                .and_then(Value::as_array)
                .and_then(|c| c.first())
            {
                out.finish_reason = choice
                    .get("finish_reason")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                if let Some(msg) = choice.get("message") {
                    if let Some(content) = msg.get("content") {
                        out.text = flatten_message_content(content).trim().to_string();
                    }
                    if let Some(calls) = msg.get("tool_calls").and_then(Value::as_array) {
                        for call in calls {
                            let fn_obj = call.get("function").unwrap_or(call);
                            let name = fn_obj
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown")
                                .to_string();
                            let call_id = call
                                .get("id")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let raw_args = fn_obj.get("arguments").cloned().unwrap_or(Value::Null);
                            let arguments = match raw_args {
                                Value::String(s) => {
                                    serde_json::from_str(&s).unwrap_or(Value::String(s))
                                }
                                other => other,
                            };
                            out.tool_calls.push(ToolCallSummary {
                                name,
                                call_id,
                                arguments,
                            });
                        }
                    }
                }
            }
        }
        ApiKind::Decisions => {
            let mut lines = Vec::new();
            if let Some(arr) = resp.get("answers").and_then(Value::as_array) {
                for item in arr {
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("decision")
                        .to_string();
                    let kind = item
                        .get("type")
                        .or_else(|| item.get("kind"))
                        .and_then(Value::as_str)
                        .unwrap_or("choice")
                        .to_string();
                    let choice = item
                        .get("choice")
                        .or_else(|| item.get("value"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    let probability = item.get("probability").and_then(Value::as_f64);
                    let confidence = item.get("confidence").and_then(Value::as_f64);
                    let mut probabilities = Vec::new();
                    if let Some(probs) = item.get("probabilities").and_then(Value::as_array) {
                        for p in probs {
                            if let (Some(val), Some(prob)) = (
                                p.get("value").and_then(Value::as_str),
                                p.get("probability").and_then(Value::as_f64),
                            ) {
                                probabilities.push(DecisionProbability {
                                    value: val.to_string(),
                                    probability: prob,
                                });
                            }
                        }
                    } else if let Some(probs) = item.get("probabilities").and_then(Value::as_object)
                    {
                        for (val, prob) in probs {
                            if let Some(prob_f) = prob.as_f64() {
                                probabilities.push(DecisionProbability {
                                    value: val.clone(),
                                    probability: prob_f,
                                });
                            }
                        }
                    }
                    lines.push(format_decision_line(
                        &name,
                        choice.as_deref(),
                        probability,
                        confidence,
                        &probabilities,
                    ));
                    out.decisions.push(DecisionAnswerSummary {
                        name,
                        kind,
                        choice,
                        probability,
                        confidence,
                        probabilities,
                    });
                }
            } else if let Some(map) = resp.get("answers").and_then(Value::as_object) {
                for (name, item) in map {
                    let kind = item
                        .get("kind")
                        .or_else(|| item.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("choice")
                        .to_string();
                    let choice = item
                        .get("choice")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("value").and_then(Value::as_str))
                        .map(ToString::to_string);
                    let probability = item
                        .get("probability")
                        .and_then(Value::as_f64)
                        .or_else(|| item.get("value").and_then(Value::as_f64));
                    let confidence = item.get("confidence").and_then(Value::as_f64);
                    lines.push(format_decision_line(
                        name,
                        choice.as_deref(),
                        probability,
                        confidence,
                        &[],
                    ));
                    out.decisions.push(DecisionAnswerSummary {
                        name: name.clone(),
                        kind,
                        choice,
                        probability,
                        confidence,
                        probabilities: Vec::new(),
                    });
                }
            }
            if !out.decisions.is_empty() {
                out.finish_reason = Some("stop".to_string());
            }
            out.text = lines.join("\n");
        }
    }
    out
}

fn format_decision_line(
    name: &str,
    choice: Option<&str>,
    probability: Option<f64>,
    confidence: Option<f64>,
    probabilities: &[DecisionProbability],
) -> String {
    let mut parts = Vec::new();
    if let Some(c) = choice {
        if let Some(matched) = probabilities.iter().find(|p| p.value == c) {
            parts.push(format!("{c} ({:.0}%)", matched.probability * 100.0));
        } else {
            parts.push(c.to_string());
        }
    } else if let Some(prob) = probability {
        parts.push(format!("{:.1}%", prob * 100.0));
    }
    if let Some(conf) = confidence {
        parts.push(format!("conf {conf:.2}"));
    }
    if parts.is_empty() {
        name.to_string()
    } else {
        format!("{name}: {}", parts.join(", "))
    }
}

pub fn extract_run_messages(
    request: &Value,
    response: &Value,
    kind: ApiKind,
) -> Vec<RunMessageItem> {
    let mut items = Vec::new();
    match kind {
        ApiKind::Responses => {
            if let Some(arr) = request.get("input").and_then(Value::as_array) {
                for entry in arr {
                    push_responses_item(&mut items, entry, false);
                }
            }
            if let Some(arr) = response.get("output").and_then(Value::as_array) {
                for entry in arr {
                    push_responses_item(&mut items, entry, true);
                }
            } else if let Some(txt) = response.get("output_text").and_then(Value::as_str)
                && !txt.trim().is_empty()
            {
                items.push(make_msg(
                    "assistant",
                    None,
                    None,
                    txt.to_string(),
                    true,
                    false,
                ));
            }
        }
        ApiKind::Chat => {
            if let Some(arr) = request.get("messages").and_then(Value::as_array) {
                for entry in arr {
                    let role = entry.get("role").and_then(Value::as_str).unwrap_or("user");
                    if matches!(role, "system" | "developer") {
                        continue;
                    }
                    push_chat_message(&mut items, entry, false);
                }
            }
            if let Some(msg) = response.pointer("/choices/0/message") {
                push_chat_message(&mut items, msg, true);
            }
        }
        ApiKind::Decisions => {
            if let Some(arr) = request.get("input").and_then(Value::as_array) {
                for entry in arr {
                    push_responses_item(&mut items, entry, false);
                }
            } else if let Some(arr) = request.get("messages").and_then(Value::as_array) {
                for entry in arr {
                    let role = entry.get("role").and_then(Value::as_str).unwrap_or("user");
                    if matches!(role, "system" | "developer") {
                        continue;
                    }
                    push_chat_message(&mut items, entry, false);
                }
            } else if let Some(state) = request.get("state").and_then(Value::as_str)
                && !state.trim().is_empty()
            {
                items.push(make_msg(
                    "user",
                    None,
                    None,
                    pretty_if_json(state),
                    false,
                    false,
                ));
            }
            if let Some(q_summary) = summarize_decision_questions(request) {
                items.push(make_msg(
                    "decision_question",
                    None,
                    None,
                    q_summary,
                    false,
                    false,
                ));
            }
            let summary = extract_response_summary(response, ApiKind::Decisions);
            if !summary.decisions.is_empty() {
                for ans in &summary.decisions {
                    let mut lines = Vec::new();
                    if let Some(ref c) = ans.choice {
                        lines.push(format!("choice: {c}"));
                    }
                    if let Some(p) = ans.probability {
                        lines.push(format!("probability: {:.2}%", p * 100.0));
                    }
                    if let Some(conf) = ans.confidence {
                        lines.push(format!("confidence: {conf:.2}"));
                    }
                    if !ans.probabilities.is_empty() {
                        let dist = ans
                            .probabilities
                            .iter()
                            .map(|p| format!("{}: {:.1}%", p.value, p.probability * 100.0))
                            .collect::<Vec<_>>()
                            .join(" · ");
                        lines.push(format!("distribution: {dist}"));
                    }
                    items.push(make_msg(
                        "decision",
                        Some(ans.name.clone()),
                        None,
                        lines.join("\n"),
                        true,
                        false,
                    ));
                }
            }
        }
    }
    items
}

fn summarize_decision_questions(request: &Value) -> Option<String> {
    let mut blocks = Vec::new();
    if let Some(arr) = request.get("questions").and_then(Value::as_array) {
        for q in arr {
            let name = q.get("name").and_then(Value::as_str).unwrap_or("decision");
            let kind = q.get("type").and_then(Value::as_str).unwrap_or("choice");
            let mut lines = vec![format!("{name} ({kind})")];
            if let Some(choices) = q.get("choices").and_then(Value::as_array) {
                for ch in choices {
                    if let Some(val) = ch.get("value").and_then(Value::as_str) {
                        let desc = ch
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if desc.is_empty() {
                            lines.push(format!("  - {val}"));
                        } else {
                            lines.push(format!("  - {val}: {desc}"));
                        }
                    }
                }
            }
            blocks.push(lines.join("\n"));
        }
    } else if let Some(map) = request.get("questions").and_then(Value::as_object) {
        for (name, q) in map {
            let kind = q.get("kind").and_then(Value::as_str).unwrap_or("choice");
            let mut lines = vec![format!("{name} ({kind})")];
            if let Some(criteria) = q.get("criteria").and_then(Value::as_object) {
                for (val, desc) in criteria {
                    lines.push(format!("  - {val}: {}", desc.as_str().unwrap_or_default()));
                }
            }
            blocks.push(lines.join("\n"));
        }
    }
    if blocks.is_empty() {
        None
    } else {
        Some(blocks.join("\n\n"))
    }
}

fn push_responses_item(items: &mut Vec<RunMessageItem>, entry: &Value, is_output: bool) {
    let typ = entry
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if typ == "function_call" {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("tool")
            .to_string();
        let call_id = entry
            .get("call_id")
            .or_else(|| entry.get("id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let content = pretty_tool_args(entry.get("arguments"));
        items.push(make_msg(
            "tool_call",
            Some(name),
            call_id,
            content,
            is_output,
            false,
        ));
        return;
    }
    if typ == "function_call_output" {
        let call_id = entry
            .get("call_id")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let content = match entry.get("output") {
            Some(Value::String(s)) => pretty_if_json(s),
            Some(other) => serde_json::to_string_pretty(other).unwrap_or_default(),
            None => String::new(),
        };
        items.push(make_msg(
            "tool_result",
            None,
            call_id,
            content,
            is_output,
            false,
        ));
        return;
    }
    if typ == "reasoning" {
        let mut summary_parts = Vec::new();
        if let Some(arr) = entry.get("summary").and_then(Value::as_array) {
            for s in arr {
                if let Some(txt) = s.get("text").and_then(Value::as_str)
                    && !txt.trim().is_empty()
                {
                    summary_parts.push(txt.to_string());
                }
            }
        }
        if !summary_parts.is_empty() {
            items.push(make_msg(
                "reasoning",
                None,
                None,
                summary_parts.join("\n"),
                is_output,
                false,
            ));
        } else if let Some(enc) = entry.get("encrypted_content").and_then(Value::as_str) {
            items.push(make_msg(
                "reasoning",
                None,
                None,
                format!("ENCRYPTED · {} chars", enc.len()),
                is_output,
                true,
            ));
        }
        return;
    }

    let role = entry
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or(if is_output { "assistant" } else { "user" });
    if matches!(role, "system" | "developer") {
        return;
    }
    let content = entry
        .get("content")
        .map(flatten_message_content)
        .unwrap_or_default();
    if !content.trim().is_empty() {
        items.push(make_msg(role, None, None, content, is_output, false));
    }
}

fn push_chat_message(items: &mut Vec<RunMessageItem>, entry: &Value, is_output: bool) {
    let role = entry
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or(if is_output { "assistant" } else { "user" });
    if role == "tool" {
        let call_id = entry
            .get("tool_call_id")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let content = entry
            .get("content")
            .map(flatten_message_content)
            .map(|s| pretty_if_json(&s))
            .unwrap_or_default();
        items.push(make_msg(
            "tool_result",
            None,
            call_id,
            content,
            is_output,
            false,
        ));
        return;
    }
    if let Some(content) = entry.get("content") {
        let flat = flatten_message_content(content);
        if !flat.trim().is_empty() {
            items.push(make_msg(role, None, None, flat, is_output, false));
        }
    }
    if let Some(calls) = entry.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let fn_obj = call.get("function").unwrap_or(call);
            let name = fn_obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let call_id = call
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let content = pretty_tool_args(fn_obj.get("arguments"));
            items.push(make_msg(
                "tool_call",
                Some(name),
                call_id,
                content,
                is_output,
                false,
            ));
        }
    }
}

fn pretty_tool_args(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => pretty_if_json(s),
        Some(other) => serde_json::to_string_pretty(other).unwrap_or_default(),
        None => String::new(),
    }
}

fn pretty_if_json(raw: &str) -> String {
    let trimmed = raw.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
        && let Ok(pretty) = serde_json::to_string_pretty(&parsed)
    {
        return pretty;
    }
    raw.to_string()
}

fn make_msg(
    role: &str,
    name: Option<String>,
    call_id: Option<String>,
    content: String,
    is_output: bool,
    encrypted: bool,
) -> RunMessageItem {
    let line_count = content.lines().count().max(1);
    RunMessageItem {
        role: role.to_string(),
        name,
        call_id,
        content,
        is_output,
        encrypted,
        line_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_responses_log_and_applies_patch() {
        let log = json!({
            "model": "gpt-test",
            "responses_input_history": [{"role": "user", "content": "Open settings"}],
            "params": {
                "instructions": "Always check prerequisite before opening Settings.",
                "tool_choice": "auto"
            },
            "tools": [{"type": "function", "name": "open_settings"}]
        });
        let req = normalize_source_json(&log, Some("log_1".into())).unwrap();
        assert_eq!(req.api_kind, ApiKind::Responses);
        assert_eq!(
            extract_prompt_text(&req),
            "Always check prerequisite before opening Settings."
        );

        let mut patch = CandidatePatch {
            instructions: Some("Check prerequisite, then stop if missing.".into()),
            ..Default::default()
        };
        patch.body_set.insert("temperature".into(), json!(0));
        let patched = apply_candidate_patch(&req, &patch).unwrap();
        assert_eq!(
            extract_prompt_text(&patched),
            "Check prerequisite, then stop if missing."
        );
        assert_eq!(patched.body["temperature"], json!(0));
    }

    #[test]
    fn extracts_responses_tool_calls_and_usage() {
        let resp = json!({
            "id": "resp_123",
            "status": "completed",
            "usage": {"input_tokens": 120, "output_tokens": 35, "total_tokens": 155},
            "output": [
                {"type": "function_call", "call_id": "call_1", "name": "device_action", "arguments": "{\"action\":\"check\"}"}
            ]
        });
        let summary = extract_response_summary(&resp, ApiKind::Responses);
        assert_eq!(summary.tool_calls.len(), 1);
        assert_eq!(summary.tool_calls[0].name, "device_action");
        assert_eq!(summary.tool_calls[0].arguments["action"], "check");
        assert_eq!(summary.usage.total_tokens, Some(155));
    }

    #[test]
    fn extracts_run_messages_for_responses_and_chat() {
        let req = json!({
            "instructions": "System instructions stay out of timeline.",
            "input": [
                {"role": "developer", "content": "Hidden dev note"},
                {"role": "user", "content": "Open pattern lock settings"},
                {"role": "assistant", "content": "Opening pattern lock screen."},
                {"type": "function_call", "call_id": "call_plan", "name": "make_plan", "arguments": "{\"steps\":1}"},
                {"type": "function_call_output", "call_id": "call_plan", "output": "Plan registered."},
                {"type": "reasoning", "encrypted_content": "abc123encryptedpayload"}
            ]
        });
        let resp = json!({
            "output": [
                {"type": "reasoning", "summary": [{"text": "Need to check device security first."}]},
                {"type": "function_call", "call_id": "call_chk", "name": "device_check", "arguments": "{\"property\":\"isDeviceSecure\"}"},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Checking lock state."}]}
            ]
        });
        let msgs = extract_run_messages(&req, &resp, ApiKind::Responses);
        assert_eq!(msgs.len(), 8);
        assert_eq!(msgs[0].role, "user");
        assert!(!msgs[0].is_output);
        assert_eq!(msgs[2].role, "tool_call");
        assert_eq!(msgs[2].name.as_deref(), Some("make_plan"));
        assert!(msgs[2].content.contains("\"steps\": 1"));
        assert_eq!(msgs[3].role, "tool_result");
        assert_eq!(msgs[3].call_id.as_deref(), Some("call_plan"));
        assert_eq!(msgs[4].role, "reasoning");
        assert!(msgs[4].encrypted);
        assert!(msgs[4].content.contains("ENCRYPTED"));
        assert!(!msgs[4].is_output);
        // Output items
        assert!(msgs[5].is_output);
        assert_eq!(msgs[5].role, "reasoning");
        assert!(!msgs[5].encrypted);
        assert!(msgs[6].is_output);
        assert_eq!(msgs[6].role, "tool_call");
        assert_eq!(msgs[6].name.as_deref(), Some("device_check"));
        assert!(msgs[7].is_output);
        assert_eq!(msgs[7].role, "assistant");
        assert_eq!(msgs[7].content, "Checking lock state.");

        let chat_req = json!({
            "messages": [
                {"role": "system", "content": "Be concise"},
                {"role": "user", "content": "Check billing"},
                {"role": "assistant", "content": "", "tool_calls": [{"id": "tc_1", "function": {"name": "get_plan", "arguments": "{\"uid\":7}"}}]},
                {"role": "tool", "tool_call_id": "tc_1", "content": "{\"tier\":\"pro\"}"}
            ]
        });
        let chat_resp = json!({
            "choices": [{
                "message": {"role": "assistant", "content": "Your plan is Pro."}
            }]
        });
        let chat_msgs = extract_run_messages(&chat_req, &chat_resp, ApiKind::Chat);
        assert_eq!(chat_msgs.len(), 4);
        assert_eq!(chat_msgs[0].role, "user");
        assert_eq!(chat_msgs[1].role, "tool_call");
        assert_eq!(chat_msgs[1].name.as_deref(), Some("get_plan"));
        assert_eq!(chat_msgs[2].role, "tool_result");
        assert!(chat_msgs[2].content.contains("\"tier\": \"pro\""));
        assert_eq!(chat_msgs[3].role, "assistant");
        assert!(chat_msgs[3].is_output);
        assert_eq!(chat_msgs[3].content, "Your plan is Pro.");
    }

    #[test]
    fn collects_multiple_responses_messages_and_deletes_array_dot_paths() {
        let resp = json!({
            "id": "resp_multi",
            "status": "completed",
            "output": [
                {"type": "message", "content": [{"type": "output_text", "text": "First paragraph."}]},
                {"type": "message", "content": [{"type": "output_text", "text": "Second paragraph."}]}
            ]
        });
        let summary = extract_response_summary(&resp, ApiKind::Responses);
        assert_eq!(summary.text, "First paragraph.\nSecond paragraph.");

        let mut body = json!({
            "tools": [
                {"name": "t0", "strict": true},
                {"name": "t1", "strict": false}
            ]
        });
        delete_dot_path(&mut body, "tools.0.strict");
        assert!(body["tools"][0].get("strict").is_none());
        assert_eq!(body["tools"][1]["strict"], false);
        delete_dot_path(&mut body, "tools.1");
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn resolve_candidate_base_request_detects_cycles_and_missing_parent() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({"instructions": "base"}),
            headers: std::collections::BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let a = Candidate {
            id: "cand_a".into(),
            experiment_id: "exp_1".into(),
            label: "a".into(),
            parent_id: Some("cand_b".into()),
            patch: CandidatePatch::default(),
            rationale: String::new(),
            created_at: String::new(),
        };
        let b = Candidate {
            id: "cand_b".into(),
            experiment_id: "exp_1".into(),
            label: "b".into(),
            parent_id: Some("cand_a".into()),
            patch: CandidatePatch::default(),
            rationale: String::new(),
            created_at: String::new(),
        };
        let err = resolve_candidate_base_request(&baseline, &[a.clone(), b], &a).unwrap_err();
        assert!(matches!(err, AssayError::Validation(_)));

        let orphan = Candidate {
            id: "cand_c".into(),
            experiment_id: "exp_1".into(),
            label: "c".into(),
            parent_id: Some("cand_missing".into()),
            patch: CandidatePatch::default(),
            rationale: String::new(),
            created_at: String::new(),
        };
        let err2 =
            resolve_candidate_base_request(&baseline, std::slice::from_ref(&orphan), &orphan)
                .unwrap_err();
        assert!(matches!(err2, AssayError::NotFound(_)));
    }

    #[test]
    fn apply_candidate_patch_applies_scenario_instructions_replace() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({"instructions": "Rule A\nCurrent: old step\n"}),
            headers: std::collections::BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let patch = CandidatePatch {
            instructions: Some("Rule A\nRule B\nCurrent: old step\n".into()),
            instructions_replace: vec![("Current: old step".into(), "Current: new step".into())],
            ..Default::default()
        };
        let patched = apply_candidate_patch(&baseline, &patch).unwrap();
        assert_eq!(
            patched.body["instructions"],
            "Rule A\nRule B\nCurrent: new step\n"
        );

        // No-op when instructions are absent (must not inject empty instructions)
        let empty_resp = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({"input": []}),
            headers: std::collections::BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let untouched = apply_candidate_patch(
            &empty_resp,
            &CandidatePatch {
                instructions_replace: vec![("missing".into(), "new".into())],
                ..Default::default()
            },
        )
        .unwrap();
        assert!(untouched.body.get("instructions").is_none());

        // Chat with multiple system/developer messages updates in place without duplicating
        let multi_chat = CanonicalRequest {
            api_kind: ApiKind::Chat,
            model: "gpt-test".into(),
            body: json!({
                "messages": [
                    {"role": "system", "content": "Base policy"},
                    {"role": "developer", "content": "Current: old step"},
                    {"role": "user", "content": "Hi"}
                ]
            }),
            headers: std::collections::BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let patched_chat = apply_candidate_patch(
            &multi_chat,
            &CandidatePatch {
                instructions_replace: vec![(
                    "Current: old step".into(),
                    "Current: new step".into(),
                )],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(patched_chat.body["messages"][0]["content"], "Base policy");
        assert_eq!(
            patched_chat.body["messages"][1]["content"],
            "Current: new step"
        );
    }

    #[test]
    fn normalizes_and_patches_decisions_log_and_responses() {
        let log = json!({
            "object": "decisions",
            "model": "decision-v1",
            "input_history": [{"role": "user", "content": "{\"proposed_tool\":\"read_state\"}"}],
            "params": [{
                "type": "choice",
                "name": "policy_allow",
                "instructions": "Allow only approved writes.",
                "choices": [
                    {"value": "allow", "description": "Within approved scope"},
                    {"value": "deny", "description": "Outside approved scope"}
                ]
            }]
        });
        let req = normalize_source_json(&log, Some("log_dec_1".into())).unwrap();
        assert_eq!(req.api_kind, ApiKind::Decisions);
        assert_eq!(req.api_kind.default_path(), "/v1/decisions");
        assert_eq!(extract_prompt_text(&req), "Allow only approved writes.");
        assert_eq!(
            req.body["input"][0]["content"][0]["type"],
            json!("input_text")
        );

        let patched = apply_candidate_patch(
            &req,
            &CandidatePatch {
                instructions: Some("Allow approved writes and read-only checks.".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            extract_prompt_text(&patched),
            "Allow approved writes and read-only checks."
        );

        let resp = json!({
            "id": "dec_123",
            "answers": [{
                "type": "choice",
                "name": "policy_allow",
                "choice": "allow",
                "probabilities": [
                    {"value": "allow", "probability": 0.61},
                    {"value": "deny", "probability": 0.39}
                ],
                "confidence": 0.22
            }]
        });
        let summary = extract_response_summary(&resp, ApiKind::Decisions);
        assert_eq!(summary.decisions.len(), 1);
        assert_eq!(summary.decisions[0].choice.as_deref(), Some("allow"));
        assert_eq!(summary.decisions[0].probabilities.len(), 2);
        assert!(summary.text.contains("allow"));

        let msgs = extract_run_messages(&patched.body, &resp, ApiKind::Decisions);
        assert!(msgs.iter().any(|m| m.role == "user" && !m.is_output));
        assert!(
            msgs.iter()
                .any(|m| m.role == "decision_question" && !m.is_output)
        );
        assert!(msgs.iter().any(|m| m.role == "decision" && m.is_output));

        // Map-format answers carrying both string value and numeric probability must preserve both
        let map_resp = json!({
            "answers": {
                "policy_allow": {
                    "kind": "choice",
                    "value": "allow",
                    "probability": 0.78,
                    "confidence": 0.56
                }
            }
        });
        let map_summary = extract_response_summary(&map_resp, ApiKind::Decisions);
        assert_eq!(map_summary.decisions.len(), 1);
        assert_eq!(map_summary.decisions[0].choice.as_deref(), Some("allow"));
        assert_eq!(map_summary.decisions[0].probability, Some(0.78));

        // Messages-based Decisions request supports input_text replacement and message timeline extraction
        let msg_dec = normalize_source_json(
            &json!({
                "model": "decision-v1",
                "messages": [{"role": "user", "content": "old state"}],
                "questions": [{"type": "choice", "name": "ok", "instructions": "Check."}]
            }),
            None,
        )
        .unwrap();
        let patched_msg_dec = apply_candidate_patch(
            &msg_dec,
            &CandidatePatch {
                input_text: Some("new state".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(patched_msg_dec.body["messages"][0]["content"], "new state");
        let dec_msgs = extract_run_messages(&patched_msg_dec.body, &map_resp, ApiKind::Decisions);
        assert!(
            dec_msgs
                .iter()
                .any(|m| m.role == "user" && m.content.contains("new state"))
        );
    }
}
