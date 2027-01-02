//! Fourify. `main.rs` starts it as a program, and Android loads it as a library of the app.
#[cfg(target_os = "android")]
mod android;
mod artist_modal;
mod concerts;
#[cfg(windows)]
mod autostart;
mod check;
mod chrome;
mod cleanup;
mod new_releases;
#[cfg(windows)]
mod clipboard;
mod community;
mod compare;
mod connect;
mod cover_cache;
#[cfg(not(target_os = "android"))]
mod crash;
mod credits;
mod css;
mod debug_info;
mod dj;
mod equalizer;
mod find;
mod glass;
mod history;
mod hotkeys;
mod i18n;
mod insights;
mod instance;
mod island;
mod jam;
mod jam_quiz;
mod jam_ui;
#[cfg(feature = "lab")]
mod lab;
mod lastfm;
mod ledger;
mod lyric_fx;
mod media;
mod memory;
mod mini;
mod mixer;
mod mix_ui;
mod model;
mod stage;
mod sung;
mod verse;
use rust_glass::winit::window::{Fullscreen, Window};
mod changes;
mod library;
mod menus;
mod native;
mod offline;
mod pace;
mod pages;
mod phone;
mod playback;
mod proxy;
mod pulse;
mod quiz;
mod saving;
mod session;
mod settings;
#[cfg(windows)]
mod setup;
mod share;
mod shell;
mod shortcuts;
mod sidebar;
mod skin;
#[cfg(test)]
mod smoke;
mod spotify;
mod stats;
mod sync;
mod themes;
mod toolbar;
mod tray;
mod trouble;
mod ui_kit;
mod updater;
mod worker;

use i18n::{format_count, format_duration_long, label, subtitle, tf, tr};
use model::*;
use rust_glass::{context::HostCommand, input::Key, prelude::*, widgets::press::PressEffect};
use rustify_core::{
    actions,
    catalog::*,
    discord,
    downloads::{canonical_uri, OfflineKind, OfflineManifest, OfflinePlaylist},
    local_files, login, lyrics, playlist_extras,
    podcast::{self, ShowPage},
    releases, translation,
    user_data::{self, Preferences},
    weekly, youtube, ApiClient, AudioCache, AuthSession, Pathfinder, SpClient, SpotifyError,
};
use rustify_player::{Player, PlayerCommand, PlayerState, RepeatMode, SongSource, EQ_BANDS, EQ_MAX_DB};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use ui_kit::*;
use worker::{DownloadOutcome, Event, Jobs};

enum Auth {
    Checking,
    Start(&'static str),
    Waiting {
        code: String,
        url: String,
        base: String,
        end: Instant,
    },
    Ready(AuthSession),
    Approved(login::StoredSession),
}
/// A code to approve on Spotify's page, the page with the code in it and without, and until
/// when it is good.
pub(crate) struct Code {
    pub code: String,
    pub url: String,
    pub base: String,
    pub end: Instant,
}
/// Asks Spotify for a code, tells `shown` of it, and waits until it is approved on Spotify's
/// page: the new sign-in with the name of its account, or why not.
pub(crate) async fn approval(shown: impl FnOnce(Code)) -> Result<login::StoredSession, &'static str> {
    let Ok(d) = login::start_device_login(login::DEFAULT_SCOPES).await else {
        return Err(tr("Couldn’t request a code. Try again."));
    };
    let end = Instant::now() + Duration::from_secs(d.expires_in.min(3600));
    let url = if d.verification_uri_complete.is_empty() { d.verification_uri.clone() } else { d.verification_uri_complete };
    shown(Code { code: d.user_code, url, base: d.verification_uri, end });
    let mut wait = Duration::from_secs(d.interval.clamp(1, 60));
    loop {
        tokio::time::sleep(wait).await;
        if Instant::now() >= end {
            break;
        }
        match login::poll_device_token(&d.device_code).await {
            Ok(login::DevicePoll::Pending) => (),
            Ok(login::DevicePoll::SlowDown) => wait += login::SLOW_DOWN,
            Ok(login::DevicePoll::Denied) => return Err(tr("Request declined. You can try again.")),
            Ok(login::DevicePoll::Expired) => break,
            Ok(login::DevicePoll::Approved(mut session)) => {
                session.username = login::fetch_current_username(&session.access_token).await;
                return Ok(session);
            }
            // One lost request must not throw away a code that is still valid.
            Err(e) if login::poll_retryable(&e) => (),
            Err(_) => return Err(tr("Couldn't verify this code. Check your connection.")),
        }
    }
    Err(tr("Your code expired. Request a new one."))
}
struct Fourify {
    #[cfg(windows)]
    start_minimized: bool,
    window: Option<Arc<Window>>,
    auth: Auth,
    /// Whether the last connect attempt started the browser device flow.
    auth_device: bool,
    rx: mpsc::Receiver<Auth>,
    task: Option<tokio::task::JoinHandle<()>>,
    desk: Option<Desk>,
    glow: Option<ImageId>,
    login_since: Option<f64>,
    /// The proxy form of the sign-in screen, while it is open.
    proxy: Option<proxy::Form>,
    css: css::CssWatcher,
    /// See [`display_scale`]. `None` until there was a monitor to measure.
    display: Option<f32>,
    /// Saved interface settings used before the account session is ready.
    stored_zoom: i8,
    stored_reduce: bool,
    stored_skin: Option<Skin>,
    mini: mini::MiniWindow,
}
/// The smallest window the layout is made for, in points.
const MIN_SIZE: (f32, f32) = (760., 540.);
/// The interface at 100 %, compared to the points its layout is counted in.
const USUAL: f32 = 1.07;
/// How much larger that is on a monitor with `points` along its short side. Monitors grow with
/// their resolution, but only about half as fast: 1.15 for QHD and 1.41 for 4K without scaling.
fn display_scale(points: f32) -> f32 {
    (points / 1080.).sqrt().clamp(1., 1.5)
}
fn signed_out() -> PathBuf {
    user_data::data_dir().join("signed-out")
}
impl Fourify {
    /// Measures the monitor of the window. Returns whether that changes how large things are.
    fn measure_display(&mut self) -> bool {
        let Some(w) = &self.window else { return false };
        // Wayland tells which monitor a window is on once it is there, so the first look guesses.
        let guess = cfg!(target_os = "linux") && self.display.is_none();
        let monitor = w.current_monitor().or_else(|| guess.then(|| w.available_monitors().next())?);
        // On Windows winit panics when asked for the size of a monitor that was just unplugged.
        let Some(m) = monitor.filter(|m| !cfg!(windows) || m.refresh_rate_millihertz().is_some()) else { return false };
        let size = m.size();
        let display = display_scale(size.width.min(size.height) as f32 / w.scale_factor() as f32);
        self.display.replace(display) != Some(display)
    }
    fn sync_tray_visibility(&self) {
        tray::set_visible(self.window.as_ref().is_some_and(|w| {
            w.is_visible() != Some(false) && w.is_minimized() != Some(true)
        }));
    }
    fn pump_tray(&mut self, ctx: &mut Context) {
        let mut show = false;
        let mut hide = false;
        let mut quit = false;
        while let Some(command) = tray::next() {
            match command {
                tray::Command::Show => show = true,
                tray::Command::Hide => hide = true,
                tray::Command::Quit => quit = true,
                tray::Command::Toggle => {
                    if let Some(d) = self.desk.as_mut() {
                        d.toggle()
                    }
                }
                tray::Command::Next => {
                    if let Some(d) = self.desk.as_mut() {
                        d.skip(1)
                    }
                }
                tray::Command::Previous => {
                    if let Some(d) = self.desk.as_mut() {
                        d.skip(-1)
                    }
                }
                tray::Command::Notified => {
                    show = true;
                    if let Some(d) = self.desk.as_mut() {
                        d.open_notified(ctx)
                    }
                }
            }
        }
        if let Some(d) = self.desk.as_mut() {
            d.pump_hotkeys(ctx);
            d.pump_jam(ctx)
        }
        if quit {
            ctx.host_commands.push(HostCommand::Close);
        } else if show {
            ctx.show_window();
            tray::set_visible(true);
            if let Some(d) = self.desk.as_mut() {
                d.v.transition = Transition::Reveal;
                d.v.transition_at = -1.;
                d.v.entered = -1.;
                d.v.prev_route = None;
                d.v.prev_page = None;
                d.v.loading_done = None;
                d.v.loading_since = None;
            } else {
                self.login_since = None;
            }
        } else if hide {
            ctx.hide_window();
            tray::set_visible(false);
        }
    }
    /// Everything that is quick. The slow rest is in `closed`, once the window is gone.
    fn shutdown(&mut self) {
        if let Some(d) = self.desk.as_mut() {
            d.save();
            d.quiz_quit();
            d.player.stop();
            if let Some(r) = &d.presence {
                r.clear()
            }
            d.media = None;
            d.hotkeys = None;
        }
        // The process ends soon, and what was saved last must be on disk by then.
        saving::flush();
        tray::shutdown();
    }
    fn poll_auth(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Auth::Ready(s) => {
                    self.desk = Some(Desk::new(s));
                    self.login_since = None;
                    self.proxy = None;
                    self.auth = Auth::Checking;
                }
                Auth::Approved(s) => {
                    if login::save_stored_session(&s).is_ok() {
                        let _ = std::fs::remove_file(signed_out());
                        self.connect(false);
                    } else {
                        self.auth =
                            Auth::Start(tr("Can’t save the session. Check disk permissions."))
                    }
                }
                e => self.auth = e,
            }
        }
    }
    fn connect(&mut self, device: bool) {
        // Only pairing is cut off. A check of the saved login may be about to store a new token,
        // and the old one is worth nothing then.
        if let Some(t) = self.task.take().filter(|_| self.auth_device) {
            t.abort()
        }
        self.auth_device = device;
        let (tx, rx) = mpsc::channel();
        self.rx = rx;
        self.auth = Auth::Checking;
        self.task = Some(tokio::spawn(async move {
            let event = if !device {
                match AuthSession::from_default().await {
                    Ok(s) => Auth::Ready(s),
                    // A saved login that merely couldn't be checked is still good.
                    Err(e)
                        if login::poll_retryable(&e)
                            && login::load_stored_session().is_some() =>
                    {
                        Auth::Start(tr("Couldn't reach Spotify. Check your connection."))
                    }
                    Err(_) => Auth::Start(tr("Connect your Spotify account to get started.")),
                }
            } else {
                Self::pair(&tx).await
            };
            let _ = tx.send(event);
        }));
    }
    async fn pair(tx: &mpsc::Sender<Auth>) -> Auth {
        let shown = |c: Code| {
            let _ = tx.send(Auth::Waiting { code: c.code, url: c.url, base: c.base, end: c.end });
        };
        match approval(shown).await {
            Ok(session) => Auth::Approved(session),
            Err(why) => Auth::Start(why),
        }
    }
    fn login_screen(&mut self, ctx: &mut Context) {
        use updater::{update_primary, update_secondary};
        let t = if ctx.theme.reduce_motion {
            1.
        } else {
            stage::phase(ctx.time, *self.login_since.get_or_insert(ctx.time), 0.36)
        };
        if t < 1. {
            ctx.request_repaint();
        }
        welcome_panel("sign", ctx.screen, t, 0.).show(ctx, |ui| {
            let a = ui.available();
            let w = a.width();
            let primary = sub(a, 142., 306., w - 142., 58.);
            let secondary = sub(a, 0., 306., 130., 58.);
            if let Some(form) = &mut self.proxy {
                welcome_header(ui, tr("Proxy settings"), "", t, false);
                text(ui, sub(a, 0., 124., w - 276., 36.), tr("Proxy type"), 15., Weight::Medium, WHITE);
                form.mode(ui, sub(a, w - 266., 124., 266., 36.));
                // Escape first leaves the field. That happens while it is drawn, so ask before.
                let typing = form.typing;
                ui.in_rect("proxy", sub(a, 0., 172., w, 122.), |ui| form.fields(ui));
                let applied = ui.add_enabled(form.ready(), |ui| update_primary(ui, primary, tr("Apply and reconnect"), false, 0., false)) && form.apply(ui.ctx);
                if applied || update_secondary(ui, secondary, tr("Cancel")) || !typing && ui.ctx.input.take_key(Key::Escape) {
                    self.proxy = None
                }
                if applied && !(signed_out().exists() && matches!(self.auth, Auth::Start(_))) {
                    // A saved login may only have needed a way to Spotify.
                    self.connect(self.auth_device && login::load_stored_session().is_none())
                }
                return;
            }
            match &self.auth {
                Auth::Waiting {
                    code,
                    url,
                    base,
                    end,
                } => {
                    welcome_header(
                        ui,
                        tr("Connect Spotify"),
                        tr("Enter this code on the Spotify pairing page."),
                        t,
                        false,
                    );
                    let side = if w < 420. { 12. } else { 80. };
                    let code_box = sub(a, side, 147., w - 2. * side, 68.);
                    surface(ui, code_box, 21., 0.25);
                    center(ui, code_box.shrink(8.), code, 36., Weight::Bold, ACCENT);
                    center(
                        ui,
                        sub(a, 0., 222., w, 26.),
                        base,
                        14.,
                        Weight::Medium,
                        WHITE,
                    );
                    if update_primary(ui, primary, tr("Open in browser"), false, 0., false)
                        && url.starts_with("https://")
                    {
                        ui.ctx
                            .host_commands
                            .push(rust_glass::context::HostCommand::OpenUrl(url.clone()))
                    }
                    let secs = end.saturating_duration_since(Instant::now()).as_secs();
                    center(
                        ui,
                        sub(a, 0., 249., w, 28.),
                        &tf(
                            "Waiting for approval  ·  {time}",
                            &[("time", &format!("{}:{:02}", secs / 60, secs % 60))],
                        ),
                        14.,
                        Weight::Medium,
                        MUTED,
                    );
                    ui.ctx.request_repaint_after(Duration::from_millis(250));
                    if update_secondary(ui, secondary, tr("Cancel"))
                        || ui.ctx.input.take_key(Key::Escape)
                    {
                        if let Some(task) = self.task.take() {
                            task.abort()
                        }
                        self.rx = mpsc::channel().1;
                        self.auth = Auth::Start(tr("Sign in when you’re ready."));
                    }
                }
                Auth::Start(msg) => {
                    welcome_header(ui, tr("Welcome to Fourify"), msg, t, false);
                    let retry = !signed_out().exists();
                    center(
                        ui,
                        sub(a, 0., 178., w, 32.),
                        tr("Sign in through your browser"),
                        18.,
                        Weight::Semibold,
                        WHITE,
                    );
                    center(
                        ui,
                        sub(a, 0., 213., w, 28.),
                        tr("Use a one-time code to link this device to Spotify."),
                        14.,
                        Weight::Regular,
                        MUTED,
                    );
                    let slot = if retry {
                        primary
                    } else {
                        sub(a, 0., 306., w, 58.)
                    };
                    if update_primary(ui, slot, tr("Sign in with Spotify"), false, 0., false) {
                        self.connect(true)
                    } else if retry && update_secondary(ui, secondary, tr("Retry")) {
                        if self.auth_device || login::load_stored_session().is_none() {
                            self.connect(true)
                        } else {
                            self.connect(false)
                        }
                    }
                }
                _ => {
                    welcome_header(ui, tr("Fourify"), tr("Connecting to Spotify…"), t, true);
                    ui.in_rect("busy", sub(a, w * 0.5 - 14., 210., 28., 28.), |ui| {
                        ui.spinner();
                    });
                    ui.ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
            if !matches!(self.auth, Auth::Waiting { .. }) {
                let label = tr("Proxy settings");
                let size = ui.ctx.measure(label, 14., Weight::Semibold).x + 36.;
                if pill(ui, "proxy-settings", sub(a, (w - size) * 0.5, 255., size, 34.), label, None, false) {
                    self.proxy = Some(proxy::Form::default())
                }
            }
        });
    }
}
impl Fourify {
    /// The chosen version of the interface. `None` before the first choice.
    fn skin(&self) -> Option<Skin> {
        self.desk.as_ref().map_or(self.stored_skin, |d| d.extra.skin)
    }
    fn apply_skin(&self, ctx: &mut Context) {
        let skin = self.skin().unwrap_or_default();
        css::set_skin(skin);
        Look::of(skin, &Default::default()).apply(ctx)
    }
}
impl App for Fourify {
    fn zoom(&self) -> f32 {
        // Spotify's 100 % is about a step smaller than the glass layout's usual size.
        let usual = if self.skin() == Some(Skin::Spotify) { USUAL * 0.9 } else { USUAL };
        usual
            * self.display.unwrap_or(1.)
            * self
                .desk
                .as_ref()
                .map_or_else(|| zoom(self.stored_zoom), |d| zoom(d.extra.zoom))
    }
    fn render_scale(&self) -> f32 {
        match &self.window {
            Some(w) if cfg!(target_os = "android") => {
                phone::render_scale(w.scale_factor(), self.desk.as_ref().is_some_and(|d| d.extra.eco))
            }
            _ => 1.,
        }
    }
    fn decorations(&self) -> bool {
        !chrome::OWN_FRAME
    }
    fn corner_radius(&self) -> f32 {
        // DWM rounds the window on Windows, and a phone has the corners of its screen.
        if cfg!(any(windows, target_os = "macos", target_os = "android")) {
            0.
        } else {
            14.
        }
    }
    fn minimized_interval(&self) -> Option<Duration> {
        Some(Duration::from_millis(if self.desk.as_ref().is_some_and(Desk::remote_ab_active) { 125 } else { 400 }))
    }
    fn minimized_update(&mut self) {
        memory::hidden_tick();
        self.poll_auth();
        self.sync_tray_visibility();
        if let Some(d) = &mut self.desk {
            // A hidden window has no song quiz.
            d.quiz_away();
            let a = d.player.snapshot();
            d.poll_remote_ab_minimized(&a);
            d.local = a.clone();
            d.mix_tick();
            if let Some(media) = &mut d.media {
                d.v.media_error = media.sync(&a).is_err();
            }
            if d.v.connect_remote.is_empty() {
                d.audio = a;
            }
            d.sleep_poll(None);
            d.sync_discord();
            d.sync_tray();
        }
    }
    fn release_images(&mut self, ctx: &mut Context) {
        if let Some(d) = &mut self.desk {
            d.art.release(ctx);
            d.drop_share(ctx)
        }
        memory::released();
    }
    fn frame_limit(&self) -> Option<Duration> {
        self.desk.as_ref().and_then(|d| {
            if d.extra.eco {
                Some(Duration::from_micros(33333))
            } else {
                d.extra.fps_limit.interval()
            }
        })
    }
    fn host_window(&mut self, w: Arc<Window>) {
        chrome::native_frame(&w, true);
        tray::init(w.clone());
        tray::set_visible(true);
        #[cfg(windows)]
        if self.start_minimized {
            chrome::show_minimized(&w);
        }
        self.css.set_window(w.clone());
        self.window = Some(w);
        self.measure_display();
        // The window is back: on Android, Fourify came to the front again.
        sync::back();
        pulse::front(true);
    }
    fn window_dropped(&mut self) {
        self.window = None;
        self.css.clear_window();
        self.mini = mini::MiniWindow::default();
        tray::set_visible(false);
        pulse::front(false);
    }
    fn woken(&mut self, ctx: &mut Context) {
        self.pump_tray(ctx);
        // A covered window gets no frames, and the next song still needs its transition.
        if let Some(d) = self.desk.as_mut() {
            d.local = d.player.snapshot();
            d.mix_tick()
        }
    }
    fn closed(&mut self) {
        if let Some(d) = &mut self.desk {
            stats::close();
            d.connect.close();
            // The others hear that it ended, rather than that it was lost.
            if d.jam.take().is_some() {
                std::thread::sleep(Duration::from_millis(300))
            }
        }
    }

    fn setup(&mut self, ctx: &mut Context) {
        tray::set_waker(ctx.waker());
        ctx.theme.dark = true;
        ctx.theme.accent = ACCENT;
        ctx.theme.body_size = 15.;
        ctx.theme.scroll_bars = true;
        add_fonts(ctx);
        self.apply_skin(ctx);
        ctx.theme.reduce_motion = self.stored_reduce;
        ctx.quality = Quality::AutoReduced;
        self.css.poll();
        css::apply_to_context(ctx, ACCENT);
        self.glow = Some(glow(ctx));
        if !signed_out().exists() {
            self.connect(false)
        }
    }
    fn update(&mut self, ctx: &mut Context, info: &FrameInfo) {
        memory::shown();
        ctx.request_repaint_after(Duration::from_millis(400));
        if self.measure_display() {
            ctx.request_repaint()
        }
        self.sync_tray_visibility();
        self.poll_auth();
        if let Some(d) = self.desk.as_mut() {
            d.pump_hotkeys(ctx);
            d.pump_jam(ctx);
            history::announce(ctx);
        }
        self.css
            .set_enabled(self.desk.as_ref().is_some_and(|d| d.extra.custom_css));
        self.css.poll();
        css::apply_to_context(ctx, ACCENT);
        if let Some(w) = self.window.as_deref() {
            self.mini.observe(w);
        }
        let mut drew_mini = false;
        if self.skin().is_none() {
            if let Some(d) = self.desk.as_mut() {
                d.tick(ctx)
            }
            background(ctx, self.glow.unwrap(), DUSK);
            if let Some(skin) = skin::choose(ctx) {
                self.stored_skin = Some(skin);
                match self.desk.as_mut() {
                    Some(d) => d.set_skin(ctx, skin),
                    None => skin::store(skin),
                }
            }
        } else if let Some(d) = self.desk.as_mut() {
            d.tick(ctx);
            if self.mini.active() && !d.can_mini_player() {
                if let Some(w) = self.window.as_deref() { self.mini.exit(w); }
                d.v.mini_artwork.clear(ctx);
                d.v.mini_lyrics.clear();
            }
            if self.mini.active() {
                drew_mini = true;
                d.quiz_away();
                d.apply_look(ctx);
                if let Some(action) = d.mini_ui(ctx, self.glow.unwrap(), self.mini.lyrics_open()) {
                    if action == mini::MiniAction::Restore {
                        if let Some(w) = self.window.as_deref() { self.mini.exit(w); }
                        d.v.mini_artwork.clear(ctx);
                        d.v.mini_lyrics.clear();
                        ctx.set_focus(None);
                        ctx.request_repaint();
                    } else if action == mini::MiniAction::Lyrics {
                        if let Some(w) = self.window.as_deref() { self.mini.toggle_lyrics(w); }
                        ctx.request_repaint();
                    } else {
                        d.mini_action(action, ctx.time);
                    }
                }
            } else {
                d.shell(ctx, self.glow.unwrap());
                if std::mem::take(&mut d.v.mini_requested) && d.can_mini_player() {
                    if let Some(w) = self.window.as_deref() {
                        if self.mini.enter(w) {
                            d.v.search_history_open = false;
                            d.v.editing = false;
                            ctx.set_focus(None);
                            ctx.request_repaint();
                        }
                    }
                }
            }
            d.windows(self.window.as_deref());
            d.copy_debug_info(ctx, self.window.as_deref(), info);
            if d.v.logout {
                if std::fs::write(signed_out(), b"").is_ok() && login::logout().is_ok() {
                    if let Some(w) = self.window.as_deref() { self.mini.exit(w); }
                    d.v.mini_artwork.clear(ctx);
                    d.v.mini_lyrics.clear();
                    self.stored_zoom = d.extra.zoom;
                    self.stored_reduce = d.extra.reduce;
                    self.stored_skin = d.extra.skin;
                    d.extra.local_recent.clear();
                    d.extra.hidden_recent.clear();
                    d.shutdown(ctx);
                    self.desk = None;
                    #[cfg(windows)]
                    tray::thumbnail::status(None);
                    self.auth = Auth::Start(tr("Sign in to listen on this device."));
                } else {
                    d.v.logout = false;
                    let _ = std::fs::remove_file(signed_out());
                    ctx.toast(Some(Icon::Warning), tr("Couldn’t sign out. Try again."))
                }
            }
            if let Some(d) = self.desk.as_mut().filter(|d| d.v.reconnect) {
                self.stored_zoom = d.extra.zoom;
                self.stored_reduce = d.extra.reduce;
                self.stored_skin = d.extra.skin;
                d.shutdown(ctx);
                self.desk = None;
                self.connect(false);
            }
        } else {
            if let Some(w) = self.window.as_deref() { self.mini.exit(w); }
            self.apply_skin(ctx);
            background(ctx, self.glow.unwrap(), DUSK);
            self.login_screen(ctx)
        }
        if drew_mini {
            chrome::no_controls()
        } else if let Some(w) = &self.window {
            chrome::controls(ctx, w)
        }
        self.mini.finish_frame(ctx, drew_mini);
    }
    fn file_dropped(&mut self, ctx: &mut Context, p: &std::path::Path) {
        if let Some(d) = self.desk.as_mut() {
            if p.is_dir() || local_files::is_audio_file(p) {
                d.dropped(p.to_path_buf())
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("css")) {
                d.add_theme(ctx, p)
            } else {
                ctx.toast(Some(Icon::Warning), tr("This file type can’t be played"))
            }
        }
    }
    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        if self.mini.active()
            && !tray::exiting()
            && self.desk.as_ref().is_none_or(|d| !d.updater.installed && !d.updater.restarting())
        {
            if let Some(w) = self.window.as_deref() { self.mini.exit(w); }
            if let Some(d) = self.desk.as_mut() {
                d.v.mini_artwork.clear(ctx);
                d.v.mini_lyrics.clear();
            }
            ctx.set_focus(None);
            ctx.request_repaint();
            return false;
        }
        let minimize = self.desk.as_ref().is_none_or(|d| {
            d.extra.close_behavior == CloseBehavior::MinimizeToTray
                && !d.updater.installed
                && !d.updater.restarting()
        });
        if tray::enabled() && !tray::exiting() && minimize {
            ctx.hide_window();
            tray::set_visible(false);
            return false;
        }
        self.shutdown();
        true
    }
}
/// The fonts of the interface, for the window and for the cards that are drawn without one. Other
/// scripts come from the fonts of the system.
fn add_fonts(ctx: &mut Context) {
    for font in [
        include_bytes!("../../../assets/fonts/SpotifyMixUI-Regular.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUI-Bold.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUI-Cyrl-Regular.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUI-Cyrl-Bold.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Bold.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Extrabold.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Cyrl-Bold.ttf").as_slice(),
        include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Cyrl-Extrabold.ttf").as_slice(),
    ] {
        ctx.text.add_font(font.to_vec());
    }
    ctx.text.sans = "Spotify Mix UI".into();
    ctx.text.title = "Spotify Mix UI Title".into();
    ctx.text.sans_cyrillic = "Spotify Mix UI Cyrillic".into();
    ctx.text.title_cyrillic = "Spotify Mix UI Title Cyrillic".into();
}

/// The name of the desktop file and the icon on Linux. Wayland finds both by the id of the window.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const APP_ID: &str = "app.fourify.Player";

fn run_app() -> Result<(), String> {
    #[cfg(windows)]
    if let Some(result) = setup::startup() {
        return result;
    }
    let link = instance::link_arg(std::env::args_os().skip(1));
    let handoff = link.is_none()
        && std::env::args_os()
            .skip(1)
            .any(|arg| arg.to_str() == Some("--replace-instance"));
    #[cfg(windows)]
    rustify_core::time_zone::set_platform_lookup(native::time_zone);
    #[cfg(windows)]
    let startup = autostart::Mode::from_arg(
        std::env::args_os()
            .nth(1)
            .as_deref()
            .and_then(std::ffi::OsStr::to_str),
    );
    #[cfg(windows)]
    let background = startup != autostart::Mode::Off;
    #[cfg(not(windows))]
    let background = false;
    let instance = match instance::acquire(handoff, background) {
        instance::Start::First(guard) => {
            if let Some(link) = link {
                instance::keep_link(link)
            }
            guard
        }
        instance::Start::Existing => {
            #[cfg(windows)]
            if let Some(link) = &link {
                instance::hand_over(link)
            }
            return Ok(());
        }
    };
    #[cfg(not(target_os = "android"))]
    crash::keep(&user_data::data_dir());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let entered = rt.enter();
    let mut stored = std::fs::read(user_data::data_dir().join("interface.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<model::Extras>(&b).ok());
    if let Some(e) = &mut stored {
        themes::settle(e)
    }
    css::set_colors(stored.as_ref().map_or_else(Default::default, |e| e.colors));
    css::set_backdrop(stored.as_ref().is_some_and(|e| e.theme_background), false);
    if let Some(e) = &stored {
        themes::start(e.custom.as_deref())
    }
    let app = Fourify {
        #[cfg(windows)]
        start_minimized: startup == autostart::Mode::Minimized,
        window: None,
        auth: Auth::Start(tr("Sign in to listen on this device.")),
        auth_device: false,
        rx: mpsc::channel().1,
        task: None,
        desk: None,
        glow: None,
        login_since: None,
        proxy: None,
        css: css::CssWatcher::new(css::default_css_path()),
        display: None,
        stored_zoom: stored.as_ref().map_or(0, |e| e.zoom),
        stored_reduce: stored.as_ref().is_some_and(|e| e.reduce),
        stored_skin: stored.as_ref().and_then(|e| e.skin),
        mini: mini::MiniWindow::default(),
    };
    let result = run(
        Options {
            #[cfg(windows)]
            visible: !app.start_minimized,
            // Started with Windows into the tray: the drivers of the GPU and its shader compiler,
            // seconds of work, wait until the desktop is there. Opened before, it is all at once.
            gpu_delay: Some(Duration::from_secs(15)),
            title: tr("Fourify").into(),
            app_id: APP_ID.into(),
            icon: Some(chrome::app_icon()),
            size: (1340. * USUAL, 844. * USUAL),
            min_size: MIN_SIZE,
            ..Default::default()
        },
        app,
    );
    drop(entered);
    // Dropping the runtime would wait for a running file scan or an open folder dialog.
    rt.shutdown_timeout(Duration::from_millis(250));
    drop(instance);
    result
}

fn report_startup_error(error: &str) {
    let dir = user_data::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("startup-error.log"), format!("{error}\n"));
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let body: Vec<u16> = format!("{}\n\n{error}", tr("Fourify couldn’t start:"))
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let title: Vec<u16> = tr("Fourify").encode_utf16().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(body.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(target_os = "android")]
    android::report(&format!("Fourify couldn’t start: {error}"));
    #[cfg(not(windows))]
    eprintln!("Fourify couldn’t start: {error}");
}

#[test]
fn larger_monitors_get_a_larger_interface() {
    let at = |points: f32| (display_scale(points) * 100.).round() / 100.;
    assert_eq!([1080., 1440., 2160.].map(at), [1., 1.15, 1.41]);
    assert_eq!(at(768.), 1., "a small one keeps its points");
    assert_eq!(at(0.), 1., "and so does one of unknown size");
    assert_eq!(at(8640.), 1.5);
}

/// Runs Fourify until its window closes.
pub fn main() {
    native::tune_allocator();
    let _ = i18n::init_for_launch();
    if let Err(error) = run_app() {
        report_startup_error(&error);
    }
}

struct Desk {
    #[cfg(windows)]
    startup: Option<(Instant, autostart::Mode)>,
    dj: dj::PanelState,
    dj_access: Option<bool>,
    connect: connect::Receiver,
    media: Option<media::Media>,
    hotkeys: Option<hotkeys::Hotkeys>,
    /// The Jam this app takes part in.
    jam: Option<jam::Jam>,
    jobs: Jobs,
    rx: mpsc::Receiver<Event>,
    player: Player,
    audio: Arc<PlayerState>,
    local: Arc<PlayerState>,
    prefs: Preferences,
    extra: Extras,
    downloads: OfflineManifest,
    download: Option<offline::ActiveDownload>,
    presence: Option<discord::DiscordPresence>,
    route: Route,
    pages: Pages,
    loading: HashMap<Route, u64>,
    errors: HashMap<Route, &'static str>,
    serial: u64,
    likes: HashSet<String>,
    pending: Option<changes::Undo>,
    art: Art,
    mixer: mixer::Mixer,
    themes: themes::Themes,
    updater: updater::Updater,
    news: Option<updater::News>,
    v: View,
    look: Look,
    #[cfg(feature = "lab")]
    lab: lab::Lab,
}
