pub mod assertions;
pub mod canonical;
pub mod config;
pub mod diff;
pub mod error;
pub mod models;
pub mod paths;

pub use assertions::evaluate_assertions;
pub use canonical::{
    apply_candidate_patch, delete_dot_path, extract_prompt_text, extract_response_summary,
    extract_run_messages, flatten_message_content, normalize_source_json, parse_cli_value,
    resolve_candidate_base_request, set_dot_path, set_prompt_text,
};
pub use config::{AssayConfig, SourceProviderConfig, TargetProviderConfig, TranslateConfig};
pub use diff::{
    build_baseline_diff_snapshot, build_candidate_diff_view, build_candidate_diff_view_against,
    compute_hunk_hash, compute_prompt_hunks,
};
pub use error::{AssayError, Result};
pub use models::*;
pub use paths::{AssayPaths, expand_tilde};

pub fn new_id(prefix: &str) -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}", &raw[..12])
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "authorization"
            | "proxy-authorization"
            | "x-api-key"
            | "api-key"
            | "x-auth-token"
            | "cookie"
            | "set-cookie"
    ) || lower.ends_with("-token")
        || lower.ends_with("-secret")
        || lower.ends_with("-api-key")
        || lower.ends_with("-key")
}

pub fn redact_secrets(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for secret in secrets {
        if secret.len() >= 6 {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}

pub fn redact_json_secrets(val: &mut serde_json::Value, secrets: &[String]) {
    if secrets.iter().all(|s| s.len() < 6) {
        return;
    }
    match val {
        serde_json::Value::String(s) => {
            *s = redact_secrets(s, secrets);
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                redact_json_secrets(item, secrets);
            }
        }
        serde_json::Value::Object(map) => {
            for v in map.values_mut() {
                redact_json_secrets(v, secrets);
            }
        }
        _ => {}
    }
}
