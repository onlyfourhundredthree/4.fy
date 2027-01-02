//! yt-dlp finds the audio address of a YouTube track.
//!
//! Fourify does not ship it. The first time it is needed it is downloaded from the latest release
//! of github.com/yt-dlp/yt-dlp and checked against the `SHA2-256SUMS` of that release. Each
//! version has a folder of its own, so a new one never replaces a file that is running. Fourify
//! looks for a new version at most once a day, while the one it has keeps working.
//!
//! The `visionos` client of YouTube gives HLS audio without a JavaScript runtime and without the
//! wait of an ad, see `RESULTS.md` of the spike.
//!
//! Android has no Python, so yt-dlp cannot run there: [`resolve`] asks YouTube directly instead
//! (see [`super::native`]), and the addresses it finds share the cache here.

use crate::error::SpotifyError;
use serde::Deserialize;
#[cfg(any(not(target_os = "android"), test))]
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

const RELEASES_API: &str = "https://api.github.com/repos/yt-dlp/yt-dlp/releases/latest";
const SUMS: &str = "SHA2-256SUMS";
const MAX_BYTES: u64 = 96 * 1024 * 1024;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
#[cfg(any(not(target_os = "android"), test))]
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(45);
/// YouTube's addresses are valid for about six hours.
const KEEP_RESOLVED: Duration = Duration::from_secs(4 * 60 * 60);
/// HLS audio in AAC, which the player decodes.
#[cfg(any(not(target_os = "android"), test))]
const FORMAT: &str = "bestaudio[protocol^=m3u8][acodec^=mp4a]/bestaudio[protocol^=m3u8]";

/// The name of the program in a release.
#[cfg(windows)]
const ASSET: &str = "yt-dlp.exe";
#[cfg(target_os = "macos")]
const ASSET: &str = "yt-dlp_macos";
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const ASSET: &str = "yt-dlp_linux_aarch64";
#[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
const ASSET: &str = "yt-dlp_linux";
#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
const ASSET: &str = "yt-dlp";

/// Its name on this disk.
#[cfg(windows)]
const PROGRAM: &str = "yt-dlp.exe";
#[cfg(not(windows))]
const PROGRAM: &str = "yt-dlp";

/// How far yt-dlp is, for Settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Not downloaded yet.
    #[default]
    Missing,
    Installing,
    Ready(String),
    Failed(String),
}

static STATUS: Mutex<Status> = Mutex::new(Status::Missing);
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static CHECKING: AtomicBool = AtomicBool::new(false);

fn set_status(status: Status) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = status;
}

/// What Settings shows about yt-dlp.
pub fn status() -> Status {
    let status = STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if status == Status::Missing {
        if let Some(version) = installed(&dir()) {
            return Status::Ready(version);
        }
    }
    status
}

pub fn dir() -> PathBuf {
    crate::user_data::data_dir().join("yt-dlp")
}

/// The version that is installed, if its program is there.
fn installed(dir: &Path) -> Option<String> {
    let version = std::fs::read_to_string(dir.join("version")).ok()?;
    let version = version.trim();
    (valid_version(version) && program(dir, version).is_file()).then(|| version.to_string())
}

fn program(dir: &Path, version: &str) -> PathBuf {
    dir.join(version).join(PROGRAM)
}

/// Release tags are dates such as `2026.12.12`, and become the name of a folder.
fn valid_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 32 && version.bytes().all(|b| b.is_ascii_digit() || b == b'.') && !version.starts_with('.')
}

fn other(message: impl Into<String>) -> SpotifyError {
    SpotifyError::Io(std::io::Error::other(message.into()))
}

/// Whether the last look for a new version is a day ago.
fn check_due(dir: &Path) -> bool {
    let checked = std::fs::metadata(dir.join("checked")).and_then(|m| m.modified());
    checked.map_or(true, |at| SystemTime::now().duration_since(at).map_or(true, |age| age > CHECK_EVERY))
}

fn mark_checked(dir: &Path) {
    let _ = std::fs::write(dir.join("checked"), b"");
}

/// The program, downloaded first when there is none. A version that is a day old is kept while
/// a newer one is looked for in the background.
pub async fn ensure() -> Result<PathBuf, SpotifyError> {
    let dir = dir();
    if let Some(version) = installed(&dir) {
        if check_due(&dir) && !CHECKING.swap(true, Ordering::SeqCst) {
            tokio::spawn(async {
                let dir = self::dir();
                let _turn = INSTALL.lock().await;
                if let Err(e) = update(&dir).await {
                    eprintln!("yt-dlp update: {e}");
                }
                mark_checked(&dir);
                CHECKING.store(false, Ordering::SeqCst);
            });
        }
        set_status(Status::Ready(version.clone()));
        return Ok(program(&dir, &version));
    }
    let _turn = INSTALL.lock().await;
    // Installed while this one waited.
    if let Some(version) = installed(&dir) {
        return Ok(program(&dir, &version));
    }
    set_status(Status::Installing);
    match update(&dir).await {
        Ok(version) => {
            mark_checked(&dir);
            set_status(Status::Ready(version.clone()));
            Ok(program(&dir, &version))
        }
        Err(e) => {
            set_status(Status::Failed(e.to_string()));
            Err(e)
        }
    }
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

fn http() -> Result<reqwest::Client, SpotifyError> {
    Ok(crate::proxy::client_builder()
        .user_agent(concat!("Fourify/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()?)
}

async fn get(http: &reqwest::Client, url: &str) -> Result<reqwest::Response, SpotifyError> {
    let response = http.get(url).header("Accept", "application/vnd.github+json").send().await?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        return Err(SpotifyError::Status { status, body: format!("{url} answered {status}") });
    }
    Ok(response)
}

/// Installs the latest release unless it is the one installed. Returns the version in use.
async fn update(dir: &Path) -> Result<String, SpotifyError> {
    let http = http()?;
    let release: Release = get(&http, RELEASES_API).await?.json().await?;
    let version = release.tag_name.trim().to_string();
    if !valid_version(&version) {
        return Err(other(format!("unexpected yt-dlp version {version:?}")));
    }
    if installed(dir).as_deref() == Some(version.as_str()) {
        return Ok(version);
    }
    let find = |name: &str| release.assets.iter().find(|a| a.name == name);
    let asset = find(ASSET).ok_or_else(|| other(format!("yt-dlp {version} has no {ASSET}")))?;
    let sums = find(SUMS).ok_or_else(|| other(format!("yt-dlp {version} has no {SUMS}")))?;
    if asset.size == 0 || asset.size > MAX_BYTES {
        return Err(other("yt-dlp download has an unexpected size"));
    }
    let sums = get(&http, &sums.browser_download_url).await?.text().await?;
    let sha256 = checksum(&sums, ASSET).ok_or_else(|| other(format!("{SUMS} has no checksum for {ASSET}")))?;

    std::fs::create_dir_all(dir)?;
    let stage = dir.join(format!("{version}.{}.part", std::process::id()));
    let _ = std::fs::remove_dir_all(&stage);
    std::fs::create_dir_all(&stage)?;
    let written = download(&http, &asset.browser_download_url, asset.size, &sha256, &stage.join(PROGRAM)).await;
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e);
    }
    let target = dir.join(&version);
    let _ = std::fs::remove_dir_all(&target);
    if let Err(e) = std::fs::rename(&stage, &target) {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e.into());
    }
    let note = dir.join("version.tmp");
    std::fs::write(&note, &version)?;
    std::fs::rename(&note, dir.join("version"))?;
    remove_old(dir, &version);
    Ok(version)
}

/// Older versions go once nothing runs them any more.
fn remove_old(dir: &Path, keep: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let old = valid_version(name) && name != keep;
        let stale = name.ends_with(".part") && entry.metadata().and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > CHECK_EVERY));
        if (old || stale) && entry.path().is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The hash in a `sha256sum` list for `name`.
fn checksum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let hash = fields.next()?;
        let file = fields.next()?.trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

async fn download(http: &reqwest::Client, url: &str, size: u64, sha256: &str, path: &Path) -> Result<(), SpotifyError> {
    use std::io::Write;
    let mut response = get(http, url).await?;
    let mut file = std::fs::File::create(path)?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut total = 0u64;
    while let Some(chunk) = response.chunk().await? {
        total += chunk.len() as u64;
        if total > size {
            return Err(other("yt-dlp download is larger than its release says"));
        }
        hash.update(&chunk);
        file.write_all(&chunk)?;
    }
    if total != size {
        return Err(other("yt-dlp download is incomplete"));
    }
    let hex: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if hex != sha256 {
        return Err(other("yt-dlp download does not match its checksum"));
    }
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Where the audio of a track is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The HLS playlist.
    pub url: String,
    /// What the requests for it have to send.
    pub headers: Vec<(String, String)>,
    /// 0 when YouTube does not say.
    pub duration_ms: u64,
}

static RESOLVED: Mutex<Vec<(String, Instant, Source)>> = Mutex::new(Vec::new());

fn remembered(id: &str) -> Option<Source> {
    let mut known = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|(_, at, _)| at.elapsed() < KEEP_RESOLVED);
    known.iter().find(|(known, _, _)| known == id).map(|(_, _, s)| s.clone())
}

fn remember(id: &str, source: &Source) {
    let mut known = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    known.retain(|(known, _, _)| known != id);
    known.push((id.to_string(), Instant::now(), source.clone()));
    if known.len() > 64 {
        known.remove(0);
    }
}

/// The length of a track whose audio was looked up. Shelves of the home page do not say it.
pub fn duration_ms(id: &str) -> Option<u64> {
    let known = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    known.iter().find(|(known, _, _)| known == id).map(|(_, _, s)| s.duration_ms).filter(|ms| *ms > 0)
}

/// Drops the address of a track that YouTube no longer takes.
pub fn forget(id: &str) {
    RESOLVED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(known, _, _)| known != id);
}

/// The audio of the track with this video id.
pub async fn resolve(id: &str) -> Result<Source, SpotifyError> {
    if !super::valid_video_id(id) {
        return Err(other("not a YouTube video id"));
    }
    if let Some(source) = remembered(id) {
        return Ok(source);
    }
    #[cfg(target_os = "android")]
    let source = super::native::resolve(id).await?;
    #[cfg(not(target_os = "android"))]
    let source = {
        let program = ensure().await?;
        run(&program, id).await?
    };
    remember(id, &source);
    Ok(source)
}

#[cfg(any(not(target_os = "android"), test))]
fn arguments(id: &str, cache: &Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = [
        "-j",
        "--no-warnings",
        "--no-playlist",
        "--ignore-config",
        "--no-js-runtimes",
        "--socket-timeout",
        "15",
        "-f",
        FORMAT,
        "--extractor-args",
        "youtube:player_client=visionos",
        "--cache-dir",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    args.push(cache.into());
    // The proxy of the app. "Auto" is the one of the system, which yt-dlp finds itself.
    let proxy = crate::proxy::current();
    match proxy.mode {
        crate::proxy::ProxyMode::Auto => {}
        crate::proxy::ProxyMode::Off => args.extend(["--proxy".into(), "".into()]),
        // Unusable settings lead nowhere, as for the other connections.
        _ => args.extend(["--proxy".into(), proxy.url().unwrap_or_else(|| "http://127.0.0.1:0".into()).into()]),
    }
    args.push(format!("https://music.youtube.com/watch?v={id}").into());
    args
}

#[cfg(any(not(target_os = "android"), test))]
async fn run(program: &Path, id: &str) -> Result<Source, SpotifyError> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(arguments(id, &dir().join("cache")))
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    // No console window flashes up.
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let output = tokio::time::timeout(RESOLVE_TIMEOUT, command.output())
        .await
        .map_err(|_| other("yt-dlp did not answer in time"))??;
    if !output.status.success() {
        return Err(failure(&String::from_utf8_lossy(&output.stderr)));
    }
    parse(&String::from_utf8_lossy(&output.stdout))
}

/// Why yt-dlp gave up. A track that YouTube does not play is refused like a track that Spotify
/// does not play, so the queue goes on.
#[cfg(any(not(target_os = "android"), test))]
fn failure(stderr: &str) -> SpotifyError {
    let line = stderr.lines().rev().find_map(|l| l.trim().strip_prefix("ERROR:")).map(str::trim);
    let Some(line) = line else {
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output");
        return other(format!("yt-dlp: {}", last.trim()));
    };
    // "[youtube] <id>: Video unavailable" without the part for yt-dlp.
    let message = line.strip_prefix('[').and_then(|l| l.split_once(']')).map_or(line, |(_, rest)| rest.trim());
    let message = message.split_once(": ").filter(|(id, _)| super::valid_video_id(id)).map_or(message, |(_, m)| m);
    let gone = ["unavailable", "private", "removed", "not available", "terminated", "blocked", "Sign in to confirm your age"];
    if gone.iter().any(|g| message.contains(g)) {
        SpotifyError::Status { status: 403, body: format!("YouTube: {message}") }
    } else {
        other(format!("yt-dlp: {message}"))
    }
}

#[cfg(any(not(target_os = "android"), test))]
#[derive(Deserialize)]
struct Info {
    url: String,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    http_headers: HashMap<String, String>,
    #[serde(default)]
    duration: Option<f64>,
}

#[cfg(any(not(target_os = "android"), test))]
fn parse(stdout: &str) -> Result<Source, SpotifyError> {
    let line = stdout.lines().rev().find(|l| l.trim_start().starts_with('{')).ok_or_else(|| other("yt-dlp gave no answer"))?;
    let info: Info = serde_json::from_str(line)?;
    if !info.protocol.starts_with("m3u8") || !info.url.starts_with("https://") {
        return Err(other("YouTube offered no audio stream that Fourify can play"));
    }
    let mut headers: Vec<(String, String)> = info.http_headers.into_iter().filter(|(k, v)| !k.is_empty() && !v.contains(['\r', '\n'])).collect();
    headers.sort();
    let duration_ms = info.duration.filter(|s| s.is_finite() && *s > 0. && *s < 86_400.).map_or(0, |s| (s * 1000.).round() as u64);
    Ok(Source { url: info.url, headers, duration_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_folder_names() {
        assert!(valid_version("2026.12.12") && valid_version("2026.12.12.1"));
        for bad in ["", "..", ".1", "2026/12", "v2026.12.12", "2026.12.12 ", "../x"] {
            assert!(!valid_version(bad), "{bad:?}");
        }
    }

    #[test]
    fn checksums_of_the_release() {
        let a = "4ecf269c".repeat(8);
        let sums = format!("{a}  yt-dlp.exe\n{}  yt-dlp_linux\n{}  *yt-dlp_macos\n", "b".repeat(64), "C".repeat(64));
        assert_eq!(checksum(&sums, "yt-dlp.exe"), Some(a));
        assert_eq!(checksum(&sums, "yt-dlp_macos"), Some("c".repeat(64)));
        assert_eq!(checksum(&sums, "yt-dlp"), None);
        assert_eq!(checksum("abc  yt-dlp.exe", "yt-dlp.exe"), None);
    }

    #[test]
    fn the_answer_of_yt_dlp() {
        let json = r#"{"id":"5cLimFRY88U","title":"Gidiyorum","format_id":"234","url":"https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/1/id/x/file/index.m3u8","protocol":"m3u8_native","duration":290.0,"http_headers":{"User-Agent":"Mozilla/5.0","Accept":"*/*","Bad":"a\r\nb"}}"#;
        let source = parse(&format!("[debug] noise\n{json}\n")).unwrap();
        assert!(source.url.ends_with("index.m3u8"));
        assert_eq!(source.duration_ms, 290_000);
        assert_eq!(source.headers, [("Accept".to_string(), "*/*".to_string()), ("User-Agent".into(), "Mozilla/5.0".into())]);
        let https = json.replace("m3u8_native", "https");
        assert!(parse(&https).is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn errors_of_yt_dlp() {
        let gone = failure("WARNING: x\nERROR: [youtube] 5cLimFRY88U: Video unavailable. This video is not available\n");
        assert!(matches!(&gone, SpotifyError::Status { status: 403, body } if body == "YouTube: Video unavailable. This video is not available"), "{gone}");
        let offline = failure("ERROR: Unable to download webpage: [Errno 11001] getaddrinfo failed\n");
        assert_eq!(offline.to_string(), "io error: yt-dlp: Unable to download webpage: [Errno 11001] getaddrinfo failed");
        let other = failure("Traceback\nKeyError: 'x'\n");
        assert_eq!(other.to_string(), "io error: yt-dlp: KeyError: 'x'");
    }

    #[test]
    fn arguments_ask_for_hls_audio_of_the_track() {
        let args: Vec<String> = arguments("5cLimFRY88U", Path::new("cache")).into_iter().map(|a| a.into_string().unwrap()).collect();
        assert!(args.windows(2).any(|w| w == ["--extractor-args", "youtube:player_client=visionos"]));
        assert!(args.windows(2).any(|w| w == ["--cache-dir", "cache"]));
        assert_eq!(args.last().unwrap(), "https://music.youtube.com/watch?v=5cLimFRY88U");
    }
}
