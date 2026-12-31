//! Fourify on Android: how Android starts it, where it keeps its files, what it leaves behind
//! when something goes wrong, how a new version is installed, the links other apps share with
//! it, and the files it picks and saves through Android.
//!
//! Android has no console. What Fourify says goes to logcat, and a panic or a failed start is
//! also written to `fourify-errors.txt` in the folder of the app on the phone's storage,
//! `Android/data/<package>/files`, which a computer sees over USB.
use rust_glass::android::jni::objects::{JClass, JObject, JObjectArray, JString, JValue};
use rust_glass::android::jni::{self, JNIEnv};
use rust_glass::android::AndroidApp;
use std::ffi::{c_char, c_int, CString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};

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

/// A class of the app, `name` as `app.fourify.player.Updates`. They come from its class loader,
/// not from FindClass on a thread of Rust.
fn app_class<'a>(env: &mut JNIEnv<'a>, app: &JObject, name: &str) -> jni::errors::Result<JClass<'a>> {
    let loader = env.call_method(app, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?.l()?;
    let name = env.new_string(name)?;
    let class = env
        .call_method(&loader, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
        .l()?;
    Ok(JClass::from(class))
}

/// What the phone is called in its settings, or else its model.
pub fn device_name() -> Option<String> {
    fn text(env: &mut JNIEnv, text: JObject) -> jni::errors::Result<Option<String>> {
        if text.is_null() {
            return Ok(None);
        }
        let text = String::from(env.get_string(&JString::from(text))?);
        Ok(Some(text.trim().to_owned()).filter(|t| !t.is_empty()))
    }
    let named = rust_glass::android::with_context(|env, app| {
        let resolver = env.call_method(app, "getContentResolver", "()Landroid/content/ContentResolver;", &[])?.l()?;
        let key = env.new_string("device_name")?;
        let name = env
            .call_static_method(
                "android/provider/Settings$Global",
                "getString",
                "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&resolver), JValue::Object(&key)],
            )?
            .l()?;
        text(env, name)
    });
    named.flatten().or_else(|| {
        rust_glass::android::with_context(|env, _| {
            let model = env.get_static_field("android/os/Build", "MODEL", "Ljava/lang/String;")?.l()?;
            text(env, model)
        })
        .flatten()
    })
}

/// Opens the installer of Android for the APK at `path`, which the updater downloaded and checked
/// (Updates.java). It asks, and ends Fourify to install the new version.
pub fn install_apk(path: &Path) -> Result<(), String> {
    let opened = rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Updates")?;
        let apk = env.new_string(path.to_string_lossy())?;
        env.call_static_method(
            &class,
            "install",
            "(Landroid/content/Context;Ljava/lang/String;)Z",
            &[JValue::Object(app), JValue::Object(&apk)],
        )?
        .z()
    });
    if opened == Some(true) {
        Ok(())
    } else {
        Err(crate::i18n::tr("Android couldn’t open its installer").into())
    }
}

/// What Android's chooser is asked for, numbered as in Files.java.
#[derive(Clone, Copy)]
pub enum Pick {
    Songs = 1,
    Image = 2,
}

/// The pick that waits for the chooser: its number, and where what was picked goes.
static PICKING: Mutex<Option<(i64, mpsc::Sender<Vec<String>>)>> = Mutex::new(None);
static PICKS: AtomicI64 = AtomicI64::new(0);

/// Opens Android's chooser over the window and waits until it closes (Files.java). What was picked
/// comes as copies in the cache of Fourify, as the chooser gives no paths; nothing when it was
/// closed. A pick asked for meanwhile ends this one, with nothing.
pub fn pick(what: Pick) -> Vec<String> {
    let id = PICKS.fetch_add(1, Ordering::Relaxed) + 1;
    let (tx, rx) = mpsc::channel();
    *PICKING.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, tx));
    let opened = rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Files")?;
        env.call_static_method(&class, "pick", "(IJ)Z", &[JValue::Int(what as i32), JValue::Long(id)])?.z()
    });
    if opened != Some(true) {
        let mut picking = PICKING.lock().unwrap_or_else(|e| e.into_inner());
        if picking.as_ref().is_some_and(|(at, _)| *at == id) {
            *picking = None;
        }
        return Vec::new();
    }
    rx.recv().unwrap_or_default()
}

/// What the chooser of the pick `id` gave, from Files.java: the paths of the copies.
#[no_mangle]
pub extern "system" fn Java_app_fourify_player_Files_picked<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    id: i64,
    paths: JObjectArray<'local>,
) {
    // A panic is not to go on into Java.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut picked = Vec::new();
        for i in 0..env.get_array_length(&paths).unwrap_or(0) {
            let Ok(path) = env.get_object_array_element(&paths, i) else { break };
            if let Ok(path) = env.get_string(&JString::from(path)) {
                picked.push(String::from(path))
            }
        }
        let mut picking = PICKING.lock().unwrap_or_else(|e| e.into_inner());
        if picking.as_ref().is_some_and(|(at, _)| *at == id) {
            if let Some((_, tx)) = picking.take() {
                let _ = tx.send(picked);
            }
        }
    }));
}

/// Puts the downloaded song at `path` in the Music folder of the phone, `offline::PHONE_FOLDER`,
/// where other apps find it (Files.java). False when Android did not take it.
pub fn save_song(path: &Path) -> bool {
    let mime = match path.extension().and_then(|e| e.to_str()) {
        Some("flac") => "audio/flac",
        _ => "audio/ogg",
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Files")?;
        let (file, name, mime) = (env.new_string(path.to_string_lossy())?, env.new_string(name)?, env.new_string(mime)?);
        env.call_static_method(
            &class,
            "save",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(app), JValue::Object(&file), JValue::Object(&name), JValue::Object(&mime)],
        )?
        .z()
    }) == Some(true)
}

/// Puts the card at `path` in the Pictures folder of the phone as `name`, `share::PHONE_PICTURES`,
/// where the gallery shows it (Files.java). False when Android did not take it.
pub fn save_picture(path: &Path, name: &str) -> bool {
    rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Files")?;
        let (file, name) = (env.new_string(path.to_string_lossy())?, env.new_string(name)?);
        env.call_static_method(
            &class,
            "savePicture",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(app), JValue::Object(&file), JValue::Object(&name)],
        )?
        .z()
    }) == Some(true)
}

/// Opens the share menu of Android over the window for the picture at `path`, which is in the
/// `cards` folder of Fourify, the only one res/xml/updates.xml lets other apps read. `title` heads
/// the menu. False when Android could not open it.
pub fn share_picture(path: &Path, title: &str) -> bool {
    rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Files")?;
        let (file, title) = (env.new_string(path.to_string_lossy())?, env.new_string(title)?);
        env.call_static_method(
            &class,
            "share",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(app), JValue::Object(&file), JValue::Object(&title)],
        )?
        .z()
    }) == Some(true)
}

/// Opens the share menu of Android over the window for `text`, a link of stats to compare with
/// (Files.java). `title` heads the menu. False when Android could not open it.
pub fn share_text(text: &str, title: &str) -> bool {
    rust_glass::android::with_context(|env, app| {
        let class = app_class(env, app, "app.fourify.player.Files")?;
        let (text, title) = (env.new_string(text)?, env.new_string(title)?);
        env.call_static_method(
            &class,
            "shareText",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(app), JValue::Object(&text), JValue::Object(&title)],
        )?
        .z()
    }) == Some(true)
}

/// What an app shared with Fourify, or a link of Spotify or of Fourify that Android opened it with
/// (MainActivity.java). Java calls it on its main thread, also before the window is there. The
/// window takes the link as it takes one on Windows; with no link of Spotify, of stats to compare
/// or of a Jam in it, it says that it can't open it.
#[no_mangle]
pub extern "system" fn Java_app_fourify_player_MainActivity_link<'local>(
    mut env: JNIEnv<'local>,
    _class: JClass<'local>,
    text: JString<'local>,
) {
    // A panic is not to go on into Java.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Ok(text) = env.get_string(&text) else { return };
        let link = crate::instance::shared_link(&String::from(text)).unwrap_or_default();
        crate::instance::keep_link(link)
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
