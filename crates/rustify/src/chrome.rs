use super::*;
use rust_glass::winit::window::ResizeDirection;

/// Height of the strip that moves the window, in points, where the page has no line in it.
const STRIP: f32 = 36.;
/// Width kept free for the window controls at the right end of the strip.
const CONTROLS: f32 = 105.;
/// Width of the name at its left end, and of the mark alone, which is left of it in a window narrower
/// than the last number.
const NAME: f32 = 100.;
const MARK: f32 = 52.;
const NAMED: f32 = 900.;
pub const OWN_FRAME: bool = !cfg!(any(target_os = "macos", target_os = "android"));

#[cfg(any(windows, target_os = "macos"))]
use rust_glass::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{PtInRect, ScreenToClient},
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

#[cfg(windows)]
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: isize,
        attr: u32,
        value: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
}

#[cfg(windows)]
pub fn show_minimized(w: &Window) {
    if let Ok(handle) = w.window_handle() {
        if let RawWindowHandle::Win32(raw) = handle.as_raw() {
            unsafe {
                let _ = ShowWindow(HWND(raw.hwnd.get() as _), SW_SHOWMINNOACTIVE);
            }
            // The window is as it should be, and winit has to know: it hides a window that it takes
            // for a hidden one with every change, and does not hide it when asked to.
            w.set_minimized(true);
            w.set_visible(true);
            return;
        }
    }
    w.set_visible(true);
    w.set_minimized(true);
}

/// Zoom of the interface in percent. On Windows the title strip grows with it, and the hit test
/// below learns it from here. On macOS the title bar does not.
#[cfg(any(windows, target_os = "macos"))]
static ZOOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

/// How far a page stays below the top of the window. `own` is the room for the controls Fourify
/// draws itself. macOS lays its title bar over the page instead, equally tall at any zoom.
#[cfg(not(target_os = "macos"))]
pub fn top_inset(own: f32) -> f32 {
    own
}
#[cfg(target_os = "macos")]
pub fn top_inset(_own: f32) -> f32 {
    const TITLE_BAR: f32 = 38.;
    TITLE_BAR * 100. / ZOOM.load(std::sync::atomic::Ordering::Relaxed) as f32
}

/// The line on top of the window, `high` points high, in which the page has its search and its places:
/// between the name and the window controls, which stand in the middle of its height from now on. In
/// `full` screen they are not there. On macOS it lies below the title bar. Ask for it in every frame.
pub fn line(ctx: &mut Context, high: f32, full: bool) -> Rect {
    const MARGIN: f32 = 12.;
    let w = ctx.screen.width();
    if OWN_FRAME && !full {
        ctx.set(Id::new("window-line"), (ctx.frame, high));
        let left = if w < NAMED { MARK } else { NAME };
        return rect(left, 0., w - left - CONTROLS - 5., high);
    }
    rect(MARGIN, if full { 0. } else { top_inset(0.) }, w - 2. * MARGIN, high)
}
/// How high the line of the page is, if it has asked for one in this frame.
fn line_height(ctx: &mut Context) -> Option<f32> {
    let (frame, high): (u64, f32) = ctx.get(Id::new("window-line"));
    (frame == ctx.frame && high > 0.).then_some(high)
}
/// In this frame the strip does not move the window: something is open that closes with a press next to
/// it, so the page has to hear of one there.
pub fn hold(ctx: &mut Context) {
    ctx.set(Id::new("window-hold"), ctx.frame)
}
/// What is in the strip of this height and reacts to a press, from the left. The window moves by
/// everything else there.
fn taken(ctx: &mut Context, high: f32) -> Vec<Rect> {
    let w = ctx.screen.width();
    if ctx.get::<u64>(Id::new("window-hold")) == ctx.frame {
        return vec![rect(0., 0., w, high)];
    }
    let mut all = ctx.reacting(rect(0., 0., w, high));
    // What a dialog lays over the whole window does not keep that from being moved.
    all.retain(|r| r.width() < w - 1.);
    // The little room between two buttons is theirs too.
    all.iter_mut().for_each(|r| *r = r.expand(3.));
    all.sort_by(|a, b| a.left().total_cmp(&b.left()));
    all
}

// Native non-client hit tests run before press/move events can be batched
// by the frame limiter. No Rust pointers are retained by the window.
#[cfg(windows)]
pub fn native_frame(w: &Window, enabled: bool) {
    if let Ok(handle) = w.window_handle() {
        if let RawWindowHandle::Win32(raw) = handle.as_raw() {
            let hwnd = HWND(raw.hwnd.get() as _);
            unsafe {
                if enabled {
                    let _ = RemoveWindowSubclass(hwnd, Some(full_frame), 2);
                    let _ = SetWindowSubclass(hwnd, Some(test_frame), 1, 0);
                    // Windows 11 DWM rounds the borderless window corners.
                    let corner: i32 = 2; // DWMWCP_ROUND
                    let _ = DwmSetWindowAttribute(
                        hwnd.0 as isize,
                        33, // DWMWA_WINDOW_CORNER_PREFERENCE
                        (&corner as *const i32).cast(),
                        std::mem::size_of::<i32>() as u32,
                    );
                } else {
                    let _ = RemoveWindowSubclass(hwnd, Some(test_frame), 1);
                    let _ = SetWindowSubclass(hwnd, Some(full_frame), 2, 0);
                }
            }
        }
    }
}

/// The page reaches under a clear title bar, which the traffic lights share with an empty toolbar.
/// Full screen goes without the toolbar: there it would lie over the page.
#[cfg(target_os = "macos")]
pub fn native_frame(w: &Window, enabled: bool) {
    title_bar(w, true, enabled)
}

/// The controls of the mini player reach into the corners, so it keeps an ordinary title bar.
#[cfg(target_os = "macos")]
pub fn compact(w: &Window, on: bool) {
    title_bar(w, !on, !on)
}

#[cfg(not(target_os = "macos"))]
pub fn compact(_w: &Window, _on: bool) {}

#[cfg(target_os = "macos")]
fn title_bar(w: &Window, clear: bool, toolbar: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSTitlebarSeparatorStyle, NSToolbar, NSView, NSWindowStyleMask, NSWindowTitleVisibility,
        NSWindowToolbarStyle,
    };

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Ok(handle) = w.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(raw) = handle.as_raw() else {
        return;
    };
    let view = unsafe { &*raw.ns_view.as_ptr().cast::<NSView>() };
    let Some(window) = view.window() else {
        return;
    };
    let mask = window.styleMask();
    if mask.contains(NSWindowStyleMask::FullSizeContentView) != clear {
        window.setStyleMask(mask ^ NSWindowStyleMask::FullSizeContentView);
        // Without this the keyboard is dead until the next click.
        window.makeFirstResponder(Some(view));
    }
    window.setTitlebarAppearsTransparent(clear);
    let (title, line) = if clear {
        (NSWindowTitleVisibility::Hidden, NSTitlebarSeparatorStyle::None)
    } else {
        (NSWindowTitleVisibility::Visible, NSTitlebarSeparatorStyle::Automatic)
    };
    window.setTitleVisibility(title);
    window.setTitlebarSeparatorStyle(line);
    if window.toolbar().is_some() != toolbar {
        let empty = toolbar.then(|| NSToolbar::new(mtm));
        window.setToolbar(empty.as_deref());
    }
    window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn native_frame(_w: &Window, _enabled: bool) {}

/// winit keeps a maximized window inside the work area even in full screen, which leaves a black
/// strip as tall as the taskbar. In full screen the page takes the whole window.
#[cfg(windows)]
unsafe extern "system" fn full_frame(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(full_frame), id);
    }
    if msg == WM_NCCALCSIZE && wp.0 != 0 {
        return LRESULT(0);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Where the maximize button is, in pixels of the page.
#[cfg(windows)]
static MAXIMIZE: std::sync::Mutex<RECT> = std::sync::Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });

/// How high the strip that moves the window is, in points, and what of it is not for that, in pixels
/// of the page.
#[cfg(windows)]
static HIGH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(STRIP as u32);
#[cfg(windows)]
static TAKEN: std::sync::Mutex<Vec<RECT>> = std::sync::Mutex::new(Vec::new());

/// The pointer is on that button.
#[cfg(windows)]
static ON_MAXIMIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Windows 11 offers its snap layouts over what the hit test calls the maximize button. The pointer
/// is outside of the page there for Windows, so the page gets what happens on the button from here.
/// Returns the answer to a message that goes no further.
#[cfg(windows)]
unsafe fn maximize_button(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    use std::sync::atomic::Ordering::Relaxed;
    const WM_MOUSELEAVE: u32 = 0x2a3;
    let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
    let on = wp.0 == HTMAXBUTTON as usize;
    let leave = || {
        if ON_MAXIMIZE.swap(false, Relaxed) {
            DefSubclassProc(hwnd, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        }
    };
    match msg {
        WM_NCHITTEST => {
            let button = *MAXIMIZE.lock().unwrap_or_else(|e| e.into_inner());
            let hit = ScreenToClient(hwnd, &mut p).as_bool() && PtInRect(&button, p).as_bool();
            return hit.then_some(LRESULT(HTMAXBUTTON as isize));
        }
        WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK | WM_NCLBUTTONUP if on => {
            let _ = ScreenToClient(hwnd, &mut p);
            let at = LPARAM((p.y << 16 | p.x & 0xffff) as isize);
            // The left button is down in the message of a press.
            let (inner, keys) = match msg {
                WM_NCMOUSEMOVE => (WM_MOUSEMOVE, 0),
                WM_NCLBUTTONUP => (WM_LBUTTONUP, 0),
                _ => (WM_LBUTTONDOWN, 1),
            };
            let was = ON_MAXIMIZE.swap(true, Relaxed);
            DefSubclassProc(hwnd, inner, WPARAM(keys), at);
            if !was {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            // Windows would draw a button of its own for a press.
            return (msg != WM_NCMOUSEMOVE).then_some(LRESULT(0));
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => leave(),
        // The pointer has left the page for the button on it.
        WM_MOUSELEAVE if ON_MAXIMIZE.load(Relaxed) => return Some(LRESULT(0)),
        _ => {}
    }
    None
}

/// Whether a button of the page is at this place of the screen, within the strip.
#[cfg(windows)]
unsafe fn on_taken(hwnd: HWND, lp: LPARAM) -> bool {
    let mut p = POINT { x: lp.0 as i16 as i32, y: (lp.0 >> 16) as i16 as i32 };
    let taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    ScreenToClient(hwnd, &mut p).as_bool() && taken.iter().any(|r| PtInRect(r, p).as_bool())
}

#[cfg(windows)]
unsafe extern "system" fn test_frame(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(test_frame), id);
    }
    if let Some(answer) = maximize_button(hwnd, msg, wp, lp) {
        return answer;
    }
    if msg == WM_NCHITTEST {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.;
            let x = (lp.0 as i16 as i32 - r.left) as f32 / scale;
            let y = ((lp.0 >> 16) as i16 as i32 - r.top) as f32 / scale;
            let w = (r.right - r.left) as f32 / scale;
            let h = (r.bottom - r.top) as f32 / scale;
            if let Zone::Edge(d) = zone(vec2(x, y), vec2(w, h), IsZoomed(hwnd).as_bool()) {
                use ResizeDirection::*;
                return LRESULT(match d {
                    North => HTTOP,
                    South => HTBOTTOM,
                    West => HTLEFT,
                    East => HTRIGHT,
                    NorthWest => HTTOPLEFT,
                    NorthEast => HTTOPRIGHT,
                    SouthWest => HTBOTTOMLEFT,
                    SouthEast => HTBOTTOMRIGHT,
                } as isize);
            }
            let zoom = ZOOM.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.;
            let high = HIGH.load(std::sync::atomic::Ordering::Relaxed) as f32;
            if y < high * zoom && x < w - CONTROLS * zoom && !on_taken(hwnd, lp) {
                return LRESULT(HTCAPTION as isize);
            }
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// What the user asked the window to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Minimize,
    /// Maximize, or restore a maximized window.
    Maximize,
    Close,
    Move,
    Resize(ResizeDirection),
    Menu(Vec2),
}

/// What part of the window frame a point is on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Zone {
    Edge(ResizeDirection),
    Caption,
    Controls,
    Client,
}

/// Thickness of the edges that resize the window, and how far a corner
/// reaches along them.
const EDGE: f32 = 7.;
const CORNER: f32 = 16.;

fn zone(p: Vec2, size: Vec2, maximized: bool) -> Zone {
    use ResizeDirection::*;
    let (right, bottom) = (size.x - p.x, size.y - p.y);
    if !maximized && p.x.min(p.y).min(right).min(bottom) < EDGE {
        let (n, s) = (p.y < CORNER, bottom < CORNER);
        let (w, e) = (p.x < CORNER, right < CORNER);
        return Zone::Edge(match (n, s, w, e) {
            (true, _, true, _) => NorthWest,
            (true, _, _, true) => NorthEast,
            (_, true, true, _) => SouthWest,
            (_, true, _, true) => SouthEast,
            (true, ..) => North,
            (_, true, ..) => South,
            (_, _, true, _) => West,
            _ => East,
        });
    }
    match p.y < STRIP {
        true if right > CONTROLS => Zone::Caption,
        true => Zone::Controls,
        false => Zone::Client,
    }
}

fn resize_cursor(d: ResizeDirection) -> rust_glass::context::Cursor {
    use rust_glass::context::Cursor::*;
    use ResizeDirection::*;
    match d {
        East | West => ResizeHorizontal,
        North | South => ResizeVertical,
        NorthWest | SouthEast => ResizeNwSe,
        NorthEast | SouthWest => ResizeNeSw,
    }
}

/// Moving and resizing for a window without native hit tests.
fn frame(ui: &mut Ui, maximized: bool, high: f32) -> Option<Action> {
    let a = ui.ctx.screen;
    let size = vec2(a.width(), a.height());
    let id = ui.make_id("caption");
    // One handle in pieces, left and right of what the page has there.
    let end = size.x - CONTROLS;
    let (mut from, mut pieces) = (0f32, Vec::new());
    for r in taken(ui.ctx, high) {
        pieces.push((from, r.left().min(end)));
        from = from.max(r.right())
    }
    for (from, to) in pieces {
        ui.interact(id, Rect { min: vec2(from, 0.), max: vec2(to.max(from), high) }, Sense::Drag);
    }
    let bar = ui.interact(id, Rect { min: vec2(from, 0.), max: vec2(end.max(from), high) }, Sense::Drag);
    if bar.secondary_clicked {
        return bar.pointer.map(Action::Menu);
    }
    // The compositor takes the pointer once a move starts, so wait for the
    // pointer to leave the spot. That keeps double clicks working.
    let armed = id.with("armed");
    if bar.pressed {
        ui.ctx.set(armed, !bar.double_clicked);
        if bar.double_clicked {
            return Some(Action::Maximize);
        }
    }
    let from = ui.ctx.input.press_origin;
    if bar.held && bar.pointer.is_some_and(|p| (p - from).length() > 3.) && ui.ctx.get(armed) {
        ui.ctx.set(armed, false);
        return Some(Action::Move);
    }
    if maximized {
        return None;
    }
    let id = ui.make_id("edge");
    let mut action = None;
    for r in [
        rect(0., 0., size.x, EDGE),
        rect(0., size.y - EDGE, size.x, EDGE),
        rect(0., 0., EDGE, size.y),
        rect(size.x - EDGE, 0., EDGE, size.y),
    ] {
        let r = ui.interact(id, r, Sense::Drag);
        let Some(p) = r.pointer.filter(|_| r.hovered || r.pressed) else {
            continue;
        };
        if let Zone::Edge(d) = zone(if r.pressed { from } else { p }, size, false) {
            ui.ctx.cursor = resize_cursor(d);
            if r.pressed {
                action = Some(Action::Resize(d));
            }
        }
    }
    action
}

/// The place of a window button, from the left. `line` is the height of the line of the page.
fn button(screen: Rect, line: Option<f32>, n: usize) -> Rect {
    rect(screen.right() - 101. + n as f32 * 30., line.map_or(21., |h| h * 0.5) - 13., 30., 26.)
}

/// Title and window buttons. `native` leaves moving and resizing to the
/// system.
pub fn strip(ctx: &mut Context, maximized: bool, native: bool) -> Option<Action> {
    let (a, line) = (ctx.screen, line_height(ctx));
    let id = Id::new("chrome");
    // Above modal scrims, so an open dialog never traps the window.
    let layer = ctx.layer(id, Order::Popup);
    let mut ui = Ui::new(ctx, layer, id, a);
    let mut action = if native {
        None
    } else {
        frame(&mut ui, maximized, line.unwrap_or(STRIP))
    };
    // The mark with the name beside it.
    let mid = line.map_or(20., |h| h * 0.5);
    fourify_mark(&mut ui, vec2(29., mid), 16.);
    if line.is_none() || a.width() >= NAMED {
        text(&mut ui, rect(43., mid - 13., 100., 26.), "Fourify", 13., Weight::Bold, text_color());
    }
    let first = button(a, line, 0);
    let bar = rect(first.left() - 1., first.top(), 92., first.height());
    let over = ui.interact(ui.make_id("bar"), bar, Sense::Hover).hovered;
    let theme = css::active();
    let idle = theme.icon_color.unwrap_or_else(muted_color);
    let mut cells = Vec::with_capacity(3);
    for (n, (label, kind)) in [
        (tr("Minimize window"), Action::Minimize),
        (
            if maximized {
                tr("Restore window")
            } else {
                tr("Maximize window")
            },
            Action::Maximize,
        ),
        (tr("Close window"), Action::Close),
    ]
    .into_iter()
    .enumerate()
    {
        let b = button(a, line, n);
        let (r, h) = hit(&mut ui, n, b, label);
        let d = press(&mut ui, &r);
        if r.hovered {
            tooltip(ui.ctx, r.id, r.rect, label)
        }
        if r.clicked() {
            action = Some(kind)
        }
        cells.push((b, h, d, kind, r.hovered));
    }
    let lit = over || cells.iter().any(|c| c.4);
    let lit = ui
        .ctx
        .animate_bool(id.with("lit"), lit, Tuning::SNAP)
        .clamp(0., 1.);
    let square = ui
        .ctx
        .animate_bool(id.with("max"), maximized, Tuning::SNAP)
        .clamp(0., 1.);
    surface(&mut ui, bar, 13., lit);
    for (b, h, d, kind, _) in cells {
        let close = kind == Action::Close;
        let back = if close {
            Color::hex(0xff6b7d).fade(0.62)
        } else {
            theme
                .icon_hover_bg
                .unwrap_or_else(|| accent_color().fade(0.26))
        };
        let c = idle.lerp(text_color(), h.max(lit * 0.4));
        let m = b.center();
        let mut p = ui.painter();
        p.fill(
            b.shrink2(vec2(2., 3.)).shrink(1.5 * d),
            Corner::Capsule,
            back.fade((h * (1. + 0.3 * d)).min(1.)),
        );
        let z = 4.5 - 0.5 * d;
        match kind {
            Action::Minimize => p.line(m - vec2(z, 0.), m + vec2(z, 0.), 1.4, c),
            Action::Maximize => {
                // Restoring brings a second window out from behind.
                let z = z + 0.5 * square;
                let k = square * 1.3;
                let front = Rect::from_center_size(m + vec2(-k, k), Vec2::splat((z - k) * 2.));
                p.stroke(front, 2.4 - 0.6 * square, 1.4, c);
                if square > 0.01 {
                    let c = c.fade(square);
                    let (r, t) = (m.x + z, m.y - z);
                    let turn = std::f32::consts::FRAC_PI_2;
                    p.line(vec2(m.x - z + 3.4, t), vec2(r - 2.2, t), 1.4, c);
                    p.arc(vec2(r - 2.2, t + 2.2), 2.2, 1.4, -turn, turn, c, c);
                    p.line(vec2(r, t + 2.2), vec2(r, m.y + z - 3.4), 1.4, c);
                }
            }
            _ => {
                let z = z - 0.4;
                p.line(m - vec2(z, z), m + vec2(z, z), 1.4, c);
                p.line(m + vec2(-z, z), m + vec2(z, -z), 1.4, c);
            }
        }
    }
    action
}

/// The page has the place of the window controls to itself, as in the mini player.
pub fn no_controls() {
    #[cfg(windows)]
    {
        *MAXIMIZE.lock().unwrap_or_else(|e| e.into_inner()) = RECT::default();
        TAKEN.lock().unwrap_or_else(|e| e.into_inner()).clear();
        HIGH.store(STRIP as u32, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Draws the window controls and carries out what they ask for.
pub fn controls(ctx: &mut Context, w: &Window) {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let zoom = ctx.pixels_per_point / w.scale_factor() as f32;
        ZOOM.store((zoom * 100.).round() as u32, std::sync::atomic::Ordering::Relaxed);
    }
    if !OWN_FRAME || w.fullscreen().is_some() {
        no_controls();
        return;
    }
    #[cfg(windows)]
    {
        let (line, k) = (line_height(ctx), ctx.pixels_per_point);
        let px = |v: f32| (v * k).round() as i32;
        let area = |b: Rect| RECT { left: px(b.left()), top: px(b.top()), right: px(b.right()), bottom: px(b.bottom()) };
        *MAXIMIZE.lock().unwrap_or_else(|e| e.into_inner()) = area(button(ctx.screen, line, 1));
        let high = line.unwrap_or(STRIP);
        HIGH.store(high as u32, std::sync::atomic::Ordering::Relaxed);
        *TAKEN.lock().unwrap_or_else(|e| e.into_inner()) = taken(ctx, high).into_iter().map(area).collect();
    }
    let Some(action) = strip(ctx, w.is_maximized(), cfg!(windows)) else {
        return;
    };
    let result = match action {
        Action::Minimize => {
            w.set_minimized(true);
            Ok(())
        }
        Action::Maximize => {
            w.set_maximized(!w.is_maximized());
            Ok(())
        }
        Action::Close => {
            ctx.host_commands
                .push(rust_glass::context::HostCommand::Close);
            Ok(())
        }
        // The compositor keeps the release of a press that moves or resizes.
        Action::Move if ctx.hand_off_press() => w.drag_window(),
        Action::Resize(d) if ctx.hand_off_press() => w.drag_resize_window(d),
        Action::Move | Action::Resize(_) => Ok(()),
        Action::Menu(p) => {
            let p = p * ctx.pixels_per_point;
            w.show_window_menu(rust_glass::winit::dpi::PhysicalPosition::new(p.x, p.y));
            Ok(())
        }
    };
    if let Err(e) = result {
        eprintln!("window: {e}")
    }
}

/// The Fourify logo for the window, the taskbar and the tray, from `assets/fourify_logo_256.png`.
pub fn app_icon() -> rust_glass::WindowIcon {
    const SIZE: u32 = 64;
    let rgba = image::load_from_memory(LOGO_PNG)
        .map(|logo| {
            image::imageops::resize(&logo.into_rgba8(), SIZE, SIZE, image::imageops::FilterType::Lanczos3)
                .into_raw()
        })
        .unwrap_or_else(|_| vec![0; (SIZE * SIZE * 4) as usize]);
    rust_glass::WindowIcon {
        width: SIZE,
        height: SIZE,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_glass::{context::Cursor, headless::Headless, input::Event as E};
    use ResizeDirection::*;

    #[test]
    fn the_window_icon_is_the_bundled_logo() {
        if let Err(e) = image::load_from_memory(LOGO_PNG) {
            panic!("the bundled logo does not decode: {e}");
        }
        let icon = app_icon();
        assert_eq!((icon.width, icon.height, icon.rgba.len()), (64, 64, 64 * 64 * 4));
        let opaque = icon.rgba.chunks_exact(4).filter(|px| px[3] > 128).count();
        assert!(opaque > 64 * 64 / 4, "the logo covers a good part of the icon, not {opaque} pixels");
    }

    #[test]
    fn zones_cover_edges_corners_caption_and_controls() {
        let size = vec2(800., 600.);
        let at = |x, y| zone(vec2(x, y), size, false);
        for (x, y, d) in [
            (2., 300., West),
            (798., 300., East),
            (400., 3., North),
            (400., 598., South),
            (1., 1., NorthWest),
            // Corners reach along both edges.
            (12., 2., NorthWest),
            (2., 12., NorthWest),
            (799., 1., NorthEast),
            (3., 590., SouthWest),
            (795., 595., SouthEast),
            // Above the controls the edge still resizes.
            (750., 4., North),
        ] {
            assert_eq!(at(x, y), Zone::Edge(d), "{x} {y}");
        }
        assert_eq!(at(400., 20.), Zone::Caption);
        assert_eq!(at(694., 20.), Zone::Caption);
        assert_eq!(at(696., 20.), Zone::Controls);
        assert_eq!(at(785., 20.), Zone::Controls);
        assert_eq!(at(400., 36.), Zone::Client);
        assert_eq!(at(8., 300.), Zone::Client);
    }

    #[test]
    fn a_maximized_window_has_no_edges() {
        let size = vec2(800., 600.);
        assert_eq!(zone(vec2(0., 0.), size, true), Zone::Caption);
        assert_eq!(zone(vec2(799., 0.), size, true), Zone::Controls);
        assert_eq!(zone(vec2(0., 599.), size, true), Zone::Client);
    }

    /// Runs one frame of the strip without a GPU.
    fn frame_at(ctx: &mut Context, time: f64, maximized: bool, ev: &[E]) -> Option<Action> {
        ctx.begin_frame(vec2(800., 600.), 1., time, ev);
        let action = strip(ctx, maximized, false);
        if matches!(action, Some(Action::Move | Action::Resize(_))) {
            assert!(ctx.hand_off_press());
        }
        ctx.end_frame();
        action
    }

    #[test]
    fn caption_moves_once_and_leaves_no_press_behind() {
        let mut c = Context::new();
        let at = |x, y| E::PointerMoved(vec2(x, y));
        frame_at(&mut c, 0., false, &[]);
        assert_eq!(frame_at(&mut c, 1., false, &[at(300., 20.), E::PointerDown]), None);
        assert_eq!(frame_at(&mut c, 1.1, false, &[at(302., 20.)]), None);
        assert_eq!(frame_at(&mut c, 1.2, false, &[at(309., 22.)]), Some(Action::Move));
        // No release arrives: the compositor has it.
        assert!(!c.input.down && !c.any_active());
        assert_eq!(frame_at(&mut c, 1.3, false, &[at(330., 25.)]), None);
        frame_at(&mut c, 1.4, false, &[E::PointerLeft]);
        assert!(c.input.pointer.is_none());
        // The next click works as usual.
        frame_at(&mut c, 2., false, &[at(713., 20.)]);
        frame_at(&mut c, 2.1, false, &[E::PointerDown]);
        assert_eq!(frame_at(&mut c, 2.2, false, &[E::PointerUp]), Some(Action::Minimize));
    }

    #[test]
    fn caption_double_click_maximizes_without_a_move() {
        let mut c = Context::new();
        let at = |x, y| E::PointerMoved(vec2(x, y));
        frame_at(&mut c, 0., false, &[]);
        assert_eq!(frame_at(&mut c, 1., false, &[at(300., 20.), E::PointerDown]), None);
        frame_at(&mut c, 1.05, false, &[E::PointerUp]);
        assert_eq!(frame_at(&mut c, 1.2, false, &[E::PointerDown]), Some(Action::Maximize));
        assert_eq!(frame_at(&mut c, 1.25, true, &[at(320., 30.)]), None);
        frame_at(&mut c, 1.3, true, &[E::PointerUp]);
        assert_eq!(
            frame_at(&mut c, 2., true, &[E::SecondaryDown]),
            Some(Action::Menu(vec2(320., 30.)))
        );
    }

    #[test]
    fn edges_resize_on_press_unless_maximized() {
        let mut c = Context::new();
        let press = [E::PointerMoved(vec2(798., 598.)), E::PointerDown];
        frame_at(&mut c, 0., false, &[]);
        frame_at(&mut c, 0.5, false, &press[..1]);
        assert_eq!(c.cursor, Cursor::ResizeNwSe);
        assert_eq!(frame_at(&mut c, 1., false, &press), Some(Action::Resize(SouthEast)));
        assert!(!c.input.down && !c.any_active());
        let mut c = Context::new();
        frame_at(&mut c, 0., true, &[]);
        assert_eq!(frame_at(&mut c, 1., true, &press), None);
        assert_eq!(c.cursor, Cursor::Default);
    }

    #[test]
    fn a_widget_over_the_strip_wins() {
        let mut c = Context::new();
        for (t, ev) in [
            (0., vec![]),
            (1., vec![E::PointerMoved(vec2(300., 20.)), E::PointerDown]),
            (1.1, vec![E::PointerMoved(vec2(320., 20.))]),
        ] {
            c.begin_frame(vec2(800., 600.), 1., t, &ev);
            assert_eq!(strip(&mut c, false, false), None);
            let layer = c.layer(Id::new("menu"), Order::Popup);
            let r = rect(200., 10., 200., 200.);
            c.interact(Id::new("menu-item"), r, r, layer, Sense::Click);
            c.end_frame();
        }
        assert!(c.is_active(Id::new("menu-item")));
    }

    /// A frame of a window whose page has a line on top with one button in it. Returns what the window
    /// is asked for, and whether the button was clicked.
    fn line_at(c: &mut Context, width: f32, time: f64, ev: &[E]) -> (Option<Action>, bool) {
        c.begin_frame(vec2(width, 600.), 1., time, ev);
        let a = line(c, 52., false);
        let layer = c.layer(Id::new("bar"), Order::Bar);
        let clicked = c.interact(Id::new("button"), rect(a.left() + 200., 8., 36., 36.), Rect::EVERYTHING, layer, Sense::Click).clicked;
        let action = strip(c, false, false);
        if action == Some(Action::Move) {
            assert!(c.hand_off_press());
        }
        c.end_frame();
        (action, clicked)
    }

    #[test]
    fn the_line_of_the_page_shares_the_strip_with_the_window() {
        let at = |x, y| E::PointerMoved(vec2(x, y));
        for (width, left) in [(760., MARK), (1200., NAME)] {
            let mut c = Context::new();
            line_at(&mut c, width, 0., &[]);
            let x = left + 218.;
            // A press on the button is a click, even when the hand shakes a little.
            assert_eq!(line_at(&mut c, width, 1., &[at(x, 26.), E::PointerDown]), (None, false));
            assert_eq!(line_at(&mut c, width, 1.1, &[at(x + 8., 30.)]), (None, false));
            assert_eq!(line_at(&mut c, width, 1.2, &[E::PointerUp]), (None, true));
            // Everywhere else the line moves the window, all the way down.
            for (n, (x, y)) in [(left + 20., 48.), (left + 300., 26.), (20., 10.)].into_iter().enumerate() {
                let t = 2. + n as f64;
                assert_eq!(line_at(&mut c, width, t, &[at(x, y), E::PointerDown]), (None, false));
                assert_eq!(line_at(&mut c, width, t + 0.1, &[at(x + 9., y)]), (Some(Action::Move), false), "{width}: {x} {y}");
                line_at(&mut c, width, t + 0.2, &[E::PointerUp, E::PointerLeft]);
            }
            // The window controls are in the middle of its height, and next to it.
            let b = button(c.screen, Some(52.), 0);
            assert_eq!(b.center().y, 26.);
            line_at(&mut c, width, 6., &[at(b.center().x, 26.)]);
            line_at(&mut c, width, 6.1, &[E::PointerDown]);
            assert_eq!(line_at(&mut c, width, 6.2, &[E::PointerUp]).0, Some(Action::Minimize));
            c.begin_frame(vec2(width, 600.), 1., 7., &[]);
            let a = line(&mut c, 52., false);
            assert!(a.left() == left && a.right() < b.left() && a.height() == 52., "{a:?}");
            assert!(line(&mut c, 52., true).right() > b.right(), "in full screen all of it is for the page");
            c.end_frame();
        }
    }
    #[test]
    fn a_dialog_over_the_window_does_not_hold_it() {
        let mut c = Context::new();
        c.begin_frame(vec2(800., 600.), 1., 0., &[]);
        let layer = c.layer(Id::new("dialog"), Order::Modal);
        c.interact(Id::new("scrim"), rect(0., 0., 800., 600.), Rect::EVERYTHING, layer, Sense::Click);
        assert!(taken(&mut c, 52.).is_empty());
        c.interact(Id::new("late"), rect(300., 20., 40., 40.), Rect::EVERYTHING, layer, Sense::Click);
        c.interact(Id::new("early"), rect(100., 20., 40., 40.), Rect::EVERYTHING, layer, Sense::Click);
        c.interact(Id::new("below"), rect(200., 80., 40., 40.), Rect::EVERYTHING, layer, Sense::Click);
        assert_eq!(taken(&mut c, 52.), [rect(97., 17., 46., 38.), rect(297., 17., 46., 38.)]);
        // A menu does, until the press that closes it.
        hold(&mut c);
        assert_eq!(taken(&mut c, 52.), [rect(0., 0., 800., 52.)]);
        c.end_frame();
        c.begin_frame(vec2(800., 600.), 1., 1., &[]);
        assert!(taken(&mut c, 52.).is_empty());
        c.end_frame();
    }

    /// Only fails where a taskbar or a dock takes room from the work area.
    #[cfg(windows)]
    #[test]
    #[ignore = "opens a temporary full screen Windows window, needs a run of its own"]
    fn full_screen_covers_the_monitor_from_a_maximized_window() {
        use rust_glass::winit::{
            event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
        };
        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        let attrs = Window::default_attributes()
            .with_title("Fourify full screen test")
            .with_decorations(false);
        #[allow(deprecated)]
        let w = event_loop.create_window(attrs).unwrap();
        native_frame(&w, true);
        for maximized in [false, true] {
            w.set_maximized(maximized);
            let before = w.inner_size();
            native_frame(&w, false);
            w.set_fullscreen(Some(Fullscreen::Borderless(None)));
            assert_eq!(w.inner_size(), w.current_monitor().unwrap().size(), "maximized: {maximized}");
            native_frame(&w, true);
            w.set_fullscreen(None);
            assert_eq!((w.inner_size(), w.is_maximized()), (before, maximized));
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "opens a temporary Windows window, needs a run of its own"]
    fn a_window_started_minimized_can_be_restored_maximized_and_hidden() {
        use rust_glass::winit::{
            event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, IsIconic, IsWindowVisible, SendMessageW, SC_RESTORE, WM_SYSCOMMAND,
        };
        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        let attrs = Window::default_attributes()
            .with_title("Fourify start test")
            .with_visible(false)
            .with_decorations(false);
        #[allow(deprecated)]
        let w = event_loop.create_window(attrs).unwrap();
        native_frame(&w, true);
        let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else { unreachable!() };
        let hwnd = HWND(raw.hwnd.get() as _);
        let state = || unsafe { (IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool(), IsZoomed(hwnd).as_bool()) };

        show_minimized(&w);
        assert_eq!(state(), (true, true, false));
        assert_ne!(unsafe { GetForegroundWindow() }, hwnd, "it does not take the focus");
        // As a click on the taskbar does.
        unsafe { SendMessageW(hwnd, WM_SYSCOMMAND, Some(WPARAM(SC_RESTORE as usize)), None) };
        assert_eq!(state(), (true, false, false));
        w.set_maximized(true);
        assert_eq!(state(), (true, false, true));
        w.set_visible(false);
        assert!(!state().0, "closed to the tray");
        w.set_visible(true);
        assert_eq!(state(), (true, false, true));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "opens a temporary Windows window, needs a run of its own"]
    fn windows_knows_the_maximize_button() {
        use rust_glass::winit::{
            event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
        };
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        #[allow(deprecated)]
        let w = event_loop
            .create_window(Window::default_attributes().with_title("Fourify button test").with_decorations(false))
            .unwrap();
        native_frame(&w, true);
        let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else { unreachable!() };
        let hwnd = HWND(raw.hwnd.get() as _);
        let mut ctx = Context::new();
        for maximized in [false, true] {
            w.set_maximized(maximized);
            let (size, scale) = (w.inner_size(), w.scale_factor() as f32);
            ctx.begin_frame(vec2(size.width as f32 / scale, size.height as f32 / scale), scale, 0., &[]);
            controls(&mut ctx, &w);
            ctx.end_frame();
            let hit = |n: usize| unsafe {
                let c = button(ctx.screen, None, n).center() * scale;
                let mut p = POINT { x: c.x as i32, y: c.y as i32 };
                assert!(ClientToScreen(hwnd, &mut p).as_bool());
                let at = LPARAM((p.y << 16 | p.x & 0xffff) as isize);
                SendMessageW(hwnd, WM_NCHITTEST, None, Some(at)).0 as u32
            };
            assert_eq!([hit(0), hit(1), hit(2)], [HTCLIENT, HTMAXBUTTON, HTCLIENT], "maximized: {maximized}");
            no_controls();
            assert_eq!(hit(1), HTCLIENT);
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "creates a hidden Windows window, needs a run of its own"]
    fn windows_leaves_the_buttons_of_the_line_to_the_page() {
        use rust_glass::winit::{
            dpi::LogicalSize, event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows,
        };
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        let event_loop = EventLoop::builder().with_any_thread(true).build().unwrap();
        #[allow(deprecated)]
        let w = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("Fourify line test")
                    .with_visible(false)
                    .with_decorations(false)
                    .with_inner_size(LogicalSize::new(1000., 600.)),
            )
            .unwrap();
        native_frame(&w, true);
        let RawWindowHandle::Win32(raw) = w.window_handle().unwrap().as_raw() else { unreachable!() };
        let hwnd = HWND(raw.hwnd.get() as _);
        // As with a larger interface: a point of the page is more than one of Windows.
        for zoom in [1., 1.2] {
            let (size, scale) = (w.inner_size(), w.scale_factor() as f32 * zoom);
            let mut ctx = Context::new();
            ctx.begin_frame(vec2(size.width as f32 / scale, size.height as f32 / scale), scale, 0., &[]);
            let a = line(&mut ctx, 64., false);
            let layer = ctx.layer(Id::new("bar"), Order::Bar);
            let b = rect(a.left() + 100., 14., 36., 36.);
            ctx.interact(Id::new("button"), b, Rect::EVERYTHING, layer, Sense::Click);
            let close = button(ctx.screen, Some(64.), 2).center();
            controls(&mut ctx, &w);
            ctx.end_frame();
            let hit = |p: Vec2| unsafe {
                let p = p * scale;
                let mut p = POINT { x: p.x as i32, y: p.y as i32 };
                assert!(ClientToScreen(hwnd, &mut p).as_bool());
                let at = LPARAM((p.y << 16 | p.x & 0xffff) as isize);
                SendMessageW(hwnd, WM_NCHITTEST, None, Some(at)).0 as u32
            };
            assert_eq!([hit(b.center()), hit(close)], [HTCLIENT; 2], "{zoom}");
            for p in [vec2(b.right() + 20., 30.), vec2(b.left() - 30., 60.), vec2(30., 20.)] {
                assert_eq!(hit(p), HTCAPTION, "{zoom}: {p:?}");
            }
            assert_eq!(hit(vec2(300., 70.)), HTCLIENT, "{zoom}: the page begins there");
            no_controls();
            assert_eq!([hit(b.center()), hit(vec2(b.center().x, 40.))], [HTCAPTION, HTCLIENT], "{zoom}: the strip alone");
        }
    }

    struct Demo(ImageId, bool);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.0, 0x8056fa);
            strip(ctx, self.1, false);
        }
    }

    #[test]
    #[ignore = "renders the window controls on a GPU"]
    fn control_shots() {
        let Some(dir) = std::env::var_os("RUSTIFY_SETUP_SHOTS").map(PathBuf::from) else {
            return;
        };
        let mut host = Headless::new(1520, 240, 2.).unwrap();
        host.ctx.theme.dark = true;
        host.ctx.theme.focus_ring = false;
        let mut app = Demo(glow(&mut host.ctx), false);
        let mut shot = |maximized: bool, at: Option<Vec2>, down: bool, name: &str| {
            app.1 = maximized;
            host.step(&mut app, 0.02, &[E::PointerUp, at.map_or(E::PointerLeft, E::PointerMoved)]);
            host.settle(&mut app, 1.);
            if down {
                host.step(&mut app, 0.02, &[E::PointerDown]);
                host.settle(&mut app, 0.5);
            }
            let img = image::RgbaImage::from_raw(1520, 240, host.pixels()).unwrap();
            if name == "normal" {
                img.save(dir.join("strip.png")).unwrap();
            }
            image::imageops::crop_imm(&img, 1220, 0, 300, 150)
                .to_image()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        };
        shot(false, None, false, "normal");
        shot(true, None, false, "maximized");
        shot(false, Some(vec2(674., 21.)), false, "hover-minimize");
        shot(false, Some(vec2(704., 21.)), false, "hover-maximize");
        shot(true, Some(vec2(704., 21.)), false, "hover-restore");
        shot(false, Some(vec2(734., 21.)), false, "hover-close");
        shot(false, Some(vec2(734., 21.)), true, "press-close");
    }
}
