use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use regex::Regex;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{AssayError, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AssayConfig {
    #[serde(default)]
    pub translate: Option<TranslateConfig>,
    #[serde(default)]
    pub sources: BTreeMap<String, SourceProviderConfig>,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetProviderConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateConfig {
    pub base_url: String,
    pub model: String,
    #[serde(default = "default_chat_api")]
    pub api: String,
    #[serde(default = "default_thinking_disabled")]
    pub thinking: String,
    #[serde(default = "default_auth_env")]
    pub auth: String,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub credential_command: Option<Vec<String>>,
    #[serde(default = "default_translate_timeout")]
    pub timeout_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceProviderConfig {
    #[serde(default)]
    pub url_patterns: Vec<String>,
    pub fetch_command: Vec<String>,
    #[serde(default)]
    pub link_command: Option<Vec<String>>,
    #[serde(default)]
    pub session_link_command: Option<Vec<String>>,
    #[serde(default)]
    pub default_replay_session_id: Option<String>,
    #[serde(default)]
    pub session_header: Option<String>,
    #[serde(default)]
    pub default_profile: Option<String>,
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetProviderConfig {
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub credential_command: Option<Vec<String>>,
    #[serde(default)]
    pub resolve_command: Option<Vec<String>>,
    #[serde(default)]
    pub default_headers: BTreeMap<String, String>,
    #[serde(default = "default_target_timeout")]
    pub timeout_seconds: u64,
    #[serde(default)]
    pub observe_source: Option<String>,
    #[serde(default)]
    pub observe_profile: Option<String>,
}

fn default_chat_api() -> String {
    "chat".to_string()
}

fn default_thinking_disabled() -> String {
    "disabled".to_string()
}

fn default_auth_env() -> String {
    "env".to_string()
}

fn default_translate_timeout() -> u64 {
    30
}

fn default_target_timeout() -> u64 {
    120
}

impl AssayConfig {
    pub fn load_optional(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let cfg: Self = toml::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(t) = &self.translate {
            t.validate()?;
        }
        for (name, src) in &self.sources {
            if src.fetch_command.is_empty() {
                return Err(AssayError::Config(format!(
                    "source '{name}' requires non-empty fetch_command"
                )));
            }
        }
        for (name, tgt) in &self.targets {
            if tgt.base_url.is_none() && tgt.resolve_command.is_none() {
                return Err(AssayError::Config(format!(
                    "target '{name}' requires either base_url or resolve_command"
                )));
            }
            if let Some(u) = &tgt.base_url {
                validate_http_url(u)?;
            }
            if let Some(env_name) = &tgt.api_key_env {
                validate_env_name(env_name)?;
            }
        }
        Ok(())
    }

    pub fn match_source_for_url(&self, input: &str) -> Option<(&str, &SourceProviderConfig)> {
        for (name, src) in &self.sources {
            for pattern in &src.url_patterns {
                if glob_matches(pattern, input) {
                    return Some((name.as_str(), src));
                }
            }
        }
        None
    }
}

impl TranslateConfig {
    pub fn validate(&self) -> Result<()> {
        validate_http_url(&self.base_url)?;
        if self.model.trim().is_empty() || self.model.len() > 200 {
            return Err(AssayError::Config(
                "translate.model must be a valid non-empty model name".to_string(),
            ));
        }
        if !matches!(self.api.as_str(), "chat" | "responses") {
            return Err(AssayError::Config(
                "translate.api must be 'chat' or 'responses'".to_string(),
            ));
        }
        if !matches!(self.thinking.as_str(), "default" | "disabled") {
            return Err(AssayError::Config(
                "translate.thinking must be 'default' or 'disabled'".to_string(),
            ));
        }
        if !(1..=300).contains(&self.timeout_seconds) {
            return Err(AssayError::Config(
                "translate.timeout_seconds must be within 1..=300".to_string(),
            ));
        }
        match self.auth.as_str() {
            "none" => {
                if self.credential_command.is_some() {
                    return Err(AssayError::Config(
                        "translate.credential_command cannot be combined with auth = 'none'"
                            .to_string(),
                    ));
                }
            }
            "env" => {
                if self.credential_command.is_some() {
                    return Err(AssayError::Config(
                        "translate.credential_command cannot be combined with auth = 'env'"
                            .to_string(),
                    ));
                }
                let env_name = self
                    .api_key_env
                    .as_deref()
                    .unwrap_or("ASSAY_TRANSLATE_API_KEY");
                validate_env_name(env_name)?;
            }
            "command" => {
                let Some(argv) = &self.credential_command else {
                    return Err(AssayError::Config(
                        "translate.credential_command is required when auth = 'command'"
                            .to_string(),
                    ));
                };
                if argv.is_empty() || argv.len() > 32 || !Path::new(&argv[0]).is_absolute() {
                    return Err(AssayError::Config(
                        "translate.credential_command must start with an absolute executable path"
                            .to_string(),
                    ));
                }
            }
            other => {
                return Err(AssayError::Config(format!(
                    "translate.auth '{other}' must be 'env', 'command', or 'none'"
                )));
            }
        }
        Ok(())
    }
}

pub fn validate_http_url(raw: &str) -> Result<String> {
    let parsed = Url::parse(raw.trim())
        .map_err(|e| AssayError::Config(format!("invalid URL '{raw}': {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AssayError::Config(format!(
            "URL must use http or https scheme: '{raw}'"
        )));
    }
    Ok(parsed.to_string().trim_end_matches('/').to_string())
}

pub fn validate_env_name(name: &str) -> Result<()> {
    let re = Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").expect("valid env regex");
    if !re.is_match(name) {
        return Err(AssayError::Config(format!(
            "invalid environment variable name: '{name}'"
        )));
    }
    Ok(())
}

pub fn glob_matches(pattern: &str, text: &str) -> bool {
    let mut regex_str = String::from("^");
    for ch in pattern.chars() {
        if ch == '*' {
            regex_str.push_str(".*");
        } else {
            regex_str.push_str(&regex::escape(&ch.to_string()));
        }
    }
    regex_str.push('$');
    Regex::new(&regex_str)
        .map(|re| re.is_match(text))
        .unwrap_or(false)
}
