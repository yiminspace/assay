use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::symlink;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use assay_core::{AssayError, Result};

const INSTALLER: &str = include_str!("../../../install.sh");
const MANAGED_DIR: &str = ".assay";
const LAUNCHER: &str = ".assay/current";
const CURRENT: &str = "current";
const PENDING: &str = "pending";
const UPDATE_CHECK: &str = "--internal-assay-update-check";
const CHECK_INTERVAL: Duration = Duration::from_secs(60 * 60);
const LATEST_RELEASE: &str = "https://api.github.com/repos/yiminspace/assay/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ReleaseVersion {
    major: u64,
    minor: u64,
    patch: u64,
    rc: Option<u64>,
}

impl ReleaseVersion {
    fn parse(raw: &str) -> Result<Self> {
        let (core, rc) = match raw.split_once('-') {
            Some((core, pre)) => {
                let rc_num = pre
                    .strip_prefix("rc.")
                    .and_then(parse_strict_u64)
                    .filter(|n| *n >= 1)
                    .ok_or_else(|| {
                        AssayError::Validation(format!("Invalid Assay release version: {raw}"))
                    })?;
                (core, Some(rc_num))
            }
            None => (raw, None),
        };
        let mut parts = core.split('.');
        let (Some(maj), Some(min), Some(pat), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(AssayError::Validation(format!(
                "Invalid Assay release version: {raw}"
            )));
        };
        let (Some(major), Some(minor), Some(patch)) = (
            parse_strict_u64(maj),
            parse_strict_u64(min),
            parse_strict_u64(pat),
        ) else {
            return Err(AssayError::Validation(format!(
                "Invalid Assay release version: {raw}"
            )));
        };
        Ok(Self {
            major,
            minor,
            patch,
            rc,
        })
    }

    fn is_prerelease(self) -> bool {
        self.rc.is_some()
    }
}

fn parse_strict_u64(s: &str) -> Option<u64> {
    if s.is_empty() || (s.len() > 1 && s.starts_with('0')) {
        return None;
    }
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

impl Ord for ReleaseVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.rc, other.rc) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(&b),
            })
    }
}

impl PartialOrd for ReleaseVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(rc) = self.rc {
            write!(f, "-rc.{rc}")?;
        }
        Ok(())
    }
}

struct Install {
    root: PathBuf,
}

fn target(version: ReleaseVersion) -> PathBuf {
    PathBuf::from("releases")
        .join(version.to_string())
        .join("assay")
}

impl Install {
    fn for_executable() -> Option<Self> {
        let executable = std::env::current_exe().ok()?.canonicalize().ok()?;
        let version = ReleaseVersion::parse(env!("CARGO_PKG_VERSION")).ok()?;
        let root = executable.ancestors().nth(3)?;
        let install = Self { root: root.into() };
        if root.file_name()? != MANAGED_DIR
            || root.join(target(version)) != executable
            || !install.has_launcher()
            || install.pointer(CURRENT)? != version
        {
            return None;
        }
        Some(install)
    }

    fn has_launcher(&self) -> bool {
        self.root
            .parent()
            .and_then(|dir| fs::read_link(dir.join("assay")).ok())
            .is_some_and(|link| link == Path::new(LAUNCHER))
    }

    fn pointer(&self, name: &str) -> Option<ReleaseVersion> {
        let link = fs::read_link(self.root.join(name)).ok()?;
        let version = ReleaseVersion::parse(link.parent()?.file_name()?.to_str()?).ok()?;
        if link != target(version) {
            return None;
        }
        let path = self.root.join(&link);
        let metadata = path.symlink_metadata().ok()?;
        if !metadata.is_file() || path.canonicalize().ok()? != path {
            return None;
        }
        Some(version)
    }

    #[cfg(unix)]
    fn set_pointer(&self, name: &str, version: ReleaseVersion) -> Result<()> {
        let temporary = tempfile::tempdir_in(&self.root)?;
        let pointer = temporary.path().join("link");
        symlink(target(version), &pointer)?;
        fs::rename(pointer, self.root.join(name))?;
        Ok(())
    }

    fn lock(&self) -> Result<File> {
        Ok(OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join("update.lock"))?)
    }

    fn check_due(&self) -> bool {
        self.root
            .join("last-check")
            .metadata()
            .and_then(|metadata| metadata.modified())
            .map_or(true, |checked| {
                checked.elapsed().unwrap_or_default() >= CHECK_INTERVAL
            })
    }

    fn save_release(&self, version: ReleaseVersion, binary: &Path) -> Result<()> {
        let destination = self.root.join(target(version));
        let directory = destination.parent().expect("release path has a directory");
        ensure_directory(&self.root.join("releases"))?;
        ensure_directory(directory)?;
        let staging = tempfile::tempdir_in(directory)?;
        let candidate = staging.path().join("assay");
        fs::copy(binary, &candidate)?;
        fs::rename(candidate, destination)?;
        Ok(())
    }

    fn remove_pending(&self) {
        let _ = fs::remove_file(self.root.join(PENDING));
    }

    fn newer_pending(&self, current: ReleaseVersion) -> Option<ReleaseVersion> {
        self.pointer(PENDING)
            .filter(|candidate| *candidate > current && candidate.major == current.major)
    }
}

fn ensure_directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == io::ErrorKind::AlreadyExists
                && path
                    .symlink_metadata()
                    .is_ok_and(|metadata| metadata.is_dir()) =>
        {
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn auto_enabled() -> bool {
    std::env::var_os("ASSAY_AUTO_UPDATE").as_deref() != Some(OsStr::new("0"))
        && std::env::var_os("ASSAY_UPDATE_CHECK").as_deref() != Some(OsStr::new("0"))
}

pub(crate) fn internal_command(args: &[OsString]) -> Option<Result<()>> {
    match args {
        [_, command] if command == UPDATE_CHECK => Some(background_check()),
        [_, command] if command == "--internal-assay-install-protocol" => {
            println!("1");
            Some(Ok(()))
        }
        [_, command, directory, release, source] if command == "--internal-assay-install" => Some(
            install_release(Path::new(directory), release, Path::new(source)),
        ),
        _ => None,
    }
}

#[cfg(unix)]
fn install_release(directory: &Path, release: &OsStr, source: &Path) -> Result<()> {
    let release = ReleaseVersion::parse(
        release
            .to_str()
            .ok_or_else(|| AssayError::Validation("Invalid Assay release version".into()))?,
    )?;
    let directory = directory.canonicalize()?;
    let install = Install {
        root: directory.join(MANAGED_DIR),
    };
    ensure_directory(&install.root)?;
    let _lock = install.lock()?;
    fs2::FileExt::lock_exclusive(&_lock)?;
    let launcher = directory.join("assay");
    match launcher.symlink_metadata() {
        Ok(metadata) if metadata.is_symlink() && install.has_launcher() => {}
        Ok(metadata) if metadata.is_file() => {
            let backup = tempfile::Builder::new()
                .prefix("previous-assay-")
                .tempfile_in(&install.root)?;
            fs::copy(&launcher, backup.path())?;
            backup.keep().map_err(|error| error.error)?;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => {
            return Err(AssayError::Validation(
                "The selected directory has an assay launcher owned by another installer".into(),
            ));
        }
    }
    install.save_release(release, source)?;
    install.set_pointer(CURRENT, release)?;
    install.remove_pending();
    if !install.has_launcher() {
        let temporary = tempfile::tempdir_in(&directory)?;
        let link = temporary.path().join("assay");
        symlink(LAUNCHER, &link)?;
        fs::rename(link, launcher)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn install_release(_directory: &Path, _release: &OsStr, _source: &Path) -> Result<()> {
    Err(AssayError::Validation(
        "Native managed installer is supported on macOS and Linux only".into(),
    ))
}

#[cfg(unix)]
pub(crate) fn on_start(args: &[OsString]) {
    if !auto_enabled() {
        return;
    }
    if args
        .get(1)
        .and_then(|s| s.to_str())
        .is_some_and(|cmd| matches!(cmd, "update" | "translate-worker" | "--version" | "-V"))
    {
        return;
    }
    let Some(install) = Install::for_executable() else {
        return;
    };
    if install.root.join(PENDING).is_symlink() {
        let _ = activate_on_start(&install, args);
    }
    if install.check_due()
        && let Ok(mut worker) = Command::new(install.root.join(CURRENT))
            .arg(UPDATE_CHECK)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
    {
        // Reap the worker if the caller is a long-lived GUI or MCP process.
        let _ = std::thread::Builder::new().spawn(move || worker.wait());
    }
}

#[cfg(not(unix))]
pub(crate) fn on_start(_args: &[OsString]) {}

#[cfg(unix)]
fn activate_on_start(install: &Install, args: &[OsString]) -> Result<()> {
    let lock = install.lock()?;
    if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
        return Ok(());
    }
    let Some(current) = install.pointer(CURRENT) else {
        return Ok(());
    };
    let Some(candidate) = install.newer_pending(current) else {
        return Ok(());
    };
    install.set_pointer(CURRENT, candidate)?;
    install.remove_pending();
    let error = Command::new(install.root.join(target(candidate)))
        .arg0(&args[0])
        .args(&args[1..])
        .exec();
    install.set_pointer(CURRENT, current)?;
    Err(error.into())
}

#[cfg(unix)]
fn background_check() -> Result<()> {
    if !auto_enabled() {
        return Ok(());
    }
    let Some(install) = Install::for_executable() else {
        return Ok(());
    };
    let lock = install.lock()?;
    if fs2::FileExt::try_lock_exclusive(&lock).is_err() || !install.check_due() {
        return Ok(());
    }
    fs::write(install.root.join("last-check"), b"")?;
    stage_latest(&install)?;
    Ok(())
}

#[cfg(not(unix))]
fn background_check() -> Result<()> {
    Ok(())
}

#[cfg(unix)]
pub(crate) fn update_now() -> Result<()> {
    let install = Install::for_executable().ok_or_else(|| {
        AssayError::Validation(
            "Install Assay with the official native install.sh to use `assay update` (source builds can use `assay self-update`)".into(),
        )
    })?;
    let lock = install.lock()?;
    fs2::FileExt::lock_exclusive(&lock)?;
    fs::write(install.root.join("last-check"), b"")?;
    let (current, latest) = stage_latest(&install)?;
    if let Some(latest) = latest {
        install.set_pointer(CURRENT, latest)?;
        install.remove_pending();
        println!("Updated Assay to {latest}.");
    } else {
        println!("Assay {current} is up to date.");
    }
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn update_now() -> Result<()> {
    Err(AssayError::Validation(
        "Native `assay update` is supported on macOS and Linux only".into(),
    ))
}

#[cfg(unix)]
fn stage_latest(install: &Install) -> Result<(ReleaseVersion, Option<ReleaseVersion>)> {
    let current = install
        .pointer(CURRENT)
        .ok_or_else(|| AssayError::Validation("Missing current Assay release".into()))?;
    let response = Command::new("curl")
        .args([
            "-q",
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "--max-filesize",
            "1048576",
            LATEST_RELEASE,
        ])
        .output()?;
    if !response.status.success() {
        return Err(AssayError::Validation(
            "Unable to check the latest Assay release".into(),
        ));
    }
    let release: serde_json::Value = serde_json::from_slice(&response.stdout)?;
    let tag = release["tag_name"]
        .as_str()
        .and_then(|tag| tag.strip_prefix('v'))
        .ok_or_else(|| AssayError::Validation("Missing latest Assay release version".into()))?;
    let latest = ReleaseVersion::parse(tag)?;
    let pending = install.newer_pending(current);
    if latest <= current
        || latest.major != current.major
        || latest.is_prerelease()
        || release["prerelease"].as_bool() == Some(true)
        || release["draft"].as_bool() == Some(true)
        || pending.is_some_and(|pending| pending >= latest)
    {
        return Ok((current, pending));
    }

    let staging = tempfile::tempdir_in(&install.root)?;
    let mut downloader = Command::new("/bin/sh")
        .args([
            "-s",
            "--",
            "--download-only",
            "--version",
            &latest.to_string(),
            "--dir",
        ])
        .arg(staging.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let write = downloader
        .stdin
        .take()
        .expect("piped installer stdin")
        .write_all(INSTALLER.as_bytes());
    let output = downloader.wait_with_output()?;
    write?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        return Err(AssayError::Validation(format!(
            "Assay release verification failed: {}",
            error.trim()
        )));
    }
    install.save_release(latest, &staging.path().join("assay"))?;
    install.set_pointer(PENDING, latest)?;
    Ok((current, Some(latest)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_version_parses_and_orders_like_semver() {
        let rc1 = ReleaseVersion::parse("0.1.0-rc.1").unwrap();
        let rc2 = ReleaseVersion::parse("0.1.0-rc.2").unwrap();
        let v010 = ReleaseVersion::parse("0.1.0").unwrap();
        let v011 = ReleaseVersion::parse("0.1.1").unwrap();
        let v020 = ReleaseVersion::parse("0.2.0").unwrap();
        let v100 = ReleaseVersion::parse("1.0.0").unwrap();

        assert!(rc1 < rc2);
        assert!(rc2 < v010);
        assert!(v010 < v011);
        assert!(v011 < v020);
        assert!(v020 < v100);
        assert_eq!(rc1.to_string(), "0.1.0-rc.1");
        assert_eq!(v010.to_string(), "0.1.0");

        for bad in ["", "v0.1.0", "01.0.0", "0.1", "0.1.0-rc.0", "0.1.0-beta.1"] {
            assert!(
                ReleaseVersion::parse(bad).is_err(),
                "expected err for {bad}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn install_release_creates_managed_layout_and_backs_up_plain_binary() {
        let dir = tempfile::tempdir().unwrap();
        let bin_dir = dir.path().join("bin");
        fs::create_dir(&bin_dir).unwrap();

        // Simulate an existing plain binary from `make install`.
        fs::write(bin_dir.join("assay"), b"old-plain-binary").unwrap();

        let src_v1 = dir.path().join("assay-0.1.0");
        fs::write(&src_v1, b"new-0.1.0").unwrap();
        install_release(&bin_dir, OsStr::new("0.1.0"), &src_v1).unwrap();

        let launcher = bin_dir.join("assay");
        assert_eq!(fs::read_link(&launcher).unwrap(), Path::new(LAUNCHER));
        assert_eq!(fs::read(&launcher).unwrap(), b"new-0.1.0");

        let backups: Vec<_> = fs::read_dir(bin_dir.join(MANAGED_DIR))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("previous-assay-")
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(fs::read(backups[0].path()).unwrap(), b"old-plain-binary");

        // Upgrade to 0.1.1 over managed layout.
        let src_v2 = dir.path().join("assay-0.1.1");
        fs::write(&src_v2, b"new-0.1.1").unwrap();
        install_release(&bin_dir, OsStr::new("0.1.1"), &src_v2).unwrap();
        assert_eq!(fs::read(&launcher).unwrap(), b"new-0.1.1");

        // Reject foreign symlink launcher.
        let other = tempfile::tempdir().unwrap();
        let foreign = other.path().join("assay");
        symlink("/usr/bin/true", &foreign).unwrap();
        assert!(install_release(other.path(), OsStr::new("0.1.1"), &src_v2).is_err());
    }
}
