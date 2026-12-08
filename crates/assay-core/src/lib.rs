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
    set_dot_path, set_prompt_text,
};
pub use config::{AssayConfig, SourceProviderConfig, TargetProviderConfig, TranslateConfig};
pub use diff::{build_candidate_diff_view, compute_hunk_hash, compute_prompt_hunks};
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

pub fn redact_secrets(input: &str, secrets: &[String]) -> String {
    let mut out = input.to_string();
    for secret in secrets {
        if secret.len() >= 6 {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}
