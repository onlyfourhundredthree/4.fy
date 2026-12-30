//! Window host: event loop, surface, clipboard, input method and the bridge
//! to screen readers. Draws only when something changes; an idle window uses
//! no CPU or GPU time.

use std::collections::VecDeque;
use std::io::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, KeyCode, NamedKey, PhysicalKey};
use winit::window::Theme as WinitTheme;
use winit::window::{CursorIcon, Window, WindowId};

use crate::clipboard::Clipboard;
use crate::color::Color;
use crate::context::{Context, Cursor, HostCommand, Waker};
use crate::geometry::{Rect, Vec2, vec2};
pub use crate::gpu::{FrameStats, Quality};
use crate::gpu::{Gpu, Renderer};
use crate::input::{Event, Key, Modifiers};

/// Timings of recent frames, passed to [`App::update`].
///
/// `ui_ms`, `encode_ms`, `interval_ms` and `gpu.gpu_ms` are smoothed over
/// many frames, which suits a readout. To find a hitch, look at [`Self::last`]
/// and [`Self::peak`], or set the environment variable `RUST_GLASS_TRACE` to a
/// file name to have every frame written there.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameInfo {
    /// Time spent in UI code and building the draw list, in milliseconds.
    pub ui_ms: f32,
    /// Time spent sending the frame to the GPU, in milliseconds.
    pub encode_ms: f32,
    /// What the renderer did.
    pub gpu: FrameStats,
    /// Time between frames while animating, in milliseconds.
    pub interval_ms: f32,
    /// The last frame, not smoothed.
    pub last: FrameTimes,
    /// The slowest values of the frames in the last two seconds.
    pub peak: FrameTimes,
    /// How many frames were drawn in the last two seconds.
    pub frames: u32,
    /// The pixels the last frame was drawn with, fewer than those of the window below an
    /// [`App::render_scale`] of 1.
    pub drawn: (u32, u32),
}

/// Timings of one frame, or the largest of several. See [`FrameInfo`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameTimes {
    /// Time in UI code and building the draw list, in milliseconds.
    pub ui_ms: f32,
    /// Time sending the frame to the GPU, in milliseconds.
    pub encode_ms: f32,
    /// GPU time in milliseconds, where the GPU can measure it. The GPU
    /// reports it a frame or two late.
    pub gpu_ms: Option<f32>,
    /// Time since the frame before, in milliseconds. 0 after an idle gap.
    pub interval_ms: f32,
    /// How often the UI code ran for the frame: once, and again for each layout that sizes
    /// guessed in the run before changed.
    pub runs: u32,
}

impl FrameTimes {
    fn max(self, o: FrameTimes) -> FrameTimes {
        FrameTimes {
            ui_ms: self.ui_ms.max(o.ui_ms),
            encode_ms: self.encode_ms.max(o.encode_ms),
            gpu_ms: match (self.gpu_ms, o.gpu_ms) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            },
            interval_ms: self.interval_ms.max(o.interval_ms),
            runs: self.runs.max(o.runs),
        }
    }
}

/// The largest timings of the last two seconds.
#[derive(Default)]
pub(crate) struct Peaks(VecDeque<(f64, FrameTimes)>);

impl Peaks {
    /// Takes a frame. Returns the largest timings of the last two seconds and how many frames
    /// there were.
    pub(crate) fn add(&mut self, time: f64, t: FrameTimes) -> (FrameTimes, u32) {
        self.0.push_back((time, t));
        while self.0.front().is_some_and(|(at, _)| time - at > 2.0) {
            self.0.pop_front();
        }
        (self.0.iter().fold(FrameTimes::default(), |m, (_, t)| m.max(*t)), self.0.len() as u32)
    }
}

/// Your application. [`run`] calls it to draw each frame.
pub trait App {
    /// Use native window frames unless the application draws its own.
    fn decorations(&self) -> bool { true }
    /// Corner radius of the window in points, for an application that draws its
    /// own frame. Corners stay square when maximized, in full screen and where
    /// the surface cannot be transparent. Read when the window is created.
    fn corner_radius(&self) -> f32 { 0.0 }
    /// Minimum time between scheduled frames. None allows display refresh rate. Android is asked
    /// to run the screen at this rate while the app is in front, where it can.
    fn frame_limit(&self) -> Option<Duration> { None }
    /// How much larger than usual the interface is drawn. It stops where the window
    /// would have less room than [`Options::min_size`].
    fn zoom(&self) -> f32 { 1.0 }
    /// The part of the pixels of the window that frames are drawn with, in each direction: from
    /// 0.25 to 1. Below 1 the GPU fills fewer pixels and the frame is stretched over the window,
    /// a little softer. Sizes in points stay, and [`Context::pixels_per_point`] is that much
    /// smaller. For screens with more pixels than their GPU fills in time, as on many phones.
    /// The software renderer always draws them all.
    fn render_scale(&self) -> f32 { 1.0 }
    /// Opt in to servicing background work without drawing a minimized window.
    fn minimized_interval(&self) -> Option<Duration> { None }
    /// Service non-visual work at the interval requested above.
    fn minimized_update(&mut self) {}
    /// The window has been hidden or minimized for [`RELEASE_AFTER`], while
    /// [`Self::minimized_interval`] is set. Remove the images that can be loaded again with
    /// [`Context::remove_image`]: they are freed on the GPU at once, with the targets frames are
    /// drawn with and the buffers of the window. The first frame after the window is back makes
    /// those again.
    fn release_images(&mut self, _ctx: &mut Context) {}
    /// Retain the host window when native integration needs a live window handle.
    /// Called again when a window that Wayland had to destroy to hide it is back.
    fn host_window(&mut self, window: Arc<Window>) { self.window_created(&window); }
    /// The window is about to be destroyed, because Wayland cannot hide one or the app
    /// ends there. Drop every handle from [`Self::host_window`], or it stays open.
    fn window_dropped(&mut self) {}
    /// A [`Waker`] was used. Runs at once, also while the window is hidden or gets no frames.
    fn woken(&mut self, _ctx: &mut Context) {}
    /// Called last, when the window is gone. Slow goodbyes belong here.
    fn closed(&mut self) {}
    /// Called once, before the first frame. Load images here.
    fn setup(&mut self, _ctx: &mut Context) {}
    /// Describes the whole interface for this frame. Runs only when something
    /// changed or an animation is running.
    fn update(&mut self, ctx: &mut Context, info: &FrameInfo);
    /// Called when a file is dropped on the window.
    fn file_dropped(&mut self, _ctx: &mut Context, _path: &std::path::Path) {}
    /// Called when the user closes the window. Return `false` to keep the
    /// app running, for example after hiding the window with
    /// [`Context::hide_window`] to keep it in the tray.
    fn close_requested(&mut self, _ctx: &mut Context) -> bool {
        true
    }
    /// Called once with the window, after it is created and before it is
    /// shown. It gives the platform handle for calls rust-glass does not make
    /// itself, through `winit::raw_window_handle::HasWindowHandle`.
    fn window_created(&mut self, _window: &winit::window::Window) {}
}

/// An image for the window and the task bar, in RGBA order with 8 bits per
/// channel.
#[derive(Clone, Debug)]
pub struct WindowIcon {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels, row by row.
    pub rgba: Vec<u8>,
}

/// Settings of the window opened by [`run`].
#[derive(Clone, Debug)]
pub struct Options {
    /// Window title.
    pub title: String,
    /// Wayland app id and X11 window class: the name of the `.desktop` file.
    pub app_id: String,
    /// Initial size in points. The window is made smaller if the screen is.
    pub size: (f32, f32),
    /// Smallest size in points.
    pub min_size: (f32, f32),
    /// Wait for the display refresh before showing a frame.
    pub vsync: bool,
    /// Prefer the integrated GPU on machines with two. With `false` the system
    /// chooses. That is the default on Windows, where the first GPU is usually
    /// the one driving the main display and Settings > Display > Graphics can
    /// change it per app.
    pub low_power: bool,
    /// Show the window once the first frame is ready. With `false` the app
    /// starts hidden and shows it with [`Context::show_window`].
    pub visible: bool,
    /// With [`Self::visible`] `false`: how long after the start the GPU is set up, on a thread of
    /// its own at a low priority, so that an app that starts with the system leaves the system
    /// to start first. The window is there meanwhile, and showing it sets the GPU up at once.
    /// With `None`, and on systems other than Windows, it is set up before the window is there.
    pub gpu_delay: Option<Duration>,
    /// Icon of the window and the task bar. Windows and X11 only.
    pub icon: Option<WindowIcon>,
    /// The title bar follows [`Theme::dark`](crate::Theme::dark): a dark
    /// title bar on a dark theme.
    pub title_bar_follows_theme: bool,
    /// Title bar background for the light and the dark theme. Windows 11
    /// only; elsewhere the system draws the title bar.
    pub title_bar_colors: Option<[Color; 2]>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            title: "rust-glass".into(),
            app_id: String::new(),
            size: (1180.0, 780.0),
            min_size: (480.0, 360.0),
            vsync: true,
            low_power: !cfg!(windows),
            visible: true,
            gpu_delay: None,
            icon: None,
            title_bar_follows_theme: true,
            title_bar_colors: None,
        }
    }
}

/// Events sent to the event loop from other threads.
#[derive(Debug)]
pub(crate) enum HostEvent {
    Access(accesskit_winit::Event),
    Wake,
}

impl From<accesskit_winit::Event> for HostEvent {
    fn from(e: accesskit_winit::Event) -> Self {
        HostEvent::Access(e)
    }
}

/// Writes frames to the file named by `RUST_GLASS_TRACE`.
struct Trace {
    out: std::io::BufWriter<std::fs::File>,
    /// First input since the last frame, and what it was.
    input: Option<(Instant, &'static str)>,
}

impl Trace {
    fn open() -> Option<Self> {
        let path = std::env::var_os("RUST_GLASS_TRACE")?;
        match std::fs::File::create(&path) {
            Ok(f) => Some(Trace { out: std::io::BufWriter::new(f), input: None }),
            Err(e) => {
                log::warn!("cannot write the trace to {}: {e}", path.to_string_lossy());
                None
            }
        }
    }
}

/// Runs one frame of UI code, again when sizes were guessed. Returns how often it ran.
pub(crate) fn run_ui(
    ctx: &mut Context,
    app: &mut dyn App,
    info: &FrameInfo,
    size: crate::geometry::Vec2,
    ppp: f32,
    time: f64,
    events: &[Event],
) -> u32 {
    ctx.begin_frame(size, ppp, time, events);
    app.update(ctx, info);
    ctx.end_frame();
    let mut tries = 0;
    while ctx.wants_relayout() && tries < 3 {
        tries += 1;
        ctx.begin_frame(size, ppp, time, &[]);
        app.update(ctx, info);
        ctx.end_frame();
    }
    if ctx.wants_relayout() {
        ctx.request_repaint();
    }
    1 + tries
}

struct Live {
    window: Arc<Window>,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Option<Renderer>,
    raster: Option<crate::raster::Raster>,
    /// Radius of the window corners in points, 0 for a surface without alpha.
    corner: f32,
    cursor: Cursor,
    access: accesskit_winit::Adapter,
    /// [`Context::access_fingerprint`] of the last tree AccessKit took, which then needs no other.
    access_sent: Option<u64>,
    /// Caret rectangle given to the input method, `None` while no field has focus.
    ime: Option<Rect>,
    /// The surface shows the last frame the renderer drew. One that was configured since does
    /// not, and the next frame goes to it whether it changed or not.
    shown: bool,
}

/// A window whose GPU is set up on another thread meanwhile, see [`Options::gpu_delay`].
#[cfg_attr(not(windows), allow(dead_code))]
struct Bare {
    window: Arc<Window>,
    access: accesskit_winit::Adapter,
    /// Tells the thread to set it up now rather than after the delay.
    now: std::sync::mpsc::Sender<()>,
    ready: std::sync::mpsc::Receiver<Result<Prepared, String>>,
}

/// What a window draws with, but the window itself. It is made on any thread: nothing in it
/// waits for the thread of the window, which may be waiting for it.
struct Prepared {
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    caps: wgpu::SurfaceCapabilities,
    format: wgpu::TextureFormat,
    software: bool,
    renderer: Option<Renderer>,
}

/// The window to make a surface for on another thread. winit gives its handle out only on the
/// thread of the window, but a surface made with it needs that thread only when it is configured,
/// which [`Host::assemble`] does there. Holds the window, so that it outlives the surface.
#[cfg(windows)]
#[derive(Clone)]
struct Handles {
    _window: Arc<Window>,
    hwnd: winit::raw_window_handle::Win32WindowHandle,
}

#[cfg(windows)]
impl Handles {
    /// On the thread of the window.
    fn of(window: Arc<Window>) -> Result<Self, String> {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(hwnd) => Ok(Self { _window: window, hwnd }),
            _ => Err("the window has no Win32 handle".into()),
        }
    }
}

#[cfg(windows)]
impl winit::raw_window_handle::HasWindowHandle for Handles {
    fn window_handle(
        &self,
    ) -> Result<winit::raw_window_handle::WindowHandle<'_>, winit::raw_window_handle::HandleError> {
        let raw = winit::raw_window_handle::RawWindowHandle::Win32(self.hwnd);
        // SAFETY: the window is there as long as `self` is.
        Ok(unsafe { winit::raw_window_handle::WindowHandle::borrow_raw(raw) })
    }
}

#[cfg(windows)]
impl winit::raw_window_handle::HasDisplayHandle for Handles {
    fn display_handle(
        &self,
    ) -> Result<winit::raw_window_handle::DisplayHandle<'_>, winit::raw_window_handle::HandleError> {
        Ok(winit::raw_window_handle::DisplayHandle::windows())
    }
}

fn prepare<W: wgpu::DisplayAndWindowHandle + Clone + 'static>(window: W, low_power: bool) -> Result<Prepared, String> {
    let open = |instance: wgpu::Instance, software: bool| {
        let surface = instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
        let gpu = if software {
            Gpu::new_software(instance, Some(&surface), low_power)?
        } else {
            Gpu::new(instance, Some(&surface), low_power)?
        };
        Ok::<_, String>((gpu, surface))
    };
    // Prefer the native DX12 stack on Windows, then Vulkan, then WARP.
    // Some third-party Vulkan drivers crash while creating the device even
    // though DX12 works, so DX12 is the safer default.
    let (gpu, surface) = if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
        let dx = open(Gpu::instance_for(wgpu::Backends::DX12), false);
        match dx {
            Ok((gpu, surface)) if gpu.adapter.get_info().device_type != wgpu::DeviceType::Cpu => {
                (gpu, surface)
            }
            dx_soft => {
                let vk = open(Gpu::instance_for(wgpu::Backends::VULKAN), false);
                match vk {
                    Ok((gpu, surface))
                        if gpu.adapter.get_info().device_type != wgpu::DeviceType::Cpu =>
                    {
                        (gpu, surface)
                    }
                    vk_soft => dx_soft
                        .ok()
                        .or(vk_soft.ok())
                        .or_else(|| open(Gpu::instance_for(wgpu::Backends::DX12), true).ok())
                        .or_else(|| open(Gpu::instance_for(wgpu::Backends::VULKAN), true).ok())
                        .ok_or_else(|| {
                            "no usable Windows graphics adapter (DX12/Vulkan/WARP failed)"
                                .to_string()
                        })?,
                }
            }
        }
    } else {
        match open(Gpu::instance(), false) {
            Ok(gpu) => gpu,
            Err(_) => open(Gpu::instance(), true)?,
        }
    };
    let info = gpu.adapter.get_info();
    let software = info.device_type == wgpu::DeviceType::Cpu || info.name.contains("Microsoft Basic Render");
    let caps = surface.get_capabilities(&gpu.adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| matches!(f, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm))
        .unwrap_or(caps.formats[0]);
    let cpu = cfg!(windows) && software;
    let renderer = (!cpu).then(|| Renderer::new(&gpu, format));
    Ok(Prepared { gpu, surface, caps, format, software, renderer })
}

/// What outlives a destroyed window, so that images and glyphs are still there in the next one.
struct Parked {
    gpu: Gpu,
    config: wgpu::SurfaceConfiguration,
    renderer: Option<Renderer>,
    maximized: bool,
    fullscreen: bool,
}

fn round_corners(window: &Window, caps: &wgpu::SurfaceCapabilities, config: &mut wgpu::SurfaceConfiguration, radius: f32) -> f32 {
    if radius <= 0.0 {
        return 0.0;
    }
    if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
        config.alpha_mode = wgpu::CompositeAlphaMode::PreMultiplied;
        return radius;
    }
    config.alpha_mode = wgpu::CompositeAlphaMode::Auto;
    window.set_transparent(false);
    0.0
}

/// Wayland has no way to hide a window.
fn hides_by_closing(_el: &ActiveEventLoop) -> bool {
    #[cfg(target_os = "linux")]
    return winit::platform::wayland::ActiveEventLoopExtWayland::is_wayland(_el);
    #[cfg(not(target_os = "linux"))]
    false
}

/// Ends what a destroyed window was in the middle of, so that it does not go on in the next one.
fn abandoned_input() -> Vec<Event> {
    vec![Event::Focus(false), Event::PointerLeft, Event::Modifiers(Modifiers::default()), Event::Preedit(String::new(), None)]
}

#[test]
fn a_press_does_not_outlive_its_window() {
    let mut input = crate::input::Input::new();
    let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
    input.begin(&[Event::PointerMoved(vec2(9.0, 9.0)), Event::PointerDown, Event::Modifiers(ctrl)], 0.0);
    assert!(input.down);
    input.begin(&abandoned_input(), 1.0);
    assert!(!input.down && input.pointer.is_none(), "the release must not click what was under the pointer");
    assert_eq!(input.modifiers, Modifiers::default());
}

/// How long one frame spends sending images to the GPU before it leaves the rest to the next.
const UPLOAD_BUDGET: Duration = Duration::from_millis(3);

/// Shortest time between frames that the GPU surface does not pace.
const UNPACED_INTERVAL: Duration = Duration::from_micros(16666);

/// How long a window is hidden or minimized before what it draws with is freed, see
/// [`App::release_images`]. A quick look elsewhere keeps it.
pub const RELEASE_AFTER: Duration = Duration::from_secs(10);

/// Minimum time between frames. A frame that never reached the GPU surface
/// (software rendering, or a surface with nothing to present to) returns at
/// once, so an uncapped frame rate would spin the event loop. Explicit limits
/// (60/90 fps or Energy saver) are honored even when the surface is unpaced.
///
/// A surface that paces waits for the screen the last bit of a limit, [`VSYNC_SLACK`] at most. A
/// frame that waited the whole limit on a screen with that refresh rate would start a little late
/// now and then, miss the refresh, and leave the frame before on the screen twice as long.
fn frame_interval(limit: Option<Duration>, paced: bool) -> Option<Duration> {
    if paced { limit.map(|dt| dt - (dt / 16).min(VSYNC_SLACK)) } else { limit.or(Some(UNPACED_INTERVAL)) }
}

/// The most of a frame limit that a surface which paces leaves to the screen.
const VSYNC_SLACK: Duration = Duration::from_millis(2);

/// The frames a second of a limit, for the system, or 0 for as many as the screen shows.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn frame_rate(limit: Option<Duration>) -> u32 {
    limit.filter(|dt| !dt.is_zero()).map_or(0, |dt| (1.0 / dt.as_secs_f64()).round() as u32)
}

#[test]
fn frames_the_surface_does_not_pace_are_limited() {
    let eco = Duration::from_micros(33333);
    let fps60 = Duration::from_micros(16666);
    let fps90 = Duration::from_micros(11111);
    assert_eq!(frame_interval(None, true), None);
    assert_eq!(frame_interval(None, false), Some(UNPACED_INTERVAL));
    assert_eq!(frame_interval(Some(eco), false), Some(eco));
    assert_eq!(frame_interval(Some(fps90), false), Some(fps90));
    // The screen does the end of the wait, a sixteenth of it and never more than 2 ms.
    assert_eq!(frame_interval(Some(eco), true), Some(eco - VSYNC_SLACK));
    assert_eq!(frame_interval(Some(fps60), true), Some(fps60 - fps60 / 16));
    assert!(frame_interval(Some(fps60), true).unwrap() > Duration::from_micros(15500));
    assert_eq!((frame_rate(Some(eco)), frame_rate(Some(fps60)), frame_rate(Some(fps90))), (30, 60, 90));
    assert_eq!((frame_rate(None), frame_rate(Some(Duration::ZERO))), (0, 0));
}

/// Pixels per point of a window of `size` pixels, with the zoom of the app as far as it leaves
/// the window `min` points.
fn pixels_per_point(size: PhysicalSize<u32>, scale: f64, zoom: f32, min: (f32, f32)) -> f32 {
    let scale = scale as f32;
    let room = (size.width as f32 / min.0).min(size.height as f32 / min.1) / scale;
    scale * zoom.min(room.max(1.0))
}

#[test]
fn zoom_leaves_room_for_the_smallest_window() {
    let ppp = |w, h, scale, zoom| pixels_per_point(PhysicalSize::new(w, h), scale, zoom, (760.0, 540.0));
    assert_eq!(ppp(1520, 1080, 1.0, 1.5), 1.5);
    assert_eq!(ppp(1520, 1080, 1.0, 3.0), 2.0);
    assert_eq!(ppp(1520, 1080, 2.0, 1.5), 2.0, "no room, and the scale of the display stays");
    assert_eq!(ppp(400, 300, 1.0, 1.0), 1.0, "a tiled window can be smaller than allowed");
    assert_eq!(ppp(400, 300, 1.0, 0.5), 0.5);
}

/// How far a finger moves before it swipes rather than presses, in points.
const TOUCH_SLOP: f32 = 8.0;
/// How long a finger rests on something before that is a long press, the secondary click of a
/// phone.
const LONG_PRESS: Duration = Duration::from_millis(500);
/// How quickly the content gliding after a swipe slows down, per second: as on a phone.
const FLING_FRICTION: f32 = 2.0;
/// Slower than this, in points per second, a swipe that is let go stops where it is.
const FLING_MIN: f32 = 120.0;
const FLING_MAX: f32 = 8000.0;
/// How far back the speed of a swipe that is let go is measured.
const FLING_WINDOW: Duration = Duration::from_millis(90);

/// What a finger on the screen does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Gesture {
    /// It presses what is under it, until it moves.
    Press,
    /// What it pressed follows it, as a slider does.
    Drag,
    /// It moves the content under where it went down, along one axis: 0 sideways, 1 up and down.
    Swipe(usize),
    /// It rested long enough for the secondary click, and does nothing more.
    Long,
    /// It stopped content that was gliding, and presses nothing.
    Stop,
}

/// The finger that went down first, see [`Gesture`]. Others while it is down are left alone.
struct Touch {
    id: u64,
    start: Vec2,
    last: Vec2,
    since: Instant,
    gesture: Gesture,
    /// A frame has seen the press, and so knows what it pressed.
    seen: bool,
    /// Where it was lately, for how fast it was let go.
    track: VecDeque<(Instant, Vec2)>,
}

/// The content going on after a swipe was let go, slower and slower.
struct Fling {
    speed: Vec2,
    last: Instant,
}

/// `d` along `axis` only.
fn along(d: Vec2, axis: usize) -> Vec2 {
    if axis == 0 { vec2(d.x, 0.0) } else { vec2(0.0, d.y) }
}

/// How fast a finger moved at the end of `track`, in points per second, or nothing when it
/// rested before it was let go.
fn swipe_speed(track: &VecDeque<(Instant, Vec2)>, now: Instant) -> Vec2 {
    let (Some(&(t0, p0)), Some(&(t1, p1))) = (track.front(), track.back()) else { return Vec2::ZERO };
    let span = (t1 - t0).as_secs_f32();
    if now - t1 > Duration::from_millis(60) || span < 0.008 {
        return Vec2::ZERO;
    }
    let v = (p1 - p0) * (1.0 / span);
    if v.length() > FLING_MAX { v * (FLING_MAX / v.length()) } else { v }
}

#[test]
fn a_swipe_let_go_in_motion_glides_and_one_that_rested_does_not() {
    let t = Instant::now();
    let at = |ms: u64, y: f32| (t + Duration::from_millis(ms), vec2(0.0, y));
    let track: VecDeque<_> = [at(0, 0.0), at(50, 50.0), at(80, 80.0)].into();
    let v = swipe_speed(&track, t + Duration::from_millis(85));
    assert!((v.y - 1000.0).abs() < 1.0, "{v:?}");
    assert_eq!(swipe_speed(&track, t + Duration::from_millis(300)), Vec2::ZERO);
    let fast: VecDeque<_> = [at(0, 0.0), at(10, 500.0)].into();
    assert_eq!(swipe_speed(&fast, t + Duration::from_millis(10)).y, FLING_MAX);
}

struct Host<A: App> {
    app: A,
    /// The finger on the screen, see [`Gesture`].
    touch: Option<Touch>,
    fling: Option<Fling>,
    ctx: Context,
    options: Options,
    live: Option<Live>,
    /// Set instead of `live` while the window is hidden on Wayland.
    parked: Option<Parked>,
    /// Set instead of `live` while the GPU of a window that starts hidden is set up.
    bare: Option<Bare>,
    proxy: EventLoopProxy<HostEvent>,
    events: Vec<Event>,
    start: Instant,
    last: Instant,
    info: FrameInfo,
    clipboard: Option<Clipboard>,
    redraw: bool,
    was_animating: bool,
    /// The last frame reached the GPU surface, whose present mode paces the next.
    paced: bool,
    error: Option<String>,
    /// When the app asked for a frame with `request_repaint_after`.
    wake_at: Option<Instant>,
    /// Pixels of the window per point in the last frame. The context has those it was drawn
    /// with, which may be fewer, see [`App::render_scale`].
    ppp: f32,
    peaks: Peaks,
    trace: Option<Trace>,
    window_dark: Option<bool>,
    /// Since when the window is hidden or minimized, and whether what it draws with is freed.
    hidden_since: Option<Instant>,
    released: bool,
    #[cfg(target_os = "android")]
    typing: crate::android::Typing,
    #[cfg(target_os = "android")]
    rate: crate::android::FrameRate,
}

/// Opens a window and runs `app` until the window closes.
///
/// # Errors
///
/// Returns an error when the window or the GPU cannot be set up.
pub fn run(options: Options, app: impl App + 'static) -> Result<(), String> {
    let start = Instant::now();
    #[cfg_attr(not(target_os = "android"), allow(unused_mut))]
    let mut builder = EventLoop::<HostEvent>::with_user_event();
    #[cfg(target_os = "android")]
    {
        use winit::platform::android::EventLoopBuilderExtAndroid;
        builder.with_android_app(crate::android::app().ok_or("android::init was not called")?);
    }
    let el = builder.build().map_err(|e| e.to_string())?;
    let mut host = Host {
        app,
        touch: None,
        fling: None,
        ctx: Context::new(),
        options,
        live: None,
        parked: None,
        bare: None,
        proxy: el.create_proxy(),
        events: Vec::new(),
        start,
        last: Instant::now(),
        info: FrameInfo::default(),
        clipboard: None,
        redraw: true,
        was_animating: false,
        paced: false,
        error: None,
        wake_at: None,
        ppp: 1.0,
        peaks: Peaks::default(),
        trace: Trace::open(),
        window_dark: None,
        hidden_since: None,
        released: false,
        #[cfg(target_os = "android")]
        typing: Default::default(),
        #[cfg(target_os = "android")]
        rate: Default::default(),
    };
    let ran = el.run_app(&mut host).map_err(|e| e.to_string());
    host.app.closed();
    ran?;
    match host.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

impl<A: App> Host<A> {
    fn open_window(&mut self, el: &ActiveEventLoop, maximized: bool, fullscreen: bool) -> Result<(Arc<Window>, accesskit_winit::Adapter), String> {
        let o = &self.options;
        let attrs = Window::default_attributes()
            .with_decorations(self.app.decorations())
            .with_transparent(self.app.corner_radius() > 0.0)
            .with_title(&o.title)
            .with_inner_size(LogicalSize::new(o.size.0, o.size.1))
            .with_min_inner_size(LogicalSize::new(o.min_size.0, o.min_size.1))
            .with_maximized(maximized)
            .with_fullscreen(fullscreen.then_some(winit::window::Fullscreen::Borderless(None)))
            // Shown after the first frame, so there is no flash.
            .with_visible(false);
        #[cfg(target_os = "linux")]
        let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, &o.app_id, &o.app_id);
        let attrs = match &o.icon {
            Some(i) => match winit::window::Icon::from_rgba(i.rgba.clone(), i.width, i.height) {
                Ok(icon) => {
                    #[cfg(windows)]
                    let attrs = {
                        use winit::platform::windows::WindowAttributesExtWindows;
                        // winit sets only ICON_SMALL from with_window_icon; the
                        // taskbar button uses ICON_BIG and needs this as well.
                        attrs
                            .with_window_icon(Some(icon.clone()))
                            .with_taskbar_icon(Some(icon))
                    };
                    #[cfg(not(windows))]
                    let attrs = attrs.with_window_icon(Some(icon));
                    attrs
                }
                Err(e) => {
                    log::warn!("window icon: {e}");
                    attrs
                }
            },
            None => attrs,
        };
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        // Must exist before the window is shown.
        let access = accesskit_winit::Adapter::with_event_loop_proxy(el, &window, self.proxy.clone());
        fit_on_screen(&window);
        Ok((window, access))
    }

    fn create(&mut self, el: &ActiveEventLoop) -> Result<Live, String> {
        let (window, access) = self.open_window(el, false, false)?;
        let prepared = prepare(window.clone(), self.options.low_power)?;
        self.assemble(window, access, prepared)
    }

    /// Opens the window and sets up its GPU on a thread of its own after `delay`, see
    /// [`Options::gpu_delay`].
    #[cfg(windows)]
    fn open_bare(&mut self, el: &ActiveEventLoop, delay: Duration) -> Result<Bare, String> {
        use std::sync::mpsc;
        let (window, access) = self.open_window(el, false, false)?;
        let target = Handles::of(window.clone())?;
        let (now, asked) = mpsc::channel::<()>();
        let (done, ready) = mpsc::channel();
        let (low_power, proxy) = (self.options.low_power, self.proxy.clone());
        std::thread::Builder::new()
            .name("gpu setup".into())
            .spawn(move || {
                // Unless the window is shown first, the shader compiler takes what the system
                // leaves, the threads it compiles on too.
                if asked.recv_timeout(delay) == Err(mpsc::RecvTimeoutError::Timeout) {
                    crate::gpu::QUIET.with(|q| q.set(true));
                    crate::gpu::lower_priority();
                }
                let _ = done.send(prepare(target, low_power));
                let _ = proxy.send_event(HostEvent::Wake);
            })
            .map_err(|e| e.to_string())?;
        Ok(Bare { window, access, now, ready })
    }

    /// Puts the GPU set up meanwhile under the window, see [`Options::gpu_delay`]. A shown window,
    /// or `now`, waits for it.
    fn finish_gpu(&mut self, el: &ActiveEventLoop, now: bool) {
        let Some(bare) = &self.bare else { return };
        let shown = bare.window.is_visible() != Some(false) && bare.window.is_minimized() != Some(true);
        let got = if now || shown {
            let _ = bare.now.send(());
            bare.ready.recv().ok()
        } else {
            match bare.ready.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                got => got.ok(),
            }
        };
        let Some(Bare { window, access, .. }) = self.bare.take() else { return };
        let made = got.unwrap_or_else(|| Err("the setup of the GPU stopped".into()));
        match made.and_then(|p| self.assemble(window, access, p)) {
            Ok(live) => {
                self.live = Some(live);
                self.redraw = true;
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    /// The window with what it draws with, on the thread of the window.
    fn assemble(&mut self, window: Arc<Window>, access: accesskit_winit::Adapter, p: Prepared) -> Result<Live, String> {
        let Prepared { gpu, surface, caps, format, software, renderer } = p;
        self.ctx.paint.software = software;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or("the surface is not supported by the adapter")?;
        config.format = format;
        // Freed already: as small as it goes until the window is shown.
        if self.released {
            (config.width, config.height) = (1, 1);
        }
        let cpu = cfg!(windows) && software;
        config.present_mode =
            if self.options.vsync { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
        // Android's compositor keeps a shown frame until the next refresh. With one image waiting
        // the next frame stalls for it and a late one costs a whole refresh, so a phone stutters:
        // there the GPU draws one frame while the next one is made.
        config.desired_maximum_frame_latency = if cfg!(target_os = "android") { 2 } else { 1 };
        let corner = round_corners(&window, &caps, &mut config, self.app.corner_radius());
        if !cpu { surface.configure(&gpu.device, &config); }
        let raster = cpu.then(crate::raster::Raster::default);
        log::info!("rendering on {}", gpu.describe());
        let info = gpu.adapter.get_info();
        self.ctx.graphics = format!("{}, {:?}, {:?}, driver {} {}", info.name, info.device_type, info.backend, info.driver, info.driver_info).trim_end().trim_end_matches(", driver").into();
        Ok(Live { window, gpu, surface, config, renderer, raster, corner, cursor: Cursor::Default, access, access_sent: None, ime: None, shown: false })
    }

    fn hide(&mut self, el: &ActiveEventLoop) {
        if let Some(b) = &self.bare {
            b.window.set_visible(false);
            return;
        }
        if !hides_by_closing(el) {
            if let Some(l) = &self.live {
                l.window.set_visible(false);
            }
            return;
        }
        self.park();
    }

    /// Destroys the window but keeps what it draws with, for [`Self::reopen`].
    fn park(&mut self) {
        let Some(Live { window, gpu, config, renderer, .. }) = self.live.take() else { return };
        let (maximized, fullscreen) = (window.is_maximized(), window.fullscreen().is_some());
        if !maximized && !fullscreen {
            let size = window.inner_size().to_logical(window.scale_factor());
            self.options.size = (size.width, size.height);
        }
        self.app.window_dropped();
        self.parked = Some(Parked { gpu, config, renderer, maximized, fullscreen });
        self.events = abandoned_input();
        self.ctx.set_accessibility(false);
        self.window_dark = None;
        self.was_animating = false;
    }

    /// Opens the window again after [`Self::hide`] destroyed it.
    fn reopen(&mut self, el: &ActiveEventLoop) {
        let Some(mut p) = self.parked.take() else { return };
        let opened = self.open_window(el, p.maximized, p.fullscreen).and_then(|(window, access)| {
            let surface = p.gpu.instance.create_surface(window.clone()).map_err(|e| e.to_string())?;
            let caps = surface.get_capabilities(&p.gpu.adapter);
            if !caps.formats.contains(&p.config.format) {
                return Err("the surface has another format than the one before".into());
            }
            let corner = round_corners(&window, &caps, &mut p.config, self.app.corner_radius());
            Ok((window, access, surface, corner))
        });
        match opened {
            Ok((window, access, surface, corner)) => {
                // Makes the first frame configure the surface.
                p.config.width = 0;
                self.app.host_window(window.clone());
                let Parked { gpu, config, renderer, .. } = p;
                self.live = Some(Live { window, gpu, surface, config, renderer, raster: None, corner, cursor: Cursor::Default, access, access_sent: None, ime: None, shown: false });
            }
            Err(e) => {
                log::error!("the window stays hidden: {e}");
                self.parked = Some(p);
            }
        }
    }

    /// Frees what a hidden window draws with, see [`App::release_images`].
    fn release(&mut self) {
        self.released = true;
        self.app.release_images(&mut self.ctx);
        // The buffers of the window, as small as they go. The next frame makes them as large as
        // the window again, as after a resize.
        if let Some(l) = &mut self.live
            && l.renderer.is_some()
            && (l.config.width, l.config.height) != (1, 1)
        {
            l.config.width = 1;
            l.config.height = 1;
            l.surface.configure(&l.gpu.device, &l.config);
            l.shown = false;
        }
        let renderer = match (&mut self.live, &mut self.parked) {
            (Some(l), _) => l.renderer.as_mut(),
            (None, Some(p)) => p.renderer.as_mut(),
            (None, None) => None,
        };
        let Some(r) = renderer else { return };
        let removed: Vec<crate::paint::ImageId> = self.ctx.removed_images.drain(..).collect();
        // What was added while the window was hidden and is gone again never reaches the GPU.
        self.ctx.uploads.retain(|u| !removed.contains(&u.id));
        for id in removed {
            r.remove_image(id);
        }
        r.release_targets();
    }

    fn frame(&mut self) {
        let Some(live) = &mut self.live else { return };
        // A hidden window that freed what it draws with does not make it again for nothing.
        if self.released && (live.window.is_visible() == Some(false) || live.window.is_minimized() == Some(true)) {
            return;
        }
        let PhysicalSize { width, height } = live.window.inner_size();
        if width == 0 || height == 0 {
            return;
        }
        if (width, height) != (live.config.width, live.config.height) {
            live.config.width = width;
            live.config.height = height;
            if live.raster.is_none() { live.surface.configure(&live.gpu.device, &live.config); }
            live.shown = false;
        }
        // A screen of 90 or 120 Hz that can run at the limit of the app runs at it.
        #[cfg(target_os = "android")]
        self.rate.set(&live.window, frame_rate(self.app.frame_limit()));
        let now = Instant::now();
        let mut interval = 0.0;
        if self.was_animating {
            interval = (now - self.last).as_secs_f32() * 1000.0;
            self.info.interval_ms = if self.info.interval_ms == 0.0 {
                interval
            } else {
                self.info.interval_ms * 0.9 + interval * 0.1
            };
        }
        self.last = now;
        self.wake_at = None;
        self.paced = false;

        if let Some(renderer) = &mut live.renderer {
            self.ctx.apply_stats(renderer.poll_stats());
            // Glass is painted for the step an automatic quality is at now.
            self.ctx.quality_drawn = Some(renderer.quality_in_effect());
        }
        let scale = live.window.scale_factor();
        let ppp = pixels_per_point(PhysicalSize { width, height }, scale, self.app.zoom(), self.options.min_size);
        let size = vec2(width as f32, height as f32) / ppp;
        // Drawn with fewer pixels, everything keeps its size in points.
        let fill = if live.renderer.is_some() { crate::gpu::usable_fill(self.app.render_scale()) } else { 1.0 };
        // Content let go in a swipe glides on, slower and slower.
        if let Some(f) = &mut self.fling {
            let dt = (now - f.last).as_secs_f32().min(0.05);
            f.last = now;
            self.events.push(Event::Glide(f.speed * dt));
            f.speed = f.speed * (-FLING_FRICTION * dt).exp();
            if f.speed.length() < FLING_MIN * 0.3 {
                self.fling = None;
                self.events.push(Event::PointerLeft);
            }
        }
        let mut events = std::mem::take(&mut self.events);
        // A new scale moves everything under a pointer that rests.
        let old = std::mem::replace(&mut self.ppp, ppp);
        if old != ppp
            && let Some(p) = self.ctx.input.pointer
        {
            events.insert(0, Event::PointerMoved(p * (old / ppp)));
        }
        let time = (now - self.start).as_secs_f64();
        self.ctx.glide = None;
        let runs = run_ui(&mut self.ctx, &mut self.app, &self.info, size, ppp * fill, time, &events);
        // At an end, or where nothing scrolls, there is nothing left to glide. A finger that comes
        // down then presses, instead of stopping what stands still.
        if self.ctx.glide == Some(false) && self.fling.take().is_some() {
            self.events.push(Event::PointerLeft);
            self.redraw = true;
        }
        if let Some(t) = &mut self.touch {
            t.seen = true;
        }
        // Once anything on Windows has asked for the tree, it is sent for every frame from then on.
        // A frame that changed nothing in it, such as one that only fades a color, sends nothing.
        if self.ctx.accessibility() {
            let (ctx, title) = (&self.ctx, &self.options.title);
            let now = ctx.access_fingerprint(title);
            if live.access_sent != Some(now) {
                let mut taken = false;
                live.access.update_if_active(|| {
                    taken = true;
                    ctx.access_update(title)
                });
                if taken {
                    live.access_sent = Some(now)
                }
            }
        }
        if live.ime != self.ctx.ime_area {
            match self.ctx.ime_area {
                Some(r) => {
                    if live.ime.is_none() {
                        live.window.set_ime_allowed(true);
                    }
                    #[cfg(target_os = "android")]
                    self.typing.focus(live.ime.is_none());
                    live.window.set_ime_cursor_area(
                        PhysicalPosition::new(r.min.x * ppp, r.min.y * ppp),
                        PhysicalSize::new(r.width().max(1.0) * ppp, r.height().max(1.0) * ppp),
                    );
                }
                None => {
                    live.window.set_ime_allowed(false);
                    #[cfg(target_os = "android")]
                    self.typing.blur();
                }
            }
            live.ime = self.ctx.ime_area;
        }
        let ui_done = Instant::now();
        let smooth = |old: f32, new: f32| if old == 0.0 { new } else { old * 0.9 + new * 0.1 };
        let ui_ms = (ui_done - now).as_secs_f32() * 1000.0;
        self.info.ui_ms = smooth(self.info.ui_ms, ui_ms);

        if let Some(renderer) = &mut live.renderer {
            // What is gone again before it went to the GPU does not go.
            if !self.ctx.removed_images.is_empty() {
                self.ctx.uploads.retain(|u| !self.ctx.removed_images.contains(&u.id));
            }
            // Many images at once, a page of covers, would hold up this frame. What does not fit
            // goes in the next ones, and until then the image is not drawn.
            let started = Instant::now();
            let mut waiting = std::mem::take(&mut self.ctx.uploads).into_iter();
            for u in waiting.by_ref() {
                renderer.upload_image(u);
                if started.elapsed() >= UPLOAD_BUDGET {
                    break;
                }
            }
            self.ctx.uploads = waiting.collect();
            for id in self.ctx.removed_images.drain(..) {
                renderer.remove_image(id);
            }
            renderer.upload_atlas(&mut self.ctx.text);
        } else if let Some(raster)=&mut live.raster {raster.upload(&mut self.ctx); }

        let enc;
        let square = live.corner <= 0.0 || live.window.is_maximized() || live.window.fullscreen().is_some();
        let corner = if square { 0.0 } else { live.corner * ppp };
        // A frame in which nothing changed goes nowhere: the window still shows the last one,
        // and the GPU, the compositor and the battery are spared a copy of it.
        if let Some(renderer) = &mut live.renderer
            && !renderer.prepare(&self.ctx.paint.data, width, height, fill)
            && live.shown
            && renderer.corner == corner
        {
            enc = Instant::now();
            renderer.skip();
            self.info.gpu = renderer.frame_stats;
        } else if let Some(renderer) = &mut live.renderer {
            use wgpu::CurrentSurfaceTexture as C;
            let frame = match live.surface.get_current_texture() {
                C::Success(t) => t,
                C::Suboptimal(t) => {
                    // Use it now, reconfigure on the next frame.
                    live.config.width = 0;
                    t
                }
                C::Outdated | C::Lost => {
                    renderer.abandon();
                    live.surface.configure(&live.gpu.device, &live.config);
                    live.shown = false;
                    self.redraw = true;
                    return;
                }
                _ => {
                    renderer.abandon();
                    self.redraw = !live.window.is_minimized().unwrap_or(false);
                    return;
                }
            };
            enc = Instant::now();
            let view = frame.texture.create_view(&Default::default());
            renderer.corner = corner;
            renderer.render(&self.ctx.paint.data, &view, width, height, fill);
            self.info.gpu = renderer.frame_stats;
            self.info.drawn = crate::gpu::scene_size(width, height, fill);
            live.window.pre_present_notify();
            live.gpu.queue.present(frame);
            live.shown = true;
            self.paced = true;
        } else {
            enc = Instant::now();
            self.info.drawn = (width, height);
            #[cfg(windows)]
            if let Some(raster) = &mut live.raster {
                let pixels = raster.draw(&self.ctx, width as usize, height as usize);
                live.window.pre_present_notify();
                crate::raster::present(&live.window, pixels, width, height);
            }
        }
        let encode_ms = enc.elapsed().as_secs_f32() * 1000.0;
        self.info.encode_ms = smooth(self.info.encode_ms, encode_ms);

        let last = FrameTimes { ui_ms, encode_ms, gpu_ms: self.info.gpu.gpu_ms_last, interval_ms: interval, runs };
        self.info.last = last;
        (self.info.peak, self.info.frames) = self.peaks.add(time, last);
        if let Some(t) = &mut self.trace {
            let g = &self.info.gpu;
            let gpu = g.gpu_ms_last.map_or("-".into(), |ms| format!("{ms:.2}"));
            let _ = write!(
                t.out,
                "t={time:.3} frame ui {ui_ms:.2} encode {encode_ms:.2} gpu {gpu} interval {interval:.1} ms, \
                 {runs} runs, {} passes, {} kpx redrawn, {} kpx captured",
                g.passes,
                g.redrawn_px / 1000,
                g.captured_px / 1000,
            );
            if let Some((at, what)) = t.input.take() {
                let _ = write!(t.out, ", {what} to present {:.1} ms", at.elapsed().as_secs_f32() * 1000.0);
            }
            let _ = writeln!(t.out);
            let _ = t.out.flush();
        }

        if live.cursor != self.ctx.cursor {
            live.cursor = self.ctx.cursor;
            live.window.set_cursor(match live.cursor {
                Cursor::Default => CursorIcon::Default,
                Cursor::Pointer => CursorIcon::Pointer,
                Cursor::Text => CursorIcon::Text,
                Cursor::Grab => CursorIcon::Default,
                Cursor::ResizeHorizontal => CursorIcon::EwResize,
                Cursor::ResizeVertical => CursorIcon::NsResize,
                Cursor::ResizeNwSe => CursorIcon::NwseResize,
                Cursor::ResizeNeSw => CursorIcon::NeswResize,
                Cursor::NotAllowed => CursorIcon::NotAllowed,
            });
        }
        self.was_animating = self.ctx.wants_repaint();
        self.redraw |= self.was_animating || !self.ctx.uploads.is_empty() || self.fling.is_some();
        self.wake_at =
            self.ctx.repaint_deadline().map(|at| self.start + Duration::from_secs_f64(at.max(0.0)));
        self.sync_window_theme();
    }

    /// A dark title bar on a dark theme, and the title bar colors of the
    /// options.
    fn sync_window_theme(&mut self) {
        let Some(live) = &self.live else { return };
        let dark = self.ctx.theme.dark;
        if !self.options.title_bar_follows_theme || self.window_dark == Some(dark) {
            return;
        }
        self.window_dark = Some(dark);
        live.window.set_theme(Some(if dark { WinitTheme::Dark } else { WinitTheme::Light }));
        #[cfg(target_os = "windows")]
        if let Some(colors) = self.options.title_bar_colors {
            use winit::platform::windows::{Color as WinColor, WindowExtWindows};
            let c = colors[dark as usize].to_array();
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let background = WinColor::from_rgb(byte(c[0]), byte(c[1]), byte(c[2]));
            live.window.set_title_background_color(Some(background));
            let text = if dark { WinColor::from_rgb(255, 255, 255) } else { WinColor::from_rgb(0, 0, 0) };
            live.window.set_title_text_color(text);
        }
    }

    fn run_commands(&mut self, el: &ActiveEventLoop) {
        for c in std::mem::take(&mut self.ctx.host_commands) {
            match c {
                HostCommand::Copy(s) => {
                    if self.clipboard.is_none() {
                        self.clipboard = Clipboard::new(el);
                    }
                    if let Some(cb) = &mut self.clipboard {
                        cb.set_text(s);
                    }
                }
                HostCommand::OpenUrl(u) => open_url(&u),
                HostCommand::Close => if self.app.close_requested(&mut self.ctx) {
                    self.hide(el);
                    el.exit();
                },
                HostCommand::Hide => self.hide(el),
                HostCommand::Show => {
                    self.finish_gpu(el, true);
                    self.reopen(el);
                    if let Some(l) = &self.live {
                        l.window.set_visible(true);
                        l.window.set_minimized(false);
                        l.window.focus_window();
                        self.redraw = true;
                    }
                }
            }
        }
    }

    /// A finger on the screen, see [`Gesture`].
    fn touched(&mut self, id: u64, phase: winit::event::TouchPhase, p: Vec2) {
        use winit::event::TouchPhase as P;
        let now = Instant::now();
        let e = &mut self.events;
        match phase {
            P::Started => {
                if self.touch.is_some() {
                    return;
                }
                // A finger on content that glides stops it, and presses nothing.
                let gesture = if self.fling.take().is_some() { Gesture::Stop } else { Gesture::Press };
                e.push(Event::PointerMoved(p));
                if gesture == Gesture::Press {
                    e.push(Event::PointerDown);
                }
                let track = [(now, p)].into();
                self.touch = Some(Touch { id, start: p, last: p, since: now, gesture, seen: false, track });
            }
            P::Moved => {
                let Some(t) = self.touch.as_mut().filter(|t| t.id == id) else { return };
                t.track.push_back((now, p));
                while t.track.len() > 2 && t.track.front().is_some_and(|&(at, _)| now - at > FLING_WINDOW) {
                    t.track.pop_front();
                }
                let moved = p - t.start;
                let far = moved.length() > TOUCH_SLOP;
                let axis = if moved.x.abs() > moved.y.abs() { 0 } else { 1 };
                match t.gesture {
                    // Until a frame tells what was pressed, the press stays where it is.
                    Gesture::Press if far && !t.seen => return,
                    Gesture::Press if far && self.ctx.press_follows_finger() => {
                        t.gesture = Gesture::Drag;
                        e.push(Event::PointerMoved(p))
                    }
                    Gesture::Press if far => {
                        // It is no click then. The distance to here is part of the swipe.
                        t.gesture = Gesture::Swipe(axis);
                        e.push(Event::PointerCanceled);
                        e.push(Event::Swipe(along(moved, axis)))
                    }
                    Gesture::Stop if far => {
                        t.gesture = Gesture::Swipe(axis);
                        e.push(Event::Swipe(along(moved, axis)))
                    }
                    Gesture::Press | Gesture::Drag => e.push(Event::PointerMoved(p)),
                    // The pointer stays where the finger went down, over what it swipes.
                    Gesture::Swipe(axis) => e.push(Event::Swipe(along(p - t.last, axis))),
                    Gesture::Long | Gesture::Stop => {}
                }
                t.last = p;
            }
            P::Ended | P::Cancelled => {
                let Some(t) = self.touch.take_if(|t| t.id == id) else { return };
                if matches!(t.gesture, Gesture::Swipe(_)) {
                    e.push(Event::SwipeEnd(phase == P::Ended));
                }
                match t.gesture {
                    Gesture::Press | Gesture::Drag if phase == P::Ended => {
                        e.push(Event::PointerMoved(p));
                        e.push(Event::PointerUp)
                    }
                    Gesture::Press | Gesture::Drag => e.push(Event::PointerCanceled),
                    Gesture::Swipe(axis) if phase == P::Ended => {
                        let speed = along(swipe_speed(&t.track, now), axis);
                        if speed.length() >= FLING_MIN {
                            // It leaves the pointer when it stops.
                            self.fling = Some(Fling { speed, last: now });
                            return;
                        }
                    }
                    _ => {}
                }
                e.push(Event::PointerLeft)
            }
        }
    }

    /// A finger that rests on something long enough opens what a secondary click would, and the
    /// press is no click then. Returns when to look again.
    fn long_press(&mut self, now: Instant) -> Option<Instant> {
        let t = self.touch.as_mut().filter(|t| t.gesture == Gesture::Press && t.seen)?;
        let at = t.since + LONG_PRESS;
        if now < at {
            return Some(at);
        }
        if !self.ctx.press_follows_finger() {
            t.gesture = Gesture::Long;
            self.events.push(Event::SecondaryDown);
            self.events.push(Event::PointerCanceled);
            self.redraw = true;
        }
        None
    }

    fn key(&mut self, k: &WKey, physical: PhysicalKey) -> Option<Key> {
        Some(match k {
            WKey::Named(n) => match n {
                NamedKey::Enter => Key::Enter,
                NamedKey::Escape => Key::Escape,
                NamedKey::Tab => Key::Tab,
                NamedKey::Space => Key::Space,
                NamedKey::Backspace => Key::Backspace,
                NamedKey::Delete => Key::Delete,
                NamedKey::ArrowLeft => Key::Left,
                NamedKey::ArrowRight => Key::Right,
                NamedKey::ArrowUp => Key::Up,
                NamedKey::ArrowDown => Key::Down,
                NamedKey::Home => Key::Home,
                NamedKey::End => Key::End,
                NamedKey::PageUp => Key::PageUp,
                NamedKey::PageDown => Key::PageDown,
                NamedKey::F1 => Key::F(1),
                NamedKey::F2 => Key::F(2),
                NamedKey::F3 => Key::F(3),
                NamedKey::F4 => Key::F(4),
                NamedKey::F5 => Key::F(5),
                NamedKey::F6 => Key::F(6),
                NamedKey::F7 => Key::F(7),
                NamedKey::F8 => Key::F(8),
                NamedKey::F9 => Key::F(9),
                NamedKey::F10 => Key::F(10),
                NamedKey::F11 => Key::F(11),
                NamedKey::F12 => Key::F(12),
                _ => return None,
            },
            WKey::Character(s) => Key::Char(shortcut_letter(s.chars().next()?, physical)),
            _ => return None,
        })
    }
}

// Preserve logical Latin shortcuts (e.g. AZERTY). With a non-Latin layout
// use the physical letter key for commands only. Text stays in event.text.
fn shortcut_letter(logical: char, physical: PhysicalKey) -> char {
    use KeyCode::*;
    if logical.is_ascii_alphabetic() {
        return logical.to_ascii_lowercase();
    }
    let PhysicalKey::Code(code) = physical else {
        return logical;
    };
    match code {
        KeyA => 'a',
        KeyB => 'b',
        KeyC => 'c',
        KeyD => 'd',
        KeyE => 'e',
        KeyF => 'f',
        KeyG => 'g',
        KeyH => 'h',
        KeyI => 'i',
        KeyJ => 'j',
        KeyK => 'k',
        KeyL => 'l',
        KeyM => 'm',
        KeyN => 'n',
        KeyO => 'o',
        KeyP => 'p',
        KeyQ => 'q',
        KeyR => 'r',
        KeyS => 's',
        KeyT => 't',
        KeyU => 'u',
        KeyV => 'v',
        KeyW => 'w',
        KeyX => 'x',
        KeyY => 'y',
        KeyZ => 'z',
        _ => logical,
    }
}

#[test]
fn shortcut_letters_follow_non_latin_key_positions() {
    assert_eq!(shortcut_letter('ь', KeyCode::KeyM.into()), 'm');
    assert_eq!(shortcut_letter('А', KeyCode::KeyF.into()), 'f');
    assert_eq!(shortcut_letter('М', KeyCode::KeyV.into()), 'v');
    assert_eq!(shortcut_letter('Q', KeyCode::KeyA.into()), 'q');
}

impl<A: App> ApplicationHandler<HostEvent> for Host<A> {
    fn user_event(&mut self, el: &ActiveEventLoop, ev: HostEvent) {
        use accesskit_winit::WindowEvent as W;
        let ev = match ev {
            HostEvent::Access(ev) => ev,
            HostEvent::Wake => {
                self.redraw = true;
                // The GPU set up meanwhile wakes it too.
                self.finish_gpu(el, false);
                self.app.woken(&mut self.ctx);
                self.run_commands(el);
                return;
            }
        };
        // A screen reader that comes, or comes back, gets the whole tree.
        if !matches!(ev.window_event, W::ActionRequested(_))
            && let Some(live) = &mut self.live
        {
            live.access_sent = None
        }
        match ev.window_event {
            W::InitialTreeRequested => self.ctx.set_accessibility(true),
            W::ActionRequested(req) => {
                if let Some((id, a)) = crate::accessibility::from_accesskit(&req, self.ctx.access_nodes()) {
                    self.events.push(Event::Access(id, a));
                }
            }
            W::AccessibilityDeactivated => self.ctx.set_accessibility(false),
        }
        self.redraw = true;
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.clipboard = None;
    }

    /// Android takes the surface away when the app goes to the background, and gives a new one
    /// when it is back in front.
    fn suspended(&mut self, _el: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        self.park();
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        #[cfg(target_os = "android")]
        if self.parked.is_some() {
            self.reopen(el);
            self.redraw = true;
            return;
        }
        if self.live.is_some() || self.parked.is_some() || self.bare.is_some() {
            return;
        }
        let proxy = self.proxy.clone();
        self.ctx.set_waker(Waker(Arc::new(move || {
            let _ = proxy.send_event(HostEvent::Wake);
        })));
        let opened = match self.options.gpu_delay.filter(|_| !self.options.visible) {
            #[cfg(windows)]
            Some(delay) => self.open_bare(el, delay).map(|b| {
                let window = b.window.clone();
                self.bare = Some(b);
                window
            }),
            _ => self.create(el).map(|l| {
                let window = l.window.clone();
                self.live = Some(l);
                window
            }),
        };
        match opened {
            Ok(window) => {
                self.clipboard = Clipboard::new(el);
                self.app.host_window(window);
                self.app.setup(&mut self.ctx);
                self.frame();
                if let Some(l) = &self.live
                    && self.options.visible
                {
                    l.window.set_visible(true);
                }
                self.redraw = true;
                self.run_commands(el);
            }
            Err(e) => {
                self.error = Some(e);
                el.exit();
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        if el.exiting() {
            return;
        }
        if self.bare.as_ref().is_some_and(|b| b.window.id() == id) {
            self.finish_gpu(el, false);
            if self.bare.is_some() {
                // Hidden still, and nothing drawn: only a close is for the app.
                if matches!(ev, WindowEvent::CloseRequested) && self.app.close_requested(&mut self.ctx) {
                    el.exit();
                }
                self.run_commands(el);
                return;
            }
        }
        // The app has shut down, or this is the rest of a window that was destroyed to hide it.
        if self.live.as_ref().is_none_or(|l| l.window.id() != id) {
            return;
        }
        if let Some(l) = &mut self.live {
            l.access.process_event(&l.window, &ev);
        }
        let ppp = self.live.as_ref().map_or(1.0, |l| {
            let (size, scale) = (l.window.inner_size(), l.window.scale_factor());
            pixels_per_point(size, scale, self.app.zoom(), self.options.min_size).into()
        });
        let mut dirty = true;
        let label = match &ev {
            WindowEvent::MouseInput { state: ElementState::Pressed, .. } => "press",
            WindowEvent::MouseInput { .. } => "release",
            WindowEvent::KeyboardInput { .. } => "key",
            WindowEvent::MouseWheel { .. } => "scroll",
            WindowEvent::CursorMoved { .. } => "move",
            _ => "input",
        };
        match ev {
            WindowEvent::CloseRequested => {
                if self.app.close_requested(&mut self.ctx) {
                    self.hide(el);
                    el.exit();
                    return;
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw = false;
                self.frame();
                dirty = false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = position.to_logical::<f32>(ppp);
                self.events.push(Event::PointerMoved(vec2(p.x, p.y)));
            }
            WindowEvent::CursorLeft { .. } => self.events.push(Event::PointerLeft),
            WindowEvent::MouseInput { state, button, .. } => match (state, button) {
                (ElementState::Pressed, MouseButton::Left) => self.events.push(Event::PointerDown),
                (ElementState::Released, MouseButton::Left) => self.events.push(Event::PointerUp),
                (ElementState::Pressed, MouseButton::Right) => self.events.push(Event::SecondaryDown),
                (ElementState::Pressed, MouseButton::Back) => self.events.push(Event::Back),
                (ElementState::Pressed, MouseButton::Forward) => self.events.push(Event::Forward),
                _ => dirty = false,
            },
            WindowEvent::Touch(t) => {
                let p = t.location.to_logical::<f32>(ppp);
                self.touched(t.id, t.phase, vec2(p.x, p.y));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => vec2(x, y) * 56.0,
                    MouseScrollDelta::PixelDelta(p) => {
                        let p = p.to_logical::<f32>(ppp);
                        vec2(p.x, p.y)
                    }
                };
                self.events.push(Event::Scroll(d));
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.events.push(Event::Modifiers(Modifiers {
                    shift: s.shift_key(),
                    ctrl: s.control_key(),
                    alt: s.alt_key(),
                    command: if cfg!(target_os = "macos") { s.super_key() } else { s.control_key() },
                }));
            }
            // The back key of a phone goes back, as the back button of a mouse does.
            WindowEvent::KeyboardInput { event, .. }
                if cfg!(target_os = "android")
                    && event.state == ElementState::Pressed
                    && matches!(event.logical_key, WKey::Named(NamedKey::BrowserBack | NamedKey::GoBack)) =>
            {
                self.events.push(Event::Back)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                // A whole chord may arrive between redraws. Use the most
                // recent queued modifiers, not just the previous frame.
                let m = self.events.iter().rev().find_map(|e| match e {
                    Event::Modifiers(m) => Some(*m),
                    _ => None,
                }).unwrap_or(self.ctx.input.modifiers);
                if let Some(k) = self.key(&event.logical_key, event.physical_key) {
                    if k == Key::Char('v') && m.command {
                        if self.clipboard.is_none() {
                            self.clipboard = Clipboard::new(el);
                        }
                        if let Some(t) = self.clipboard.as_mut().and_then(Clipboard::text) {
                            self.events.push(Event::Paste(t));
                        }
                    } else {
                        self.events.push(if event.repeat { Event::Repeat(k) } else { Event::Key(k) });
                    }
                }
                if !m.command
                    && let Some(t) = &event.text
                    && !t.chars().all(char::is_control)
                {
                    self.events.push(Event::Text(t.to_string()));
                }
            }
            WindowEvent::Ime(Ime::Commit(t)) => {
                self.events.push(Event::Preedit(String::new(), None));
                self.events.push(Event::Text(t));
            }
            WindowEvent::Ime(Ime::Preedit(t, c)) => self.events.push(Event::Preedit(t, c)),
            WindowEvent::Ime(Ime::Disabled) => self.events.push(Event::Preedit(String::new(), None)),
            WindowEvent::Focused(f) => self.events.push(Event::Focus(f)),
            WindowEvent::DroppedFile(p) => self.app.file_dropped(&mut self.ctx, &p),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {}
            WindowEvent::Occluded(false) | WindowEvent::ThemeChanged(_) => {}
            _ => dirty = false,
        }
        self.redraw |= dirty;
        if dirty
            && let Some(t) = &mut self.trace
            && t.input.is_none()
        {
            t.input = Some((Instant::now(), label));
        }
        self.run_commands(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.run_commands(el);
        self.finish_gpu(el, false);
        if el.exiting() {
            return;
        }
        let now = Instant::now();
        let long_press = self.long_press(now);
        // What the soft keyboard typed comes with no event of winit, only a wake.
        #[cfg(target_os = "android")]
        if self.live.as_ref().is_some_and(|l| l.ime.is_some()) && self.typing.poll(&mut self.events) {
            self.redraw = true;
        }
        let hidden = match &self.live {
            Some(l) => l.window.is_minimized() == Some(true) || l.window.is_visible() == Some(false),
            None => self.parked.is_some() || self.bare.is_some(),
        };
        if !hidden {
            self.hidden_since = None;
            self.released = false;
        }
        if let Some(dt) = self.app.minimized_interval()
            && hidden
        {
            let since = *self.hidden_since.get_or_insert(now);
            if !self.released && now.duration_since(since) >= RELEASE_AFTER {
                self.release();
            }
            if now.duration_since(self.last) >= dt {
                self.last = now;
                self.app.minimized_update();
            }
            self.was_animating = false;
            self.redraw = true;
            el.set_control_flow(ControlFlow::WaitUntil(self.last + dt));
            return;
        }
        let Some(live) = &mut self.live else { return el.set_control_flow(ControlFlow::Wait) };
        if self.wake_at.is_some_and(|at| at <= now) {
            self.wake_at = None;
            self.redraw = true;
        }
        if self.redraw {
            if let Some(dt) = frame_interval(self.app.frame_limit(), self.paced) {
                let ready = self.last + dt;
                if now < ready {
                    el.set_control_flow(ControlFlow::WaitUntil(ready));
                    return;
                }
            }
            live.window.request_redraw();
            el.set_control_flow(ControlFlow::Wait);
            return;
        }
        // Nothing to draw, but measurements may still be on their way, or a finger may be about
        // to rest long enough.
        let mut until = match (self.wake_at, long_press) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        if let Some(renderer)=&mut live.renderer && renderer.stats_pending() {
            let stats = renderer.poll_stats();
            if self.ctx.apply_stats(stats) {
                live.window.request_redraw();
            }
            let soon = now + Duration::from_millis(8);
            until = Some(until.map_or(soon, |at| at.min(soon)));
        }
        el.set_control_flow(match until {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

/// Center the window on its monitor, smaller if it would not fit.
fn fit_on_screen(window: &Window) {
    let Some(m) = window.current_monitor().or_else(|| window.primary_monitor()) else { return };
    let (area, at) = (m.size(), m.position());
    // Room for a taskbar or dock and the title bar.
    let reserve = (96.0 * m.scale_factor()) as u32;
    let size = window.inner_size();
    let w = size.width.min(area.width.saturating_sub(reserve / 4));
    let h = size.height.min(area.height.saturating_sub(reserve));
    if (w, h) != (size.width, size.height) {
        let _ = window.request_inner_size(PhysicalSize::new(w, h));
    }
    let x = at.x + (area.width.saturating_sub(w) / 2) as i32;
    let y = at.y + (area.height.saturating_sub(h + reserve / 2) / 3) as i32;
    window.set_outer_position(PhysicalPosition::new(x, y));
}

#[cfg(target_os = "windows")]
fn open_url_windows(u: &str) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }
    let operation: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = std::ffi::OsStr::new(u)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn open_url(u: &str) {
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "android")]
    crate::android::open_url(u);
    #[cfg(not(target_os = "android"))]
    {
        #[cfg(target_os = "windows")]
        let r = open_url_windows(u);
        // Something has to wait for the program, or it stays in the process list until this one
        // ends.
        #[cfg(not(target_os = "windows"))]
        let r = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" })
            .arg(u)
            .spawn()
            .map(|mut child| drop(std::thread::spawn(move || child.wait())));
        if let Err(e) = r {
            log::warn!("could not open {u}: {e}");
        }
    }
}
