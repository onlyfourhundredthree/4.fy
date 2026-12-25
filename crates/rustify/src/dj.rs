use super::*;
use rust_glass::geometry::{lerp, smoothstep};
use rustify_core::dj::{self, URI};

mod mark;
mod panel;
mod ring;
#[cfg(test)]
mod tests;
mod thread;
use thread::Thread;

const MINT: Color = Color::hex(0x19e68c);
const PICK: &str = "Let DJ pick";
/// Where the button is while no bar shows it.
pub const NOWHERE: Rect = rect(-99., -99., 32., 32.);
const SUGGESTIONS: &[&str] = &[
    "Melodic techno for a morning workout",
    "Play my old favorites",
    "Late night synthwave",
    "Find new artists I might like",
    "Chill jazz for cooking",
];

struct Job {
    rx: mpsc::Receiver<Result<dj::Page, &'static str>>,
    append: bool,
    revision: u64,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort()
    }
}

pub struct PanelState {
    pub open: bool,
    pub editing: bool,
    just_opened: bool,
    pub anchor: Rect,
    pub bounds: Rect,
    draft: String,
    job: Option<Job>,
    applying: Option<(u64, Option<usize>)>,
    next: Option<dj::Cursor>,
    refill_for: Option<(u64, String)>,
    advance_from: Option<(String, usize)>,
    skip_pending: bool,
    segment: Option<usize>,
    thread: Thread,
    /// Where the request that is sent next sets off, from the lower left corner of the panel.
    origin: Option<Rect>,
    last_tick: f64,
    last_clip: String,
}

impl Default for PanelState {
    fn default() -> Self {
        Self {
            open: false,
            editing: false,
            just_opened: false,
            anchor: Rect::default(),
            bounds: Rect::default(),
            draft: String::new(),
            job: None,
            applying: None,
            next: None,
            refill_for: None,
            advance_from: None,
            skip_pending: false,
            segment: None,
            thread: Thread::default(),
            origin: None,
            last_tick: 0.,
            last_clip: String::new(),
        }
    }
}

impl PanelState {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.applying.is_some()
    }
    pub(crate) fn waiting(&self) -> bool {
        matches!(self.applying, Some((_, None))) || self.job.as_ref().is_some_and(|j| !j.append)
    }
    pub fn cancel(&mut self) {
        if self.thread.thinking.is_some() {
            // Playback can cancel a request outside the painter, without a Context.
            self.thread.note(self.last_tick, tr("Request canceled."));
        }
        self.job = None;
        self.applying = None;
        self.next = None;
        self.refill_for = None;
        self.advance_from = None;
        self.skip_pending = false;
        self.segment = None;
    }
    fn spoken(&mut self, now: f64, track: &Track) {
        if let Some(clip) = &track.narration {
            if track.uri != self.last_clip || self.thread.thinking.is_some() {
                self.thread.answer(now, &clip.text);
                self.last_clip = track.uri.clone();
            }
        }
    }
}

impl Desk {
    fn dj_load(&mut self, ctx: &mut Context, more: bool, prompt: Option<String>) {
        let cursor = if more { self.dj.next.clone() } else { None };
        if !more {
            if prompt
                .as_ref()
                .is_some_and(|p| p.chars().count() > 500 || p.chars().any(char::is_control))
            {
                self.dj.origin = None;
                self.dj.thread.note(ctx.time, tr("Enter a request of up to 500 characters."));
                return;
            }
            let shown = match prompt.as_deref() {
                Some(q) if SUGGESTIONS.contains(&q) => tr(q),
                Some(q) => q,
                None => tr(PICK),
            };
            let from = self.dj.origin.take();
            self.dj.thread.ask(ctx.time, shown, from, Some(false));
            if prompt.is_some() {
                self.dj.draft.clear();
            }
            self.v.pending_play = None;
            self.v.restore = None;
            self.dj.skip_pending = false;
            self.dj.advance_from = None;
        }
        let api = self.jobs.api.clone();
        let market = self.v.market.clone();
        let (tx, rx) = mpsc::channel();
        let task = tokio::spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(40), async {
                if let Some(page) = cursor {
                    page.load(&api).await
                } else if let Some(q) = prompt {
                    dj::request(&api, &market, &q).await
                } else {
                    dj::start(&api).await
                }
            })
            .await
            .unwrap_or(Err(tr("Spotify DJ timed out. Try again.")));
            let _ = tx.send(result);
        });
        let revision = self
            .dj
            .applying
            .map_or(self.audio.context_revision, |(n, _)| n.wrapping_add(1));
        self.dj.job = Some(Job {
            rx,
            append: more,
            revision,
            task,
        });
    }

    pub fn dj_tick(&mut self, ctx: &mut Context) {
        self.dj.last_tick = ctx.time;
        let active = self.remote_target().is_none() && self.audio.context_uri == URI;
        if self.local.empty_next_serial != self.v.empty_next_serial {
            self.v.empty_next_serial = self.local.empty_next_serial;
            if active {
                let current = self
                    .audio
                    .now_playing
                    .as_ref()
                    .map(|t| (t.uri.clone(), self.audio.context_index));
                if !self.dj.waiting() && current.is_some() {
                    self.dj.advance_from = current.clone();
                    self.dj.refill_for = current.map(|(uri, _)| (self.audio.context_revision, uri));
                    self.dj_load(ctx, true, None);
                } else if self.dj.waiting() {
                    self.dj.advance_from = current;
                }
                if !self.dj.open || !self.dj.job.as_ref().is_some_and(|job| job.append) {
                    ctx.toast(Some(Icon::Info), tr("Loading more music from DJ…"));
                }
            } else if self.remote_target().is_none() {
                ctx.toast(Some(Icon::Info), tr("No more tracks in the queue."));
            }
        }
        // A fade can leave the previous queue visible for several UI frames.
        if let Some((revision, added)) = self.dj.applying {
            if revision == self.audio.context_revision {
                return;
            }
            self.dj.applying = None;
            if !active || self.audio.context_revision != revision.wrapping_add(1) {
                self.dj.cancel();
                return;
            }
            self.dj.segment = added.map(|n| self.audio.context_len.saturating_sub(n));
            if let Some((uri, index)) = self.dj.advance_from.take() {
                // A track that ended while the page loaded is already advancing
                // inside the player; only skip here if the current track is still playing.
                if self.audio.context_index == index
                    && self
                        .audio
                        .now_playing
                        .as_ref()
                        .is_some_and(|t| t.uri == uri)
                {
                    if self.audio.upcoming.is_empty() {
                        ctx.toast(Some(Icon::Info), tr("DJ found no playable tracks."));
                    } else {
                        self.player.next();
                    }
                }
            }
        }
        if active && !self.dj.waiting() {
            if let Some(t) = self.audio.now_playing.as_ref() {
                self.dj.spoken(ctx.time, t)
            }
        }
        if let Some(job) = &self.dj.job {
            if job.revision != self.audio.context_revision || (job.append && !active) {
                self.dj.cancel();
                return;
            }
            let result = match job.rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err(tr("DJ stopped responding. Try again.")),
            };
            let append = job.append;
            let revision = job.revision;
            self.dj.job = None;
            match result {
                Ok(mut page) => {
                    for track in page.tracks.iter_mut().filter(|t| t.narration.is_some()) {
                        track.title = tr("DJ is speaking").into();
                    }
                    self.dj.applying = Some((revision, append.then_some(page.tracks.len())));
                    self.dj.next = page.next;
                    self.dj.refill_for = None;
                    if page.missed_voice && !self.extra.skip_dj_speech {
                        ctx.toast(
                            Some(Icon::Info),
                            tr("Some DJ speech is unavailable. Music will continue."),
                        )
                    }
                    if append {
                        self.player.send(PlayerCommand::AppendDj {
                            revision,
                            tracks: page.tracks,
                        });
                    } else {
                        self.v.started = true;
                        self.dj.segment = None;
                        if self.extra.skip_dj_speech {
                            if let Some(t) = page.tracks.iter().find(|t| t.narration.is_some()) {
                                self.dj.spoken(ctx.time, t);
                            }
                        }
                        if page.tracks.first().is_some_and(|t| t.narration.is_none()) {
                            self.dj.thread.answer(ctx.time, tr("Your set is ready."));
                        }
                        self.player.play_context(
                            tr("Spotify DJ").into(),
                            URI.into(),
                            page.tracks,
                            0,
                        );
                    }
                }
                Err(e) => {
                    // `rustify_core::dj` reports fixed English messages.
                    let message = tr(e);
                    if append {
                        self.dj.next = None
                    }
                    if e == dj::UNAVAILABLE {
                        self.set_dj_access(false);
                    }
                    self.dj.thread.note(ctx.time, message);
                    self.dj.skip_pending = false;
                    self.dj.advance_from = None;
                    if !self.dj.open {
                        ctx.toast(Some(Icon::Warning), message)
                    }
                }
            }
            return;
        }
        if !active {
            self.dj.cancel();
            return;
        }
        if self.dj.skip_pending
            && self
                .audio
                .upcoming
                .iter()
                .any(|u| u.track.narration.is_none())
        {
            self.dj.skip_pending = false;
            if self
                .audio
                .now_playing
                .as_ref()
                .is_some_and(|t| t.narration.is_some())
            {
                self.dj_skip_speech(ctx)
            }
        }
        // A transferred DJ queue has no local page cursor. Start one continuation
        // when it runs out, keeping the current track and any transferred songs.
        let current = self
            .audio
            .now_playing
            .as_ref()
            .map(|t| t.uri.clone())
            .unwrap_or_default();
        if self.dj.refill_for.as_ref().is_some_and(|(revision, uri)| {
            *revision != self.audio.context_revision || *uri != current
        }) {
            self.dj.refill_for = None;
        }
        let low = self
            .audio
            .context_len
            .saturating_sub(self.audio.context_index)
            <= 7;
        if self.dj.next.is_some() && self.audio.playing && low {
            self.dj_load(ctx, true, None);
        } else if self.dj.next.is_none()
            && self.dj.advance_from.is_none()
            && !self.dj.waiting()
            && !self.audio.paused
            && !self.audio.audio_loading
            && self.audio.now_playing.is_some()
            && self.audio.upcoming.is_empty()
            && self.dj.refill_for.is_none()
        {
            self.dj.refill_for = Some((self.audio.context_revision, current));
            self.dj_load(ctx, true, None);
        }
    }
    pub fn set_dj_access(&mut self, allowed: bool) {
        if self.dj_access == Some(allowed) {
            return;
        }
        if !allowed {
            self.dj_close();
        }
        self.dj_access = Some(allowed);
        self.extra.dj_access = Some(allowed);
        self.save();
    }
    pub fn open_dj(&mut self) {
        self.dj.open = true;
        self.dj.just_opened = true;
        self.v.search_history_open = false;
        self.v.menu = None;
    }
    /// A DJ card or link opens the DJ menu, or says why this account cannot use it.
    pub fn open_dj_checked(&mut self, ctx: &mut Context) {
        if self.dj_access == Some(true) {
            self.open_dj();
        } else {
            if self.dj_access.is_none() {
                self.jobs.dj_access();
            }
            ctx.toast(Some(Icon::Warning), tr(rustify_core::dj::UNAVAILABLE));
        }
    }
    /// Clicking the DJ card or its sidebar entry opens the DJ, or closes it when open.
    pub fn toggle_dj(&mut self, ctx: &mut Context) {
        if self.dj.open {
            self.dj_escape(ctx);
        } else {
            self.open_dj_checked(ctx);
        }
    }
    pub fn dj_close(&mut self) {
        self.dj.open = false;
        self.dj.editing = false;
    }
    /// Gives up on a request that is not answered yet. The set that plays goes on.
    fn dj_stop(&mut self, now: f64) {
        self.dj.job = None;
        self.dj.skip_pending = false;
        self.dj.advance_from = None;
        self.dj.thread.note(now, tr("Request canceled."));
    }
    pub fn dj_escape(&mut self, ctx: &mut Context) {
        self.dj_close();
        ctx.set_focus(None);
    }
    pub fn dj_skip_speech(&mut self, ctx: &mut Context) {
        if let Some(i) = self
            .audio
            .upcoming
            .iter()
            .position(|u| u.track.narration.is_none())
        {
            self.player.play_upcoming(i)
        } else if self.dj.job.is_some() || self.dj.applying.is_some() || self.dj.next.is_some() {
            self.dj.skip_pending = true;
            if self.dj.job.is_none() && self.dj.applying.is_none() {
                self.dj_load(ctx, true, None)
            }
        } else {
            self.dj_load(ctx, false, None)
        }
    }
    pub fn dj_pick(&mut self, ctx: &mut Context) {
        if self.dj.waiting() {
            return;
        }
        if let Some(segment) = self
            .dj
            .segment
            .filter(|i| self.audio.context_uri == URI && *i > self.audio.context_index)
        {
            if let Some(index) = self.audio.upcoming.iter().position(
                |u| matches!(u.source,rustify_player::UpcomingSource::Context(n) if n>=segment),
            ) {
                let voice = self
                    .audio
                    .upcoming
                    .get(index)
                    .is_some_and(|u| u.track.narration.is_some());
                let from = self.dj.origin.take();
                self.dj.thread.ask(ctx.time, tr(PICK), from, voice.then_some(true));
                if !voice {
                    self.dj.thread.answer(ctx.time, tr("Your set is ready."));
                }
                self.player.play_upcoming(index);
                return;
            }
        }
        self.dj_load(ctx, false, None)
    }
    /// Closes the panel when a click lands outside it. The click that hit a
    /// player control is allowed to complete first.
    pub fn dj_dismiss(&mut self, ctx: &mut Context) {
        if self.dj.just_opened {
            self.dj.just_opened = false;
            return;
        }
        if self.dj.open
            && ctx.input.released
            && ctx
                .input
                .pointer
                .is_some_and(|p| !self.dj.bounds.contains(p) && !self.dj.anchor.contains(p))
        {
            self.dj_close()
        }
    }
}

pub fn artwork(ui: &mut Ui, a: Rect, audio: &PlayerState) {
    let size = a.width().min(a.height());
    ui.painter().fill(a, size * 0.09, Color::hex(0x0b59b4));
    let (time, level) = if ui.ctx.theme.reduce_motion {
        (0., 0.)
    } else {
        (
            ui.ctx.time as f32,
            ui.ctx.animate(
                ui.make_id("dj-amplitude"),
                audio.dj_level,
                Tuning::new(0.10, 1.),
            ),
        )
    };
    mark::logo(ui, a.center(), size * 0.74, time, level);
}
