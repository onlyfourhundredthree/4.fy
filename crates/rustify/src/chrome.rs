use super::*;
use rust_glass::winit::window::ResizeDirection;

/// Height of the strip that moves the window, in points.
const STRIP: f32 = 36.;
/// Width kept free for the window controls at the right end of the strip.
const CONTROLS: f32 = 105.;
pub const OWN_FRAME: bool = !cfg!(target_os = "macos");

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
            if y < STRIP * zoom && x < w - CONTROLS * zoom {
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
fn frame(ui: &mut Ui, maximized: bool) -> Option<Action> {
    let a = ui.ctx.screen;
    let size = vec2(a.width(), a.height());
    let id = ui.make_id("caption");
    let bar = ui.interact(id, rect(0., 0., size.x - CONTROLS, STRIP), Sense::Drag);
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

/// The place of a window button, from the left.
fn button(screen: Rect, n: usize) -> Rect {
    rect(screen.right() - 101. + n as f32 * 30., 8., 30., 26.)
}

/// Title and window buttons. `native` leaves moving and resizing to the
/// system.
pub fn strip(ctx: &mut Context, maximized: bool, native: bool) -> Option<Action> {
    let a = ctx.screen;
    let id = Id::new("chrome");
    // Above modal scrims, so an open dialog never traps the window.
    let layer = ctx.layer(id, Order::Popup);
    let mut ui = Ui::new(ctx, layer, id, a);
    let mut action = if native {
        None
    } else {
        frame(&mut ui, maximized)
    };
    // The mark with the name beside it.
    fourify_mark(&mut ui.painter(), vec2(29., 20.), 16.);
    text(
        &mut ui,
        rect(43., 7., 100., 26.),
        "Fourify",
        13.,
        Weight::Bold,
        text_color(),
    );
    let bar = rect(a.right() - 102., 8., 92., 26.);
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
        let b = button(a, n);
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
        let (b, k) = (button(ctx.screen, 1), ctx.pixels_per_point);
        let px = |v: f32| (v * k).round() as i32;
        *MAXIMIZE.lock().unwrap_or_else(|e| e.into_inner()) =
            RECT { left: px(b.left()), top: px(b.top()), right: px(b.right()), bottom: px(b.bottom()) };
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

/// The Fourify mark for the window, the taskbar and the tray: a rounded square from bright red
/// to deep crimson, a white "4" and a gold dot. Same geometry as `assets/fourify_logo.svg`,
/// on its 512 grid, smoothed with 4×4 samples per pixel.
pub fn app_icon() -> rust_glass::WindowIcon {
    const SIZE: usize = 64;
    const SAMPLES: usize = 4;
    fn segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let (px, py, bx, by) = (p.0 - a.0, p.1 - a.1, b.0 - a.0, b.1 - a.1);
        let t = ((px * bx + py * by) / (bx * bx + by * by)).clamp(0., 1.);
        (px - bx * t).hypot(py - by * t)
    }
    fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
    }
    let (bright, red, crimson) = ([255., 77., 77.], [225., 29., 46.], [139., 10., 26.]);
    let (white, amber) = ([255.; 3], [251., 191., 36.]);
    let unit = 512. / SIZE as f32;
    let step = 1. / SAMPLES as f32;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (mut sum, mut hits) = ([0f32; 3], 0usize);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let p = (
                        (x as f32 + (sx as f32 + 0.5) * step) * unit,
                        (y as f32 + (sy as f32 + 0.5) * step) * unit,
                    );
                    // The rounded square: 512 wide, corners of 116.
                    let (qx, qy) = ((p.0 - 256.).abs() - 140., (p.1 - 256.).abs() - 140.);
                    if qx.max(0.).hypot(qy.max(0.)) + qx.max(qy).min(0.) > 116. {
                        continue;
                    }
                    let t = (p.0 + p.1) / 1024.;
                    let mut c = if t < 0.55 {
                        mix(bright, red, t / 0.55)
                    } else {
                        mix(red, crimson, (t - 0.55) / 0.45)
                    };
                    if (8. ..256.).contains(&p.1) {
                        c = mix(c, white, 0.22 * (1. - (p.1 - 8.) / 248.));
                    }
                    let four = segment(p, (300., 128.), (136., 312.))
                        .min(segment(p, (136., 312.), (372., 312.)))
                        .min(segment(p, (300., 128.), (300., 392.)));
                    if four <= 32. {
                        c = white
                    } else if (p.0 - 406.).hypot(p.1 - 392.) <= 33. {
                        c = amber
                    }
                    for i in 0..3 {
                        sum[i] += c[i]
                    }
                    hits += 1;
                }
            }
            let n = hits.max(1) as f32;
            let alpha = hits as f32 / (SAMPLES * SAMPLES) as f32;
            rgba.extend_from_slice(&[
                (sum[0] / n).round() as u8,
                (sum[1] / n).round() as u8,
                (sum[2] / n).round() as u8,
                (alpha * 255.).round() as u8,
            ]);
        }
    }
    rust_glass::WindowIcon {
        width: SIZE as u32,
        height: SIZE as u32,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_glass::{context::Cursor, headless::Headless, input::Event as E};
    use ResizeDirection::*;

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
                let c = button(ctx.screen, n).center() * scale;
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
