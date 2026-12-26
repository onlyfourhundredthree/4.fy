//! System notification-area icon with Spotify-style playback actions.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Show,
    Hide,
    Toggle,
    Next,
    Previous,
    #[cfg_attr(windows, allow(dead_code))]
    Quit,
    /// The notification of the system was pressed.
    #[cfg_attr(not(windows), allow(dead_code))]
    Notified,
}

/// Adds a command to those the window has not handled yet. A window that hangs drops all but the
/// request to quit.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn enqueue(queue: &std::sync::Mutex<std::collections::VecDeque<Command>>, command: Command) {
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() < 8 || command == Command::Quit {
        queue.push_back(command);
    }
}

static WAKER: std::sync::OnceLock<rust_glass::context::Waker> = std::sync::OnceLock::new();

/// Commands do not wait for the next frame: a hidden window has none.
pub fn set_waker(waker: Option<rust_glass::context::Waker>) {
    if let Some(waker) = waker {
        let _ = WAKER.set(waker);
    }
}

pub fn wake() {
    if let Some(waker) = WAKER.get() {
        waker.wake()
    }
}

#[cfg(target_os = "linux")]
pub use imp::raise_running;

/// Brings the window back, also from the tray.
#[cfg(target_os = "linux")]
pub fn show() {
    imp::push(Command::Show)
}

pub fn next() -> Option<Command> {
    imp::next()
}

pub fn status(tip: &str, playing: bool) {
    imp::status(tip, playing)
}

pub fn set_visible(visible: bool) {
    imp::set_visible(visible)
}

pub fn enabled() -> bool {
    imp::enabled()
}

pub fn exiting() -> bool {
    imp::exiting()
}

#[cfg(windows)]
pub fn request_quit(hwnd: isize) {
    imp::request_quit(hwnd)
}

/// Asks the copy that owns `hwnd` to show its window. Returns whether it did.
#[cfg(windows)]
pub fn request_show(hwnd: isize) -> bool {
    imp::request_show(hwnd)
}

pub fn shutdown() {
    imp::shutdown()
}

/// Wayland has no way to hide a mapped window: winit's `set_visible` does nothing there.
static CAN_HIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether the window can leave the screen and live only in the tray.
pub fn can_hide() -> bool {
    CAN_HIDE.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn init(window: std::sync::Arc<rust_glass::winit::window::Window>) {
    #[cfg(target_os = "linux")]
    {
        use rust_glass::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let wayland = window
            .window_handle()
            .is_ok_and(|h| matches!(h.as_raw(), RawWindowHandle::Wayland(_)));
        CAN_HIDE.store(!wayland, std::sync::atomic::Ordering::Relaxed);
    }
    imp::init(window);
}

pub fn refresh_language() {
    imp::refresh_language();
}

/// Shows a notification of the system from the tray icon, which brings the window back when
/// pressed ([`Command::Notified`]). Returns whether it could: there is none without the icon, and
/// only Windows has one.
pub fn notify(title: &str, body: &str) -> bool {
    #[cfg(windows)]
    return imp::notify(title, body);
    #[cfg(not(windows))]
    {
        let _ = (title, body);
        false
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    use super::Command;

    pub fn init(_window: std::sync::Arc<rust_glass::winit::window::Window>) {}
    pub fn next() -> Option<Command> {
        None
    }
    pub fn status(_tip: &str, _playing: bool) {}
    pub fn set_visible(_visible: bool) {}
    pub fn enabled() -> bool {
        false
    }
    pub fn exiting() -> bool {
        true
    }
    pub fn shutdown() {}
    pub fn refresh_language() {}
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Command;
    use crate::i18n::tr;
    use std::collections::{HashMap, VecDeque};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
    use zbus::interface;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str, Value};

    /// Flatpak lets an app own only names that start with its id.
    const BUS_NAME: &str = "app.fourify.Player.Tray";
    const ITEM_PATH: &str = "/StatusNotifierItem";
    const ITEM: &str = "org.kde.StatusNotifierItem";
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const MENU_PATH: &str = "/MenuBar";
    type Pixmap = (i32, i32, Vec<u8>);
    type Props = HashMap<String, OwnedValue>;
    type Layout = (i32, Props, Vec<OwnedValue>);

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static EXITING: AtomicBool = AtomicBool::new(false);
    static PLAYING: AtomicBool = AtomicBool::new(false);
    static VISIBLE: AtomicBool = AtomicBool::new(true);
    static TIP: Mutex<String> = Mutex::new(String::new());
    static QUEUE: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
    static ICON: OnceLock<Vec<Pixmap>> = OnceLock::new();
    static CONN: OnceLock<zbus::blocking::Connection> = OnceLock::new();
    static REV: AtomicU32 = AtomicU32::new(1);

    pub fn push(command: Command) {
        super::enqueue(&QUEUE, command);
        super::wake();
    }

    fn quit() {
        EXITING.store(true, Ordering::Relaxed);
        push(Command::Quit)
    }

    /// The Wayland and the X11 display programs open their windows on.
    type Desktop = (String, String);

    fn desktop() -> Desktop {
        let name = |key| std::env::var(key).unwrap_or_default();
        (name("WAYLAND_DISPLAY"), name("DISPLAY"))
    }

    fn same_desktop(a: &Desktop, b: &Desktop) -> bool {
        // Wayland may be given with its folder, and X11 with a screen.
        let wayland = |d: &Desktop| d.0.rsplit('/').next().unwrap_or_default().to_owned();
        let x11 = |d: &Desktop| d.1.strip_suffix(".0").unwrap_or(&d.1).to_owned();
        let [a, b] = [a, b].map(|d| [wayland(d), x11(d)]);
        let known = |d: &[String; 2]| d.iter().any(|name| !name.is_empty());
        !known(&a) || !known(&b) || a.iter().zip(&b).any(|(a, b)| !a.is_empty() && a == b)
    }

    fn tip() -> String {
        TIP.lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "Fourify".into())
    }

    fn icon_pixmap() -> Vec<Pixmap> {
        ICON.get_or_init(|| {
            let icon = crate::chrome::app_icon();
            let mut data = Vec::with_capacity(icon.rgba.len());
            for px in icon.rgba.chunks_exact(4) {
                data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
            }
            vec![(icon.width as i32, icon.height as i32, data)]
        })
        .clone()
    }

    fn sval(s: &str) -> OwnedValue {
        OwnedValue::from(Str::from(s.to_owned()))
    }
    fn bval(b: bool) -> OwnedValue {
        OwnedValue::try_from(Value::from(b)).unwrap_or_else(|_| sval(""))
    }
    struct StatusItem;

    #[interface(name = "org.kde.StatusNotifierItem")]
    impl StatusItem {
        #[zbus(property)]
        fn category(&self) -> String {
            "ApplicationStatus".into()
        }
        #[zbus(property)]
        fn id(&self) -> String {
            "rustify".into()
        }
        #[zbus(property)]
        fn title(&self) -> String {
            "Fourify".into()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            "Active".into()
        }
        #[zbus(property)]
        fn window_id(&self) -> i32 {
            0
        }
        #[zbus(property)]
        fn icon_theme_path(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn icon_name(&self) -> String {
            crate::APP_ID.into()
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Vec<Pixmap> {
            icon_pixmap()
        }
        #[zbus(property)]
        fn overlay_icon_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn overlay_icon_pixmap(&self) -> Vec<Pixmap> {
            Vec::new()
        }
        #[zbus(property)]
        fn attention_icon_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn attention_icon_pixmap(&self) -> Vec<Pixmap> {
            Vec::new()
        }
        #[zbus(property)]
        fn attention_movie_name(&self) -> String {
            String::new()
        }
        #[zbus(property)]
        fn tool_tip(&self) -> (String, Vec<Pixmap>, String, String) {
            let t = tip();
            (crate::APP_ID.into(), icon_pixmap(), t.clone(), t)
        }
        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn menu(&self) -> OwnedObjectPath {
            OwnedObjectPath::try_from(MENU_PATH.to_string()).unwrap()
        }
        fn activate(&self, _x: i32, _y: i32) {
            toggle_visibility();
        }
        fn context_menu(&self, _x: i32, _y: i32) {}
        fn secondary_activate(&self, _x: i32, _y: i32) {}
        fn scroll(&self, _delta: i32, _orientation: String) {}
        /// Our own addition, for `raise_running`. Started again on another desktop of the same user,
        /// Fourify moves there: two of them would take the playback and the settings from each other.
        /// `false` when this one is about to end.
        fn open_on(&self, wayland: String, x11: String) -> bool {
            if EXITING.load(Ordering::Relaxed) {
                return false;
            }
            let here = same_desktop(&desktop(), &(wayland, x11));
            if here { push(Command::Show) } else { quit() }
            here
        }
    }

    fn toggle_visibility() {
        push(if VISIBLE.load(Ordering::Relaxed) {
            Command::Hide
        } else {
            Command::Show
        });
    }

    fn item_props(id: i32) -> (Props, Vec<i32>) {
        let mut p = Props::new();
        let mut children = Vec::new();
        if id == 0 {
            p.insert("children-display".into(), sval("submenu"));
            children = vec![1, 6, 2, 3, 4, 7, 5];
        } else if id == 6 || id == 7 {
            p.insert("type".into(), sval("separator"));
            p.insert("visible".into(), bval(true));
        } else {
            let label = match id {
                1 => {
                    if VISIBLE.load(Ordering::Relaxed) {
                        tr("Hide Fourify")
                    } else {
                        tr("Show Fourify")
                    }
                }
                2 => {
                    if PLAYING.load(Ordering::Relaxed) {
                        tr("Pause")
                    } else {
                        tr("Play")
                    }
                }
                3 => tr("Next track"),
                4 => tr("Previous track"),
                5 => tr("Quit Fourify"),
                _ => "",
            };
            p.insert("label".into(), sval(label));
            p.insert("enabled".into(), bval(true));
            p.insert("visible".into(), bval(true));
        }
        (p, children)
    }

    /// The properties with these names, or all of them.
    fn named_props(id: i32, names: &[String]) -> Props {
        let mut props = item_props(id).0;
        props.retain(|name, _| names.is_empty() || names.contains(name));
        props
    }

    /// A `depth` of 0 leaves the children out, and a negative one has no end.
    fn layout(id: i32, depth: i32, names: &[String]) -> Layout {
        let props = named_props(id, names);
        let children = if depth == 0 { Vec::new() } else { item_props(id).1 };
        let items = children
            .into_iter()
            .map(|cid| {
                let (_, cp, cc) = layout(cid, depth.saturating_sub(1), names);
                OwnedValue::try_from(Value::new((cid, cp, cc))).unwrap()
            })
            .collect();
        (id, props, items)
    }

    struct Menu;

    #[interface(name = "com.canonical.dbusmenu")]
    impl Menu {
        #[zbus(property)]
        fn version(&self) -> u32 {
            3
        }
        #[zbus(property)]
        fn text_direction(&self) -> String {
            "ltr".into()
        }
        #[zbus(property)]
        fn status(&self) -> String {
            "normal".into()
        }
        #[zbus(property)]
        fn icon_theme_path(&self) -> Vec<String> {
            Vec::new()
        }
        fn get_layout(
            &self,
            parent_id: i32,
            recursion_depth: i32,
            property_names: Vec<String>,
        ) -> (u32, Layout) {
            (REV.load(Ordering::Relaxed), layout(parent_id, recursion_depth, &property_names))
        }
        fn get_group_properties(
            &self,
            ids: Vec<i32>,
            property_names: Vec<String>,
        ) -> Vec<(i32, Props)> {
            // No ids at all ask for every item.
            let ids = if ids.is_empty() { (0..=7).collect() } else { ids };
            ids.into_iter().map(|id| (id, named_props(id, &property_names))).collect()
        }
        fn get_property(&self, id: i32, name: String) -> OwnedValue {
            item_props(id).0.remove(&name).unwrap_or_else(|| sval(""))
        }
        fn about_to_show(&self, _id: i32) -> bool {
            false
        }
        fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
            if event_id != "clicked" {
                return;
            }
            match id {
                1 => toggle_visibility(),
                2 => push(Command::Toggle),
                3 => push(Command::Next),
                4 => push(Command::Previous),
                5 => quit(),
                _ => {}
            }
        }
    }

    fn serve() -> zbus::Result<zbus::blocking::Connection> {
        zbus::blocking::connection::Builder::session()?
            .name(BUS_NAME)?
            .serve_at(ITEM_PATH, StatusItem)?
            .serve_at(MENU_PATH, Menu)?
            .build()
    }

    fn register(conn: &zbus::blocking::Connection) -> bool {
        conn.call_method(
            Some(WATCHER),
            "/StatusNotifierWatcher",
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &(BUS_NAME,),
        )
        .is_ok()
    }

    /// Keeps the icon in the tray, also when the bar starts later or restarts. While there is
    /// no tray, closing the window quits.
    fn follow_watcher(conn: &zbus::blocking::Connection) -> zbus::Result<()> {
        let bus = zbus::blocking::fdo::DBusProxy::new(conn)?;
        let mut changes = bus.receive_name_owner_changed_with_args(&[(0, WATCHER)])?;
        let mut there = true;
        loop {
            // A bar that has just started may need a moment before it answers.
            let registered = there
                && (0..10).any(|_| {
                    register(conn) || {
                        std::thread::sleep(Duration::from_millis(300));
                        false
                    }
                });
            ACTIVE.store(registered, Ordering::Relaxed);
            let Some(change) = changes.next() else {
                return Ok(());
            };
            there = change.args()?.new_owner().is_some();
        }
    }

    /// Shows the window of the Fourify that is already running, unless that one ends.
    pub fn raise_running() -> bool {
        zbus::blocking::connection::Builder::session()
            .and_then(|b| b.method_timeout(Duration::from_secs(1)).build())
            .and_then(|conn| conn.call_method(Some(BUS_NAME), ITEM_PATH, Some(ITEM), "OpenOn", &desktop()))
            .is_ok_and(|reply| reply.body().deserialize().unwrap_or(false))
    }

    pub fn init(_window: std::sync::Arc<rust_glass::winit::window::Window>) {
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::Relaxed) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("rustify-tray".into())
            .spawn(|| {
                let conn = loop {
                    match serve() {
                        Ok(conn) => break conn,
                        Err(_) => std::thread::sleep(Duration::from_secs(3)),
                    }
                };
                let _ = CONN.set(conn.clone());
                let _ = follow_watcher(&conn);
                ACTIVE.store(false, Ordering::Relaxed);
            });
    }
    pub fn next() -> Option<Command> {
        QUEUE.lock().ok()?.pop_front()
    }
    fn refresh_menu() {
        let Some(conn) = CONN.get() else { return };
        let rev = REV.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = conn.emit_signal(
            None::<&str>,
            MENU_PATH,
            "com.canonical.dbusmenu",
            "LayoutUpdated",
            &(rev, 0i32),
        );
    }

    pub fn status(t: &str, playing: bool) {
        let playing_changed = PLAYING.swap(playing, Ordering::Relaxed) != playing;
        let tip_changed = TIP
            .lock()
            .map(|mut tip| {
                let changed = *tip != t;
                if changed {
                    *tip = t.to_owned();
                }
                changed
            })
            .unwrap_or(false);
        if tip_changed {
            if let Some(conn) = CONN.get() {
                let _ = conn.emit_signal(
                    None::<&str>,
                    ITEM_PATH,
                    ITEM,
                    "NewToolTip",
                    &(),
                );
            }
        }
        if playing_changed {
            refresh_menu();
        }
    }

    pub fn set_visible(visible: bool) {
        if VISIBLE.swap(visible, Ordering::Relaxed) != visible {
            refresh_menu();
        }
    }
    pub fn enabled() -> bool {
        ACTIVE.load(Ordering::Relaxed)
    }
    pub fn exiting() -> bool {
        EXITING.load(Ordering::Relaxed)
    }
    pub fn shutdown() {
        ACTIVE.store(false, Ordering::Relaxed);
        // The icon goes with the window, and a second start no longer finds this one.
        if let Some(conn) = CONN.get() {
            let _ = conn.clone().close();
        }
    }

    pub fn refresh_language() {
        refresh_menu();
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_menu_answers_as_the_protocol_asks() {
            assert_eq!(Menu.get_group_properties(vec![], vec![]).len(), 8);
            let labels = Menu.get_group_properties(vec![3, 6], vec!["label".into()]);
            assert_eq!(labels.iter().map(|(id, p)| (*id, p.len())).collect::<Vec<_>>(), [(3, 1), (6, 0)]);
            let children = |id, depth| Menu.get_layout(id, depth, vec![]).1 .2.len();
            assert_eq!([children(0, -1), children(0, 1), children(0, 0), children(3, -1)], [7, 7, 0, 0]);
        }

        #[test]
        fn a_second_start_knows_its_desktop() {
            let same = |a: [&str; 2], b: [&str; 2]| {
                let [a, b] = [a, b].map(|d| (d[0].to_owned(), d[1].to_owned()));
                same_desktop(&a, &b) && same_desktop(&b, &a)
            };
            assert!(same(["wayland-0", ":0"], ["wayland-0", ""]));
            assert!(same(["wayland-0", ":0"], ["/run/user/1000/wayland-0", ":0.0"]));
            assert!(same(["", ":0"], ["wayland-0", ":0"]), "X11 was asked for on the same desktop");
            assert!(same(["", ""], ["", ":1"]), "it has nowhere else to open a window");
            assert!(!same(["", ":0"], ["", ":1"]));
            assert!(!same(["wayland-0", ":0"], ["wayland-1", ":1"]));
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Command;
    use crate::i18n::tr;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{
        NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
    };
    use objc2_foundation::{MainThreadMarker, NSObject, NSObjectProtocol, NSString};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static EXITING: AtomicBool = AtomicBool::new(false);
    static PLAYING: AtomicBool = AtomicBool::new(false);
    static VISIBLE: AtomicBool = AtomicBool::new(true);
    static QUEUE: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());

    fn push(command: Command) {
        super::enqueue(&QUEUE, command);
        super::wake();
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[ivars = ()]
        struct TrayDelegate;

        unsafe impl NSObjectProtocol for TrayDelegate {}

        impl TrayDelegate {
            #[unsafe(method(toggleVisibility:))]
            fn toggle_visibility(&self, _sender: Option<&AnyObject>) {
                push(if VISIBLE.load(Ordering::Relaxed) {
                    Command::Hide
                } else {
                    Command::Show
                });
            }
            #[unsafe(method(togglePlay:))]
            fn toggle(&self, _sender: Option<&AnyObject>) {
                push(Command::Toggle);
            }
            #[unsafe(method(nextTrack:))]
            fn next(&self, _sender: Option<&AnyObject>) {
                push(Command::Next);
            }
            #[unsafe(method(previousTrack:))]
            fn previous(&self, _sender: Option<&AnyObject>) {
                push(Command::Previous);
            }
            #[unsafe(method(quitRustify:))]
            fn quit(&self, _sender: Option<&AnyObject>) {
                EXITING.store(true, Ordering::Relaxed);
                push(Command::Quit);
            }
        }
    );

    impl TrayDelegate {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            unsafe { msg_send![super(this), init] }
        }
    }

    struct MacTray {
        item: Retained<NSStatusItem>,
        _delegate: Retained<TrayDelegate>,
        _menu: Retained<NSMenu>,
        visibility: Retained<NSMenuItem>,
        play: Retained<NSMenuItem>,
        next: Retained<NSMenuItem>,
        previous: Retained<NSMenuItem>,
        quit: Retained<NSMenuItem>,
    }

    thread_local! {
        static TRAY: RefCell<Option<MacTray>> = const { RefCell::new(None) };
    }

    fn menu_item(
        menu: &NSMenu,
        mtm: MainThreadMarker,
        title: &str,
        action: Sel,
        target: &AnyObject,
    ) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(title));
        unsafe {
            item.setTarget(Some(target));
            item.setAction(Some(action));
        }
        menu.addItem(&item);
        item
    }

    pub fn init(_window: std::sync::Arc<rust_glass::winit::window::Window>) {
        if ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            button.setTitle(&NSString::from_str("♪"));
            button.setToolTip(Some(&NSString::from_str("Fourify")));
        }
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let delegate = TrayDelegate::new(mtm);
        let target: &AnyObject = unsafe { &*(Retained::as_ptr(&delegate) as *const AnyObject) };
        let visibility = menu_item(
            &menu,
            mtm,
            crate::i18n::tr("Hide Fourify"),
            sel!(toggleVisibility:),
            target,
        );
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let play = menu_item(
            &menu,
            mtm,
            crate::i18n::tr("Play"),
            sel!(togglePlay:),
            target,
        );
        let next = menu_item(
            &menu,
            mtm,
            crate::i18n::tr("Next track"),
            sel!(nextTrack:),
            target,
        );
        let previous = menu_item(
            &menu,
            mtm,
            crate::i18n::tr("Previous track"),
            sel!(previousTrack:),
            target,
        );
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let quit = menu_item(
            &menu,
            mtm,
            crate::i18n::tr("Quit Fourify"),
            sel!(quitRustify:),
            target,
        );
        item.setMenu(Some(&menu));
        TRAY.with(|cell| {
            *cell.borrow_mut() = Some(MacTray {
                item,
                _delegate: delegate,
                _menu: menu,
                visibility,
                play,
                next,
                previous,
                quit,
            })
        });
        ACTIVE.store(true, Ordering::Relaxed);
    }

    pub fn next() -> Option<Command> {
        QUEUE.lock().ok()?.pop_front()
    }

    fn sync_visibility(tray: &MacTray) {
        let label = if VISIBLE.load(Ordering::Relaxed) {
            crate::i18n::tr("Hide Fourify")
        } else {
            crate::i18n::tr("Show Fourify")
        };
        tray.visibility.setTitle(&NSString::from_str(label));
    }

    pub fn refresh_language() {
        TRAY.with(|cell| {
            if let Some(tray) = &*cell.borrow() {
                sync_visibility(tray);
                let play = if PLAYING.load(Ordering::Relaxed) {
                    crate::i18n::tr("Pause")
                } else {
                    crate::i18n::tr("Play")
                };
                tray.play.setTitle(&NSString::from_str(play));
                tray.next
                    .setTitle(&NSString::from_str(crate::i18n::tr("Next track")));
                tray.previous
                    .setTitle(&NSString::from_str(crate::i18n::tr("Previous track")));
                tray.quit
                    .setTitle(&NSString::from_str(crate::i18n::tr("Quit Fourify")));
            }
        });
    }

    pub fn status(tip: &str, playing: bool) {
        PLAYING.store(playing, Ordering::Relaxed);
        let label = if playing {
            crate::i18n::tr("Pause")
        } else {
            crate::i18n::tr("Play")
        };
        TRAY.with(|cell| {
            if let Some(tray) = &*cell.borrow() {
                if let Some(mtm) = MainThreadMarker::new() {
                    if let Some(button) = tray.item.button(mtm) {
                        button.setToolTip(Some(&NSString::from_str(tip)));
                    }
                    tray.play.setTitle(&NSString::from_str(label));
                    sync_visibility(tray);
                }
            }
        });
    }

    pub fn set_visible(visible: bool) {
        if VISIBLE.swap(visible, Ordering::Relaxed) != visible {
            TRAY.with(|cell| {
                if let Some(tray) = &*cell.borrow() {
                    if MainThreadMarker::new().is_some() {
                        sync_visibility(tray);
                    }
                }
            });
        }
    }

    pub fn enabled() -> bool {
        ACTIVE.load(Ordering::Relaxed)
    }
    pub fn exiting() -> bool {
        EXITING.load(Ordering::Relaxed)
    }
    pub fn shutdown() {
        ACTIVE.store(false, Ordering::Relaxed);
        TRAY.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

#[cfg(windows)]
pub(crate) mod thumbnail;

#[cfg(windows)]
mod imp {
    use super::{thumbnail, Command};
    use crate::i18n::tr;
    use rust_glass::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use rust_glass::winit::window::Window;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
            UI::{
                Shell::{
                    DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
                    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_LARGE_ICON, NIIF_USER,
                    NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
                },
                WindowsAndMessaging::{
                    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, KillTimer, LoadIconW,
                    PostMessageW, RegisterWindowMessageW, SendMessageTimeoutW, SendMessageW,
                    SetForegroundWindow, SetTimer, TrackPopupMenu, HICON, ICON_SMALL, IDI_APPLICATION,
                    MF_SEPARATOR, MF_STRING, SMTO_ABORTIFHUNG, TPM_BOTTOMALIGN, TPM_RETURNCMD,
                    TPM_RIGHTBUTTON, WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_GETICON, WM_LBUTTONDBLCLK,
                    WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP, WM_TIMER,
                },
            },
        },
    };

    const TRAY_ID: u32 = 1;
    const CALLBACK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
    const QUIT: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
    const SHOW: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;
    const SUBCLASS_ID: usize = 2;
    const RETRY: usize = 0x5254;

    static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
    static HICON_RAW: AtomicIsize = AtomicIsize::new(0);
    static BUTTON_CREATED: AtomicU32 = AtomicU32::new(0);
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static EXITING: AtomicBool = AtomicBool::new(false);
    static PLAYING: AtomicBool = AtomicBool::new(false);
    static TIP: Mutex<String> = Mutex::new(String::new());
    static QUEUE: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
    thread_local! {
        static WINDOW: RefCell<Option<Arc<Window>>> = const { RefCell::new(None) };
    }

    fn hwnd(raw: isize) -> HWND {
        HWND(raw as *mut std::ffi::c_void)
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn icon_data() -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW::default();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd(HWND_RAW.load(Ordering::Relaxed));
        data.uID = TRAY_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK;
        data.hIcon = HICON(HICON_RAW.load(Ordering::Relaxed) as *mut _);
        let tip = TIP.lock().map(|s| s.clone()).unwrap_or_default();
        let tip = if tip.is_empty() {
            "Fourify".to_owned()
        } else {
            tip
        };
        let mut units: Vec<u16> = tip.encode_utf16().take(127).collect();
        units.resize(128, 0);
        data.szTip.copy_from_slice(&units);
        data
    }

    fn add_icon() -> bool {
        if HWND_RAW.load(Ordering::Relaxed) == 0 {
            return false;
        }
        let data = icon_data();
        unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
    }

    /// Explorer may not be ready for the icon yet, and a window in the tray has no other way back.
    fn place_icon(window: HWND) {
        let placed = add_icon();
        ACTIVE.store(placed, Ordering::Relaxed);
        unsafe {
            if placed {
                let _ = KillTimer(Some(window), RETRY);
            } else {
                SetTimer(Some(window), RETRY, 3000, None);
            }
        }
    }

    fn shown() -> bool {
        WINDOW.with(|slot| {
            slot.borrow()
                .as_ref()
                .is_some_and(|w| w.is_visible() != Some(false) && w.is_minimized() != Some(true))
        })
    }

    fn show_window(_raw: isize) {
        let window = WINDOW.with(|slot| slot.borrow().clone());
        if let Some(window) = window {
            window.set_visible(true);
            window.set_minimized(false);
            window.focus_window();
            window.request_redraw();
        }
        push(Command::Show);
    }

    fn hide_window() {
        let window = WINDOW.with(|slot| slot.borrow().clone());
        if let Some(window) = window {
            window.set_visible(false);
        }
        push(Command::Hide);
    }

    fn menu_separator(menu: windows::Win32::UI::WindowsAndMessaging::HMENU) {
        let _ = unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn menu_item(menu: windows::Win32::UI::WindowsAndMessaging::HMENU, id: usize, label: &str) {
        let text = wide(label);
        let _ = unsafe { AppendMenuW(menu, MF_STRING, id, PCWSTR(text.as_ptr())) };
    }

    fn popup(raw: isize) {
        let w = hwnd(raw);
        let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let visible = shown();
        menu_item(
            menu,
            1,
            if visible {
                tr("Hide Fourify")
            } else {
                tr("Show Fourify")
            },
        );
        menu_separator(menu);
        menu_item(
            menu,
            2,
            if PLAYING.load(Ordering::Relaxed) {
                tr("Pause")
            } else {
                tr("Play")
            },
        );
        menu_item(menu, 3, tr("Next track"));
        menu_item(menu, 4, tr("Previous track"));
        menu_separator(menu);
        menu_item(menu, 5, tr("Quit Fourify"));
        let mut point = POINT::default();
        let _ = unsafe { GetCursorPos(&mut point) };
        unsafe {
            let _ = SetForegroundWindow(w);
        }
        let command = unsafe {
            TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_BOTTOMALIGN,
                point.x,
                point.y,
                None,
                w,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(menu) };
        let _ = unsafe { PostMessageW(Some(w), WM_NULL, WPARAM(0), LPARAM(0)) };
        match command.0 as usize {
            1 => {
                if visible {
                    hide_window();
                } else {
                    show_window(raw);
                }
            }
            2 => push(Command::Toggle),
            3 => push(Command::Next),
            4 => push(Command::Previous),
            5 => quit(raw),
            _ => {}
        }
    }

    fn push(command: Command) {
        if let Ok(mut queue) = QUEUE.lock() {
            if queue.len() < 8 {
                queue.push_back(command);
            }
        }
        super::wake();
    }

    fn quit(raw: isize) {
        EXITING.store(true, Ordering::Relaxed);
        let _ = unsafe { PostMessageW(Some(hwnd(raw)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    unsafe extern "system" fn tray_proc(
        window: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        if msg == WM_COMMAND {
            if let Some(command) = thumbnail::command(wp) {
                push(command);
                return LRESULT(0);
            }
        }
        let created = BUTTON_CREATED.load(Ordering::Relaxed);
        if created != 0 && msg == created {
            thumbnail::created(window);
        }
        if msg == CALLBACK && wp.0 as u32 == TRAY_ID {
            match lp.0 as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => show_window(window.0 as isize),
                WM_RBUTTONUP => popup(window.0 as isize),
                NIN_BALLOONUSERCLICK => {
                    show_window(window.0 as isize);
                    push(Command::Notified)
                }
                _ => {}
            }
            return LRESULT(0);
        }
        if msg == QUIT {
            EXITING.store(true, Ordering::Relaxed);
            let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        if msg == SHOW && !EXITING.load(Ordering::Relaxed) {
            show_window(window.0 as isize);
            return LRESULT(1);
        }
        // A link that started another copy.
        if msg == WM_COPYDATA && !EXITING.load(Ordering::Relaxed) && crate::instance::receive(lp.0) {
            show_window(window.0 as isize);
            return LRESULT(1);
        }
        let taskbar = TASKBAR_CREATED.load(Ordering::Relaxed);
        if taskbar != 0 && msg == taskbar || msg == WM_TIMER && wp.0 == RETRY {
            place_icon(window);
            return LRESULT(0);
        }
        if msg == WM_NCDESTROY {
            thumbnail::reset();
            let _ = RemoveWindowSubclass(window, Some(tray_proc), id);
        }
        DefSubclassProc(window, msg, wp, lp)
    }

    pub fn init(window: Arc<Window>) {
        if ACTIVE.load(Ordering::Relaxed) {
            return;
        }
        let Ok(handle) = window.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(raw) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(raw.hwnd.get() as _);
        let mut icon = HICON(
            unsafe {
                SendMessageW(
                    hwnd,
                    WM_GETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(0)),
                )
            }
            .0 as *mut _,
        );
        if icon.0.is_null() {
            icon = unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or(HICON::default()) };
        }
        crate::instance::mark(hwnd.0 as isize);
        HWND_RAW.store(hwnd.0 as isize, Ordering::Relaxed);
        HICON_RAW.store(icon.0 as isize, Ordering::Relaxed);
        BUTTON_CREATED.store(thumbnail::register(), Ordering::Relaxed);
        let created = wide("TaskbarCreated");
        let message = unsafe { RegisterWindowMessageW(PCWSTR(created.as_ptr())) };
        TASKBAR_CREATED.store(message, Ordering::Relaxed);
        // The taskbar thumbnail works even if the notification icon is unavailable.
        if unsafe { SetWindowSubclass(hwnd, Some(tray_proc), SUBCLASS_ID, 0) }.as_bool() {
            WINDOW.with(|slot| *slot.borrow_mut() = Some(window));
            place_icon(hwnd);
        }
    }

    pub fn next() -> Option<Command> {
        QUEUE.lock().ok()?.pop_front()
    }

    pub fn status(tip: &str, playing: bool) {
        thumbnail::status(Some(playing));
        PLAYING.store(playing, Ordering::Relaxed);
        let changed = TIP
            .lock()
            .map(|mut current| {
                if *current == tip {
                    false
                } else {
                    *current = tip.to_owned();
                    true
                }
            })
            .unwrap_or(false);
        if changed && ACTIVE.load(Ordering::Relaxed) {
            let data = icon_data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
            }
        }
    }

    pub fn set_visible(_visible: bool) {}

    /// A balloon of the tray icon, which Windows 10 and 11 show as a notification with the icon.
    pub fn notify(title: &str, body: &str) -> bool {
        if !ACTIVE.load(Ordering::Relaxed) {
            return false;
        }
        let mut data = icon_data();
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON;
        let fill = |to: &mut [u16], text: &str| {
            let units: Vec<u16> = text.encode_utf16().take(to.len() - 1).collect();
            to[..units.len()].copy_from_slice(&units);
            to[units.len()..].fill(0);
        };
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, body);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() }
    }

    pub fn enabled() -> bool {
        ACTIVE.load(Ordering::Relaxed)
    }

    pub fn exiting() -> bool {
        EXITING.load(Ordering::Relaxed)
    }

    pub fn request_quit(raw: isize) {
        if raw != 0 {
            let _ = unsafe { PostMessageW(Some(hwnd(raw)), QUIT, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn request_show(raw: isize) -> bool {
        let mut shown = 0;
        unsafe {
            SendMessageTimeoutW(
                hwnd(raw),
                SHOW,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                1000,
                Some(&mut shown),
            );
        }
        shown == 1
    }

    pub fn shutdown() {
        thumbnail::reset();
        if ACTIVE.swap(false, Ordering::Relaxed) {
            let data = icon_data();
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }
        let raw = HWND_RAW.swap(0, Ordering::Relaxed);
        if raw != 0 {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd(raw), Some(tray_proc), SUBCLASS_ID);
            }
        }
        WINDOW.take();
    }

    pub fn refresh_language() {
        thumbnail::refresh();
    }
}

#[test]
fn a_full_queue_still_takes_the_request_to_quit() {
    let queue = std::sync::Mutex::default();
    for _ in 0..20 {
        enqueue(&queue, Command::Next)
    }
    enqueue(&queue, Command::Quit);
    let queue = queue.into_inner().unwrap();
    assert_eq!((queue.len(), queue.back()), (9, Some(&Command::Quit)));
}
