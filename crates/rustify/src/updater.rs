//! Asks the site for the latest version, downloads it from GitHub Releases, and shows the iOS-style
//! update sheet.

use super::*;
use rust_glass::accessibility::Role;
use rustify_core::user_data;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// The site knows the latest release and the names of its files (`site/api/release.js`). GitHub
/// itself answers only 60 questions an hour from one address, which everyone behind it shares, so it
/// is asked only when the site does not answer.
const LATEST: &str = "https://jam.4cord.com/api/release";
const LATEST_ON_GITHUB: &str = "https://api.github.com/repos/onlyfourhundredthree/4.fy/releases/latest";
/// Fourify: the files come only from the releases of your own repository, built there by GitHub
/// Actions from its source (`.github/workflows/release.yml`), whoever named the version.
const FILES: &str = "https://github.com/onlyfourhundredthree/4.fy/releases/download";
const SUMS: &str = "SHA256SUMS.txt";
const MAX_UPDATE_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Clone, Debug, serde::Deserialize)]
struct AssetJson {
    name: String,
    size: u64,
}

#[derive(Clone, Debug, serde::Deserialize)]
struct ReleaseJson {
    tag_name: String,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(Clone, Debug)]
struct UpdateRelease {
    version: String,
    asset: String,
    url: String,
    size: u64,
    sha256: String,
}

/// What the latest release has for this system.
#[derive(Debug)]
enum Found {
    UpToDate,
    /// It is newer, but its file for this system is not there yet: the APK comes to a release some
    /// minutes after it is out, and not at all when it could not be built. It is asked again later.
    NotYet,
    Update(UpdateRelease),
}
/// How long until a release that had nothing for this system yet is asked again.
const NOT_YET_AGAIN: f64 = 10. * 60.;

/// Compares like semantic versions do: a final version comes after its previews, and numbers in
/// their names before words.
fn parse_version(raw: &str) -> ((u32, u32, u32), bool, Vec<(bool, u64, String)>) {
    let raw = raw.trim().trim_start_matches(['v', 'V']);
    let raw = raw.split('+').next().unwrap_or("");
    let (core, preview) = raw.split_once('-').map_or((raw, None), |(core, p)| (core, Some(p)));
    let mut parts = core.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let mut part = || parts.next().unwrap_or(0);
    let names = preview.into_iter().flat_map(|p| p.split('.')).map(|name| match name.parse() {
        Ok(n) => (false, n, String::new()),
        Err(_) => (true, 0, name.to_string()),
    });
    ((part(), part(), part()), preview.is_none(), names.collect())
}

pub(super) fn version_newer(latest: &str, current: &str) -> bool {
    parse_version(latest) > parse_version(current)
}

fn checksum_from_sums(text: &str, asset: &str) -> Option<String> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(hash) = fields.next() else { continue };
        let Some(name) = fields.next() else { continue };
        let name = name.trim_start_matches('*');
        if name == asset && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Releases have only Setup. The program is the same file without its trailer.
#[cfg(target_os = "windows")]
fn asset_name(version: &str) -> String {
    format!("Fourify-{version}-windows-x86_64-Setup.exe")
}

/// `APPIMAGE` is inherited, so it can belong to the program that started us.
#[cfg(target_os = "linux")]
fn own_appimage() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    appimage_of(&std::env::current_exe().ok()?, var("APPIMAGE")?, &var("APPDIR")?)
}

#[cfg(target_os = "linux")]
fn appimage_of(exe: &Path, appimage: PathBuf, appdir: &Path) -> Option<PathBuf> {
    let inside = appdir.canonicalize().is_ok_and(|dir| dir != Path::new("/") && exe.starts_with(dir));
    inside.then_some(appimage)
}

#[cfg(target_os = "linux")]
fn asset_name(version: &str) -> String {
    if own_appimage().is_some() {
        format!("Fourify-{version}-x86_64.AppImage")
    } else {
        format!("Fourify-{version}-linux-x86_64")
    }
}

#[cfg(target_os = "macos")]
fn asset_name(version: &str) -> String {
    format!("Fourify-{version}-macos-universal.zip")
}

/// Android installs the APK itself, after it asked.
#[cfg(target_os = "android")]
fn asset_name(version: &str) -> String {
    format!("Fourify-{version}-android-arm64.apk")
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
fn asset_name(version: &str) -> String {
    format!("Fourify-{version}-linux-x86_64")
}

pub(super) fn http_client(seconds: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::ClientBuilder::from(rustify_core::proxy::client_builder())
        .user_agent(format!("Fourify/{CURRENT_VERSION}"))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(seconds))
        .build()
        .map_err(|e| format!("network client: {e}"))
}

/// The latest release that `url` tells of. None when it knows of none.
fn ask_latest(client: &reqwest::blocking::Client, url: &str) -> Result<Option<ReleaseJson>, String> {
    let response = client.get(url).header("Accept", "application/json").send().map_err(|e| format!("update check: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    response.error_for_status().and_then(|r| r.json()).map(Some).map_err(|e| format!("update check: {e}"))
}

/// Where the file `name` of the release `tag` is. The tag is only a version, so that it cannot lead
/// anywhere else.
fn file_url(tag: &str, name: &str) -> Result<String, String> {
    let tag = tag.trim();
    let version = tag.trim_start_matches(['v', 'V']);
    let plain = version.starts_with(|c: char| c.is_ascii_digit()) && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    if plain { Ok(format!("{FILES}/{tag}/{name}")) } else { Err(format!("update check: no version: {tag:?}")) }
}

fn fetch_latest() -> Result<Found, String> {
    let client = http_client(18)?;
    let release = match ask_latest(&client, LATEST) {
        Ok(Some(release)) => release,
        _ => match ask_latest(&client, LATEST_ON_GITHUB)? {
            Some(release) => release,
            // Until the first release is published there is nothing to update to.
            None => return Ok(Found::UpToDate),
        },
    };
    let (version, asset) = match newer_file(&release, CURRENT_VERSION)? {
        Some(file) => file,
        None if version_newer(&release.tag_name, CURRENT_VERSION) => return Ok(Found::NotYet),
        None => return Ok(Found::UpToDate),
    };
    let url = file_url(&release.tag_name, &asset.name)?;
    let sums = client
        .get(file_url(&release.tag_name, SUMS)?)
        .send()
        .map_err(|e| format!("checksum download: {e}"))?
        .error_for_status()
        .map_err(|e| format!("checksum download: {e}"))?
        .text()
        .map_err(|e| format!("checksum download: {e}"))?;
    // Its line is written with the file, when the APK is added.
    let Some(sha256) = checksum_from_sums(&sums, &asset.name) else { return Ok(Found::NotYet) };
    Ok(Found::Update(UpdateRelease {
        version,
        asset: asset.name.clone(),
        url,
        size: asset.size,
        sha256,
    }))
}

/// The version of a release newer than `current` and its file for this system. None when it is not
/// newer, or has not both that and SHA256SUMS.txt yet.
fn newer_file<'a>(release: &'a ReleaseJson, current: &str) -> Result<Option<(String, &'a AssetJson)>, String> {
    if !version_newer(&release.tag_name, current) {
        return Ok(None);
    }
    let version = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let wanted = asset_name(&version);
    let find = |name: &str| release.assets.iter().find(|a| a.name == name);
    let (Some(asset), Some(_)) = (find(&wanted), find(SUMS)) else { return Ok(None) };
    if asset.size == 0 || asset.size > MAX_UPDATE_BYTES {
        return Err(tr("release asset has an invalid size").into());
    }
    Ok(Some((version, asset)))
}

fn update_dir() -> PathBuf {
    user_data::data_dir().join("updates")
}

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        ^ (std::process::id() as u128)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".rustify-write-{}", unique_suffix()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(f) => {
            drop(f);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

struct DownloadProgress {
    bytes: AtomicU64,
    paused: AtomicBool,
    cancel: AtomicBool,
}

#[allow(dead_code)]
enum StagedInstall {
    ReplaceExe {
        stage: PathBuf,
        target: PathBuf,
        spawn: PathBuf,
        user_desktop: bool,
    },
    MacApp {
        new_app: PathBuf,
        target_app: PathBuf,
        script_dir: PathBuf,
    },
    /// The APK, which the installer of Android takes from Fourify.
    #[cfg(target_os = "android")]
    Apk { path: PathBuf },
}

struct StagedUpdate {
    install: StagedInstall,
    cleanup: bool,
}

impl Drop for StagedUpdate {
    fn drop(&mut self) {
        if !self.cleanup {
            return;
        }
        match &self.install {
            StagedInstall::ReplaceExe { stage, .. } => {
                let _ = fs::remove_file(stage);
            }
            StagedInstall::MacApp {
                new_app,
                script_dir,
                ..
            } => {
                let _ = fs::remove_dir_all(new_app);
                let _ = fs::remove_dir_all(script_dir);
            }
            #[cfg(target_os = "android")]
            StagedInstall::Apk { path } => {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn download_to_part(
    release: &UpdateRelease,
    part: &Path,
    progress: &DownloadProgress,
) -> Result<(), String> {
    if let Some(parent) = part.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("updates folder: {e}"))?;
    }
    let client = http_client(1800)?;
    let mut response = client
        .get(&release.url)
        .send()
        .map_err(|e| format!("download: {e}"))?
        .error_for_status()
        .map_err(|e| format!("download: {e}"))?;
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(part)
        .map_err(|e| format!("create update file: {e}"))?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        while progress.paused.load(Ordering::Relaxed) && !progress.cancel.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if progress.cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(part);
            return Err(tr("Canceled").into());
        }
        let n = match response.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(part);
                return Err(format!("download: {e}"));
            }
        };
        total = total.saturating_add(n as u64);
        if total > release.size || total > MAX_UPDATE_BYTES {
            drop(file);
            let _ = fs::remove_file(part);
            return Err(tr("Downloaded update has an unexpected size").into());
        }
        if let Err(e) = file.write_all(&buf[..n]) {
            drop(file);
            let _ = fs::remove_file(part);
            return Err(format!("write update: {e}"));
        }
        hash.update(&buf[..n]);
        progress.bytes.store(total, Ordering::Relaxed);
    }
    if let Err(e) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(part);
        return Err(format!("write update: {e}"));
    }
    drop(file);
    if total != release.size {
        let _ = fs::remove_file(part);
        return Err(format!(
            "Update size mismatch ({} vs {} bytes)",
            total, release.size
        ));
    }
    let hex: String = hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hex != release.sha256 {
        let _ = fs::remove_file(part);
        return Err(tr("Update checksum mismatch").into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
fn finalize_update(_r: &UpdateRelease, _part: &Path) -> Result<(PathBuf, PathBuf, bool), String> {
    Err(tr("Automatic updates aren't supported on this platform").into())
}

/// Moves a finished download next to the program, also from another disk. Nothing is left there when
/// that fails, as on a full one.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn stage_file(part: &Path, stage: &Path) -> Result<(), String> {
    if fs::rename(part, stage).is_ok() {
        return Ok(());
    }
    let copied = fs::copy(part, stage).and_then(|_| fs::OpenOptions::new().write(true).open(stage)?.sync_all());
    if let Err(e) = copied {
        let _ = fs::remove_file(stage);
        return Err(format!("stage update: {e}"));
    }
    let _ = fs::remove_file(part);
    Ok(())
}

#[cfg(target_os = "windows")]
fn finalize_update(_r: &UpdateRelease, part: &Path) -> Result<(PathBuf, PathBuf, bool), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let stage = exe.with_file_name(format!(
        "{}.{}.update",
        exe.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Fourify.exe"),
        unique_suffix()
    ));
    // Checked against SHA256SUMS already: now drop the trailer that makes it Setup.
    if let Err(e) = crate::setup::strip_trailer(part) {
        let _ = fs::remove_file(part);
        return Err(format!("unpack update: {e}"));
    }
    stage_file(part, &stage)?;
    Ok((stage, exe, false))
}

#[cfg(target_os = "linux")]
fn finalize_update(_r: &UpdateRelease, part: &Path) -> Result<(PathBuf, PathBuf, bool), String> {
    use std::os::unix::fs::PermissionsExt;
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    let (target, user_desktop) = if let Some(app) = own_appimage() {
        (app, false)
    } else if exe.parent().is_some_and(dir_writable)
        && exe.parent().is_some_and(|p| p != Path::new("/usr/bin"))
        && exe.parent().is_some_and(|p| p != Path::new("/usr/sbin"))
    {
        (exe.clone(), false)
    } else {
        (update_dir().join("Fourify"), true)
    };
    let parent = target
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(update_dir);
    fs::create_dir_all(&parent).map_err(|e| format!("updates folder: {e}"))?;
    let stage = parent.join(format!(
        ".{}.{}.update",
        target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Fourify"),
        unique_suffix()
    ));
    stage_file(part, &stage)?;
    let _ = fs::set_permissions(&stage, fs::Permissions::from_mode(0o755));
    Ok((stage, target, user_desktop))
}

#[cfg(target_os = "macos")]
fn mac_app_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current exe: {e}"))?;
    for ancestor in exe.ancestors() {
        if ancestor.extension().and_then(|e| e.to_str()) == Some("app") {
            return Ok(ancestor.to_path_buf());
        }
    }
    Err("Fourify is not running from a .app bundle".into())
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn sh_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

/// Swaps the app once this process has ended. The old app is only moved aside
/// until the new one has started, and comes back if that fails.
#[cfg(any(target_os = "macos", all(test, unix)))]
fn mac_update_script(pid: u32, new_app: &Path, target: &Path, script_dir: &Path) -> String {
    let backup = target.with_extension(format!("{}.previous", unique_suffix()));
    format!(
        r#"#!/bin/sh
NEW={new}
APP={app}
OLD={old}
OPENED=
while kill -0 {pid} 2>/dev/null; do sleep 0.2; done
if [ -d "$NEW" ]; then
    mkdir -p "$(dirname "$APP")"
    if [ ! -e "$APP" ] || mv "$APP" "$OLD"; then
        if mv "$NEW" "$APP"; then
            if open "$APP"; then
                OPENED=1
                rm -rf "$OLD"
            fi
        else
            rm -rf "$APP"
        fi
        if [ -e "$OLD" ]; then
            rm -rf "$APP"
            mv "$OLD" "$APP"
        fi
    fi
fi
[ -n "$OPENED" ] || open "$APP"
rm -rf {dir}
"#,
        new = sh_quote(new_app),
        app = sh_quote(target),
        old = sh_quote(&backup),
        dir = sh_quote(script_dir),
    )
}

#[cfg(target_os = "macos")]
fn finalize_update(r: &UpdateRelease, part: &Path) -> Result<StagedInstall, String> {
    let work = update_dir();
    fs::create_dir_all(&work).map_err(|e| format!("updates folder: {e}"))?;
    let extract = work.join(format!("extract-{}", unique_suffix()));
    fs::create_dir_all(&extract).map_err(|e| format!("updates folder: {e}"))?;
    let status = std::process::Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(part)
        .arg(&extract)
        .status()
        .map_err(|e| format!("unzip update: {e}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(&extract);
        let _ = fs::remove_file(part);
        return Err(tr("Couldn't unpack the update").into());
    }
    let mut app = None;
    if let Ok(entries) = fs::read_dir(&extract) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("app") {
                app = Some(path);
                break;
            }
        }
    }
    let Some(found) = app else {
        let _ = fs::remove_dir_all(&extract);
        let _ = fs::remove_file(part);
        return Err(tr("Update archive has no Fourify.app").into());
    };
    let new_app = work.join(format!("Fourify-{}.app", r.version));
    if new_app.exists() {
        let _ = fs::remove_dir_all(&new_app);
    }
    fs::rename(&found, &new_app).map_err(|e| format!("stage app: {e}"))?;
    let _ = fs::remove_dir_all(&extract);
    let _ = fs::remove_file(part);

    let current = mac_app_bundle()?;
    let parent = current.parent().ok_or("invalid app location")?;
    let target_app = if dir_writable(parent) {
        current
    } else {
        let home = std::env::var("HOME").map_err(|_| "HOME is not set")?;
        let fallback = PathBuf::from(home).join("Applications").join("Fourify.app");
        fs::create_dir_all(fallback.parent().unwrap_or(Path::new("/Applications")))
            .map_err(|e| format!("Applications folder: {e}"))?;
        fallback
    };
    let script_dir = work.join(format!("helper-{}", unique_suffix()));
    fs::create_dir_all(&script_dir).map_err(|e| format!("updates folder: {e}"))?;
    let script = script_dir.join("update.sh");
    let content = mac_update_script(std::process::id(), &new_app, &target_app, &script_dir);
    fs::write(&script, content).map_err(|e| format!("write updater helper: {e}"))?;
    Ok(StagedInstall::MacApp {
        new_app,
        target_app,
        script_dir,
    })
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos", target_os = "android")))]
fn stage_update(
    r: &UpdateRelease,
    part: &Path,
    _progress: &DownloadProgress,
) -> Result<StagedUpdate, String> {
    let (stage, target, desktop) = finalize_update(r, part)?;
    let spawn = target.clone();
    Ok(StagedUpdate {
        install: StagedInstall::ReplaceExe {
            stage,
            target,
            spawn,
            user_desktop: desktop,
        },
        cleanup: true,
    })
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn stage_update(
    _r: &UpdateRelease,
    part: &Path,
    _progress: &DownloadProgress,
) -> Result<StagedUpdate, String> {
    let (stage, target, user_desktop) = finalize_update(_r, part)?;
    let spawn = target.clone();
    Ok(StagedUpdate {
        install: StagedInstall::ReplaceExe {
            stage,
            target,
            spawn,
            user_desktop,
        },
        cleanup: true,
    })
}

#[cfg(target_os = "macos")]
fn stage_update(
    r: &UpdateRelease,
    part: &Path,
    _progress: &DownloadProgress,
) -> Result<StagedUpdate, String> {
    Ok(StagedUpdate {
        install: finalize_update(r, part)?,
        cleanup: true,
    })
}

/// The APK stays in the folder that the installer of Android is let read (res/xml/updates.xml).
#[cfg(target_os = "android")]
fn stage_update(
    r: &UpdateRelease,
    part: &Path,
    _progress: &DownloadProgress,
) -> Result<StagedUpdate, String> {
    let apk = update_dir().join(&r.asset);
    let _ = fs::remove_file(&apk);
    stage_file(part, &apk)?;
    Ok(StagedUpdate {
        install: StagedInstall::Apk { path: apk },
        cleanup: true,
    })
}

fn download_update(r: &UpdateRelease, progress: &DownloadProgress) -> Result<StagedUpdate, String> {
    let part = update_dir().join(format!("{}.{}.part", r.asset, unique_suffix()));
    download_to_part(r, &part, progress)?;
    match stage_update(r, &part, progress) {
        Ok(staged) => Ok(staged),
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
}

/// A path for the `Exec` key of a desktop entry. A backslash is needed once for the quotes and once
/// more for the value they are in.
#[cfg(any(target_os = "linux", test))]
fn exec_quoted(path: &str) -> String {
    let mut out = String::from('"');
    for c in path.chars() {
        match c {
            '\\' => out.push_str(r"\\\\"),
            '"' | '`' | '$' => out.extend(['\\', '\\', c]),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out + "\""
}

/// The desktop entry of the packages, or the user's own copy of it, starting the program at `exec`.
#[cfg(any(target_os = "linux", test))]
fn user_desktop(own: Option<&str>, exec: &str) -> String {
    const PACKAGED: &str = include_str!("../../../packaging/linux/app.fourify.Player.desktop");
    let mut out = String::new();
    let mut main = false;
    for line in own.unwrap_or(PACKAGED).lines() {
        if line.starts_with('[') {
            main = line.trim_end() == "[Desktop Entry]"
        }
        if main && line.starts_with("Exec=") {
            out += &format!("Exec={exec}\n")
        } else if !(main && line.starts_with("TryExec=")) {
            out += &format!("{line}\n")
        }
    }
    out
}

/// What updates wrote to `rustify.desktop` when the packages already had another name for it.
#[cfg(any(target_os = "linux", test))]
fn is_old_user_desktop(text: &str) -> bool {
    let lines: Vec<_> = text.lines().collect();
    lines.len() == 8 && lines[3] == "Comment=Independent Spotify client" && lines[4].starts_with("Exec=") && lines[5] == "Icon=rustify"
}

#[cfg(target_os = "linux")]
fn write_user_desktop(exe: &Path) {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("share"))
        });
    let Some(base) = base else { return };
    let dir = base.join("applications");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    // The same name as in the packages: it stands in for that entry, also where it is pinned.
    let path = dir.join(format!("{}.desktop", crate::APP_ID));
    let own = fs::read_to_string(&path).ok();
    if own.is_none() && path.exists() {
        return;
    }
    let _ = fs::write(&path, user_desktop(own.as_deref(), &exec_quoted(&exe.to_string_lossy())));
    let old = dir.join("rustify.desktop");
    if fs::read_to_string(&old).is_ok_and(|text| is_old_user_desktop(&text)) {
        let _ = fs::remove_file(old);
    }
}

fn prune_previous() {
    // The APK that Android installed, or one that was left: a new one is downloaded again.
    #[cfg(target_os = "android")]
    if let Ok(entries) = fs::read_dir(update_dir()) {
        for entry in entries.flatten() {
            if entry.path().extension().is_some_and(|e| e == "apk") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    // Backups are next to the .AppImage, not inside the mount.
    #[cfg(target_os = "linux")]
    if let Some(app) = own_appimage() {
        return prune_backups(&app);
    }
    #[cfg(not(target_os = "android"))]
    if let Ok(exe) = std::env::current_exe() {
        prune_backups(&exe)
    }
}

#[cfg(not(target_os = "android"))]
fn prune_backups(exe: &Path) {
    let Some(dir) = exe.parent() else { return };
    let Some(name) = exe.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let prefix = format!("{name}.");
    // The names given by the updater and by Setup. Copies made by hand are called otherwise.
    let ours = |id: &str| {
        id.len() > 18 && id.bytes().all(|b| b.is_ascii_digit()) || uuid::Uuid::try_parse(id).is_ok()
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(name) = file.to_str() else { continue };
        let id = name.strip_prefix(&prefix).and_then(|n| n.strip_suffix(".previous"));
        if id.is_some_and(ours) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Puts the previous program back after a failed update. Where that fails as well, the error says
/// where it is.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn put_back(backup: &Path, target: &Path) -> Result<(), String> {
    fs::rename(backup, target)
        .or_else(|_| fs::copy(backup, target).map(drop))
        .map_err(|e| format!("The previous version is still in {}: {e}", backup.display()))
}

impl StagedUpdate {
    fn install(&mut self) -> Result<(), String> {
        match &self.install {
            StagedInstall::ReplaceExe {
                stage,
                target,
                spawn,
                user_desktop,
            } => {
                let saved = target.exists();
                let backup = target.with_file_name(format!(
                    "{}.{}.previous",
                    target
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Fourify"),
                    unique_suffix()
                ));
                let undo = |error: String| match put_back(&backup, target) {
                    Err(lost) if saved => format!("{error}. {lost}"),
                    _ => error,
                };
                if saved {
                    fs::rename(target, &backup).map_err(|e| format!("replace old version: {e}"))?;
                }
                if let Err(e) = fs::rename(stage, target) {
                    return Err(undo(format!("install update: {e}")));
                }
                if let Err(e) = std::process::Command::new(spawn)
                    .arg("--replace-instance")
                    .spawn()
                {
                    let _ = fs::remove_file(target);
                    return Err(undo(format!("launch updated version: {e}")));
                }
                #[cfg(target_os = "linux")]
                if *user_desktop {
                    write_user_desktop(target);
                }
                #[cfg(not(target_os = "linux"))]
                let _ = user_desktop;
                self.cleanup = false;
                Ok(())
            }
            StagedInstall::MacApp {
                new_app,
                target_app,
                script_dir,
            } => {
                let script = script_dir.join("update.sh");
                std::process::Command::new("/bin/sh")
                    .arg(&script)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| format!("launch updater helper: {e}"))?;
                self.cleanup = false;
                let _ = (new_app, target_app);
                Ok(())
            }
            // Android asks, then ends Fourify to install it. The APK is kept until then, for when
            // its installer is closed without that.
            #[cfg(target_os = "android")]
            StagedInstall::Apk { path } => crate::android::install_apk(path),
        }
    }
}

struct Transfer {
    progress: Arc<DownloadProgress>,
    rx: Receiver<Result<StagedUpdate, String>>,
}

pub struct Updater {
    check_rx: Option<Receiver<Result<Found, String>>>,
    manual: bool,
    /// When to ask again for the file of a release that did not have it yet, in seconds of `ctx.time`.
    again_at: Option<f64>,
    offer: Option<UpdateRelease>,
    transfer: Option<Transfer>,
    ready: Option<StagedUpdate>,
    /// The new version has started and takes over once this one is gone.
    pub installed: bool,
    failed: Option<String>,
    status: String,
    opened: f64,
    closing_at: Option<f64>,
    restarting: bool,
}

impl Default for Updater {
    fn default() -> Self {
        Self {
            check_rx: None,
            manual: false,
            again_at: None,
            offer: None,
            transfer: None,
            ready: None,
            installed: false,
            failed: None,
            status: String::new(),
            opened: 0.,
            closing_at: None,
            restarting: false,
        }
    }
}

impl Drop for Updater {
    fn drop(&mut self) {
        if let Some(t) = &self.transfer {
            t.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Updater {
    pub fn check(&mut self, manual: bool) {
        if self.check_rx.is_some() || self.transfer.is_some() {
            return;
        }
        if self.offer.is_some() && self.closing_at.is_none() && manual {
            return;
        }
        if self.closing_at.is_some() {
            self.offer = None;
            self.closing_at = None;
        }
        self.failed = None;
        self.ready = None;
        self.again_at = None;
        self.status = tr("Checking for updates…").into();
        self.manual = manual;
        let (tx, rx) = mpsc::channel();
        self.check_rx = Some(rx);
        std::thread::spawn(move || {
            if !manual {
                std::thread::sleep(Duration::from_secs(2));
            }
            prune_previous();
            let _ = tx.send(fetch_latest());
        });
    }

    /// Called from Settings. Returns true when a check was started.
    pub fn check_now(&mut self) -> bool {
        if self.check_rx.is_some() || self.transfer.is_some() {
            return false;
        }
        self.check(true);
        true
    }

    pub fn visible(&self) -> bool {
        self.offer.is_some() && self.closing_at.is_none()
    }

    pub fn checking(&self) -> bool {
        self.check_rx.is_some()
    }

    pub fn restarting(&self) -> bool {
        self.restarting
    }

    pub fn summary(&self) -> String {
        if self.checking() {
            return tr("Checking for updates…").into();
        }
        if let Some(t) = &self.transfer {
            let total = self.offer.as_ref().map_or(1, |r| r.size.max(1));
            let pct = (t.progress.bytes.load(Ordering::Relaxed) as f32 / total as f32 * 100.)
                .clamp(0., 100.);
            return tf(
                "Downloading update… {pct}%",
                &[("pct", &format!("{pct:.0}"))],
            );
        }
        if self.ready.is_some() {
            return tr("Update ready to install").into();
        }
        if self.failed.is_some() {
            return tr("Couldn’t update. Try again.").into();
        }
        if let Some(r) = &self.offer {
            if self.closing_at.is_none() {
                return tf(
                    "Update available: Fourify {version}",
                    &[("version", &r.version)],
                );
            }
        }
        // Until it has checked it has nothing to say.
        self.status.clone()
    }

    pub fn dismiss(&mut self, now: f64) {
        if self.offer.is_none() || self.closing_at.is_some() {
            return;
        }
        if let Some(t) = self.transfer.take() {
            t.progress.cancel.store(true, Ordering::Relaxed);
        }
        self.ready = None;
        self.failed = None;
        self.status.clear();
        self.closing_at = Some(now);
    }

    fn start_download(&mut self, release: UpdateRelease) {
        if self.transfer.is_some() || self.ready.is_some() {
            return;
        }
        self.failed = None;
        let progress = Arc::new(DownloadProgress {
            bytes: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
        });
        let (tx, rx) = mpsc::channel();
        let p = progress.clone();
        let r = release.clone();
        std::thread::spawn(move || {
            let _ = tx.send(download_update(&r, &p));
        });
        self.transfer = Some(Transfer { progress, rx });
    }

    pub fn show(&mut self, ctx: &mut Context, reduce: bool) -> bool {
        let now = ctx.time;
        if let Some(at) = self.again_at {
            if now >= at {
                self.check(false)
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(at - now))
            }
        }
        // Poll the background update check.
        if self.check_rx.is_some() {
            let polled = match self.check_rx.as_ref().unwrap().try_recv() {
                Ok(r) => Some(Ok(r)),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(tr("update check stopped").to_string()))
                }
            };
            match polled {
                None => ctx.request_repaint_after(Duration::from_millis(120)),
                Some(result) => {
                    self.check_rx = None;
                    match result {
                        Ok(Ok(Found::Update(release))) => {
                            self.status = tf(
                                "Update available: Fourify {version}",
                                &[("version", &release.version)],
                            );
                            self.offer = Some(release);
                            self.opened = now;
                            self.closing_at = None;
                            self.failed = None;
                            self.ready = None;
                        }
                        Ok(Ok(found @ (Found::UpToDate | Found::NotYet))) => {
                            if matches!(found, Found::NotYet) {
                                self.again_at = Some(now + NOT_YET_AGAIN);
                            }
                            self.status = tr("Fourify is up to date").into();
                            if self.manual {
                                ctx.toast(Some(Icon::Check), tr("Fourify is up to date"));
                            }
                        }
                        Ok(Err(_)) | Err(_) => {
                            self.status = tr("Couldn’t check for updates").into();
                            if self.manual {
                                ctx.toast(Some(Icon::Warning), tr("Couldn’t check for updates"));
                            }
                        }
                    }
                }
            }
        }
        // Poll the active download.
        if self.transfer.is_some() {
            let polled = match self.transfer.as_ref().unwrap().rx.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err(tr("update download stopped").to_string()))
                }
            };
            match polled {
                None => ctx.request_repaint_after(Duration::from_millis(50)),
                Some(result) => {
                    self.transfer = None;
                    match result {
                        Ok(staged) => {
                            self.ready = Some(staged);
                            self.failed = None;
                            self.status = tr("Update ready to install").into();
                        }
                        Err(e) => {
                            self.failed = Some(e);
                            self.status = tr("Couldn’t download the update").into();
                        }
                    }
                }
            }
        }
        if self.offer.is_none() {
            return false;
        }
        let open = self.closing_at.is_none();
        let t = if reduce {
            if open {
                1.
            } else {
                0.
            }
        } else if let Some(start) = self.closing_at {
            (1. - stage::phase(now, start, 0.20)).clamp(0., 1.)
        } else {
            stage::phase(now, self.opened, 0.24)
        };
        if !open && t <= 0.001 {
            self.offer = None;
            self.closing_at = None;
            self.failed = None;
            self.ready = None;
            self.status.clear();
            return false;
        }
        if t < 1. {
            ctx.request_repaint();
        }
        let release = self.offer.clone().unwrap();
        let screen = ctx.screen;
        // Narrower on a phone, inside its edges.
        let area = Rect::from_center_size(screen.center(), vec2(446f32.min(screen.width() - 24.), 274.));
        let layer = ctx.layer(Id::new("update-modal-scrim"), Order::Modal);
        ctx.interact(
            Id::new("update-modal-block"),
            screen,
            screen,
            layer,
            Sense::Click,
        );
        {
            let mut p = ctx.painter(layer, screen);
            if !reduce && t > 0.01 {
                p.blur(screen, 0., 16. * t);
            }
            p.fill(screen, 0., Color::black(0.48 * t));
        }
        let panel_rect = area.scale_from_center(1. - 0.05 * (1. - t), 1. - 0.05 * (1. - t));
        let mut clicked_primary = false;
        let mut clicked_secondary = false;
        let downloading = self.transfer.is_some();
        let ready = self.ready.is_some();
        let failed = self.failed.is_some().then(|| self.status.clone());
        let fraction = self
            .offer
            .as_ref()
            .map(|r| {
                self.transfer.as_ref().map_or(0., |t| {
                    (t.progress.bytes.load(Ordering::Relaxed) as f32 / r.size.max(1) as f32)
                        .clamp(0., 1.)
                })
            })
            .unwrap_or(0.);
        let paused = self
            .transfer
            .as_ref()
            .is_some_and(|t| t.progress.paused.load(Ordering::Relaxed));
        Panel::new(("update-modal", self.opened.to_bits()), panel_rect)
            .presence(t)
            .order(Order::Popup)
            .padding(0.)
            .corner(30.)
            .show(ctx, |ui| {
                ui.opacity = t;
                let full = ui.available();
                ui.painter().gradient(
                    full,
                    30.,
                    Color::hex(0x2a335f).fade(0.76),
                    Color::hex(0x0b0c1a).fade(0.86),
                    vec2(0.16, 1.),
                );
                ui.painter().stroke(full, 30., 1., Color::white(0.17));
                // Soft top highlight like the FearLink update glass.
                ui.painter().gradient(
                    rect(full.left() + 28., full.top() + 1., full.width() - 56., 70.),
                    0.,
                    Color::hex(0x7b9aff).fade(0.10),
                    Color::TRANSPARENT,
                    vec2(0., 1.),
                );
                center(
                    ui,
                    sub(full, 16., 24., full.width() - 32., 40.),
                    tr("Update Available"),
                    27.,
                    Weight::Bold,
                    WHITE,
                );
                let detail = if downloading {
                    format!(
                        "{}  ·  {:.0}%",
                        if paused {
                            tr("Paused")
                        } else {
                            tr("Downloading update")
                        },
                        fraction * 100.
                    )
                } else if ready {
                    tf(
                        "Fourify {version}  ·  Download complete",
                        &[("version", &release.version)],
                    )
                } else if let Some(problem) = &failed {
                    problem.clone()
                } else {
                    tf(
                        "Fourify {version}  ·  {size} MB",
                        &[
                            ("version", &release.version),
                            ("size", &format!("{:.1}", release.size as f64 / 1_000_000.)),
                        ],
                    )
                };
                center(
                    ui,
                    sub(full, 16., 66., full.width() - 32., 24.),
                    &detail,
                    14.5,
                    Weight::Medium,
                    Color::white(0.64),
                );
                let primary_label = if downloading {
                    if paused {
                        tr("Resume")
                    } else {
                        tr("Pause")
                    }
                } else if ready && cfg!(target_os = "android") {
                    // Android installs it, and opens the new version from its own screen.
                    tr("Install Update")
                } else if ready {
                    tr("Update & Restart")
                } else if failed.is_some() {
                    tr("Try Again")
                } else {
                    tr("Update Now")
                };
                clicked_primary = update_primary(
                    ui,
                    sub(full, 26., 112., full.width() - 52., 58.),
                    primary_label,
                    downloading,
                    fraction,
                    paused,
                );
                let secondary = if downloading {
                    tr("Cancel")
                } else if ready {
                    tr("Not Now")
                } else {
                    tr("Not Now")
                };
                clicked_secondary =
                    update_secondary(ui, sub(full, 26., 188., full.width() - 52., 52.), secondary);
            });
        if clicked_primary && open {
            if let Some(t) = &self.transfer {
                let now_paused = !t.progress.paused.load(Ordering::Relaxed);
                t.progress.paused.store(now_paused, Ordering::Relaxed);
            } else if self.ready.is_some() {
                let mut staged = self.ready.take().unwrap();
                match staged.install() {
                    // Its installer has it now. The sheet stays for when that is closed.
                    Ok(()) if cfg!(target_os = "android") => self.ready = Some(staged),
                    Ok(()) => {
                        self.installed = true;
                        self.restarting = true;
                        ctx.host_commands
                            .push(rust_glass::context::HostCommand::Close);
                    }
                    Err(e) => {
                        drop(staged);
                        ctx.toast(Some(Icon::Warning), e.as_str());
                        self.failed = Some(e);
                        self.status = tr("Couldn’t install the update").into();
                    }
                }
            } else if let Some(release) = self.offer.clone() {
                self.start_download(release);
            }
            ctx.request_repaint();
        }
        if clicked_secondary && open {
            self.dismiss(now);
            ctx.request_repaint();
        }
        true
    }
}

pub(super) fn update_primary(
    ui: &mut Ui,
    slot: Rect,
    label: &str,
    downloading: bool,
    progress: f32,
    paused: bool,
) -> bool {
    let id = ui.make_id("update-primary");
    let t = ui
        .ctx
        .animate_bool(id.with("collapse"), downloading, Tuning::new(0.32, 1.0))
        .clamp(0., 1.);
    let r = Rect::from_center_size(
        slot.center(),
        vec2(slot.width() + (58. - slot.width()) * t, 58. - 4. * t),
    );
    let response = ui.interact(id, r, Sense::Click);
    if ui.enabled {
        ui.focusable(id);
    }
    if let Some(n) = ui.access(id, Role::Button, r) {
        n.label(label);
    }
    if response.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    let f = ui
        .ctx
        .animate(id.with("progress"), progress, Tuning::new(0.18, 1.0))
        .clamp(0., 1.);
    let a = slot.center();
    let angle = if ui.ctx.theme.reduce_motion {
        0.
    } else {
        ui.ctx.time as f32 * 5.
    };
    if downloading && !paused && progress == 0. && !ui.ctx.theme.reduce_motion {
        ui.ctx.request_repaint();
    }
    // The surface goes while the button closes around the progress.
    let opacity = ui.opacity;
    ui.opacity = opacity * (1. - t);
    let (gel, words) = bezel(ui, &response, Tone::Main, 1.);
    ui.opacity = opacity;
    {
        let mut p = ui.painter();
        if t > 0.01 {
            let c = text_color().fade(t);
            let track = c.fade(0.24);
            p.arc(a, 18., 3.4, 0., std::f32::consts::TAU, track, track);
            if downloading && progress == 0. && !paused {
                p.arc(a, 18., 3.4, angle, 1.5, Color::TRANSPARENT, c);
            } else {
                p.arc(
                    a,
                    18.,
                    3.4,
                    -std::f32::consts::FRAC_PI_2,
                    f * std::f32::consts::TAU,
                    c,
                    c,
                );
                let icon = if paused { Icon::Play } else { Icon::Pause };
                p.icon(a, 16., icon, c);
            }
        }
    }
    if t < 0.6 {
        let alpha = ((0.6 - t) / 0.6).clamp(0., 1.);
        button_words(ui, r, &gel, label, None, 17., Weight::Semibold, words.fade(alpha));
    }
    ui.focus_ring(id, r, Corner::Capsule);
    response.clicked()
}

pub(super) fn update_secondary(ui: &mut Ui, slot: Rect, label: &str) -> bool {
    let id = ui.make_id("update-secondary");
    let response = ui.interact(id, slot, Sense::Click);
    ui.focusable(id);
    if let Some(n) = ui.access(id, Role::Button, slot) {
        n.label(label);
    }
    if response.hovered {
        ui.ctx.cursor = rust_glass::context::Cursor::Pointer;
    }
    let (gel, words) = bezel(ui, &response, Tone::Main, 0.);
    button_words(ui, slot, &gel, label, None, 17., Weight::Semibold, words);
    ui.focus_ring(id, slot, Corner::Capsule);
    response.clicked()
}

// Keep the short in-app list available offline, including for manual upgrades.
fn highlights() -> impl Iterator<Item = &'static str> {
    include_str!("../../../RELEASE_NOTES.md")
        .lines()
        .skip_while(|line| *line != "## What’s new")
        .skip(1)
        .take_while(|line| !line.starts_with('#'))
        .filter_map(|line| line.strip_prefix("- "))
        .filter(|line| cfg!(windows) || !line.starts_with("Windows:"))
        .take(3)
}

/// Splits a `**Lead:** rest` bullet into a bold lead and wrapped body.
fn highlight_parts(line: &str) -> (Option<&str>, &str) {
    let Some(rest) = line.strip_prefix("**") else {
        return (None, line);
    };
    let Some((lead, body)) = rest.split_once("**") else {
        return (None, line);
    };
    let lead = lead.trim_end_matches(':').trim();
    let body = body.trim_start_matches([':', ' ']);
    if lead.is_empty() || body.is_empty() {
        (None, line)
    } else {
        (Some(lead), body)
    }
}

/// The major and minor version. RELEASE_NOTES.md describes a series (0.2, 0.3 ...): the patch
/// releases that the Release workflow makes on its own update quietly.
fn series(version: &str) -> (u32, u32) {
    let ((major, minor, _), _, _) = parse_version(version);
    (major, minor)
}

fn pending_news(dir: &Path, current: &str) -> bool {
    let path = dir.join("last-version");
    match fs::read_to_string(&path) {
        Ok(old) => series(current) > series(&old),
        // Versions through 0.1.2 saved preferences but no version marker.
        Err(_) if dir.join("interface.json").is_file() || dir.join("prefs.json").is_file() => true,
        Err(_) => {
            remember_version(dir, current);
            false
        }
    }
}

fn remember_version(dir: &Path, current: &str) {
    let tmp = dir.join(format!("last-version.{}.tmp", unique_suffix()));
    if fs::create_dir_all(dir)
        .and_then(|_| fs::write(&tmp, current))
        .and_then(|_| fs::rename(&tmp, dir.join("last-version")))
        .is_err()
    {
        let _ = fs::remove_file(tmp);
    }
}

#[derive(Default)]
pub(super) struct News {
    opened: Option<f64>,
    closing: Option<f64>,
    pending: Option<PathBuf>,
}

impl News {
    pub fn startup() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let dir = user_data::data_dir();
        pending_news(&dir, CURRENT_VERSION).then_some(Self {
            pending: Some(dir),
            ..Self::default()
        })
    }

    pub fn visible(&self) -> bool {
        self.opened.is_some()
    }

    pub fn show(&mut self, ctx: &mut Context) -> bool {
        let now = ctx.time;
        let open = *self.opened.get_or_insert(now);
        let t = if ctx.theme.reduce_motion {
            if self.closing.is_some() {
                return true;
            }
            1.
        } else if let Some(start) = self.closing {
            1. - stage::phase(now, start, 0.18)
        } else {
            stage::phase(now, open, 0.36)
        };
        if self.closing.is_some() && t <= 0.001 {
            return true;
        }
        if t < 1. || self.closing.is_some() {
            ctx.request_repaint();
        }
        let screen = ctx.screen;
        let layer = ctx.layer(Id::new("news-scrim"), Order::Modal);
        let top = chrome::top_inset(36.);
        let body = sub(screen, 0., top, screen.width(), screen.height() - top);
        ctx.interact(Id::new("news-block"), body, screen, layer, Sense::Click);
        let blur = !ctx.theme.reduce_motion && !ctx.quality_in_effect().at_most_low();
        let mut p = ctx.painter(layer, screen);
        if blur && t > 0.01 {
            p.blur(body, 0., 6. * t);
        }
        p.fill(body, 0., Color::black(0.42 * t));
        drop(p);
        let mut done = ctx.input.take_key(Key::Escape)
            || ctx.input.take_key(Key::Enter)
            || ctx.input.take_key(Key::Space);
        let size = vec2(
            (screen.width() - 48.).clamp(380., 620.),
            (screen.height() - 48.).clamp(400., 660.),
        );
        let area = Rect::from_center_size(
            screen.center() + vec2(0., 15. * (1. - t)),
            size,
        );
        Panel::new("updated", area)
            .corner(36.)
            .padding(29.)
            .presence(t)
            .order(Order::Popup)
            .show(ctx, |ui| {
                let a = ui.available();
                welcome_header(
                    ui,
                    tr("Fourify updated"),
                    &tf("What’s new in {version}", &[("version", CURRENT_VERSION)]),
                    t,
                    false,
                );
                let list_top = 142.;
                let footer = 58.;
                let list_h = (a.height() - list_top - footer - 14.).max(60.);
                let list = sub(a, 0., list_top, a.width(), list_h);
                ui.in_rect("update-news", list, |ui| {
                    ScrollArea::new()
                        .id("update-news-scroll")
                        .height(list_h)
                        .fade(12., 20.)
                        .show(ui, |ui| {
                            ui.spacing = 0.;
                            let w = ui.available_width();
                            for (i, line) in highlights().enumerate() {
                                if i > 0 {
                                    ui.space(18.);
                                }
                                let (lead, body) = highlight_parts(line);
                                let text_x = 42.;
                                let text_w = (w - text_x - 16.).max(80.);
                                let title_style = TextStyle::new(15.5).weight(Weight::Bold);
                                let title = lead.map(|s| ui.layout_text(s, &title_style));
                                let body_style = if lead.is_some() {
                                    TextStyle::new(14.2).weight(Weight::Regular)
                                } else {
                                    TextStyle::new(14.8).weight(Weight::Medium)
                                }
                                .wrap(text_w)
                                .leading(1.14);
                                let body = ui.layout_text(body, &body_style);
                                let title_h = title
                                    .as_ref()
                                    .map_or(0., |l| l.size.y + 4.);
                                let row = ui.allocate(vec2(w, title_h + body.size.y));
                                let icon_y = row.top()
                                    + if title.is_some() { title_h * 0.5 } else { body.size.y * 0.5 };
                                ui.painter().icon(
                                    vec2(row.left() + 12., icon_y),
                                    18.,
                                    Icon::Check,
                                    accent_color(),
                                );
                                if let Some(title) = &title {
                                    ui.painter().text(
                                        vec2(row.left() + text_x, row.top()),
                                        title,
                                        text_color(),
                                    );
                                }
                                ui.painter().text(
                                    vec2(row.left() + text_x, row.top() + title_h),
                                    &body,
                                    text_color().fade(if title.is_some() { 0.80 } else { 0.92 }),
                                );
                            }
                            ui.space(6.);
                        });
                });
                done |= update_primary(
                    ui,
                    sub(a, 0., a.height() - footer, a.width(), footer),
                    tr("OK"),
                    false,
                    0.,
                    false,
                );
            });
        if t >= 0.95 || done {
            if let Some(dir) = self.pending.take() {
                remember_version(&dir, CURRENT_VERSION);
            }
        }
        if done {
            self.closing.get_or_insert(now);
            ctx.request_repaint();
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_once_after_upgrade_only() {
        let dir = std::env::temp_dir().join(format!("rustify-news-{}", unique_suffix()));
        assert!(!pending_news(&dir, "0.1.2"));
        // A patch release updates quietly; a new series shows its notes.
        assert!(!pending_news(&dir, "0.1.3"));
        assert!(pending_news(&dir, "0.2.0"));
        assert!(pending_news(&dir, "0.2.4"));
        assert_eq!(
            fs::read_to_string(dir.join("last-version")).unwrap(),
            "0.1.2"
        );
        remember_version(&dir, "0.2.4");
        assert!(!pending_news(&dir, "0.2.4"));
        assert!(!pending_news(&dir, "0.2.9"));
        assert!(!pending_news(&dir, "0.1.2"));
        assert!(pending_news(&dir, "1.0.0"));
        fs::remove_file(dir.join("last-version")).unwrap();
        fs::write(dir.join("interface.json"), "{}").unwrap();
        assert!(pending_news(&dir, CURRENT_VERSION));
        remember_version(&dir, CURRENT_VERSION);
        assert!(!pending_news(&dir, CURRENT_VERSION));
        fs::remove_dir_all(dir).unwrap();
        assert!(include_str!("../../../RELEASE_NOTES.md")
            .starts_with(&format!("# Fourify {CURRENT_VERSION}")));
        assert!((1..=3).contains(&highlights().count()));
    }

    #[test]
    fn compares_versions() {
        assert!(version_newer("v0.2.0", "0.1.0"));
        assert!(version_newer("0.2.10", "0.2.9"));
        assert!(!version_newer("v0.2.0", "0.2.0"));
        assert!(!version_newer("0.1.9", "0.2.0"));
        assert_eq!(parse_version("v1.2.3-beta").0, (1, 2, 3));
        // Every one is newer than those before it.
        let order = [
            "0.1.9", "0.2.0-1", "0.2.0-alpha", "v0.2.0-alpha.1", "0.2.0-alpha.2", "0.2.0-alpha.10", "0.2.0-beta.1",
            "0.2.0-rc.1", "v0.2.0", "0.2.1-alpha.1",
        ];
        for (i, a) in order.iter().enumerate() {
            for (j, b) in order.iter().enumerate() {
                assert_eq!(version_newer(a, b), i > j, "{a} and {b}");
            }
        }
        assert!(!version_newer("0.2.0+build.2", "0.2.0"));
    }

    #[test]
    fn parses_sha256sums() {
        let h = "a".repeat(64);
        let text = format!(
            "{h}  Fourify-0.2.0-windows-x86_64.exe\n{}  *other.zip\n",
            "b".repeat(64)
        );
        assert_eq!(
            checksum_from_sums(&text, "Fourify-0.2.0-windows-x86_64.exe").as_deref(),
            Some(h.as_str())
        );
        assert_eq!(checksum_from_sums(&text, "other.zip"), Some("b".repeat(64)));
        assert_eq!(checksum_from_sums(&text, "missing"), None);
        assert_eq!(checksum_from_sums("nothex  x", "x"), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_the_appimage_we_run_from_is_ours() {
        let dir = std::env::temp_dir().join(format!("rustify-appimage-{}", unique_suffix()));
        let (mount, other) = (dir.join("mount"), dir.join("other"));
        fs::create_dir_all(&mount).unwrap();
        fs::create_dir_all(&other).unwrap();
        let exe = mount.canonicalize().unwrap().join("usr/bin/Fourify");
        let app = dir.join("Fourify.AppImage");
        assert_eq!(appimage_of(&exe, app.clone(), &mount), Some(app.clone()));
        assert_eq!(appimage_of(&exe, app.clone(), &other), None);
        assert_eq!(appimage_of(&exe, app.clone(), Path::new("/")), None);
        assert_eq!(appimage_of(&exe, app, &dir.join("gone")), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn backups_of_other_programs_stay() {
        let dir = std::env::temp_dir().join(format!("rustify-backups-{}", unique_suffix()));
        fs::create_dir_all(&dir).unwrap();
        let app = dir.join("Fourify.AppImage");
        let id = unique_suffix();
        let ours = [id.to_string(), uuid::Uuid::new_v4().to_string()].map(|id| dir.join(format!("Fourify.AppImage.{id}.previous")));
        let foreign = [
            format!("Editor.AppImage.{id}.previous"),
            "Fourify.AppImage.before-upgrade.previous".into(),
            "Fourify.AppImage.20261224.previous".into(),
            "Fourify.AppImage.previous".into(),
        ]
        .map(|name| dir.join(name));
        for path in ours.iter().chain(&foreign).chain([&app]) {
            fs::write(path, "x").unwrap();
        }
        prune_backups(&app);
        assert!(app.exists() && !ours.iter().any(|p| p.exists()));
        assert!(foreign.iter().all(|p| p.exists()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_failed_update_leaves_the_program_or_says_where_it_is() {
        let dir = std::env::temp_dir().join(format!("rustify-undo-{}", unique_suffix()));
        fs::create_dir_all(&dir).unwrap();
        let (target, stage) = (dir.join("Fourify.exe"), dir.join("new.update"));
        let update = || StagedUpdate {
            install: StagedInstall::ReplaceExe {
                stage: stage.clone(),
                target: target.clone(),
                spawn: dir.join("missing"),
                user_desktop: false,
            },
            cleanup: false,
        };
        fs::write(&target, "old").unwrap();
        // Nothing to install, and then a new version that does not start.
        for start in [false, true] {
            if start {
                fs::write(&stage, "new").unwrap();
            }
            let error = update().install().unwrap_err();
            assert!(error.starts_with(if start { "launch" } else { "install" }), "{error}");
            assert_eq!(fs::read(&target).unwrap(), b"old");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "nothing else is left");
        }
        // A folder in the way: the old version stays where it is, and the error names it.
        let backup = dir.join("backup");
        fs::rename(&target, &backup).unwrap();
        fs::create_dir_all(target.join("full")).unwrap();
        assert!(put_back(&backup, &target).unwrap_err().contains(&backup.display().to_string()));
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn special_characters_in_a_desktop_entry() {
        assert_eq!(exec_quoted("/home/me/100% new/Fourify"), r#""/home/me/100%% new/Fourify""#);
        assert_eq!(exec_quoted(r#"/a"b$c`d\e"#), r#""/a\\"b\\$c\\`d\\\\e""#);
    }

    #[test]
    fn the_desktop_entry_of_an_update_replaces_the_packaged_one() {
        let entry = user_desktop(None, "\"/home/me/Fourify\"");
        assert!(entry.starts_with("[Desktop Entry]\n") && entry.contains("\nExec=\"/home/me/Fourify\"\n"), "{entry}");
        assert!(entry.contains("\nIcon=app.fourify.Player\n") && !entry.contains("Exec=Rustify"));
        let own = "[Desktop Entry]\nName=My music\nTryExec=Fourify\nExec=Fourify\nIcon=mine\n\n[Desktop Action Quit]\nExec=pkill Fourify\n";
        assert_eq!(user_desktop(Some(own), "new"), "[Desktop Entry]\nName=My music\nExec=new\nIcon=mine\n\n[Desktop Action Quit]\nExec=pkill Fourify\n");

        let old = "[Desktop Entry]\nType=Application\nName=Fourify\nComment=Independent Spotify client\nExec=\"/x\"\nIcon=rustify\nTerminal=false\nCategories=AudioVideo;Audio;Player;\n";
        assert!(is_old_user_desktop(old));
        assert!(!is_old_user_desktop(own) && !is_old_user_desktop(&entry) && !is_old_user_desktop(&old.replace("Icon=rustify", "Icon=mine")));
    }

    #[test]
    fn an_update_that_cannot_be_copied_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("rustify-stage-{}", unique_suffix()));
        fs::create_dir_all(&dir).unwrap();
        let [part, stage] = ["new.part", "Fourify.update"].map(|name| dir.join(name));
        assert!(stage_file(&part, &stage).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::write(&part, "new").unwrap();
        stage_file(&part, &stage).unwrap();
        assert!(!part.exists() && fs::read(&stage).unwrap() == b"new");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn asset_name_has_release_version() {
        let n = asset_name("0.2.0");
        assert!(n.contains("0.2.0"));
    }

    #[test]
    fn a_newer_release_without_the_file_of_this_system_yet_is_no_update_yet() {
        let asset = |name: &str, size| AssetJson { name: name.into(), size };
        let mine = asset_name("9.0.0");
        let mut r = ReleaseJson { tag_name: "v9.0.0".into(), assets: vec![asset(SUMS, 100)] };
        assert!(newer_file(&r, "0.2.19").unwrap().is_none(), "the APK comes some minutes later");
        r.assets.push(asset(&mine, 1000));
        let (version, file) = newer_file(&r, "0.2.19").unwrap().unwrap();
        assert_eq!((version.as_str(), file.name.as_str()), ("9.0.0", mine.as_str()));
        assert!(newer_file(&r, "9.0.0").unwrap().is_none(), "not newer");
        r.assets[1].size = 0;
        assert!(newer_file(&r, "0.2.19").is_err());
    }

    #[test]
    fn files_come_only_from_the_releases_on_github() {
        let url = |tag| file_url(tag, SUMS).ok();
        assert_eq!(url("v0.2.24").as_deref(), Some("https://github.com/onlyfourhundredthree/4.fy/releases/download/v0.2.24/SHA256SUMS.txt"));
        assert!(url("v1.0.0-beta.2").is_some());
        for tag in ["", "v", "..", "v../../../../other/app/releases/download/v9.0.0", "9/../..", "9?x", "9#x", "9%2e%2e"] {
            assert_eq!(url(tag), None, "{tag:?}");
        }
    }

    /// The site as it runs on this computer, with the real releases behind it:
    /// `node scripts/release-server.test.js --serve 8788`
    #[test]
    #[ignore = "needs FOURIFY_RELEASE_TEST_URL and the network"]
    fn the_site_tells_of_a_release_that_is_there() {
        let site = std::env::var("FOURIFY_RELEASE_TEST_URL").expect("the address of the site");
        let client = http_client(18).unwrap();
        let release = ask_latest(&client, &site).unwrap().expect("a release");
        let (version, file) = newer_file(&release, "0.0.1").unwrap().expect("a file for this system");
        assert_eq!(file.name, asset_name(&version));
        let sums = client.get(file_url(&release.tag_name, SUMS).unwrap()).send().unwrap().error_for_status().unwrap().text().unwrap();
        assert!(checksum_from_sums(&sums, &file.name).is_some(), "{sums}");
        let there = client.head(file_url(&release.tag_name, &file.name).unwrap()).send().unwrap().error_for_status().unwrap();
        assert_eq!(there.headers()["content-length"].to_str().unwrap(), file.size.to_string());
    }

    /// Runs the macOS helper with a stand-in for `open` and returns what is
    /// installed afterwards and how often it was opened.
    #[cfg(unix)]
    fn run_mac_helper(new: bool, old: bool, block_move: bool, block_open: bool) -> (Option<String>, bool, usize) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rustify it's-{}", unique_suffix()));
        let app = dir.join("Applications").join("Fourify.app");
        let staged = dir.join("Fourify-9.app");
        let helper = dir.join("helper");
        let bin = dir.join("bin");
        for d in [&helper, &bin] {
            fs::create_dir_all(d).unwrap();
        }
        for (path, on) in [(&staged, new), (&app, old)] {
            if on {
                fs::create_dir_all(path).unwrap();
                let version = if path == &app { "old" } else { "new" };
                fs::write(path.join("version"), version).unwrap();
            }
        }
        let tool = |name: &str, text: String| {
            let path = bin.join(name);
            fs::write(&path, text).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let log = dir.join("opened");
        let refuse = if block_open { "[ \"$(cat \"$1/version\")\" != new ]\n" } else { "" };
        tool("open", format!("#!/bin/sh\necho x >> {}\n{refuse}", sh_quote(&log)));
        if block_move {
            // Moving the new app into place fails, everything else works.
            tool(
                "mv",
                "#!/bin/sh\ncase \"$1\" in *Fourify-9.app) exit 1;; esac\nexec /bin/mv \"$@\"\n"
                    .into(),
            );
        }
        let script = helper.join("update.sh");
        // No process has this number.
        fs::write(&script, mac_update_script(u32::MAX >> 1, &staged, &app, &helper)).unwrap();
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let run = std::process::Command::new("/bin/sh")
            .arg(&script)
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(run.stderr.is_empty(), "{}", String::from_utf8_lossy(&run.stderr));
        let installed = fs::read_to_string(app.join("version")).ok();
        let left = fs::read_dir(dir.join("Applications")).map_or(0, |d| d.count());
        let opened = fs::read_to_string(&log).unwrap_or_default().lines().count();
        assert!(!helper.exists());
        let _ = fs::remove_dir_all(&dir);
        (installed, left == 1, opened)
    }

    #[cfg(unix)]
    #[test]
    fn mac_update_never_loses_the_installed_app() {
        let done = |v: &str| (Some(v.to_string()), true, 1);
        assert_eq!(run_mac_helper(true, true, false, false), done("new"));
        assert_eq!(run_mac_helper(true, false, false, false), done("new"));
        // The staged app is gone, or cannot be moved: the old one stays.
        assert_eq!(run_mac_helper(false, true, false, false), done("old"));
        assert_eq!(run_mac_helper(true, true, true, false), done("old"));
        // The new one does not start: the old one is opened after it.
        assert_eq!(run_mac_helper(true, true, false, true), (Some("old".into()), true, 2));
    }
}
