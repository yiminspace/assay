use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use assay_core::{AssayError, Result, expand_tilde};
use clap::Args;
use serde_json::json;

pub const POST_MERGE_HOOK_MARKER: &str = "# assay-self-update-hook";

#[derive(Debug, Clone, Args)]
pub struct SelfUpdateArgs {
    /// Source repository directory (defaults to ASSAY_SOURCE_DIR or compile-time repo root)
    #[arg(long)]
    pub source: Option<PathBuf>,
    /// Target binary path to install/replace (defaults to ~/.local/bin/assay)
    #[arg(long)]
    pub target: Option<PathBuf>,
    /// Rebuild and reinstall even if HEAD matches
    #[arg(long)]
    pub force: bool,
    /// Skip web/cargo build and atomically install existing target/release/assay
    #[arg(long)]
    pub skip_build: bool,
    /// Install a managed git post-merge hook so merging into main auto-updates assay
    #[arg(long)]
    pub install_hook: bool,
    /// Roll back to previous installed binary (.assay.prev)
    #[arg(long)]
    pub rollback: bool,
}

pub fn default_target_bin() -> PathBuf {
    if let Some(raw) = std::env::var_os("ASSAY_INSTALL_BIN").filter(|v| !v.is_empty()) {
        return expand_tilde(&raw.to_string_lossy());
    }
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/bin/assay")
}

pub fn resolve_source_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = explicit {
        return Ok(expand_tilde(&p.to_string_lossy()));
    }
    if let Some(raw) = std::env::var_os("ASSAY_SOURCE_DIR").filter(|v| !v.is_empty()) {
        return Ok(expand_tilde(&raw.to_string_lossy()));
    }
    let compiled = env!("ASSAY_BUILD_SOURCE_DIR");
    if !compiled.is_empty() {
        return Ok(PathBuf::from(compiled));
    }
    Err(AssayError::Validation(
        "cannot determine source repo directory; pass --source <dir>".into(),
    ))
}

pub fn run_self_update(args: &SelfUpdateArgs, data_dir: &Path) -> Result<()> {
    let target = args
        .target
        .as_deref()
        .map(|p| expand_tilde(&p.to_string_lossy()))
        .unwrap_or_else(default_target_bin);
    let mcp_html_target = data_dir.join("mcp-app.html");

    if args.rollback {
        let prev = prev_path(&target);
        if !prev.is_file() {
            return Err(AssayError::NotFound(format!(
                "no rollback binary found at {}",
                prev.display()
            )));
        }
        atomic_replace(&prev, &target)?;
        // Remove any newer disk mcp-app.html so the rolled-back binary uses its matching embedded UI.
        let _ = fs::remove_file(&mcp_html_target);
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "action": "rollback",
                "target": target.display().to_string()
            }))?
        );
        return Ok(());
    }

    let source = resolve_source_dir(args.source.as_deref())?;
    if args.install_hook {
        let hook_path = install_post_merge_hook(&source)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "action": "install_hook",
                "hook": hook_path.display().to_string()
            }))?
        );
        return Ok(());
    }

    if !args.force && target.is_file() {
        let head_sha = Command::new("git")
            .args(["rev-parse", "--short", "HEAD"])
            .current_dir(&source)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty());
        let installed_ver = Command::new(&target)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if let (Some(sha), Some(ver)) = (head_sha, installed_ver)
            && ver.contains(&sha)
        {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "action": "up_to_date",
                    "target": target.display().to_string(),
                    "git_sha": sha
                }))?
            );
            return Ok(());
        }
    }

    if !args.skip_build {
        let web_status = Command::new("npm")
            .args(["run", "build:all"])
            .current_dir(source.join("web"))
            .stdin(Stdio::null())
            .status()?;
        if !web_status.success() {
            return Err(AssayError::Provider(
                "frontend build:all failed during self-update".into(),
            ));
        }
        let cargo_status = Command::new("cargo")
            .args(["build", "--release", "-p", "assay-cli"])
            .current_dir(&source)
            .stdin(Stdio::null())
            .status()?;
        if !cargo_status.success() {
            return Err(AssayError::Provider(
                "cargo release build failed during self-update".into(),
            ));
        }
    }

    let built = source.join("target/release/assay");
    if !built.is_file() {
        return Err(AssayError::NotFound(format!(
            "release binary not found at {}",
            built.display()
        )));
    }
    atomic_replace(&built, &target)?;
    let built_mcp_html = source.join("web/dist-mcp/index.html");
    let installed_mcp_html = if built_mcp_html.is_file() {
        atomic_replace_file(&built_mcp_html, &mcp_html_target)?;
        Some(mcp_html_target.display().to_string())
    } else {
        None
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "action": "installed",
            "source": built.display().to_string(),
            "target": target.display().to_string(),
            "mcp_app_html": installed_mcp_html,
            "git_sha": env!("ASSAY_GIT_SHA")
        }))?
    );
    Ok(())
}

fn prev_path(target: &Path) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("assay");
    parent.join(format!(".{name}.prev"))
}

#[cfg(unix)]
fn set_executable_mode(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable_mode(_path: &Path) -> Result<()> {
    Ok(())
}

fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\"'\"'"))
}

fn atomic_replace(src: &Path, dst: &Path) -> Result<()> {
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".assay.tmp.{}", std::process::id()));
    fs::copy(src, &tmp)?;
    set_executable_mode(&tmp)?;
    if dst.is_file() {
        let _ = fs::copy(dst, prev_path(dst));
    }
    fs::rename(&tmp, dst)?;
    Ok(())
}

fn atomic_replace_file(src: &Path, dst: &Path) -> Result<()> {
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = dst
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("mcp-app.html");
    let tmp = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    fs::copy(src, &tmp)?;
    fs::rename(&tmp, dst)?;
    Ok(())
}

fn install_post_merge_hook(source: &Path) -> Result<PathBuf> {
    let hook_dir = source.join(".git/hooks");
    fs::create_dir_all(&hook_dir)?;
    let hook_path = hook_dir.join("post-merge");
    let quoted_source = shell_single_quote(&source.to_string_lossy());
    let snippet = format!(
        "\n{POST_MERGE_HOOK_MARKER}\nif [ \"$(git rev-parse --abbrev-ref HEAD)\" = \"main\" ] && command -v assay >/dev/null 2>&1; then\n  (assay self-update --source {quoted_source} --force >/dev/null 2>&1 &)\nfi\n",
    );
    let existing = fs::read_to_string(&hook_path).unwrap_or_default();
    if !existing.contains(POST_MERGE_HOOK_MARKER) {
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&hook_path)?;
        if existing.is_empty() {
            writeln!(f, "#!/usr/bin/env bash")?;
        }
        write!(f, "{snippet}")?;
        set_executable_mode(&hook_path)?;
    }
    Ok(hook_path)
}
