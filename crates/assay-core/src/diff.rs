use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;
use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};

use crate::canonical::{apply_candidate_patch, extract_prompt_text};
use crate::models::{
    ApiKind, BaselineDiffView, Candidate, CandidateDiffView, CanonicalRequest, DiffHunk,
    InlineSegKind, InlineSegment, TranslationEntry, TranslationStatus,
};

pub fn compute_hunk_hash(before: &str, after: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(before.trim_end_matches('\n').as_bytes());
    hasher.update(b"\0");
    hasher.update(after.trim_end_matches('\n').as_bytes());
    hex::encode(hasher.finalize())
}

fn ensure_trailing_newline(s: &str) -> Cow<'_, str> {
    if s.is_empty() || s.ends_with('\n') {
        Cow::Borrowed(s)
    } else {
        Cow::Owned(format!("{s}\n"))
    }
}

fn extract_prompt_section_label(
    all_lines: &[&str],
    line_1based: usize,
    hunk_text: &str,
) -> Option<String> {
    // 1. Check if the hunk itself starts with a markdown heading (`# ...`) or bold lead-in (`- **...**`)
    if let Some(first) = hunk_text.lines().find(|l| !l.trim().is_empty()) {
        let trimmed = first.trim();
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            if !heading.is_empty() && heading.chars().count() <= 64 {
                return Some(heading.to_string());
            }
        }
        if let Some(start) = trimmed.find("**") {
            let rest = &trimmed[start + 2..];
            if let Some(end) = rest.find("**") {
                let candidate = rest[..end]
                    .trim()
                    .trim_end_matches(['.', ':', '：', '。'])
                    .trim();
                if !candidate.is_empty() && candidate.chars().count() <= 64 {
                    return Some(candidate.replace('`', ""));
                }
            }
        }
    }
    // 2. Otherwise walk upward for the nearest markdown heading (`# ...` / `## ...`)
    let up_to = line_1based.saturating_sub(1).min(all_lines.len());
    for line in all_lines[..up_to].iter().rev() {
        let t = line.trim();
        if t.starts_with('#') {
            let heading = t.trim_start_matches('#').trim();
            if !heading.is_empty() && heading.chars().count() <= 64 {
                return Some(heading.to_string());
            }
        }
    }
    None
}

pub fn compute_prompt_hunks(
    before_text: &str,
    after_text: &str,
    translations: &HashMap<String, TranslationEntry>,
) -> (Vec<DiffHunk>, usize, usize) {
    let norm_before = ensure_trailing_newline(before_text);
    let norm_after = ensure_trailing_newline(after_text);
    let diff = TextDiff::from_lines(norm_before.as_ref(), norm_after.as_ref());
    let base_lines: Vec<&str> = before_text.lines().collect();
    let mut hunks = Vec::new();
    let mut total_added = 0usize;
    let mut total_removed = 0usize;
    let mut prev_old_end = 0usize;

    for group in diff.grouped_ops(0) {
        let mut before_lines = Vec::new();
        let mut after_lines = Vec::new();
        let mut before_start = usize::MAX;
        let mut after_start = usize::MAX;
        let mut old_end = 0usize;
        let mut group_added = 0usize;
        let mut group_removed = 0usize;

        for op in &group {
            let old_r = op.old_range();
            let new_r = op.new_range();
            before_start = before_start.min(old_r.start + 1);
            after_start = after_start.min(new_r.start + 1);
            old_end = old_end.max(old_r.end);

            for change in diff.iter_changes(op) {
                let line = change.value().trim_end_matches('\n');
                match change.tag() {
                    ChangeTag::Delete => {
                        before_lines.push(line.to_string());
                        group_removed += 1;
                    }
                    ChangeTag::Insert => {
                        after_lines.push(line.to_string());
                        group_added += 1;
                    }
                    ChangeTag::Equal => {
                        before_lines.push(line.to_string());
                        after_lines.push(line.to_string());
                    }
                }
            }
        }

        let before_str = before_lines.join("\n");
        let after_str = after_lines.join("\n");
        if before_str == after_str || (before_str.trim().is_empty() && after_str.trim().is_empty())
        {
            continue;
        }
        total_added += group_added;
        total_removed += group_removed;

        let idx = hunks.len();
        let content_hash = compute_hunk_hash(&before_str, &after_str);
        let (before_segments, after_segments) = compute_inline_segments(&before_str, &after_str);
        let resolved_before_start = if before_start == usize::MAX {
            1
        } else {
            before_start
        };
        let resolved_after_start = if after_start == usize::MAX {
            1
        } else {
            after_start
        };
        let collapsed_before_lines = resolved_before_start.saturating_sub(prev_old_end + 1);
        prev_old_end = old_end;

        let (translation_status, before_zh, after_zh, translation_error) =
            lookup_translation(translations, &content_hash);
        let section_label = extract_prompt_section_label(
            &base_lines,
            resolved_before_start,
            if !after_str.is_empty() {
                &after_str
            } else {
                &before_str
            },
        );

        hunks.push(DiffHunk {
            hunk_id: format!("hunk_{}", idx + 1),
            content_hash,
            index: idx,
            before_start: resolved_before_start,
            before_count: before_lines.len(),
            after_start: resolved_after_start,
            after_count: after_lines.len(),
            collapsed_before_lines,
            before: before_str,
            after: after_str,
            before_segments,
            after_segments,
            translation_status,
            before_zh,
            after_zh,
            translation_error,
            section_label,
            note: None,
            file_path: None,
            file_url: None,
            is_metadata_noise: false,
        });
    }

    (hunks, total_added, total_removed)
}

fn lookup_translation(
    translations: &HashMap<String, TranslationEntry>,
    content_hash: &str,
) -> (TranslationStatus, String, String, Option<String>) {
    if let Some(entry) = translations.get(content_hash) {
        (
            entry.status,
            entry.before_zh.clone(),
            entry.after_zh.clone(),
            entry.error.clone(),
        )
    } else {
        (
            TranslationStatus::Pending,
            String::new(),
            String::new(),
            None,
        )
    }
}

fn tool_entry_name(tool: &Value) -> Option<String> {
    tool.get("name")
        .or_else(|| tool.pointer("/function/name"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
}

fn render_schema_value(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_else(|_| other.to_string()),
    }
}

fn collect_changed_tool_fields(
    before: &Value,
    after: &Value,
    path: &str,
    out: &mut Vec<(String, String, String)>,
) {
    if before == after {
        return;
    }
    match (before, after) {
        (Value::String(a), Value::String(b)) => {
            if a != b {
                out.push((path.to_string(), a.clone(), b.clone()));
            }
        }
        (Value::Object(oa), Value::Object(ob)) => {
            let mut keys: Vec<&str> = oa.keys().chain(ob.keys()).map(String::as_str).collect();
            keys.sort_unstable();
            keys.dedup();
            for k in keys {
                let next_path = if path.is_empty() {
                    k.to_string()
                } else {
                    format!("{path}.{k}")
                };
                match (oa.get(k), ob.get(k)) {
                    (Some(va), Some(vb)) => collect_changed_tool_fields(va, vb, &next_path, out),
                    (Some(va), None) => {
                        out.push((next_path, render_schema_value(va), String::new()));
                    }
                    (None, Some(vb)) => {
                        out.push((next_path, String::new(), render_schema_value(vb)));
                    }
                    (None, None) => {}
                }
            }
        }
        (a, b) => {
            out.push((
                if path.is_empty() {
                    "schema".to_string()
                } else {
                    path.to_string()
                },
                render_schema_value(a),
                render_schema_value(b),
            ));
        }
    }
}

fn shorten_tool_field_path(raw: &str) -> String {
    let s = raw
        .strip_prefix("function.")
        .unwrap_or(raw)
        .replace("parameters.properties.", "")
        .replace(".description", "");
    if s.is_empty() || s == "description" {
        "description".to_string()
    } else {
        s
    }
}

fn is_tool_schema_metadata_noise(field_path: &str, before_str: &str, after_str: &str) -> bool {
    let last_seg = field_path.rsplit('.').next().unwrap_or(field_path);
    if last_seg == "title"
        && field_path != "properties.title"
        && !field_path.ends_with(".properties.title")
    {
        return true;
    }
    if last_seg == "additionalProperties" {
        let is_bool_or_empty = |s: &str| {
            let t = s.trim();
            t.is_empty() || t == "true" || t == "false"
        };
        if is_bool_or_empty(before_str) && is_bool_or_empty(after_str) {
            return true;
        }
    }
    let is_single_ref = |s: &str| {
        let t = s.trim();
        t.starts_with("#/$defs/")
            || (t.starts_with('[')
                && serde_json::from_str::<Value>(t).ok().is_some_and(|v| {
                    v.as_array().is_some_and(|arr| {
                        arr.len() == 1
                            && arr[0]
                                .as_object()
                                .is_some_and(|o| o.len() == 1 && o.contains_key("$ref"))
                    })
                }))
    };
    (last_seg == "$ref" || last_seg == "anyOf" || last_seg == "oneOf")
        && ((before_str.trim().is_empty() && is_single_ref(after_str))
            || (after_str.trim().is_empty() && is_single_ref(before_str)))
}

#[allow(clippy::too_many_arguments)]
fn push_tool_hunk(
    hunks: &mut Vec<DiffHunk>,
    added: &mut usize,
    removed: &mut usize,
    translations: &HashMap<String, TranslationEntry>,
    start_index: usize,
    section_label: String,
    before_str: String,
    after_str: String,
    collapsed_before_lines: usize,
    is_metadata_noise: bool,
) {
    let idx = start_index + hunks.len();
    let content_hash = compute_hunk_hash(&before_str, &after_str);
    let (before_segments, after_segments) = compute_inline_segments(&before_str, &after_str);
    let (translation_status, before_zh, after_zh, translation_error) = if is_metadata_noise {
        (
            TranslationStatus::Ready,
            before_str.clone(),
            after_str.clone(),
            None,
        )
    } else {
        lookup_translation(translations, &content_hash)
    };
    let before_cnt = if before_str.is_empty() {
        0
    } else {
        before_str.lines().count().max(1)
    };
    let after_cnt = if after_str.is_empty() {
        0
    } else {
        after_str.lines().count().max(1)
    };
    *removed += before_cnt;
    *added += after_cnt;

    hunks.push(DiffHunk {
        hunk_id: format!("hunk_{}", idx + 1),
        content_hash,
        index: idx,
        before_start: 0,
        before_count: before_cnt,
        after_start: 0,
        after_count: after_cnt,
        collapsed_before_lines,
        before: before_str,
        after: after_str,
        before_segments,
        after_segments,
        translation_status,
        before_zh,
        after_zh,
        translation_error,
        section_label: Some(section_label),
        note: None,
        file_path: None,
        file_url: None,
        is_metadata_noise,
    });
}

#[allow(clippy::too_many_arguments)]
fn push_tool_field_hunks(
    hunks: &mut Vec<DiffHunk>,
    added: &mut usize,
    removed: &mut usize,
    translations: &HashMap<String, TranslationEntry>,
    start_index: usize,
    base_label: String,
    before_str: String,
    after_str: String,
    is_metadata_noise: bool,
) {
    if before_str.is_empty()
        || after_str.is_empty()
        || (!before_str.contains('\n') && !after_str.contains('\n'))
    {
        push_tool_hunk(
            hunks,
            added,
            removed,
            translations,
            start_index,
            base_label,
            before_str,
            after_str,
            0,
            is_metadata_noise,
        );
        return;
    }

    let total_before_lines = before_str.lines().count().max(1);
    let total_after_lines = after_str.lines().count().max(1);
    let norm_before = ensure_trailing_newline(&before_str);
    let norm_after = ensure_trailing_newline(&after_str);
    let diff = TextDiff::from_lines(norm_before.as_ref(), norm_after.as_ref());
    let groups = diff.grouped_ops(0);
    let initial_hunk_count = hunks.len();
    let mut prev_old_end = 0usize;

    for group in groups {
        let mut before_lines = Vec::new();
        let mut after_lines = Vec::new();
        let mut before_start = usize::MAX;
        let mut old_end = 0usize;

        for op in &group {
            let old_r = op.old_range();
            before_start = before_start.min(old_r.start + 1);
            old_end = old_end.max(old_r.end);

            for change in diff.iter_changes(op) {
                let line = change.value().trim_end_matches('\n');
                match change.tag() {
                    ChangeTag::Delete => before_lines.push(line.to_string()),
                    ChangeTag::Insert => after_lines.push(line.to_string()),
                    ChangeTag::Equal => {
                        before_lines.push(line.to_string());
                        after_lines.push(line.to_string());
                    }
                }
            }
        }

        let before_hunk = before_lines.join("\n");
        let after_hunk = after_lines.join("\n");
        if before_hunk == after_hunk
            || (before_hunk.trim().is_empty() && after_hunk.trim().is_empty())
        {
            continue;
        }

        let resolved_before_start = if before_start == usize::MAX {
            1
        } else {
            before_start
        };
        let collapsed_before_lines = if hunks.len() == initial_hunk_count {
            0
        } else {
            resolved_before_start.saturating_sub(prev_old_end + 1)
        };
        prev_old_end = old_end;

        let is_partial =
            before_lines.len() < total_before_lines || after_lines.len() < total_after_lines;
        let label = if is_partial {
            if before_lines.len() > 1 {
                let end_line = resolved_before_start + before_lines.len() - 1;
                format!("{base_label} · L{resolved_before_start}-L{end_line}")
            } else {
                format!("{base_label} · L{resolved_before_start}")
            }
        } else {
            base_label.clone()
        };

        push_tool_hunk(
            hunks,
            added,
            removed,
            translations,
            start_index,
            label,
            before_hunk,
            after_hunk,
            collapsed_before_lines,
            is_metadata_noise,
        );
    }
}

fn compute_tool_schema_hunks(
    baseline_body: &Value,
    patched_body: &Value,
    translations: &HashMap<String, TranslationEntry>,
    start_index: usize,
) -> (Vec<DiffHunk>, usize, usize) {
    let base_tools = baseline_body
        .get("tools")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let cand_tools = patched_body
        .get("tools")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if base_tools == cand_tools {
        return (Vec::new(), 0, 0);
    }

    let base_by_name: HashMap<String, &Value> = base_tools
        .iter()
        .filter_map(|t| tool_entry_name(t).map(|n| (n, t)))
        .collect();
    let cand_by_name: HashMap<String, &Value> = cand_tools
        .iter()
        .filter_map(|t| tool_entry_name(t).map(|n| (n, t)))
        .collect();

    let mut hunks = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;

    for cand_tool in cand_tools {
        let Some(name) = tool_entry_name(cand_tool) else {
            continue;
        };
        let Some(base_tool) = base_by_name.get(&name) else {
            push_tool_hunk(
                &mut hunks,
                &mut added,
                &mut removed,
                translations,
                start_index,
                format!("工具 · {name}（新增）"),
                String::new(),
                render_schema_value(cand_tool),
                0,
                false,
            );
            continue;
        };
        if *base_tool == cand_tool {
            continue;
        }
        let mut diffs = Vec::new();
        collect_changed_tool_fields(base_tool, cand_tool, "", &mut diffs);
        for (field_path, before_str, after_str) in diffs {
            let short = shorten_tool_field_path(&field_path);
            let noise = is_tool_schema_metadata_noise(&field_path, &before_str, &after_str);
            push_tool_field_hunks(
                &mut hunks,
                &mut added,
                &mut removed,
                translations,
                start_index,
                format!("工具 · {name}.{short}"),
                before_str,
                after_str,
                noise,
            );
        }
    }

    for base_tool in base_tools {
        let Some(name) = tool_entry_name(base_tool) else {
            continue;
        };
        if !cand_by_name.contains_key(&name) {
            push_tool_hunk(
                &mut hunks,
                &mut added,
                &mut removed,
                translations,
                start_index,
                format!("工具 · {name}（移除）"),
                render_schema_value(base_tool),
                String::new(),
                0,
                false,
            );
        }
    }

    (hunks, added, removed)
}

fn get_dot_path<'a>(target: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cursor = target;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cursor = match cursor {
            Value::Array(arr) => arr.get(seg.parse::<usize>().ok()?)?,
            Value::Object(obj) => obj.get(seg)?,
            _ => return None,
        };
    }
    Some(cursor)
}

fn parse_message_path(path: &str) -> Option<(&'static str, usize, Vec<&str>)> {
    let mut parts = path.split('.').filter(|s| !s.is_empty());
    let root = match parts.next()? {
        "input" => "input",
        "messages" => "messages",
        _ => return None,
    };
    let idx = parts.next()?.parse::<usize>().ok()?;
    let sub: Vec<&str> = parts.collect();
    // Require at least one field segment beneath the message item (e.g. `input.7.output`).
    if sub.is_empty() {
        return None;
    }
    Some((root, idx, sub))
}

fn canonical_message_path(body: &Value, root: &str, idx: usize, sub: &[&str]) -> String {
    let mut cursor = body
        .get(root)
        .and_then(Value::as_array)
        .and_then(|arr| arr.get(idx));
    let mut out = Vec::with_capacity(sub.len() + 2);
    out.push(root.to_string());
    out.push(idx.to_string());
    for seg in sub {
        match cursor {
            Some(Value::Array(arr)) => {
                if let Ok(n) = seg.parse::<usize>() {
                    out.push(n.to_string());
                    cursor = arr.get(n);
                } else {
                    out.push((*seg).to_string());
                    cursor = None;
                }
            }
            Some(Value::Object(obj)) => {
                out.push((*seg).to_string());
                cursor = obj.get(*seg);
            }
            _ => {
                out.push((*seg).to_string());
                cursor = None;
            }
        }
    }
    out.join(".")
}

fn is_prompt_content_subpath(sub: &[&str]) -> bool {
    match sub {
        ["content"] => true,
        ["content", idx] | ["content", idx, "text"] => idx.parse::<usize>().is_ok(),
        _ => false,
    }
}

fn message_role_at<'a>(body: &'a Value, root: &str, idx: usize) -> Option<&'a str> {
    body.get(root)
        .and_then(Value::as_array)
        .and_then(|arr| arr.get(idx))
        .and_then(|msg| msg.get("role"))
        .and_then(Value::as_str)
}

fn is_prompt_covered_message_edit(
    api_kind: ApiKind,
    before_body: &Value,
    patched_body: &Value,
    root: &str,
    before_idx: usize,
    patched_idx: Option<usize>,
    sub: &[&str],
) -> bool {
    if api_kind != ApiKind::Chat || root != "messages" || !is_prompt_content_subpath(sub) {
        return false;
    }
    let patched_item_exists = patched_idx
        .and_then(|idx| {
            patched_body
                .get("messages")
                .and_then(Value::as_array)
                .and_then(|arr| arr.get(idx))
        })
        .is_some();
    if patched_item_exists {
        matches!(
            patched_idx.and_then(|idx| message_role_at(patched_body, "messages", idx)),
            Some("system" | "developer")
        )
    } else {
        matches!(
            message_role_at(before_body, "messages", before_idx),
            Some("system" | "developer")
        )
    }
}

fn track_index_after_body_del(root: &str, idx: usize, body_del: &[String]) -> Option<usize> {
    let mut cur = idx;
    for del_path in body_del {
        let segs: Vec<&str> = del_path.split('.').filter(|s| !s.is_empty()).collect();
        if segs.first().copied() != Some(root) {
            continue;
        }
        match segs.len() {
            1 => return None,
            2 => {
                if let Ok(del_idx) = segs[1].parse::<usize>() {
                    if del_idx == cur {
                        return None;
                    }
                    if del_idx < cur {
                        cur -= 1;
                    }
                }
            }
            _ => {}
        }
    }
    Some(cur)
}

fn find_responses_tool_name_for_call_id<'a>(body: &'a Value, call_id: &str) -> Option<&'a str> {
    body.get("input")
        .and_then(Value::as_array)?
        .iter()
        .find(|item| {
            item.get("type").and_then(Value::as_str) == Some("function_call")
                && item.get("call_id").and_then(Value::as_str) == Some(call_id)
        })
        .and_then(|item| item.get("name").and_then(Value::as_str))
}

fn find_chat_tool_name_for_call_id<'a>(body: &'a Value, call_id: &str) -> Option<&'a str> {
    body.get("messages")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|msg| msg.get("tool_calls").and_then(Value::as_array))
        .flatten()
        .find(|tc| tc.get("id").and_then(Value::as_str) == Some(call_id))
        .and_then(|tc| {
            tc.get("function")
                .and_then(|f| f.get("name"))
                .or_else(|| tc.get("name"))
                .and_then(Value::as_str)
        })
}

fn describe_message_path_label(body: &Value, path: &str) -> String {
    let Some((root, idx, _)) = parse_message_path(path) else {
        return format!("消息字段 · {path}");
    };
    let Some(item) = body
        .get(root)
        .and_then(Value::as_array)
        .and_then(|arr| arr.get(idx))
    else {
        return format!("消息字段 · {path}");
    };

    if root == "input" {
        match item.get("type").and_then(Value::as_str) {
            Some("function_call_output") => {
                if let Some(call_id) = item.get("call_id").and_then(Value::as_str)
                    && let Some(tool_name) = find_responses_tool_name_for_call_id(body, call_id)
                {
                    return format!("工具回执 · {tool_name} ({path})");
                }
                return format!("工具回执 · {path}");
            }
            Some("function_call") => {
                if let Some(tool_name) = item.get("name").and_then(Value::as_str) {
                    return format!("工具调用 · {tool_name} ({path})");
                }
                return format!("工具调用 · {path}");
            }
            _ => {}
        }
    }

    match item.get("role").and_then(Value::as_str) {
        Some("tool") => {
            let tool_name = item
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    item.get("tool_call_id")
                        .and_then(Value::as_str)
                        .and_then(|cid| find_chat_tool_name_for_call_id(body, cid))
                });
            if let Some(name) = tool_name {
                format!("工具回执 · {name} ({path})")
            } else {
                format!("工具回执 · {path}")
            }
        }
        Some("user") => format!("用户消息 · {path}"),
        Some("assistant") => format!("助手消息 · {path}"),
        Some("system" | "developer") => format!("系统消息 · {path}"),
        _ => format!("消息字段 · {path}"),
    }
}

fn extract_textual_diff_pair(
    before: Option<&Value>,
    after: Option<&Value>,
) -> Option<(String, String)> {
    match (before, after) {
        (Some(Value::String(a)), Some(Value::String(b))) => Some((a.clone(), b.clone())),
        (None | Some(Value::Null), Some(Value::String(b))) => Some((String::new(), b.clone())),
        (Some(Value::String(a)), None | Some(Value::Null)) => Some((a.clone(), String::new())),
        _ => None,
    }
}

fn compute_body_message_hunks(
    base: &CanonicalRequest,
    patched: &CanonicalRequest,
    candidate: &Candidate,
    translations: &HashMap<String, TranslationEntry>,
    start_index: usize,
) -> (Vec<DiffHunk>, usize, usize, HashSet<String>) {
    let mut hunks = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    let mut handled_keys = HashSet::new();

    // `apply_candidate_patch` runs `instructions`/`instructions_replace`/`input_text` BEFORE `body_set`.
    // Compare `body_set` paths against that pre-`body_set` state so prepended system messages do not
    // misalign indices against `base.body`.
    let has_message_body_set = candidate
        .patch
        .body_set
        .keys()
        .any(|k| parse_message_path(k).is_some());
    if !has_message_body_set {
        return (hunks, added, removed, handled_keys);
    }

    let pre_body_set_req = if candidate.patch.instructions.is_some()
        || !candidate.patch.instructions_replace.is_empty()
        || candidate.patch.input_text.is_some()
    {
        let mut pre_patch = candidate.patch.clone();
        pre_patch.body_set.clear();
        pre_patch.body_del.clear();
        apply_candidate_patch(base, &pre_patch).unwrap_or_else(|_| base.clone())
    } else {
        base.clone()
    };

    // Deduplicate equivalent dot-path aliases (e.g. `.input.2.output`, `input.02.output`,
    // `input.2.output`) while keeping the last key in BTreeMap order to match `apply_candidate_patch`.
    let mut grouped: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    for raw_path in candidate.patch.body_set.keys() {
        let Some((root, idx, sub)) = parse_message_path(raw_path) else {
            continue;
        };
        let canonical = canonical_message_path(&pre_body_set_req.body, root, idx, &sub);
        let entry = grouped
            .entry(canonical)
            .or_insert_with(|| (raw_path.clone(), Vec::new()));
        entry.0 = raw_path.clone();
        entry.1.push(raw_path.clone());
    }

    for (canonical, (_effective_raw, alias_keys)) in grouped {
        let Some((root, idx, sub)) = parse_message_path(&canonical) else {
            continue;
        };
        let patched_idx = track_index_after_body_del(root, idx, &candidate.patch.body_del);
        if is_prompt_covered_message_edit(
            base.api_kind,
            &pre_body_set_req.body,
            &patched.body,
            root,
            idx,
            patched_idx,
            &sub,
        ) {
            handled_keys.extend(alias_keys);
            continue;
        }
        let before_val = get_dot_path(&pre_body_set_req.body, &canonical);
        let patched_path =
            patched_idx.map(|p_idx| canonical_message_path(&patched.body, root, p_idx, &sub));
        let after_val = patched_path
            .as_deref()
            .and_then(|p| get_dot_path(&patched.body, p));
        let Some((before_str, after_str)) = extract_textual_diff_pair(before_val, after_val) else {
            continue;
        };
        handled_keys.extend(alias_keys);
        if before_str == after_str {
            continue;
        }
        let label = if let Some(ref p_path) = patched_path
            && get_dot_path(&patched.body, p_path).is_some()
        {
            describe_message_path_label(&patched.body, p_path)
        } else {
            describe_message_path_label(&pre_body_set_req.body, &canonical)
        };
        push_tool_field_hunks(
            &mut hunks,
            &mut added,
            &mut removed,
            translations,
            start_index,
            label,
            before_str,
            after_str,
            false,
        );
    }

    (hunks, added, removed, handled_keys)
}

fn is_positional_meta_key(key: &str) -> bool {
    if key.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if let Some(rest) = key.strip_prefix("hunk_")
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = key.strip_prefix('l')
        && !rest.is_empty()
        && rest.chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    false
}

fn match_hunk_meta(hunk: &DiffHunk, map: &BTreeMap<String, String>) -> Option<String> {
    if map.is_empty() {
        return None;
    }
    let idx_key = (hunk.index + 1).to_string();
    if let Some(v) = map.get(&hunk.hunk_id).or_else(|| map.get(&idx_key)) {
        return Some(v.clone());
    }
    if hunk.before_start > 0 {
        let line_key = format!("L{}", hunk.before_start);
        if let Some(v) = map.get(&line_key) {
            return Some(v.clone());
        }
    }
    if hunk.after_start > 0 && hunk.after_start != hunk.before_start {
        let line_key = format!("L{}", hunk.after_start);
        if let Some(v) = map.get(&line_key) {
            return Some(v.clone());
        }
    }
    if let Some(ref label) = hunk.section_label {
        let lower_label = label.to_lowercase();
        let mut best: Option<(usize, &String)> = None;
        for (k, v) in map {
            let kl = k.trim().to_lowercase();
            if kl.is_empty() || kl == "*" || is_positional_meta_key(&kl) {
                continue;
            }
            if lower_label.contains(&kl) {
                let score = kl.len();
                if best.is_none_or(|(best_len, _)| score > best_len) {
                    best = Some((score, v));
                }
            }
        }
        if let Some((_, v)) = best {
            return Some(v.clone());
        }
    }
    map.get("*").cloned()
}

pub fn normalize_repo_path(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

pub fn sanitize_http_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    parsed.host_str()?;
    Some(trimmed.to_string())
}

/// Build a GitHub Pull Request file diff anchor URL (`.../pull/<num>/changes#diff-<sha256(path)>`).
pub fn github_pr_file_diff_url(pr_url: &str, file_path: &str) -> Option<String> {
    let norm_path = normalize_repo_path(file_path);
    if norm_path.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(pr_url.trim()).ok()?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return None;
    }
    let host = parsed.host_str()?;
    let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segments.len() < 4
        || segments[2] != "pull"
        || !segments[3].chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let port_part = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
    let base = format!(
        "{}://{}{}/{}/{}/pull/{}/changes",
        parsed.scheme(),
        host,
        port_part,
        segments[0],
        segments[1],
        segments[3]
    );
    let mut hasher = Sha256::new();
    hasher.update(norm_path.as_bytes());
    let digest = hex::encode(hasher.finalize());
    Some(format!("{base}#diff-{digest}"))
}

fn extract_repo_file_from_note(note: &str) -> (Option<String>, Option<String>) {
    static MD_LINK_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = MD_LINK_RE
        .get_or_init(|| regex::Regex::new(r"\[[^\]]+\]\((https?://[^)\s]+)\)").expect("valid"));
    for caps in re.captures_iter(note) {
        let Some(href) = caps.get(1).map(|m| m.as_str()) else {
            continue;
        };
        let Ok(parsed) = url::Url::parse(href) else {
            continue;
        };
        let Some(segs) = parsed.path_segments() else {
            continue;
        };
        let parts: Vec<&str> = segs.filter(|s| !s.is_empty()).collect();
        if parts.len() >= 5 && (parts[2] == "blob" || parts[2] == "edit") {
            let rel = normalize_repo_path(&parts[4..].join("/"));
            if !rel.is_empty() {
                return (Some(rel), Some(href.to_string()));
            }
        }
    }
    (None, None)
}

fn tokenize_inline(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < len {
        let b = bytes[i];
        if b == b'`' {
            let mut j = i + 1;
            let mut found = None;
            while j < len && bytes[j] != b'\n' {
                if bytes[j] == b'`' {
                    if j > i + 1 {
                        found = Some(j);
                    }
                    break;
                }
                j += 1;
            }
            if let Some(end) = found {
                tokens.push(&text[i..=end]);
                i = end + 1;
                continue;
            }
            tokens.push(&text[i..i + 1]);
            i += 1;
        } else if b.is_ascii_alphanumeric() || b == b'_' {
            let mut j = i + 1;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            tokens.push(&text[i..j]);
            i = j;
        } else if b == b' ' || b == b'\t' {
            let mut j = i + 1;
            while j < len && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            tokens.push(&text[i..j]);
            i = j;
        } else {
            let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
            tokens.push(&text[i..i + ch_len]);
            i += ch_len;
        }
    }

    tokens
}

const MAX_INLINE_LCS_CELLS: usize = 260_000;
const INLINE_RUN_OPEN_PENALTY: u32 = 6;

fn is_horizontal_ws(token: &str) -> bool {
    !token.is_empty() && token.bytes().all(|b| b == b' ' || b == b'\t')
}

/// Assign semantic match weights so real words, inline code spans, and CJK characters
/// outweigh isolated whitespace or punctuation tokens, while keeping whitespace positive
/// so contiguous matched runs keep surrounding spaces.
fn inline_token_weight(token: &str) -> u32 {
    if is_horizontal_ws(token) {
        return 1;
    }
    if token == "\n" {
        return 4;
    }
    if token.chars().all(|c| !c.is_alphanumeric() && c != '_') {
        return 3;
    }
    (token.chars().count().clamp(1, 256) as u32).saturating_mul(8)
}

fn smooth_inline_islands(segs: Vec<InlineSegment>, edit_kind: InlineSegKind) -> Vec<InlineSegment> {
    if segs.len() < 3 {
        return segs;
    }
    let mut out: Vec<InlineSegment> = Vec::with_capacity(segs.len());
    for i in 0..segs.len() {
        let cur = &segs[i];
        let prev_matches = out.last().is_some_and(|p| p.kind == edit_kind);
        let next_matches = segs.get(i + 1).is_some_and(|n| n.kind == edit_kind);
        let kind = if cur.kind == InlineSegKind::Equal
            && prev_matches
            && next_matches
            && !cur.text.contains('\n')
            && (cur.text.chars().count() <= 1 || is_horizontal_ws(&cur.text))
        {
            edit_kind
        } else {
            cur.kind
        };
        push_seg(&mut out, kind, &cur.text);
    }
    out
}

pub fn compute_inline_segments(
    before: &str,
    after: &str,
) -> (Vec<InlineSegment>, Vec<InlineSegment>) {
    if before.is_empty() && after.is_empty() {
        return (Vec::new(), Vec::new());
    }
    if before.is_empty() {
        return (
            Vec::new(),
            vec![InlineSegment {
                kind: InlineSegKind::Insert,
                text: after.to_string(),
            }],
        );
    }
    if after.is_empty() {
        return (
            vec![InlineSegment {
                kind: InlineSegKind::Delete,
                text: before.to_string(),
            }],
            Vec::new(),
        );
    }
    if before == after {
        return (
            vec![InlineSegment {
                kind: InlineSegKind::Equal,
                text: before.to_string(),
            }],
            vec![InlineSegment {
                kind: InlineSegKind::Equal,
                text: after.to_string(),
            }],
        );
    }

    let a = tokenize_inline(before);
    let b = tokenize_inline(after);

    let mut prefix = 0usize;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mut left = Vec::new();
    let mut right = Vec::new();

    if prefix > 0 {
        let eq = a[..prefix].concat();
        push_seg(&mut left, InlineSegKind::Equal, &eq);
        push_seg(&mut right, InlineSegKind::Equal, &eq);
    }

    let mid_a = &a[prefix..a.len() - suffix];
    let mid_b = &b[prefix..b.len() - suffix];

    if mid_a.is_empty() {
        if !mid_b.is_empty() {
            push_seg(&mut right, InlineSegKind::Insert, &mid_b.concat());
        }
    } else if mid_b.is_empty() {
        push_seg(&mut left, InlineSegKind::Delete, &mid_a.concat());
    } else if mid_a.len().saturating_mul(mid_b.len()) <= MAX_INLINE_LCS_CELLS {
        let n = mid_a.len();
        let m = mid_b.len();
        let stride = m + 1;
        let mut open = vec![0u32; (n + 1) * stride];
        let mut cont = vec![0u32; (n + 1) * stride];
        let weights_a: Vec<u32> = mid_a.iter().map(|t| inline_token_weight(t)).collect();

        for i in (0..n).rev() {
            let row = i * stride;
            let next_row = (i + 1) * stride;
            let w = weights_a[i];
            for j in (0..m).rev() {
                let down = open[next_row + j];
                let right_val = open[row + j + 1];
                let skip = down.max(right_val);
                if mid_a[i] == mid_b[j] {
                    let match_cont = w.saturating_add(cont[next_row + j + 1]);
                    cont[row + j] = match_cont.max(skip);
                    let match_open = match_cont.saturating_sub(INLINE_RUN_OPEN_PENALTY);
                    open[row + j] = match_open.max(skip);
                } else {
                    open[row + j] = skip;
                    cont[row + j] = skip;
                }
            }
        }

        let mut i = 0usize;
        let mut j = 0usize;
        let mut in_run = false;
        while i < n && j < m {
            let skip_down = open[(i + 1) * stride + j];
            let skip_right = open[i * stride + (j + 1)];
            let skip = skip_down.max(skip_right);

            if mid_a[i] == mid_b[j] {
                let match_cont = weights_a[i].saturating_add(cont[(i + 1) * stride + (j + 1)]);
                if in_run {
                    if match_cont >= skip {
                        push_seg(&mut left, InlineSegKind::Equal, mid_a[i]);
                        push_seg(&mut right, InlineSegKind::Equal, mid_b[j]);
                        i += 1;
                        j += 1;
                        continue;
                    }
                    in_run = false;
                } else if match_cont > INLINE_RUN_OPEN_PENALTY
                    && match_cont - INLINE_RUN_OPEN_PENALTY >= skip
                {
                    push_seg(&mut left, InlineSegKind::Equal, mid_a[i]);
                    push_seg(&mut right, InlineSegKind::Equal, mid_b[j]);
                    i += 1;
                    j += 1;
                    in_run = true;
                    continue;
                }
            } else {
                in_run = false;
            }

            if skip_down >= skip_right {
                push_seg(&mut left, InlineSegKind::Delete, mid_a[i]);
                i += 1;
            } else {
                push_seg(&mut right, InlineSegKind::Insert, mid_b[j]);
                j += 1;
            }
        }
        while i < n {
            push_seg(&mut left, InlineSegKind::Delete, mid_a[i]);
            i += 1;
        }
        while j < m {
            push_seg(&mut right, InlineSegKind::Insert, mid_b[j]);
            j += 1;
        }
    } else {
        let diff = TextDiff::from_slices(mid_a, mid_b);
        for change in diff.iter_all_changes() {
            let txt = change.value();
            match change.tag() {
                ChangeTag::Equal => {
                    push_seg(&mut left, InlineSegKind::Equal, txt);
                    push_seg(&mut right, InlineSegKind::Equal, txt);
                }
                ChangeTag::Delete => push_seg(&mut left, InlineSegKind::Delete, txt),
                ChangeTag::Insert => push_seg(&mut right, InlineSegKind::Insert, txt),
            }
        }
    }

    if suffix > 0 {
        let eq = a[a.len() - suffix..].concat();
        push_seg(&mut left, InlineSegKind::Equal, &eq);
        push_seg(&mut right, InlineSegKind::Equal, &eq);
    }

    (
        smooth_inline_islands(left, InlineSegKind::Delete),
        smooth_inline_islands(right, InlineSegKind::Insert),
    )
}

fn push_seg(list: &mut Vec<InlineSegment>, kind: InlineSegKind, text: &str) {
    if let Some(last) = list.last_mut()
        && last.kind == kind
    {
        last.text.push_str(text);
        return;
    }
    list.push(InlineSegment {
        kind,
        text: text.to_string(),
    });
}

pub fn build_candidate_diff_view(
    baseline: &CanonicalRequest,
    candidate: &Candidate,
    translations: &HashMap<String, TranslationEntry>,
) -> CandidateDiffView {
    build_candidate_diff_view_against(baseline, candidate, translations, None)
}

pub fn build_candidate_diff_view_against(
    base: &CanonicalRequest,
    candidate: &Candidate,
    translations: &HashMap<String, TranslationEntry>,
    base_label: Option<String>,
) -> CandidateDiffView {
    let base_prompt = extract_prompt_text(base);
    let patched = apply_candidate_patch(base, &candidate.patch).unwrap_or_else(|_| base.clone());
    let cand_prompt = extract_prompt_text(&patched);
    let (mut hunks, mut added_lines, mut removed_lines) =
        compute_prompt_hunks(&base_prompt, &cand_prompt, translations);

    // Diff changed tool schema descriptions into first-class translated hunks instead of dumping raw JSON
    let (tool_hunks, tool_added, tool_removed) =
        compute_tool_schema_hunks(&base.body, &patched.body, translations, hunks.len());
    hunks.extend(tool_hunks);
    added_lines += tool_added;
    removed_lines += tool_removed;

    // Diff textual message/tool-output body_set edits (e.g. `input.7.output`, `messages.3.content`) into hunks
    let (msg_hunks, msg_added, msg_removed, handled_msg_keys) =
        compute_body_message_hunks(base, &patched, candidate, translations, hunks.len());
    hunks.extend(msg_hunks);
    added_lines += msg_added;
    removed_lines += msg_removed;

    let normalized_target_file = candidate
        .patch
        .target_file
        .as_deref()
        .map(normalize_repo_path)
        .filter(|s| !s.is_empty());
    let safe_pr_url = candidate
        .patch
        .pr_url
        .as_deref()
        .and_then(sanitize_http_url);

    // Attach optional explicit per-hunk notes, file paths, and PR/file source links
    for hunk in &mut hunks {
        hunk.note = match_hunk_meta(hunk, &candidate.patch.hunk_notes);
        let explicit_file = match_hunk_meta(hunk, &candidate.patch.hunk_files)
            .map(|s| normalize_repo_path(&s))
            .filter(|s| !s.is_empty());
        let (note_file, note_url) = hunk
            .note
            .as_deref()
            .map(extract_repo_file_from_note)
            .unwrap_or((None, None));
        let resolved_file = explicit_file
            .or(note_file)
            .or_else(|| normalized_target_file.clone());
        let resolved_url = match (safe_pr_url.as_deref(), resolved_file.as_deref()) {
            (Some(pr), Some(path)) => github_pr_file_diff_url(pr, path).or(note_url),
            _ => note_url,
        };
        hunk.file_path = resolved_file;
        hunk.file_url = resolved_url;
    }

    let target_file_url = match (safe_pr_url.as_deref(), normalized_target_file.as_deref()) {
        (Some(pr), Some(path)) => github_pr_file_diff_url(pr, path),
        _ => None,
    };

    let pending_translations = hunks
        .iter()
        .filter(|h| h.translation_status == TranslationStatus::Pending)
        .count();
    let failed_translations = hunks
        .iter()
        .filter(|h| h.translation_status == TranslationStatus::Failed)
        .count();

    let mut other_changes = Vec::new();
    for (k, v) in &candidate.patch.body_set {
        if k == "tools" || k.starts_with("tools.") || handled_msg_keys.contains(k) {
            // Tool schema and textual message edits are presented cleanly as diff hunks above.
            continue;
        }
        let rendered = v.to_string();
        if rendered.len() <= 72 && !v.is_object() && !v.is_array() {
            other_changes.push(format!("{k} = {rendered}"));
        } else {
            other_changes.push(format!("已修改 {k}"));
        }
    }
    for k in &candidate.patch.body_del {
        other_changes.push(format!("移除 {k}"));
    }
    if candidate.patch.input_text.is_some() {
        other_changes.push("替换首条用户输入".to_string());
    }
    for k in candidate.patch.headers.keys() {
        other_changes.push(format!("header: {k}"));
    }

    let effective_kind = if candidate.patch.kind == crate::models::CandidateKind::Replay
        || candidate.label == "replay"
    {
        crate::models::CandidateKind::Replay
    } else {
        crate::models::CandidateKind::Change
    };

    CandidateDiffView {
        candidate_id: candidate.id.clone(),
        label: candidate.label.clone(),
        kind: effective_kind,
        target_file: candidate.patch.target_file.clone(),
        target_file_url,
        pr_url: safe_pr_url,
        parent_id: candidate.parent_id.clone(),
        base_label,
        rationale: candidate.rationale.clone(),
        added_lines,
        removed_lines,
        total_lines: cand_prompt.lines().count(),
        pending_translations,
        failed_translations,
        hunks,
        baseline_diff: None,
        other_changes,
    }
}

/// Build the full net diff from `experiment_baseline` to the candidate's effective patched request,
/// merging hunk notes and file metadata along the ancestor chain (child overrides parent).
pub fn build_baseline_diff_snapshot(
    experiment_baseline: &CanonicalRequest,
    parent_base: &CanonicalRequest,
    ancestors: &[&Candidate],
    candidate: &Candidate,
    translations: &HashMap<String, TranslationEntry>,
) -> BaselineDiffView {
    let patched = apply_candidate_patch(parent_base, &candidate.patch)
        .unwrap_or_else(|_| parent_base.clone());
    let base_prompt = extract_prompt_text(experiment_baseline);
    let cand_prompt = extract_prompt_text(&patched);
    let (mut hunks, mut added_lines, mut removed_lines) =
        compute_prompt_hunks(&base_prompt, &cand_prompt, translations);

    let (tool_hunks, tool_added, tool_removed) = compute_tool_schema_hunks(
        &experiment_baseline.body,
        &patched.body,
        translations,
        hunks.len(),
    );
    hunks.extend(tool_hunks);
    added_lines += tool_added;
    removed_lines += tool_removed;

    // Track surviving message slots across the ancestor chain so cross-generation `body_del`
    // index shifts never misalign or drop child `body_set` message hunks.
    let (msg_hunks, msg_added, msg_removed) = compute_chained_body_message_hunks(
        experiment_baseline,
        &patched,
        ancestors,
        candidate,
        translations,
        hunks.len(),
    );
    hunks.extend(msg_hunks);
    added_lines += msg_added;
    removed_lines += msg_removed;

    // Merge target_file, pr_url, hunk_notes, hunk_files along ancestor chain (child overrides ancestor)
    let mut merged_notes: BTreeMap<String, String> = BTreeMap::new();
    let mut merged_files: BTreeMap<String, String> = BTreeMap::new();
    let mut target_file: Option<String> = None;
    let mut pr_url: Option<String> = None;
    for c in ancestors.iter().copied().chain(std::iter::once(candidate)) {
        if let Some(ref tf) = c.patch.target_file {
            let norm = normalize_repo_path(tf);
            if !norm.is_empty() {
                target_file = Some(norm);
            }
        }
        if let Some(url) = c.patch.pr_url.as_deref().and_then(sanitize_http_url) {
            pr_url = Some(url);
        }
        for (k, v) in &c.patch.hunk_notes {
            merged_notes.insert(k.clone(), v.clone());
        }
        for (k, v) in &c.patch.hunk_files {
            merged_files.insert(k.clone(), v.clone());
        }
    }

    for hunk in &mut hunks {
        hunk.note = match_hunk_meta(hunk, &merged_notes);
        let explicit_file = match_hunk_meta(hunk, &merged_files)
            .map(|s| normalize_repo_path(&s))
            .filter(|s| !s.is_empty());
        let (note_file, note_url) = hunk
            .note
            .as_deref()
            .map(extract_repo_file_from_note)
            .unwrap_or((None, None));
        let resolved_file = explicit_file.or(note_file).or_else(|| target_file.clone());
        let resolved_url = match (pr_url.as_deref(), resolved_file.as_deref()) {
            (Some(pr), Some(path)) => github_pr_file_diff_url(pr, path).or(note_url),
            _ => note_url,
        };
        hunk.file_path = resolved_file;
        hunk.file_url = resolved_url;
    }

    let pending_translations = hunks
        .iter()
        .filter(|h| !h.is_metadata_noise && h.translation_status == TranslationStatus::Pending)
        .count();
    let failed_translations = hunks
        .iter()
        .filter(|h| !h.is_metadata_noise && h.translation_status == TranslationStatus::Failed)
        .count();

    BaselineDiffView {
        added_lines,
        removed_lines,
        pending_translations,
        failed_translations,
        hunks,
    }
}

fn compute_chained_body_message_hunks(
    experiment_baseline: &CanonicalRequest,
    patched: &CanonicalRequest,
    ancestors: &[&Candidate],
    candidate: &Candidate,
    translations: &HashMap<String, TranslationEntry>,
    start_index: usize,
) -> (Vec<DiffHunk>, usize, usize) {
    #[derive(Clone)]
    struct MsgSlot {
        orig_idx: Option<usize>,
        touched_subs: BTreeMap<String, Vec<String>>,
    }

    let init_slots = |root: &str| -> Vec<MsgSlot> {
        let len = experiment_baseline
            .body
            .get(root)
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        (0..len)
            .map(|i| MsgSlot {
                orig_idx: Some(i),
                touched_subs: BTreeMap::new(),
            })
            .collect()
    };

    let mut slots: HashMap<&'static str, Vec<MsgSlot>> = HashMap::new();
    slots.insert("input", init_slots("input"));
    slots.insert("messages", init_slots("messages"));

    let mut cur_req = experiment_baseline.clone();
    for c in ancestors.iter().copied().chain(std::iter::once(candidate)) {
        let before_msg_len = cur_req
            .body
            .get("messages")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let mut pre_patch = c.patch.clone();
        pre_patch.body_set.clear();
        pre_patch.body_del.clear();
        let pre_req =
            apply_candidate_patch(&cur_req, &pre_patch).unwrap_or_else(|_| cur_req.clone());
        let after_pre_msg_len = pre_req
            .body
            .get("messages")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if after_pre_msg_len > before_msg_len
            && let Some(msg_slots) = slots.get_mut("messages")
        {
            for _ in 0..(after_pre_msg_len - before_msg_len) {
                msg_slots.insert(
                    0,
                    MsgSlot {
                        orig_idx: None,
                        touched_subs: BTreeMap::new(),
                    },
                );
            }
        }

        for raw_path in c.patch.body_set.keys() {
            let Some((root, idx, sub)) = parse_message_path(raw_path) else {
                continue;
            };
            if let Some(root_slots) = slots.get_mut(root)
                && let Some(slot) = root_slots.get_mut(idx)
            {
                let sub_key = sub.join(".");
                slot.touched_subs
                    .insert(sub_key, sub.into_iter().map(ToString::to_string).collect());
            }
        }

        for del_path in &c.patch.body_del {
            let segs: Vec<&str> = del_path.split('.').filter(|s| !s.is_empty()).collect();
            let Some(&root) = segs.first() else {
                continue;
            };
            let Some(root_slots) = slots.get_mut(root) else {
                continue;
            };
            if segs.len() == 1 {
                root_slots.clear();
            } else if segs.len() == 2
                && let Ok(del_idx) = segs[1].parse::<usize>()
                && del_idx < root_slots.len()
            {
                root_slots.remove(del_idx);
            }
        }

        cur_req = apply_candidate_patch(&cur_req, &c.patch).unwrap_or(pre_req);
    }

    let mut hunks = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;

    for root in ["input", "messages"] {
        let Some(root_slots) = slots.get(root) else {
            continue;
        };
        for (final_idx, slot) in root_slots.iter().enumerate() {
            for sub_vec in slot.touched_subs.values() {
                let sub_refs: Vec<&str> = sub_vec.iter().map(String::as_str).collect();
                if is_prompt_covered_message_edit(
                    experiment_baseline.api_kind,
                    &experiment_baseline.body,
                    &patched.body,
                    root,
                    slot.orig_idx.unwrap_or(final_idx),
                    Some(final_idx),
                    &sub_refs,
                ) {
                    continue;
                }
                let orig_path = slot.orig_idx.map(|oi| {
                    canonical_message_path(&experiment_baseline.body, root, oi, &sub_refs)
                });
                let final_path = canonical_message_path(&patched.body, root, final_idx, &sub_refs);
                let before_val = orig_path
                    .as_deref()
                    .and_then(|p| get_dot_path(&experiment_baseline.body, p));
                let after_val = get_dot_path(&patched.body, &final_path);
                let Some((before_str, after_str)) =
                    extract_textual_diff_pair(before_val, after_val)
                else {
                    continue;
                };
                if before_str == after_str {
                    continue;
                }
                let label = if get_dot_path(&patched.body, &final_path).is_some() {
                    describe_message_path_label(&patched.body, &final_path)
                } else if let Some(ref op) = orig_path {
                    describe_message_path_label(&experiment_baseline.body, op)
                } else {
                    format!("消息字段 · {final_path}")
                };
                push_tool_field_hunks(
                    &mut hunks,
                    &mut added,
                    &mut removed,
                    translations,
                    start_index,
                    label,
                    before_str,
                    after_str,
                    false,
                );
            }
        }
    }

    (hunks, added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ApiKind, CandidatePatch};
    use serde_json::json;

    #[test]
    fn computes_only_changed_hunks_with_stable_hash() {
        let before = "## Security\nLine 2\nAlways open Settings immediately.\nLine 4\n";
        let after = "## Security\nLine 2\nCheck prerequisite before opening Settings.\nLine 4\n";
        let map = HashMap::new();
        let (hunks, added, removed) = compute_prompt_hunks(before, after, &map);
        assert_eq!(hunks.len(), 1);
        assert_eq!(added, 1);
        assert_eq!(removed, 1);
        assert_eq!(hunks[0].collapsed_before_lines, 2);
        assert_eq!(hunks[0].section_label.as_deref(), Some("Security"));
        assert_eq!(
            hunks[0].content_hash,
            compute_hunk_hash(
                "Always open Settings immediately.",
                "Check prerequisite before opening Settings."
            )
        );
    }

    #[test]
    fn diffs_tool_schema_changes_into_hunks_without_dumping_raw_json() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "- **Manual takeover (`cu_takeover`).** Old rule.",
                "tools": [
                    {
                        "type": "function",
                        "name": "cu_takeover",
                        "description": "Ask user to take over.",
                        "parameters": {
                            "type": "object",
                            "properties": {
                                "message": {"type": "string", "description": "Old message prompt."}
                            }
                        }
                    }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch {
            instructions: Some("- **Manual takeover (`cu_takeover`).** New concise rule.".into()),
            ..Default::default()
        };
        patch.body_set.insert(
            "tools.0.parameters.properties.message.description".into(),
            json!("Short conversational prompt."),
        );
        patch
            .hunk_notes
            .insert("cu_takeover.message".into(), "收紧工具字段描述".into());

        let cand = Candidate {
            id: "cand_1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-08T00:00:00Z".into(),
        };

        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        assert_eq!(view.other_changes, Vec::<String>::new());
        assert_eq!(view.hunks.len(), 2);
        assert_eq!(
            view.hunks[0].section_label.as_deref(),
            Some("Manual takeover (cu_takeover)")
        );
        assert_eq!(
            view.hunks[1].section_label.as_deref(),
            Some("工具 · cu_takeover.message")
        );
        assert_eq!(view.hunks[1].before, "Old message prompt.");
        assert_eq!(view.hunks[1].after, "Short conversational prompt.");
        assert_eq!(view.hunks[1].note.as_deref(), Some("收紧工具字段描述"));
    }

    #[test]
    fn diffs_added_removed_tools_and_non_string_schema_fields() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Keep same prompt.",
                "tools": [
                    {
                        "type": "function",
                        "name": "legacy_tool",
                        "parameters": {"type": "object", "required": ["a"]}
                    },
                    {
                        "type": "function",
                        "name": "device_check",
                        "parameters": {
                            "type": "object",
                            "properties": {"prop": {"type": "string", "enum": ["a", "b"]}},
                            "required": ["prop"]
                        }
                    }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        patch.body_set.insert(
            "tools".into(),
            json!([
                {
                    "type": "function",
                    "name": "device_check",
                    "parameters": {
                        "type": "object",
                        "properties": {"prop": {"type": "string", "enum": ["a", "b", "c"]}},
                        "required": ["prop"]
                    }
                },
                {
                    "type": "function",
                    "name": "new_tool",
                    "description": "Added tool."
                }
            ]),
        );
        let cand = Candidate {
            id: "cand_2".into(),
            experiment_id: "exp_1".into(),
            label: "v2".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-08T00:00:00Z".into(),
        };
        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        let labels: Vec<String> = view
            .hunks
            .iter()
            .filter_map(|h| h.section_label.clone())
            .collect();
        assert!(
            labels
                .iter()
                .any(|l| l.contains("device_check") && l.contains("enum"))
        );
        assert!(labels.iter().any(|l| l == "工具 · new_tool（新增）"));
        assert!(labels.iter().any(|l| l == "工具 · legacy_tool（移除）"));
    }

    #[test]
    fn line_diffs_multiline_tool_description_instead_of_dumping_entire_field() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Keep same prompt.",
                "tools": [
                    {
                        "type": "function",
                        "name": "make_plan",
                        "description": "Line 1 overview.\nLine 2 skills:\n- skill=a | old a\n- skill=b | old b\n- skill=c | unchanged c"
                    }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        patch.body_set.insert(
            "tools.0.description".into(),
            json!("Line 1 overview.\nLine 2 skills:\n- skill=a | old a\n- skill=b | expanded b\n- skill=c | unchanged c"),
        );
        let cand = Candidate {
            id: "cand_3".into(),
            experiment_id: "exp_1".into(),
            label: "v3".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-08T00:00:00Z".into(),
        };

        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        assert_eq!(view.hunks.len(), 1);
        assert_eq!(view.added_lines, 1);
        assert_eq!(view.removed_lines, 1);
        assert_eq!(
            view.hunks[0].section_label.as_deref(),
            Some("工具 · make_plan.description · L4")
        );
        assert_eq!(view.hunks[0].before, "- skill=b | old b");
        assert_eq!(view.hunks[0].after, "- skill=b | expanded b");
        assert_eq!(view.hunks[0].before_start, 0);
        assert_eq!(view.hunks[0].after_start, 0);
    }

    #[test]
    fn skips_empty_or_identical_tool_hunks_on_blank_line_or_trailing_newline() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Keep same prompt.",
                "tools": [
                    {
                        "type": "function",
                        "name": "make_plan",
                        "description": "Line A\nLine B"
                    }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        for patched_desc in ["Line A\n\nLine B", "Line A\nLine B\n"] {
            let mut patch = CandidatePatch::default();
            patch
                .body_set
                .insert("tools.0.description".into(), json!(patched_desc));
            let cand = Candidate {
                id: "cand_blank".into(),
                experiment_id: "exp_1".into(),
                label: "v-blank".into(),
                parent_id: None,
                patch,
                rationale: String::new(),
                created_at: "2026-12-08T00:00:00Z".into(),
            };
            let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
            assert!(
                view.hunks.is_empty(),
                "expected no empty/identical hunk for {patched_desc:?}, got {:?}",
                view.hunks
            );
        }
    }

    #[test]
    fn appending_section_without_prior_trailing_newline_avoids_spurious_delete_and_uses_new_heading()
     {
        let before = "## Authorization recovery\n- Last rule without trailing newline.";
        let after = "## Authorization recovery\n- Last rule without trailing newline.\n\n# Phone controls\nWrite JavaScript here.";
        let (hunks, added, removed) = compute_prompt_hunks(before, after, &HashMap::new());
        assert_eq!(hunks.len(), 1);
        assert_eq!(removed, 0);
        assert_eq!(added, 3);
        assert!(hunks[0].before.is_empty());
        assert_eq!(hunks[0].section_label.as_deref(), Some("Phone controls"));
    }

    #[test]
    fn diffs_child_candidate_incrementally_against_resolved_parent_request() {
        use crate::canonical::resolve_candidate_base_request;

        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Old skill prompt.",
                "tools": [
                    { "type": "function", "name": "old_tool", "description": "Old tool." }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };

        let mut setup_patch = CandidatePatch {
            instructions: Some("# Phone controls\nRule 1.\nRule 2.".into()),
            ..Default::default()
        };
        setup_patch.body_set.insert(
            "tools".into(),
            json!([
                {
                    "type": "function",
                    "name": "device_action",
                    "description": "Run device action."
                },
                {
                    "type": "function",
                    "name": "continue_in_settings",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "settings_intent": {
                                "type": "string",
                                "enum": ["wifi", "bluetooth"]
                            }
                        }
                    }
                }
            ]),
        );
        let setup = Candidate {
            id: "cand_setup".into(),
            experiment_id: "exp_1".into(),
            label: "setup · current main".into(),
            parent_id: None,
            patch: setup_patch,
            rationale: "Harness setup".into(),
            created_at: "2026-12-09T00:00:00Z".into(),
        };

        let mut child_patch = CandidatePatch {
            instructions: Some(
                "# Phone controls\nRule 1.\nRule 2.\nRule 3: outbound bluetooth.".into(),
            ),
            ..Default::default()
        };
        child_patch.body_set.insert(
            "tools.1.parameters.properties.settings_intent.enum".into(),
            json!(["wifi", "bluetooth", "bluetooth_outbound_transfers"]),
        );
        let child = Candidate {
            id: "cand_child".into(),
            experiment_id: "exp_1".into(),
            label: "v1 · add outbound bluetooth".into(),
            parent_id: Some("cand_setup".into()),
            patch: child_patch,
            rationale: "Actual code diff".into(),
            created_at: "2026-12-09T00:01:00Z".into(),
        };

        let all = vec![setup, child.clone()];
        let (parent_req, base_label) =
            resolve_candidate_base_request(&baseline, &all, &child).unwrap();
        assert_eq!(base_label.as_deref(), Some("setup · current main"));

        let view =
            build_candidate_diff_view_against(&parent_req, &child, &HashMap::new(), base_label);
        assert_eq!(view.parent_id.as_deref(), Some("cand_setup"));
        assert_eq!(view.base_label.as_deref(), Some("setup · current main"));
        // Only the 1 added prompt line + 1 enum hunk, NOT device_action/continue_in_settings/old_tool!
        assert_eq!(view.hunks.len(), 2);
        assert_eq!(view.hunks[0].after, "Rule 3: outbound bluetooth.");
        assert!(
            view.hunks[1]
                .section_label
                .as_deref()
                .unwrap_or_default()
                .contains("continue_in_settings")
        );
        assert!(!view.hunks.iter().any(|h| {
            h.section_label
                .as_deref()
                .unwrap_or_default()
                .contains("device_action")
        }));
    }

    #[test]
    fn inline_segments_treat_clause_insertion_after_word_as_pure_insert_without_false_delete() {
        let before = "The operation runs on a dedicated executor and returns a terminal report.";
        let after = "The operation runs on a dedicated executor, directly receives session files bound to the current task for sharing, attaching, or publishing, and returns a terminal report.";
        let (left, right) = compute_inline_segments(before, after);

        let left_text: String = left.iter().map(|s| s.text.as_str()).collect();
        let right_text: String = right.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(left_text, before);
        assert_eq!(right_text, after);

        assert!(
            left.iter().all(|s| s.kind == InlineSegKind::Equal),
            "expected no false delete highlight on unchanged word before comma, got {left:?}"
        );
        let right_pairs: Vec<(InlineSegKind, &str)> =
            right.iter().map(|s| (s.kind, s.text.as_str())).collect();
        assert_eq!(
            right_pairs,
            vec![
                (
                    InlineSegKind::Equal,
                    "The operation runs on a dedicated executor",
                ),
                (
                    InlineSegKind::Insert,
                    ", directly receives session files bound to the current task for sharing, attaching, or publishing,",
                ),
                (InlineSegKind::Equal, " and returns a terminal report."),
            ]
        );
    }

    #[test]
    fn inline_segments_keep_backtick_code_atomic_and_smooth_phrase_replacements() {
        let before = "Use `run_task` for old message prompt.";
        let after = "Use `run_task`, or `fallback_task`, for short concise prompt.";
        let (left, right) = compute_inline_segments(before, after);

        let left_text: String = left.iter().map(|s| s.text.as_str()).collect();
        let right_text: String = right.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(left_text, before);
        assert_eq!(right_text, after);

        assert!(
            left.iter()
                .any(|s| s.kind == InlineSegKind::Equal && s.text.contains("`run_task`"))
        );
        assert!(
            left.iter()
                .any(|s| s.kind == InlineSegKind::Delete && s.text == "old message")
        );
        assert!(
            right
                .iter()
                .any(|s| s.kind == InlineSegKind::Insert && s.text == ", or `fallback_task`,")
        );
        assert!(
            right
                .iter()
                .any(|s| s.kind == InlineSegKind::Insert && s.text == "short concise")
        );
    }

    #[test]
    fn inline_segments_weight_real_phrases_above_isolated_whitespace_tokens() {
        let before = "- **SocialApp:** view posts here (locating an account or its profile is covered only to find or view posts); like posts;";
        let after = "- **SocialApp:** search accounts; view profiles; manage lists; view posts here; like posts;";
        let (left, right) = compute_inline_segments(before, after);

        let left_text: String = left.iter().map(|s| s.text.as_str()).collect();
        let right_text: String = right.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(left_text, before);
        assert_eq!(right_text, after);

        assert!(
            left.iter()
                .any(|s| s.kind == InlineSegKind::Equal && s.text.contains("view posts here")),
            "expected unchanged phrase to stay equal on left, got {left:?}"
        );
        assert!(
            left.iter().any(|s| s.kind == InlineSegKind::Delete
                && s.text
                    == " (locating an account or its profile is covered only to find or view posts)"),
            "expected parenthetical clause to be one clean delete, got {left:?}"
        );
        assert!(
            right.iter().any(|s| s.kind == InlineSegKind::Insert
                && s.text == "search accounts; view profiles; manage lists; "),
            "expected inserted prefix clauses to be one clean insert, got {right:?}"
        );
    }

    #[test]
    fn inline_segments_preserve_alignment_on_pure_whitespace_edits() {
        let before = "  alpha   beta";
        let after = "  alpha beta";
        let (left, right) = compute_inline_segments(before, after);

        let left_pairs: Vec<(InlineSegKind, &str)> =
            left.iter().map(|s| (s.kind, s.text.as_str())).collect();
        let right_pairs: Vec<(InlineSegKind, &str)> =
            right.iter().map(|s| (s.kind, s.text.as_str())).collect();

        assert_eq!(
            left_pairs,
            vec![
                (InlineSegKind::Equal, "  alpha"),
                (InlineSegKind::Delete, "   "),
                (InlineSegKind::Equal, "beta"),
            ]
        );
        assert_eq!(
            right_pairs,
            vec![
                (InlineSegKind::Equal, "  alpha"),
                (InlineSegKind::Insert, " "),
                (InlineSegKind::Equal, "beta"),
            ]
        );
    }

    #[test]
    fn github_pr_file_diff_url_normalizes_and_hashes_path() {
        let u1 =
            github_pr_file_diff_url("https://github.com/acme/demo/pull/42", "prompts/agent.md")
                .unwrap();
        let u2 = github_pr_file_diff_url(
            "https://github.com/acme/demo/pull/42/files#diff-old",
            "./prompts/agent.md",
        )
        .unwrap();
        let u3 = github_pr_file_diff_url(
            "https://github.com/acme/demo/pull/42/changes",
            "/prompts/agent.md",
        )
        .unwrap();
        assert_eq!(u1, u2);
        assert_eq!(u1, u3);
        assert!(u1.starts_with("https://github.com/acme/demo/pull/42/changes#diff-"));
        assert_eq!(u1.split("#diff-").nth(1).unwrap().len(), 64);

        assert!(
            github_pr_file_diff_url("https://github.com/acme/demo/issues/42", "a.md").is_none()
        );
        assert!(github_pr_file_diff_url("not-a-url", "a.md").is_none());
    }

    #[test]
    fn resolves_per_hunk_files_and_pr_urls_across_prompt_and_tool_hunks() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "test-model".to_string(),
            body: json!({
                "model": "test-model",
                "instructions": "Header\nOld core rule\nMiddle 1\nMiddle 2\nOld app rule",
                "tools": [{
                    "type": "function",
                    "name": "launch_app",
                    "description": "Old launch desc",
                    "parameters": {"type": "object", "properties": {}}
                }]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut hunk_files = BTreeMap::new();
        hunk_files.insert("L2".to_string(), "prompts/core.md".to_string());
        hunk_files.insert("launch_app".to_string(), "toolsets/launch.py".to_string());
        let mut hunk_notes = BTreeMap::new();
        hunk_notes.insert(
            "L5".to_string(),
            "App rule update, see [app.md](https://github.com/acme/demo/blob/abc123/prompts/app.md#L5)".to_string(),
        );
        let mut body_set = BTreeMap::new();
        body_set.insert("tools.0.description".to_string(), json!("New launch desc"));
        let candidate = Candidate {
            id: "cand_1".to_string(),
            experiment_id: "exp_1".to_string(),
            label: "v1".to_string(),
            parent_id: None,
            patch: CandidatePatch {
                target_file: Some("prompts/core.md".to_string()),
                pr_url: Some("https://github.com/acme/demo/pull/99".to_string()),
                instructions: Some(
                    "Header\nNew core rule\nMiddle 1\nMiddle 2\nNew app rule".to_string(),
                ),
                body_set,
                hunk_notes,
                hunk_files,
                ..Default::default()
            },
            rationale: "Multi-file test".to_string(),
            created_at: "2026-01-01T00:00:00Z".to_string(),
        };

        let view = build_candidate_diff_view(&baseline, &candidate, &HashMap::new());
        assert_eq!(
            view.target_file_url,
            github_pr_file_diff_url("https://github.com/acme/demo/pull/99", "prompts/core.md")
        );
        assert_eq!(view.hunks.len(), 3);
        assert_eq!(view.hunks[0].file_path.as_deref(), Some("prompts/core.md"));
        assert_eq!(
            view.hunks[0].file_url,
            github_pr_file_diff_url("https://github.com/acme/demo/pull/99", "prompts/core.md")
        );
        // Derived from hunk_notes blob link + upgraded to PR diff anchor
        assert_eq!(view.hunks[1].file_path.as_deref(), Some("prompts/app.md"));
        assert_eq!(
            view.hunks[1].file_url,
            github_pr_file_diff_url("https://github.com/acme/demo/pull/99", "prompts/app.md")
        );
        // Matched by section_label substring "launch_app"
        assert_eq!(
            view.hunks[2].file_path.as_deref(),
            Some("toolsets/launch.py")
        );
        assert_eq!(
            view.hunks[2].file_url,
            github_pr_file_diff_url("https://github.com/acme/demo/pull/99", "toolsets/launch.py")
        );
    }

    #[test]
    fn match_hunk_meta_skips_positional_keys_in_label_match_and_prefers_longer_keys() {
        assert_eq!(
            normalize_repo_path("/./prompts//./agent.md/"),
            "prompts/agent.md"
        );
        assert_eq!(sanitize_http_url("javascript:alert(1)"), None);
        assert_eq!(
            sanitize_http_url("https://github.com/acme/demo/pull/99").as_deref(),
            Some("https://github.com/acme/demo/pull/99")
        );

        let hunk = DiffHunk {
            hunk_id: "hunk_3".to_string(),
            content_hash: "h".to_string(),
            index: 2,
            before_start: 0,
            before_count: 1,
            after_start: 0,
            after_count: 1,
            collapsed_before_lines: 0,
            before: "a".to_string(),
            after: "b".to_string(),
            before_segments: vec![],
            after_segments: vec![],
            translation_status: TranslationStatus::Pending,
            before_zh: String::new(),
            after_zh: String::new(),
            translation_error: None,
            section_label: Some("工具 · launch_app.description · L12".to_string()),
            note: None,
            file_path: None,
            file_url: None,
            is_metadata_noise: false,
        };
        let mut map = BTreeMap::new();
        map.insert("1".to_string(), "prompts/first.md".to_string());
        map.insert("L1".to_string(), "prompts/line1.md".to_string());
        map.insert("app".to_string(), "toolsets/generic.py".to_string());
        map.insert("launch_app".to_string(), "toolsets/launch.py".to_string());
        map.insert("*".to_string(), "prompts/fallback.md".to_string());
        // Neither "1" nor "L1" may match "L12"; "launch_app" must beat shorter "app".
        assert_eq!(
            match_hunk_meta(&hunk, &map).as_deref(),
            Some("toolsets/launch.py")
        );

        let mut pos_only = BTreeMap::new();
        pos_only.insert("1".to_string(), "prompts/first.md".to_string());
        pos_only.insert("L1".to_string(), "prompts/line1.md".to_string());
        pos_only.insert("*".to_string(), "prompts/fallback.md".to_string());
        assert_eq!(
            match_hunk_meta(&hunk, &pos_only).as_deref(),
            Some("prompts/fallback.md")
        );
    }

    #[test]
    fn diffs_responses_tool_output_body_set_into_first_class_hunk() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Keep system prompt unchanged.",
                "input": [
                    {"role": "user", "content": "Check latest messages"},
                    {
                        "type": "function_call",
                        "call_id": "call_plan_1",
                        "name": "plan_task",
                        "arguments": "{}"
                    },
                    {
                        "type": "function_call_output",
                        "call_id": "call_plan_1",
                        "output": "Missing app. Add an old_tool install step: com.example.chat."
                    }
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch {
            target_file: Some("app/agents/precheck.py".into()),
            ..Default::default()
        };
        patch.body_set.insert(
            "input.2.output".into(),
            json!("Missing app. Add an app_control install step: com.example.chat."),
        );
        patch.body_set.insert("temperature".into(), json!(0));
        patch
            .hunk_notes
            .insert("plan_task".into(), "修复缺包重试提示词中的工具名".into());

        let cand = Candidate {
            id: "cand_msg_1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: "Fix retry message.".into(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };

        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        assert_eq!(view.hunks.len(), 1);
        assert_eq!(
            view.hunks[0].section_label.as_deref(),
            Some("工具回执 · plan_task (input.2.output)")
        );
        assert_eq!(
            view.hunks[0].before,
            "Missing app. Add an old_tool install step: com.example.chat."
        );
        assert_eq!(
            view.hunks[0].after,
            "Missing app. Add an app_control install step: com.example.chat."
        );
        assert_eq!(
            view.hunks[0].note.as_deref(),
            Some("修复缺包重试提示词中的工具名")
        );
        assert_eq!(
            view.hunks[0].file_path.as_deref(),
            Some("app/agents/precheck.py")
        );
        assert_eq!(view.other_changes, vec!["temperature = 0".to_string()]);
        assert_eq!(view.pending_translations, 1);
    }

    #[test]
    fn diffs_chat_tool_message_and_skips_system_message_duplicate() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Chat,
            model: "gpt-test".into(),
            body: json!({
                "messages": [
                    {"role": "system", "content": "Old system instruction."},
                    {
                        "role": "assistant",
                        "content": "",
                        "tool_calls": [
                            {
                                "id": "tc_1",
                                "type": "function",
                                "function": {"name": "search_items", "arguments": "{}"}
                            }
                        ]
                    },
                    {"role": "tool", "tool_call_id": "tc_1", "content": "Old tool feedback."}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        patch.body_set.insert(
            "messages.0.content".into(),
            json!("New system instruction."),
        );
        patch
            .body_set
            .insert("messages.2.content".into(), json!("New tool feedback."));

        let cand = Candidate {
            id: "cand_chat_1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };

        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        // messages.0.content is already diffed by compute_prompt_hunks; messages.2.content becomes one tool hunk.
        assert_eq!(view.hunks.len(), 2);
        assert_eq!(view.hunks[0].before, "Old system instruction.");
        assert_eq!(view.hunks[0].after, "New system instruction.");
        assert_eq!(
            view.hunks[1].section_label.as_deref(),
            Some("工具回执 · search_items (messages.2.content)")
        );
        assert_eq!(view.hunks[1].before, "Old tool feedback.");
        assert_eq!(view.hunks[1].after, "New tool feedback.");
        assert_eq!(view.other_changes, Vec::<String>::new());
    }

    #[test]
    fn preserves_non_content_fields_and_role_changes_on_chat_system_message() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Chat,
            model: "gpt-test".into(),
            body: json!({
                "messages": [
                    {"role": "system", "name": "old_sys", "content": "Old system prompt."},
                    {"role": "system", "content": "Second system prompt."}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        // Non-content textual + non-textual fields on a system message must remain visible.
        patch
            .body_set
            .insert("messages.0.name".into(), json!("new_sys"));
        patch.body_set.insert(
            "messages.0.cache_control".into(),
            json!({"type": "ephemeral"}),
        );
        // Changing role from system -> user while updating content must not swallow the new content.
        patch
            .body_set
            .insert("messages.1.role".into(), json!("user"));
        patch
            .body_set
            .insert("messages.1.content".into(), json!("Promoted user message."));

        let cand = Candidate {
            id: "cand_chat_sys_edge".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };

        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        assert!(
            view.hunks
                .iter()
                .any(|h| h.before == "old_sys" && h.after == "new_sys"),
            "messages.0.name edit should not be swallowed"
        );
        assert!(
            view.hunks
                .iter()
                .any(|h| h.before == "system" && h.after == "user"),
            "messages.1.role edit should not be swallowed"
        );
        assert!(
            view.hunks
                .iter()
                .any(|h| h.before == "Second system prompt." && h.after == "Promoted user message."),
            "messages.1.content after system->user role switch should not be swallowed"
        );
        assert!(
            view.other_changes
                .iter()
                .any(|s| s.contains("messages.0.cache_control")),
            "non-textual cache_control edit should remain in other_changes"
        );
    }

    #[test]
    fn tracks_shifted_indices_across_body_del_and_prepended_instructions() {
        // Case 1: Responses body_del removes input.0 while body_set edits input.2.output
        let responses_base = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "input": [
                    {"role": "user", "content": "Drop me"},
                    {"type": "function_call", "call_id": "call_1", "name": "lookup", "arguments": "{}"},
                    {"type": "function_call_output", "call_id": "call_1", "output": "Old output"}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut resp_patch = CandidatePatch::default();
        resp_patch
            .body_set
            .insert("input.2.output".into(), json!("New output"));
        resp_patch.body_del.push("input.0".into());

        let resp_cand = Candidate {
            id: "cand_shift_1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch: resp_patch,
            rationale: String::new(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };
        let resp_view = build_candidate_diff_view(&responses_base, &resp_cand, &HashMap::new());
        assert_eq!(resp_view.hunks.len(), 1);
        assert_eq!(resp_view.hunks[0].before, "Old output");
        assert_eq!(resp_view.hunks[0].after, "New output");
        assert_eq!(
            resp_view.hunks[0].section_label.as_deref(),
            Some("工具回执 · lookup (input.1.output)")
        );

        // Case 2: Chat without system message sets instructions (prepends messages[0]) + edits messages.1.content
        let chat_base = CanonicalRequest {
            api_kind: ApiKind::Chat,
            model: "gpt-test".into(),
            body: json!({
                "messages": [
                    {"role": "user", "content": "Original user ask"}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut chat_patch = CandidatePatch {
            instructions: Some("Added system prompt".into()),
            ..Default::default()
        };
        chat_patch
            .body_set
            .insert("messages.1.content".into(), json!("Updated user ask"));
        let chat_cand = Candidate {
            id: "cand_shift_2".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch: chat_patch,
            rationale: String::new(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };
        let chat_view = build_candidate_diff_view(&chat_base, &chat_cand, &HashMap::new());
        assert_eq!(chat_view.hunks.len(), 2);
        assert_eq!(chat_view.hunks[0].before, "");
        assert_eq!(chat_view.hunks[0].after, "Added system prompt");
        assert_eq!(chat_view.hunks[1].before, "Original user ask");
        assert_eq!(chat_view.hunks[1].after, "Updated user ask");
    }

    #[test]
    fn deduplicates_equivalent_dot_path_aliases_in_body_set() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "input": [
                    {"role": "user", "content": "hi"},
                    {"type": "function_call", "call_id": "call_1", "name": "plan_task", "arguments": "{}"},
                    {"type": "function_call_output", "call_id": "call_1", "output": "Old value"}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        patch
            .body_set
            .insert(".input.2.output".into(), json!("Alias 1"));
        patch
            .body_set
            .insert("input.02.output".into(), json!("Alias 2"));
        patch
            .body_set
            .insert("input.2.output".into(), json!("Final value"));

        let cand = Candidate {
            id: "cand_alias_1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-15T00:00:00Z".into(),
        };
        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        assert_eq!(view.hunks.len(), 1);
        assert_eq!(view.hunks[0].before, "Old value");
        assert_eq!(view.hunks[0].after, "Final value");
        assert_eq!(view.other_changes, Vec::<String>::new());
    }

    #[test]
    fn flags_pydantic_schema_title_and_ref_metadata_as_noise_while_keeping_semantic_changes() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Keep concise.",
                "tools": [{
                    "type": "function",
                    "name": "open_page",
                    "parameters": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "target": {
                                "type": "string",
                                "description": "Old description."
                            }
                        }
                    }
                }]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut patch = CandidatePatch::default();
        patch.body_set.insert(
            "tools.0.parameters".into(),
            json!({
                "type": "object",
                "title": "OpenPageParams",
                "properties": {
                    "target": {
                        "type": "string",
                        "title": "Target",
                        "description": "New semantic description."
                    },
                    "title": {
                        "type": "string",
                        "description": "Calendar event title."
                    }
                }
            }),
        );
        let cand = Candidate {
            id: "cand_noise".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch,
            rationale: String::new(),
            created_at: "2026-12-17T00:00:00Z".into(),
        };
        let view = build_candidate_diff_view(&baseline, &cand, &HashMap::new());
        let noise_hunks: Vec<_> = view.hunks.iter().filter(|h| h.is_metadata_noise).collect();
        let semantic_hunks: Vec<_> = view.hunks.iter().filter(|h| !h.is_metadata_noise).collect();
        assert_eq!(noise_hunks.len(), 3); // parameters.title, target.title, additionalProperties
        // Real business parameter named `title` under `properties.title` MUST remain semantic!
        assert_eq!(semantic_hunks.len(), 2);
        assert!(
            semantic_hunks
                .iter()
                .any(|h| h.before == "Old description." && h.after == "New semantic description.")
        );
        assert!(
            semantic_hunks
                .iter()
                .any(|h| h.after.contains("Calendar event title."))
        );
        // Noise hunks should be immediately Ready so translation polling never stalls on them
        assert!(
            noise_hunks
                .iter()
                .all(|h| h.translation_status == TranslationStatus::Ready)
        );
    }

    #[test]
    fn builds_full_net_baseline_diff_snapshot_across_parent_chain() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Rule 1\nRule 2",
                "input": [{"role": "developer", "content": "Skill doc v0"}],
                "tools": [{
                    "type": "function",
                    "name": "act",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "target": {"type": "string", "description": "Generic target."}
                        }
                    }
                }]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let mut p1 = CandidatePatch {
            target_file: Some("prompts/rules.md".into()),
            instructions: Some("Rule 1\nRule 2\nRule 3".into()),
            ..Default::default()
        };
        p1.body_set
            .insert("input.0.content".into(), json!("Skill doc v1"));
        p1.body_set.insert(
            "tools.0.parameters.properties.target.description".into(),
            json!("Specific target."),
        );
        let c1 = Candidate {
            id: "c1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch: p1,
            rationale: String::new(),
            created_at: "2026-12-17T00:00:00Z".into(),
        };
        let mut p2 = CandidatePatch::default();
        p2.body_set.insert(
            "tools.0.parameters.properties.target.description".into(),
            json!("Generic target."),
        );
        let c2 = Candidate {
            id: "c2".into(),
            experiment_id: "exp_1".into(),
            label: "v2".into(),
            parent_id: Some("c1".into()),
            patch: p2,
            rationale: String::new(),
            created_at: "2026-12-17T00:01:00Z".into(),
        };
        let parent_req = apply_candidate_patch(&baseline, &c1.patch).unwrap();
        let snap =
            build_baseline_diff_snapshot(&baseline, &parent_req, &[&c1], &c2, &HashMap::new());
        // Net diff vs baseline retains Rule 3 and ancestor input.0.content, with zero diff for reverted target.description
        assert_eq!(snap.hunks.len(), 2);
        assert_eq!(snap.hunks[0].after, "Rule 3");
        assert_eq!(snap.hunks[0].file_path.as_deref(), Some("prompts/rules.md"));
        assert_eq!(snap.hunks[1].before, "Skill doc v0");
        assert_eq!(snap.hunks[1].after, "Skill doc v1");
    }

    #[test]
    fn baseline_diff_tracks_cross_generation_body_del_index_shifts() {
        let baseline = CanonicalRequest {
            api_kind: ApiKind::Responses,
            model: "gpt-test".into(),
            body: json!({
                "instructions": "Base",
                "input": [
                    {"role": "user", "content": "drop me"},
                    {"role": "developer", "content": "Skill doc v0"}
                ]
            }),
            headers: BTreeMap::new(),
            source_ref: None,
            source_kind: None,
        };
        let p1 = CandidatePatch {
            body_del: vec!["input.0".into()],
            ..Default::default()
        };
        let c1 = Candidate {
            id: "c1".into(),
            experiment_id: "exp_1".into(),
            label: "v1".into(),
            parent_id: None,
            patch: p1,
            rationale: String::new(),
            created_at: "2026-12-17T00:00:00Z".into(),
        };
        let mut p2 = CandidatePatch::default();
        // After c1 deletes input.0, original input.1 is now at input.0!
        p2.body_set
            .insert("input.0.content".into(), json!("Skill doc v2"));
        let c2 = Candidate {
            id: "c2".into(),
            experiment_id: "exp_1".into(),
            label: "v2".into(),
            parent_id: Some("c1".into()),
            patch: p2,
            rationale: String::new(),
            created_at: "2026-12-17T00:01:00Z".into(),
        };
        let parent_req = apply_candidate_patch(&baseline, &c1.patch).unwrap();
        let snap =
            build_baseline_diff_snapshot(&baseline, &parent_req, &[&c1], &c2, &HashMap::new());
        assert_eq!(snap.hunks.len(), 1);
        assert_eq!(snap.hunks[0].before, "Skill doc v0");
        assert_eq!(snap.hunks[0].after, "Skill doc v2");
    }
}
