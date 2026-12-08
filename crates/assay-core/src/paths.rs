use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AssayPaths {
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub db_file: PathBuf,
    pub state_dir: PathBuf,
}

impl AssayPaths {
    pub fn resolve(config_override: Option<&Path>, data_dir_override: Option<&Path>) -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let config_file = config_override
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("ASSAY_CONFIG")
                    .filter(|v| !v.is_empty())
                    .map(|v| expand_tilde(&v.to_string_lossy()))
            })
            .unwrap_or_else(|| home.join(".config/assay/config.toml"));

        let data_dir = data_dir_override
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("ASSAY_DATA_DIR")
                    .filter(|v| !v.is_empty())
                    .map(|v| expand_tilde(&v.to_string_lossy()))
            })
            .unwrap_or_else(|| home.join(".local/share/assay"));

        let state_dir = std::env::var_os("ASSAY_STATE_DIR")
            .filter(|v| !v.is_empty())
            .map(|v| expand_tilde(&v.to_string_lossy()))
            .unwrap_or_else(|| home.join(".local/state/assay"));

        let db_file = data_dir.join("assay.db");
        Self {
            config_file,
            data_dir,
            db_file,
            state_dir,
        }
    }
}

pub fn expand_tilde(input: &str) -> PathBuf {
    if let Some(rest) = input.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    if input == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    PathBuf::from(input)
}
