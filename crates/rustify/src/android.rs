//! Fourify on Android: how Android starts it, where it keeps its files, and what it leaves
//! behind when something goes wrong.
//!
//! Android has no console. What Fourify says goes to logcat, and a panic or a failed start is
//! also written to `fourify-errors.txt` in the folder of the app on the phone's storage,
//! `Android/data/<package>/files`, which a computer sees over USB.
use rust_glass::android::AndroidApp;
use std::ffi::{c_char, c_int, CString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The folder on the phone's storage that a computer can read over USB.
static OUTSIDE: OnceLock<PathBuf> = OnceLock::new();
/// More is cut, so that a panic over and over does not fill the phone.
const MOST: u64 = 256 * 1024;

#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

/// Android calls it on a thread of its own once the activity is created.
///
/// The process ends with it. A new start is a new process, so nothing of the one before is left
/// in the statics, which Fourify sets up once.
#[no_mangle]
fn android_main(app: AndroidApp) {
    let _ = log::set_logger(&Logcat).map(|()| log::set_max_level(log::LevelFilter::Info));
    if let Some(dir) = app.internal_data_path() {
        place(&dir)
    }
    if let Some(dir) = app.external_data_path() {
        let _ = OUTSIDE.set(dir);
    }
    keep_panics();
    rust_glass::android::init(app);
    crate::main();
    std::process::exit(0)
}

/// Puts the files of Fourify into the private folder of the app, where its desktop folders
/// would be. Before any other thread of Rust: the environment is not to be changed once
/// there are others.
fn place(files: &Path) {
    let tmp = files.join("tmp");
    let cache = files.join("cache");
    let _ = std::fs::create_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&cache);
    std::env::set_var("HOME", files);
    std::env::set_var("XDG_DATA_HOME", files);
    std::env::set_var("XDG_CONFIG_HOME", files);
    std::env::set_var("XDG_CACHE_HOME", &cache);
    // The temporary folder of Android, /data/local/tmp, is not for apps.
    std::env::set_var("TMPDIR", &tmp);
}

/// Writes `text` to logcat, line by line.
fn logcat(priority: c_int, text: &str) {
    for line in text.lines() {
        if let Ok(line) = CString::new(line) {
            unsafe { __android_log_write(priority, c"Fourify".as_ptr(), line.as_ptr()) };
        }
    }
}

/// Adds `text` to the file a computer can read, after the time it happened.
pub fn report(text: &str) {
    logcat(6, text);
    let Some(dir) = OUTSIDE.get() else { return };
    let path = dir.join("fourify-errors.txt");
    let _ = std::fs::create_dir_all(dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MOST) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = writeln!(f, "--- {secs} (seconds since 1970, UTC)\n{text}");
    }
}

/// A panic goes to logcat and to the file, with where it happened. The audio caught those of a
/// damaged file before Android did, so not every one ended the app.
fn keep_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(&format!("{info}\n{}", std::backtrace::Backtrace::force_capture()));
        before(info)
    }));
}

/// What the libraries log, to logcat.
struct Logcat;
impl log::Log for Logcat {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            let priority = match r.level() {
                log::Level::Error => 6,
                log::Level::Warn => 5,
                _ => 4,
            };
            logcat(priority, &format!("{}: {}", r.target(), r.args()))
        }
    }
    fn flush(&self) {}
}
