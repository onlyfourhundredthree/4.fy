//! Android: the app that Android started, and what only its Java side does, links and the
//! clipboard.
//!
//! An app is a library there, and Android calls its `android_main` with an [`AndroidApp`]. That
//! hands it to [`init`] before [`crate::run`].

use jni::JNIEnv;
use jni::objects::{JObject, JString, JValue};
use std::sync::Mutex;

/// The app as Android started it.
pub use winit::platform::android::activity::AndroidApp;
/// For an app that calls more of Java, with [`with_context`].
pub use jni;

/// Android can start `android_main` again in the same process, with a new app.
static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);

/// Keeps the app that Android started, for [`crate::run`]. Call it first in `android_main`.
pub fn init(app: AndroidApp) {
    *APP.lock().unwrap_or_else(|e| e.into_inner()) = Some(app);
}

pub(crate) fn app() -> Option<AndroidApp> {
    APP.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Runs `f` with the `android.app.Application` of the app, a Context, on this thread. A Java
/// exception is cleared and the result lost.
///
/// `FindClass` of JNI sees only the classes of Android on a thread that Rust started: the
/// classes of the app come from `getClassLoader()` of the context.
pub fn with_context<T>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>) -> Option<T> {
    let ctx = ndk_context::android_context();
    // SAFETY: android-activity puts its Java VM and the application into the context before
    // `android_main`, and they live as long as the process.
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let app = unsafe { JObject::from_raw(ctx.context().cast()) };
    // The references made in it go with the frame, as the thread lives on.
    let done = env.with_local_frame(16, |env| f(env, &app));
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
    done.map_err(|e| log::warn!("android: {e}")).ok()
}

/// What the soft keyboard types, which winit does not pass on. GameActivity gives the keyboard an
/// editor of its own, and what changes in that is typed into the field with the focus, see
/// [`crate::input::soft_edits`].
#[derive(Default)]
pub(crate) struct Typing {
    /// The text of the editor as it was last seen.
    seen: String,
}

impl Typing {
    /// A field has the focus, or a press in it moved its caret: the keyboard comes up, also when
    /// it was put away. A new focus empties the editor, whose end is then where the caret is.
    /// What the field has already is not in the editor, and the keyboard sends a Backspace there
    /// as a key.
    pub(crate) fn focus(&mut self, new: bool) {
        let Some(app) = app() else { return };
        if new {
            app.set_text_input_state(Default::default());
            self.seen = app.text_input_state().text;
        }
        // winit asks for it as implicit, which Android may ignore.
        app.show_soft_input(false);
    }

    /// No field has the focus.
    pub(crate) fn blur(&mut self) {
        if let Some(app) = app() {
            // winit takes away only a keyboard that came up implicitly.
            app.hide_soft_input(false);
        }
    }

    /// Adds what the keyboard typed since the last time to `events`. True when it typed.
    pub(crate) fn poll(&mut self, events: &mut Vec<crate::input::Event>) -> bool {
        let Some(app) = app() else { return false };
        let now = app.text_input_state().text;
        if now == self.seen {
            return false;
        }
        crate::input::soft_edits(&self.seen, &now, events);
        self.seen = now;
        true
    }
}

/// The frames a second that Android was told of, for the window it was told of.
#[derive(Default)]
pub(crate) struct FrameRate {
    told: Option<(usize, u32)>,
}

impl FrameRate {
    /// Tells Android that the window draws `fps` frames a second, 0 for as many as the screen
    /// shows. A screen that can run at that rate, as most of 90 and 120 Hz can at 60, then does
    /// while the app is in front, and the frames of the app follow its refreshes one each, none
    /// shown longer than the one before. Android 11 and later: 10 has no way to tell it.
    pub(crate) fn set(&mut self, window: &winit::window::Window, fps: u32) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(handle) = window.window_handle() else { return };
        let RawWindowHandle::AndroidNdk(h) = handle.as_raw() else { return };
        let ptr = h.a_native_window.as_ptr();
        // A new window after the app was away starts without it.
        if self.told == Some((ptr as usize, fps)) {
            return;
        }
        self.told = Some((ptr as usize, fps));
        let Some(set) = set_frame_rate() else { return };
        // SAFETY: winit holds the window while the app draws in it, on this thread, and the
        // function is `ANativeWindow_setFrameRate` of the NDK, with its signature.
        let r = unsafe { set(ptr, fps as f32, FRAME_RATE_COMPATIBILITY_DEFAULT) };
        if r != 0 {
            log::warn!("android: setFrameRate({fps}) gave {r}");
        }
    }
}

/// `ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_DEFAULT`: frames that the app draws as it likes, not
/// a video.
const FRAME_RATE_COMPATIBILITY_DEFAULT: i8 = 0;

type SetFrameRate = unsafe extern "C" fn(*mut std::ffi::c_void, f32, i8) -> i32;

/// `ANativeWindow_setFrameRate`, which Android 11 brought. Looked up while the app runs, as an
/// app that linked it would not start on Android 10.
fn set_frame_rate() -> Option<SetFrameRate> {
    use std::ffi::{c_char, c_int, c_void};
    #[link(name = "dl")]
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    const RTLD_NOW: c_int = 2;
    static FOUND: std::sync::OnceLock<Option<SetFrameRate>> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        [c"libnativewindow.so", c"libandroid.so"].into_iter().find_map(|lib| {
            // SAFETY: both are libraries of the NDK, which an app may open, with a name that
            // ends in a nul.
            let handle = unsafe { dlopen(lib.as_ptr(), RTLD_NOW) };
            if handle.is_null() {
                return None;
            }
            // SAFETY: a symbol of the library that was opened, also with a nul at its end.
            let f = unsafe { dlsym(handle, c"ANativeWindow_setFrameRate".as_ptr()) };
            // SAFETY: the symbol is the function of that name, of the signature of `SetFrameRate`.
            (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, SetFrameRate>(f) })
        })
    })
}

/// `Intent.FLAG_ACTIVITY_NEW_TASK`.
const NEW_TASK: i32 = 0x1000_0000;

/// Opens `url` in the app Android has for it: a browser, or the app of the site.
pub(crate) fn open_url(url: &str) {
    with_context(|env, app| {
        let text = env.new_string(url)?;
        let uri = env
            .call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&text)])?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        // Android 9 and later start an activity from the application, which is no activity, only
        // in a task of its own: without it they throw, and nothing opens.
        env.call_method(&intent, "addFlags", "(I)Landroid/content/Intent;", &[JValue::Int(NEW_TASK)])?;
        env.call_method(app, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
        Ok(())
    });
}

fn clipboard_manager<'a>(env: &mut JNIEnv<'a>, app: &JObject) -> jni::errors::Result<JObject<'a>> {
    let name = env.new_string("clipboard")?;
    env.call_method(app, "getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;", &[JValue::Object(&name)])?.l()
}

/// Puts `text` on the clipboard of the system.
pub(crate) fn set_clipboard(text: &str) {
    with_context(|env, app| {
        let manager = clipboard_manager(env, app)?;
        let label = env.new_string("text")?;
        let text = env.new_string(text)?;
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[JValue::Object(&label), JValue::Object(&text)],
            )?
            .l()?;
        env.call_method(&manager, "setPrimaryClip", "(Landroid/content/ClipData;)V", &[JValue::Object(&clip)])?;
        Ok(())
    });
}

/// The text on the clipboard of the system. Android gives it only to the app in front.
pub(crate) fn clipboard_text() -> Option<String> {
    with_context(|env, app| {
        let manager = clipboard_manager(env, app)?;
        let clip = env.call_method(&manager, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
        if clip.is_null() || env.call_method(&clip, "getItemCount", "()I", &[])?.i()? < 1 {
            return Ok(None);
        }
        let item = env.call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[JValue::Int(0)])?.l()?;
        let chars = env
            .call_method(&item, "coerceToText", "(Landroid/content/Context;)Ljava/lang/CharSequence;", &[JValue::Object(app)])?
            .l()?;
        if chars.is_null() {
            return Ok(None);
        }
        let text = JString::from(env.call_method(&chars, "toString", "()Ljava/lang/String;", &[])?.l()?);
        Ok(Some(env.get_string(&text)?.into()))
    })
    .flatten()
}
