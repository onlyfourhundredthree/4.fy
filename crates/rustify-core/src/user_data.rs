//! Local user data that lives outside Spotify's own directories:
//! an offline/UI cache of Liked Songs and UI/player preferences under
//! `%LOCALAPPDATA%\rustify` on Windows, `~/Library/Application Support/rustify`
//! on macOS and `~/.local/share/rustify` on Linux.
//! The authoritative server-side Liked Songs
//! collection is fetched through `catalog::load_liked_songs_for` and
//! modified through `actions`.

use crate::catalog::Track;
use crate::error::SpotifyError;
use crate::local_files::{same_path, within};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
        PathBuf::from(local).join("fourify")
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("fourify");
            }
        }
        PathBuf::from(".fourify")
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            // The specification has a relative path ignored.
            if Path::new(&xdg).is_absolute() {
                return PathBuf::from(xdg).join("fourify");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join(".local").join("share").join("fourify");
            }
        }
        PathBuf::from(".fourify")
    }
}

/// Persistent 40-char hex device id shared by client-token and Connect.
pub fn stable_device_id() -> String {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let path = data_dir().join("device_id");
        if let Ok(raw) = fs::read_to_string(&path) {
            let id = raw.trim().to_ascii_lowercase();
            if id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return id;
            }
        }
        use ring::rand::{SecureRandom, SystemRandom};
        let mut bytes = [0u8; 20];
        let _ = SystemRandom::new().fill(&mut bytes);
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let _ = fs::create_dir_all(data_dir());
        let _ = fs::write(&path, &id);
        id
    })
    .clone()
}

pub fn liked_path() -> PathBuf {
    data_dir().join("liked.json")
}

pub fn load_liked_from(path: &Path) -> Vec<Track> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

/// Loads the locally persisted Liked Songs collection (newest first).
pub fn load_liked() -> Vec<Track> {
    load_liked_from(&liked_path())
}

pub fn save_liked_to(path: &Path, tracks: &[Track]) -> Result<(), SpotifyError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(tracks)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn save_liked(tracks: &[Track]) {
    let _ = save_liked_to(&liked_path(), tracks);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// 0.0..=1.0 output volume.
    pub volume: f32,
    pub shuffle: bool,
    /// "off" | "context" | "track"
    pub repeat: String,
    pub auto_advance: bool,
    /// Maximum size of the decrypted audio cache in MiB.
    pub audio_cache_limit_mb: u64,
    pub last_context_uri: String,
    pub last_context_label: String,
    pub last_track_uri: String,
    pub last_position_ms: u64,
    /// Account that owns the saved playback snapshot; empty for older prefs.
    pub last_account: String,
    /// Folders scanned for local audio files.
    #[serde(default)]
    pub local_folders: Vec<String>,
    /// Single audio files outside of these folders.
    #[serde(default)]
    pub local_files: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            volume: 0.8,
            shuffle: false,
            repeat: "off".into(),
            auto_advance: true,
            audio_cache_limit_mb: 512,
            last_context_uri: String::new(),
            last_context_label: String::new(),
            last_track_uri: String::new(),
            last_position_ms: 0,
            last_account: String::new(),
            local_folders: Vec::new(),
            local_files: Vec::new(),
        }
    }
}

impl Preferences {
    /// Notes one audio file. `false` when it is known, or a folder has it anyway. The scan of a
    /// folder passes over links.
    pub fn add_local_file(&mut self, path: &Path) -> bool {
        let known = !path.is_symlink() && self.local_folders.iter().any(|f| within(path, Path::new(f)))
            || self.local_files.iter().any(|f| same_path(Path::new(f), path));
        if !known {
            self.local_files.push(path.to_string_lossy().into_owned())
        }
        !known
    }

    /// Notes a folder, which takes over the single files in it.
    pub fn add_local_folder(&mut self, path: String) -> bool {
        self.local_files.retain(|f| !within(Path::new(f), Path::new(&path)) || Path::new(f).is_symlink());
        let known = self.local_folders.iter().any(|x| same_path(Path::new(x), Path::new(&path)));
        if !known {
            self.local_folders.push(path)
        }
        !known
    }
}

pub fn preferences_path() -> PathBuf {
    data_dir().join("prefs.json")
}

/// Settings files that are there but could not be read.
static UNREAD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Reads a settings file, `None` when there is none. A virus scanner or a backup may hold it for a
/// moment, so a failed read is repeated. While it keeps failing, [`write_settings`] refuses to put
/// defaults in its place.
pub fn read_settings(path: &Path) -> Option<Vec<u8>> {
    let mut tries = 0;
    let read = loop {
        match fs::read(path) {
            Err(e) if e.kind() != ErrorKind::NotFound && tries < 4 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(50))
            }
            read => break read,
        }
    };
    let mut unread = UNREAD.lock().unwrap_or_else(|e| e.into_inner());
    unread.retain(|p| p != path);
    if let Err(e) = &read {
        if e.kind() != ErrorKind::NotFound {
            eprintln!("{} is left alone: {e}", path.display());
            unread.push(path.into())
        }
    }
    read.ok()
}

/// Replaces a settings file in one step.
pub fn write_settings(path: &Path, bytes: &[u8]) -> Result<(), SpotifyError> {
    if UNREAD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == path) {
        return Err(std::io::Error::other("the settings could not be read").into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load_preferences_from(path: &Path) -> Preferences {
    let Some(bytes) = read_settings(path) else {
        return Preferences::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let _ = fs::write(path.with_extension("json.bak"), &bytes);
        Preferences::default()
    })
}

pub fn load_preferences() -> Preferences {
    load_preferences_from(&preferences_path())
}

pub fn save_preferences_to(path: &Path, prefs: &Preferences) -> Result<(), SpotifyError> {
    write_settings(path, &serde_json::to_vec_pretty(prefs)?)
}

pub fn save_preferences(prefs: &Preferences) -> Result<(), SpotifyError> {
    save_preferences_to(&preferences_path(), prefs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Track;

    #[test]
    fn a_folder_takes_over_its_single_files() {
        let mut prefs = Preferences::default();
        assert!(prefs.add_local_folder("/music".into()));
        assert!(!prefs.add_local_file(Path::new("/music/a.mp3")));
        assert!(prefs.add_local_file(Path::new("/other/b.mp3")));
        assert!(!prefs.add_local_file(Path::new("/other/b.mp3")));
        assert!(prefs.add_local_file(Path::new("/others/c.mp3")));
        assert!(prefs.add_local_folder("/other".into()));
        assert_eq!(prefs.local_files, ["/others/c.mp3"]);
        assert!(!prefs.add_local_folder("/other".into()));
        assert_eq!(prefs.local_folders, ["/music", "/other"]);
    }

    #[test]
    fn a_folder_in_other_letters_is_added_where_it_is_another() {
        let dir = std::env::temp_dir().join(format!("rustify-case-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Rock")).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let mut prefs = Preferences::default();
        assert!(prefs.add_local_folder(path("Rock")));
        // Fails where the first one is found under this name too.
        let another = fs::create_dir(dir.join("rock")).is_ok();
        assert_eq!(prefs.add_local_folder(path("rock")), another);

        // So are the files in them.
        for name in ["Rock", "rock"] {
            fs::write(dir.join(name).join("One.mp3"), b"").unwrap();
        }
        let mut prefs = Preferences::default();
        assert!(prefs.add_local_file(&dir.join("Rock").join("One.mp3")));
        assert_eq!(prefs.add_local_file(&dir.join("rock").join("One.mp3")), another);
        assert!(prefs.add_local_folder(path("rock")));
        assert_eq!(prefs.local_files.len(), another as usize);
        assert!(!prefs.add_local_file(&dir.join("Rock").join("One.mp3")));
        assert!(!prefs.add_local_file(&dir.join("rock").join("Two.mp3")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_does_not_take_over_a_link() {
        let dir = std::env::temp_dir().join(format!("rustify-link-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let link = dir.join("a.wav");
        std::os::unix::fs::symlink("/elsewhere/a.wav", &link).unwrap();
        let mut prefs = Preferences::default();
        assert!(prefs.add_local_file(&link));
        assert!(prefs.add_local_folder(dir.to_string_lossy().into()));
        assert_eq!(prefs.local_files.len(), 1);
        prefs.local_files.clear();
        assert!(prefs.add_local_file(&link));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn liked_roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("rustify-liked-test-{}", std::process::id()));
        let path = dir.join("liked.json");
        let _ = fs::remove_dir_all(&dir);
        assert!(load_liked_from(&path).is_empty());
        let tracks = vec![Track {
            uri: "spotify:track:a".into(),
            title: "A".into(),
            playable: true,
            ..Default::default()
        }];
        save_liked_to(&path, &tracks).unwrap();
        let loaded = load_liked_from(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].uri, "spotify:track:a");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_that_cannot_be_read_are_not_replaced() {
        let dir = std::env::temp_dir().join(format!("rustify-unread-test-{}", std::process::id()));
        let path = dir.join("prefs.json");
        let _ = fs::remove_dir_all(&dir);
        assert!(read_settings(&path).is_none());
        write_settings(&path, b"first").unwrap();

        // Reading a folder fails on every system, and not because nothing is there.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(load_preferences_from(&path).volume, 0.8);
        // The file can be read again, but what is in memory did not come from it.
        fs::remove_dir(&path).unwrap();
        fs::write(&path, "kept").unwrap();
        assert!(save_preferences_to(&path, &Preferences::default()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"kept");

        // Damaged settings are copied before they are replaced.
        load_preferences_from(&path);
        save_preferences_to(&path, &Preferences::default()).unwrap();
        assert_eq!(fs::read(path.with_extension("json.bak")).unwrap(), b"kept");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preferences_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rustify-prefs-test-{}", std::process::id()));
        let path = dir.join("prefs.json");
        let _ = fs::remove_dir_all(&dir);
        let mut p = Preferences::default();
        p.volume = 0.42;
        p.shuffle = true;
        p.repeat = "track".into();
        save_preferences_to(&path, &p).unwrap();
        let loaded = load_preferences_from(&path);
        assert!((loaded.volume - 0.42).abs() < 1e-6);
        assert!(loaded.shuffle);
        assert_eq!(loaded.repeat, "track");
        p.last_account = "listener".into();
        p.last_track_uri = "spotify:track:test".into();
        save_preferences_to(&path, &p).unwrap();
        let loaded = load_preferences_from(&path);
        assert_eq!(loaded.last_account, "listener");
        assert_eq!(loaded.last_track_uri, "spotify:track:test");
        let _ = fs::remove_dir_all(&dir);
    }
}
