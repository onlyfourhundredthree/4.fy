//! The page of the settings: groups of lines on a few tabs. A line says what it changes and nothing
//! else. Versions and how everything stands are on the last tab, [`Tab::About`].
use super::*;
use check::Check;
use menus::Menu;
use std::cell::Cell;

/// The tabs, in the order the page shows them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    General,
    Sound,
    Appearance,
    Accounts,
    Keyboard,
    About,
}
impl Tab {
    /// A phone has no keyboard for shortcuts.
    pub fn here() -> impl Iterator<Item = (Self, &'static str)> {
        let all = [
            (Self::General, "General"),
            (Self::Sound, "Sound"),
            (Self::Appearance, "Appearance"),
            (Self::Accounts, "Accounts"),
            (Self::Keyboard, "Keyboard"),
            (Self::About, "About"),
        ];
        all.into_iter().filter(|(tab, _)| *tab != Self::Keyboard || !cfg!(target_os = "android"))
    }
}

thread_local! {
    /// Where the card begins that gets lines right now, see [`card`].
    static CARD: Cell<Option<f32>> = const { Cell::new(None) };
}
/// Space at the sides of a card.
const PAD: f32 = 16.;
/// Where the project that Fourify started from, and the one behind `rustify_core::playplay`, live.
const RUSTIFY: &str = "github.com/Davidonchik/rustify";
const SOURCE: &str = "https://github.com/onlyfourhundredthree/4.fy";

/// The ground of a card.
pub fn ground(ui: &mut Ui, a: Rect, round: f32) {
    let theme = css::active();
    let color = theme.surface_bg.unwrap_or_else(|| Color::white(0.05));
    ui.painter().fill(a, round, color.fade(theme.surface_opacity.unwrap_or(1.)))
}
/// Lines on one ground, below a title and a few words at the end of that line. Without any line, as
/// when a search finds none of them, nothing is there.
fn card(ui: &mut Ui, key: &str, title: &str, aside: &str, f: impl FnOnce(&mut Ui)) {
    let id = ui.make_id(("settings-card", key));
    let height: f32 = ui.ctx.try_get(id).unwrap_or(0.);
    let spacing = std::mem::replace(&mut ui.spacing, 0.);
    if height > 0. {
        ui.space(if title.is_empty() { 16. } else { 24. });
        if !title.is_empty() {
            let a = row(ui, 32.);
            mark_heading(ui, a, title);
            let w = ui.ctx.measure(title, 17., Weight::Bold).x + 16.;
            text(ui, sub(a, 2., 0., a.width() - 2., 26.), title, 17., Weight::Bold, text_color());
            right(ui, sub(a, w, 1., (a.width() - w - 2.).max(0.), 26.), aside, 13., Weight::Regular, muted_color())
        }
        let a = Rect::from_min_size(ui.next_pos(), vec2(ui.available_width(), height));
        ground(ui, a, 18.)
    }
    let top = ui.next_pos().y;
    let around = CARD.replace(Some(top));
    f(ui);
    CARD.set(around);
    let now = ui.next_pos().y - top;
    ui.spacing = spacing;
    if (now - height).abs() > 0.4 {
        ui.ctx.set(id, now);
        ui.ctx.request_relayout()
    }
}
/// Whether something at `y` is the first in its card. What follows has a line above it.
fn first(y: f32) -> bool {
    CARD.get().is_none_or(|top| y <= top + 1.)
}
/// A settings line with a control of `size` points at its end. A label without enough room wraps.
/// Outside of a card the line has a ground of its own.
pub fn setting_row(ui: &mut Ui, label: &str, size: f32) -> Rect {
    let w = ui.available_width();
    let gap = if size > 0. { size + 14. } else { 0. };
    let l = ui.layout_text(label, &TextStyle::new(15.).weight(Weight::Medium).wrap((w - PAD * 2. - gap).max(60.)));
    let a = row(ui, (l.size.y + 28.).max(50.).round());
    if CARD.get().is_none() {
        ground(ui, a, 13.)
    } else if !first(a.top()) {
        ui.painter().fill(rect(a.left() + PAD, a.top(), w - PAD * 2., 1.), 0., Color::white(0.06))
    }
    ui.painter().text(vec2(a.left() + PAD, (a.center().y - l.size.y * 0.5).round()), &l, text_color());
    sub(a, w - size - 14., ((a.height() - 34.) * 0.5).round(), size, 34.)
}
/// A few words that belong to the line above them.
pub fn note(ui: &mut Ui, s: &str) {
    let w = ui.available_width() - PAD * 2.;
    let l = ui.layout_text(s, &TextStyle::new(13.).wrap(w));
    // Below a line there is some room already.
    let above = if first(ui.next_pos().y) { 14. } else { -5. };
    let a = row(ui, l.size.y + above + 14.);
    ui.painter().text(vec2(a.left() + PAD, a.top() + above), &l, muted_color())
}
/// What is not a line, with the space at the sides of a card.
pub fn inside(ui: &mut Ui, key: &str, f: impl FnOnce(&mut Ui)) {
    let (at, w) = (ui.next_pos(), ui.available_width());
    let a = rect(at.x + PAD, at.y, w - PAD * 2., 4_000.);
    let used = ui.in_rect_sized(key, a, |ui| {
        ui.spacing = 8.;
        f(ui)
    });
    row(ui, used.1.y + 14.);
}
/// Width of a control in most lines.
pub fn control_width(ui: &Ui) -> f32 {
    (ui.available_width() * 0.42).clamp(156., 220.)
}
/// A switch at the end of , which is 34 points high.
pub fn toggle(ui: &mut Ui, key: &str, b: Rect, name: &str, on: &mut bool) -> bool {
    // The flat one of the Spotify look is smaller.
    let (x, y) = if ui.ctx.theme.flat.is_some() { (36.5, 5.) } else { (52., 3.) };
    let r = ui.in_rect(key, sub(b, b.width() - x, y, x, 34. - y), |ui| ui.add(Toggle::new(on).scale(0.86).tint(accent_color())));
    ui.ctx.access_label(r.id, name);
    r.changed()
}
/// A line with a switch. Returns whether it was pressed.
pub fn switch_row(ui: &mut Ui, label: &str, mut on: bool) -> bool {
    let b = setting_row(ui, label, 52.);
    toggle(ui, label, b, label, &mut on)
}
/// A button as wide as its words, at the end of `b`, and what is left of `b` before it.
fn end_button(ui: &mut Ui, key: impl std::hash::Hash, b: Rect, name: &str) -> bool {
    let w = button_width(ui, name, 14., 32., 72.).min(b.width());
    pill(ui, key, sub(b, b.width() - w, 0., w, 34.), name, None, false)
}
fn end_width(ui: &mut Ui, name: &str) -> f32 {
    button_width(ui, name, 14., 32., 72.)
}

/// Whether each word of `query` is in one of the `labels`, as they are shown or in English.
fn hits(query: &str, labels: &[&str]) -> bool {
    let mut all = String::new();
    for label in labels {
        for text in [*label, tr(label)] {
            all.push_str(text);
            all.push(' ');
            for key in i18n::keys_for(text) {
                all.push_str(key);
                all.push(' ')
            }
        }
    }
    let all = all.to_lowercase();
    query.split_whitespace().all(|word| all.contains(word))
}
/// The lines of the page: all of a tab, or of every tab those that a search finds.
pub struct Lines {
    query: String,
    /// The tab that the lines come from.
    tab: &'static str,
    /// The search names the group or the tab itself, so everything in it is shown.
    whole: bool,
    found: bool,
}
impl Lines {
    fn new(query: &str) -> Self {
        Self { query: query.trim().to_lowercase(), tab: "", whole: false, found: false }
    }
    fn searching(&self) -> bool {
        !self.query.is_empty()
    }
    /// Whether something with this label is shown. `words` are others that people look for.
    fn hit(&mut self, label: &str, words: &[&str]) -> bool {
        let hit = self.whole || !self.searching() || hits(&self.query, &[&[label], words].concat());
        self.found |= hit;
        hit
    }
    fn named(&mut self, label: &str, f: impl FnOnce(&mut Self)) {
        let whole = self.whole;
        self.whole |= self.searching() && !label.is_empty() && hits(&self.query, &[label]);
        f(self);
        self.whole = whole
    }
    fn card(&mut self, ui: &mut Ui, title: &str, f: impl FnOnce(&mut Ui, &mut Self)) {
        self.card_with(ui, title, title, "", f)
    }
    fn card_with(&mut self, ui: &mut Ui, key: &str, title: &str, aside: &str, f: impl FnOnce(&mut Ui, &mut Self)) {
        // Among what a search finds, the lines without a title have the name of their tab.
        let title = if title.is_empty() && self.searching() { self.tab } else { title };
        self.named(title, |s| card(ui, key, tr(title), aside, |ui| f(ui, s)))
    }
    /// A line with room for a control. `None` when a search hides it: its control must not be there
    /// for the keyboard either.
    fn line(&mut self, ui: &mut Ui, label: &str, words: &[&str], size: f32) -> Option<Rect> {
        self.hit(label, words).then(|| setting_row(ui, tr(label), size))
    }
    fn switch(&mut self, ui: &mut Ui, label: &str, words: &[&str], on: bool) -> bool {
        self.hit(label, words) && switch_row(ui, tr(label), on)
    }
    /// A line with one of several choices. Returns another one once it is taken.
    fn choice(&mut self, ui: &mut Ui, label: &str, words: &[&str], options: &[&str], now: usize) -> Option<usize> {
        if !self.hit(label, words) {
            return None;
        }
        let size = ui.ctx.theme.body_size;
        let widest = options.iter().map(|o| ui.ctx.measure(o, size, Weight::Semibold).x).fold(0., f32::max) + 50.;
        let b = setting_row(ui, tr(label), control_width(ui).max(widest));
        let mut n = now;
        let picked = ui.in_rect(label, b, |ui| {
            let combo = ComboBox::new(&mut n, options).width(b.width());
            if options.len() > 7 { combo.max_height(260.) } else { combo }.show(ui)
        });
        (picked && n != now).then_some(n)
    }
    /// A line with a button. Returns whether it was pressed.
    fn button(&mut self, ui: &mut Ui, label: &str, words: &[&str], name: &str, icon: Option<Icon>) -> bool {
        if !self.hit(label, words) {
            return false;
        }
        let least = button_width(ui, name, 14., if icon.is_some() { 54. } else { 32. }, 72.);
        let w = least.min(ui.available_width() * 0.56);
        let b = setting_row(ui, tr(label), w);
        pill(ui, label, b, name, icon, false)
    }
    /// A line that only says something.
    fn fact(&mut self, ui: &mut Ui, label: &str, value: &str) {
        if value.is_empty() || !self.hit(label, &[value]) {
            return;
        }
        let w = ui.available_width() - PAD * 2.;
        let name = ui.layout_text(tr(label), &TextStyle::new(14.).weight(Weight::Medium));
        let l = ui.layout_text(value, &TextStyle::new(14.).wrap((w - name.size.x - 20.).max(w * 0.4)));
        let a = row(ui, (l.size.y + 22.).max(42.).round());
        let mut p = ui.painter();
        if !first(a.top()) {
            p.fill(rect(a.left() + PAD, a.top(), w, 1.), 0., Color::white(0.06))
        }
        p.text(vec2(a.left() + PAD, (a.center().y - name.size.y * 0.5).round()), &name, text_color());
        p.text(vec2(a.right() - PAD - l.size.x, (a.center().y - l.size.y * 0.5).round()), &l, muted_color())
    }
}

/// Takes the place called `label` out of the menu, or puts it back.
fn set_shown(hidden: &mut Vec<String>, label: &str, shown: bool) {
    hidden.retain(|h| h != label);
    if !shown {
        hidden.push(label.into())
    }
}
/// "6 followers • 5 following", as under the name on the profile page of Spotify.
fn follow_counts(followers: u64, following: u64) -> String {
    let following = tf("{count} following", &[("count", &format_count(following))]);
    format!("{} • {following}", i18n::tn("{count} follower", "{count} followers", followers))
}
/// When the stats sync last went through: the time, and the day too when it was not today.
fn synced_at(ms: u64) -> String {
    let local = ms as i64 + i64::from(stats::utc_offset()) * 60_000;
    let (day, min) = (local.div_euclid(stats::DAY), local.rem_euclid(stats::DAY) / 60_000);
    let time = format!("{:02}:{:02}", min / 60, min % 60);
    if day == stats::today() {
        return time;
    }
    let (y, m, d) = model::civil_from_days(day);
    format!("{d:02}.{m:02}.{y} {time}")
}
/// What is wrong with the stats sync, if something is.
fn sync_trouble(phase: &sync::Phase) -> Option<&'static str> {
    use sync::Phase;
    Some(match phase {
        Phase::Unready => tr("The sync server isn’t set up yet. Fourify will try again later."),
        Phase::Unreachable => tr("Couldn’t reach the sync server. Fourify will try again later."),
        Phase::Spotify => tr("Spotify didn’t confirm this account to the sync server. Fourify will try again later."),
        Phase::Full => tr("Your account already has 8 devices in sync. Remove one from another device."),
        Phase::Removed => tr("This device was removed from sync on another device."),
        Phase::Starting | Phase::Working | Phase::Synced => return None,
    })
}

impl Desk {
    pub fn settings(&mut self, ui: &mut Ui) {
        self.settings_head(ui);
        // The line of the check says so again while it can be seen.
        if let Check::Running(seen) = &mut self.v.check {
            *seen = false
        }
        let mut s = Lines::new(&self.v.settings_query);
        if !s.searching() {
            let (tabs, labels): (Vec<_>, Vec<_>) = Tab::here().map(|(tab, label)| (tab, tr(label))).unzip();
            let on = tabs.iter().position(|t| *t == self.v.settings_tab).unwrap_or(0);
            if let Some(n) = pages::choice_line(ui, "settings-tabs", &labels, on) {
                self.v.settings_tab = tabs[n];
                ui.ctx.request_relayout()
            }
            return self.settings_tab(ui, tabs[on], &mut s);
        }
        for (tab, label) in Tab::here() {
            s.tab = label;
            s.named(label, |s| self.settings_tab(ui, tab, s))
        }
        if !s.found {
            let a = row(ui, 132.);
            ui.painter().icon(vec2(a.center().x, a.top() + 30.), 26., Icon::Search, muted_color());
            center(ui, sub(a, 0., 58., a.width(), 26.), tr("No settings found"), 17., Weight::Semibold, WHITE);
            center(ui, sub(a, 0., 86., a.width(), 22.), tr("Try another word or phrase"), 13., Weight::Regular, MUTED)
        }
    }
    /// The title with the search, which has a line of its own where the title leaves no room.
    fn settings_head(&mut self, ui: &mut Ui) {
        let (at, w) = (ui.next_pos(), ui.available_width());
        page_title(ui, tr("Settings"));
        let b = if w >= 560. {
            let h = ui.next_pos().y - ui.spacing - at.y;
            rect(at.x + w - 250., at.y + ((h - 38.) * 0.5).round(), 250., 38.)
        } else {
            row(ui, 38.)
        };
        let r = ui.in_rect("settings-search", b, |ui| ui.add(TextEdit::new(&mut self.v.settings_query).search().hint(tr("Search settings")).width(b.width())));
        ui.ctx.access_label(r.id, tr("Search settings"));
        self.v.editing |= r.focused
    }
    fn settings_tab(&mut self, ui: &mut Ui, tab: Tab, s: &mut Lines) {
        match tab {
            Tab::General => self.general_settings(ui, s),
            Tab::Sound => self.sound_settings(ui, s),
            Tab::Appearance => self.appearance_settings(ui, s),
            Tab::Accounts => self.account_settings(ui, s),
            Tab::Keyboard => self.keyboard_settings(ui, s),
            Tab::About => self.about_settings(ui, s),
        }
    }

    fn general_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        s.card_with(ui, "general", "", "", |ui, s| {
            self.language_setting(ui, s);
            #[cfg(windows)]
            self.startup_setting(ui, s);
            // A phone has no close button and no tray.
            if !cfg!(target_os = "android") {
                let stays = self.extra.close_behavior == CloseBehavior::MinimizeToTray;
                if s.switch(ui, "Keep playing when the window is closed", &["Close button should minimize the Fourify window", "tray", "window"], stays) {
                    self.extra.close_behavior = if stays { CloseBehavior::Quit } else { CloseBehavior::MinimizeToTray };
                    self.save()
                }
                if stays && !tray::enabled() && !s.searching() {
                    note(ui, tr("This desktop has no tray, so closing the window quits Fourify."))
                }
            }
            #[cfg(windows)]
            {
                if s.switch(ui, "Open Spotify links in Fourify", &["browser"], !self.extra.no_spotify_links) {
                    self.extra.no_spotify_links ^= true;
                    self.save();
                    crate::setup::sync_spotify_links(!self.extra.no_spotify_links)
                }
                if s.switch(ui, "Notify about new releases", &["New releases from artists you follow", "notification"], !self.extra.no_release_alerts) {
                    self.extra.no_release_alerts ^= true;
                    self.save()
                }
            }
            if s.switch(ui, "Send anonymous usage statistics", &["Privacy", "analytics", "data"], !self.extra.no_counts) {
                self.extra.no_counts ^= true;
                self.save();
                crate::pulse::set(!self.extra.no_counts)
            }
        });
        s.card(ui, "Storage", |ui, s| self.storage_settings(ui, s));
        s.card(ui, "Internet", |ui, s| {
            if s.hit("Proxy", &["Proxy type", "Apply and reconnect", "HTTP", "SOCKS5"]) {
                let size = control_width(ui);
                let b = setting_row(ui, tr("Proxy"), size);
                let proxy = &mut self.v.proxy;
                proxy.mode(ui, b);
                if proxy.manual() {
                    inside(ui, "proxy-fields", |ui| proxy.fields(ui))
                } else {
                    proxy.typing = false
                }
                self.v.editing |= proxy.typing;
                if proxy.ready() {
                    let name = tr("Apply and reconnect");
                    let mut pressed = false;
                    inside(ui, "proxy-apply", |ui| pressed = action(ui, name, Icon::Check, true));
                    if pressed {
                        self.v.reconnect = self.v.proxy.apply(ui.ctx)
                    }
                }
            }
            if s.hit("Check connection", &["Something doesn’t load or play?", "internet", "server", "error"]) {
                self.connection_check(ui)
            }
        })
    }
    fn language_setting(&mut self, ui: &mut Ui, s: &mut Lines) {
        let now = self.extra.language.unwrap_or_else(i18n::current);
        let names = Language::ALL.map(|l| l.native_name());
        let Some(n) = s.choice(ui, "Language", &[], &names, now.index()) else { return };
        let next = Language::from_index(n);
        self.extra.language = Some(next);
        i18n::set(next);
        self.v.lang_at = ui.ctx.time.max(0.001);
        self.save();
        tray::refresh_language();
        // Spotify's own titles are in the old language.
        self.pages.retain(|r, _| matches!(r, Route::Profile | Route::Library(_)));
        self.loading.clear();
        self.errors.clear();
        self.reload(Route::library());
        ui.ctx.request_repaint()
    }
    #[cfg(windows)]
    fn startup_setting(&mut self, ui: &mut Ui, s: &mut Lines) {
        use crate::autostart::Mode;
        // Refresh external changes without querying the registry every frame.
        let now = match self.startup {
            Some((at, mode)) if at.elapsed() < Duration::from_secs(1) => mode,
            _ => {
                let mode = Mode::current().unwrap_or_default();
                self.startup = Some((Instant::now(), mode));
                mode
            }
        };
        let options = [tr("No"), tr("Yes"), tr("Minimized")];
        let words = ["Launch Fourify on Windows startup", "autostart"];
        if let Some(n) = s.choice(ui, "Start with Windows", &words, &options, now as usize) {
            if [Mode::Off, Mode::Normal, Mode::Minimized][n].apply().is_err() {
                ui.ctx.toast(Some(Icon::Warning), tr("Couldn’t change Windows startup settings."))
            }
            self.startup = None
        }
    }
    fn storage_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        let qualities = AudioQuality::ALL.map(|q| tr(q.label()));
        if let Some(n) = s.choice(ui, "Download quality", &["Downloads"], &qualities, self.extra.download_quality.index()) {
            self.extra.download_quality = AudioQuality::from_index(n);
            self.save()
        }
        // Android has one folder for them.
        if cfg!(target_os = "android") {
            s.fact(ui, "Download folder", offline::PHONE_FOLDER)
        } else {
            let folder = self.download_dir();
            let name = folder.file_name().map_or_else(|| folder.display().to_string(), |n| n.to_string_lossy().into_owned());
            if s.button(ui, "Download folder", &["Downloads"], &name, Some(Icon::Folder)) {
                self.pick_download_folder(ui.ctx, None)
            }
        }
        if let Some(e) = self.v.export.as_ref().filter(|_| !s.searching()) {
            let label = if e.canceling {
                tr("Canceling…").to_owned()
            } else if e.total > 0 {
                tf("Downloading {done} of {total}", &[("done", &e.done.to_string()), ("total", &e.total.to_string())])
            } else {
                tr("Downloading…").to_owned()
            };
            let current = e.current.clone();
            let w = end_width(ui, tr("Cancel"));
            let b = setting_row(ui, &label, w);
            if outline(ui, "cancel-export", b, tr("Cancel")) {
                self.cancel_export(ui.ctx)
            }
            if !current.is_empty() {
                note(ui, &current)
            }
            ui.ctx.request_repaint_after(Duration::from_millis(33))
        }
        const LIMITS: [u32; 5] = [128, 256, 512, 1024, 2048];
        let now = LIMITS.iter().position(|v| *v as u64 == self.prefs.audio_cache_limit_mb as u64).unwrap_or(2);
        if let Some(n) = s.choice(ui, "Cache limit", &["Cache limit after restart", "storage"], &["128 MB", "256 MB", "512 MB", "1 GB", "2 GB"], now) {
            self.prefs.audio_cache_limit_mb = LIMITS[n] as _;
            self.save();
            ui.ctx.toast(Some(Icon::Info), tr("The new limit counts after a restart"))
        }
        let clear = tr("Clear");
        let (w, size) = (end_width(ui, clear), format!("{} MB", self.v.cache_bytes.unwrap_or(0) >> 20));
        let said = ui.ctx.measure(&size, 14., Weight::Regular).x + 13.;
        if let Some(b) = s.line(ui, "Cache", &["Clear cache", "storage"], w + said) {
            text(ui, sub(b, 0., 0., said, 34.), &size, 14., Weight::Regular, muted_color());
            if end_button(ui, "clear-cache", b, clear) {
                self.popup(ui.ctx, Menu::Clear)
            }
        }
    }

    /// The device the sound comes out of, as the system calls it.
    pub fn output_name(&self) -> &str {
        match &self.extra.output {
            None => tr("System default"),
            Some(id) => self.v.outputs.as_ref().and_then(|list| list.iter().find(|(k, _)| k == id)).map_or(tr("Selected output"), |(_, name)| name),
        }
    }
    fn sound_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        s.card_with(ui, "sound", "", "", |ui, s| {
            let output = self.output_name().to_owned();
            if s.button(ui, "Audio output", &["Choose device", "speaker"], &output, Some(Icon::Devices)) {
                self.v.pane = Pane::AudioOutput;
                self.jobs.outputs()
            }
            let qualities = AudioQuality::ALL.map(|q| tr(q.label()));
            if let Some(n) = s.choice(ui, "Streaming quality", &["kbps", "FLAC"], &qualities, self.extra.audio_quality.index()) {
                self.extra.audio_quality = AudioQuality::from_index(n);
                rustify_core::spclient::set_audio_quality(self.extra.audio_quality);
                self.save();
                if self.remote_target().is_none() && self.audio.now_playing.is_some() {
                    self.player.reload_audio()
                }
            }
            if s.switch(ui, "Same volume for every song", &["loudness", "normalize"], !self.extra.no_even) {
                self.extra.no_even ^= true;
                self.player.equalizer().set_even(!self.extra.no_even);
                self.save()
            }
            // The DJ sets the order itself.
            let dj = self.audio.context_uri == rustify_core::dj::URI;
            if ui.add_enabled(!dj, |ui| s.switch(ui, "Auto-advance", &["next song"], self.audio.auto_advance)) {
                self.player.set_auto_advance(!self.audio.auto_advance)
            }
        });
        if s.hit("Equalizer", &["Bass", "Treble", "Preset", "EQ"]) {
            ui.space(6.);
            self.equalizer(ui)
        }
    }

    fn appearance_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        s.card_with(ui, "appearance", "", "", |ui, s| {
            let skin = Skin::ALL.iter().find(|(skin, _)| *skin == css::skin()).map_or("", |(_, name)| tr(name));
            let words = ["Themes", "skin", "Spotify", "Floating island", "Liquid Glass", "Color themes", "Element colors", "Background of the window", "Custom CSS (hot-reload)"];
            if s.button(ui, "Theme", &words, skin, Some(Icon::Palette)) {
                self.visit(Route::Themes)
            }
            let now = self.extra.zoom.clamp(-ZOOM_STEPS, ZOOM_STEPS);
            let sizes: Vec<_> = (-ZOOM_STEPS..=ZOOM_STEPS).map(|n| format!("{:.0}%", zoom(n) * 100.)).collect();
            let sizes: Vec<_> = sizes.iter().map(String::as_str).collect();
            if let Some(n) = s.choice(ui, "Interface size", &["Zoom level", "scale"], &sizes, (now + ZOOM_STEPS) as usize) {
                let to = n as i8 - ZOOM_STEPS;
                self.rescale(ui.ctx, if to == 0 { 0 } else { to - now })
            }
            if css::skin() == Skin::Glass && s.switch(ui, "Blurred artwork", &["background"], !self.extra.plain) {
                self.extra.plain ^= true;
                self.save()
            }
            if !css::island() && s.switch(ui, "Library as covers only", &["compact"], self.extra.compact) {
                let next = !self.extra.compact;
                self.fold_library(next)
            }
            if !css::spotify() {
                self.glass_settings(ui, s)
            }
        });
        s.card(ui, "Lyrics", |ui, s| {
            let sizes = ["Small", "Normal", "Large"].map(tr);
            if let Some(n) = s.choice(ui, "Text size", &[], &sizes, self.extra.lyric_size) {
                self.extra.lyric_size = n;
                self.save()
            }
            let modes = LyricMode::ALL.map(|(_, label)| tr(label));
            if let Some(n) = s.choice(ui, "Highlight", &["karaoke"], &modes, self.extra.lyric_mode as usize) {
                self.extra.lyric_mode = LyricMode::ALL[n].0;
                self.save()
            }
            let effects = LyricFx::ALL.map(|(_, label)| tr(label));
            if let Some(n) = s.choice(ui, "Lyric animation", &["fx", "effect", "lyrics", "glow", "full screen"], &effects, self.extra.lyric_fx as usize) {
                self.extra.lyric_fx = LyricFx::ALL[n].0;
                self.save()
            }
            let size = control_width(ui);
            if let Some(b) = s.line(ui, "Timing adjustment", &["offset"], size) {
                let mut to = self.extra.offset;
                if icon(ui, "earlier", sub(b, 0., 0., 34., 34.), Icon::Minus, tr("Delay by 100 ms"), false) {
                    to = (to - 100).max(-5000)
                }
                if icon(ui, "later", sub(b, size - 34., 0., 34., 34.), Icon::Plus, tr("Advance by 100 ms"), false) {
                    to = (to + 100).min(5000)
                }
                if pill(ui, "offset-reset", b.shrink2(vec2(40., 0.)), &format!("{to:+} ms"), None, false) {
                    to = 0
                }
                if to != self.extra.offset {
                    self.extra.offset = to;
                    self.save()
                }
            }
        });
        s.card(ui, "Show in the menu", |ui, s| self.menu_settings(ui, s));
        s.card(ui, "Performance", |ui, s| {
            let qualities = ArtworkQuality::ALL.map(|q| tr(q.label()));
            if let Some(n) = s.choice(ui, "Artwork quality", &["covers"], &qualities, self.extra.artwork as usize) {
                self.set_artwork(ui.ctx, ArtworkQuality::ALL[n])
            }
            const LIMITS: [(FpsLimit, &str); 3] = [(FpsLimit::Fps60, "60 fps"), (FpsLimit::Fps90, "90 fps"), (FpsLimit::Adaptive, "Adaptive")];
            let now = LIMITS.iter().position(|(l, _)| *l == self.extra.fps_limit).unwrap_or(2);
            if let Some(n) = s.choice(ui, "Frame rate limit", &["fps", "Hz"], &LIMITS.map(|(_, label)| tr(label)), now) {
                self.extra.fps_limit = LIMITS[n].0;
                self.save()
            }
            if s.switch(ui, "Energy saver, 30 fps", &["battery"], self.extra.eco) {
                self.extra.eco ^= true;
                self.save()
            }
            if s.switch(ui, "Reduce motion", &["animation"], self.extra.reduce) {
                self.extra.reduce ^= true;
                self.save()
            }
        })
    }
    /// The glass. The window itself shows what a change does.
    fn glass_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        use glass::GlassStyle;
        let before = self.extra.glass;
        let mut done = false;
        // How round the corners are is a matter of its own.
        let presets = GlassStyle::PRESETS.map(|(_, preset)| GlassStyle { round: before.round, ..preset });
        let mut labels: Vec<_> = GlassStyle::PRESETS.iter().map(|(label, _)| tr(label)).collect();
        let now = presets.iter().position(|p| *p == before).unwrap_or(presets.len());
        if now == presets.len() {
            labels.push(tr("Custom"))
        }
        if let Some(n) = s.choice(ui, "Glass", &["Liquid Glass"], &labels, now) {
            self.extra.glass = presets[n.min(presets.len() - 1)];
            done = true
        }
        // The sliders fold out below. Whoever looks for the glass finds all of them.
        let id = ui.make_id("glass-open");
        let mut open = ui.ctx.try_get::<bool>(id).unwrap_or(false);
        if !s.searching() {
            let b = setting_row(ui, tr("Fine-tune the glass"), 34.);
            if icon(ui, "glass-open", b, if open { Icon::ChevronUp } else { Icon::ChevronDown }, tr("Fine-tune the glass"), false) {
                open ^= true;
                ui.ctx.set(id, open);
                ui.ctx.request_relayout()
            }
        }
        let sliders = if open || s.searching() { &GlassStyle::SLIDERS[..] } else { &[] };
        for &(label, field, usual) in sliders {
            let size = (ui.available_width() * 0.55).clamp(180., 300.);
            let Some(b) = s.line(ui, label, &["Glass"], size) else { continue };
            let set = *field(&mut self.extra.glass);
            let mut value = set.map_or_else(|| usual(&ui.ctx.theme).round(), f32::from);
            let r = ui.in_rect(label, sub(b, 0., 1., size - 74., 32.), |ui| {
                ui.add(Slider::new(&mut value, 0.0..=100.0).step(1.).scale(0.59).width(ui.available_width()).tint(accent_color()).track_color(Color::white(0.18)))
            });
            ui.ctx.access_label(r.id, tr(label));
            right(ui, sub(b, size - 70., 0., 40., 34.), &format!("{value:.0}%"), 13., Weight::Medium, MUTED);
            if r.changed() {
                *field(&mut self.extra.glass) = Some(value as u8)
            }
            // A drag is written down when it ends.
            done |= r.released || r.changed() && !r.held;
            if set.is_some() && icon(ui, (label, "reset"), sub(b, size - 28., 3., 28., 28.), Icon::Undo, tr("Reset"), false) {
                *field(&mut self.extra.glass) = None;
                done = true
            }
        }
        if before != self.extra.glass {
            ui.ctx.request_repaint()
        }
        if done {
            self.save()
        }
    }
    /// Which places have a button on every page. One without it opens from here.
    fn menu_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        // Liked Songs are in the library, and only the phone has a button for them.
        let liked = phone::on() && !css::spotify();
        let open = end_width(ui, tr("Open"));
        for (_, label, route) in library::places().into_iter().filter(|(_, label, _)| liked || *label != "Liked Songs") {
            let mut shown = self.place_shown(label);
            let Some(b) = s.line(ui, label, &["Menu"], if shown { 52. } else { open + 64. }) else { continue };
            if !shown && pill(ui, ("open-place", label), sub(b, 0., 0., open, 34.), tr("Open"), None, false) {
                self.visit(route)
            }
            if toggle(ui, label, b, &tf("Show {name} in the menu", &[("name", tr(label))]), &mut shown) {
                set_shown(&mut self.extra.hidden_places, label, shown);
                self.save();
                ui.ctx.request_relayout()
            }
        }
    }

    fn account_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        if s.hit("Spotify account", &["Sign out", "Open profile"]) {
            ui.space(6.);
            self.account(ui)
        }
        s.card(ui, "Discord", |ui, s| {
            if s.switch(ui, "Share listening activity", &["Discord Rich Presence"], self.extra.discord) {
                self.extra.discord ^= true;
                self.discord_changed()
            }
            // On a phone Discord shows the Spotify card only, see `DESKTOP_DISCORD`.
            if self.extra.discord && DESKTOP_DISCORD {
                if let Some(n) = s.choice(ui, "Show in Discord as", &[], &["Fourify", "Spotify"], self.extra.discord_source as usize) {
                    self.extra.discord_source = [DiscordSource::Own, DiscordSource::Spotify][n];
                    self.discord_changed()
                }
            }
            if self.extra.discord && !self.extra.own_presence() && !s.searching() {
                note(ui, tr("For this, link Spotify in Discord under Connections."))
            }
        });
        if rustify_core::lastfm::available() {
            s.card(ui, "Last.fm", lastfm_settings)
        }
        s.card(ui, "Stats sync", sync_settings)
    }
    fn account(&mut self, ui: &mut Ui) {
        // On a phone the words need the room, and the button has a line of its own.
        let tight = ui.available_width() < 420.;
        let a = row(ui, if tight { 148. } else { 94. });
        ground(ui, a, 18.);
        let exit = button_width(ui, tr("Sign out"), 14., 32., 118.);
        if let Some(p) = self.pages.get(&Route::Profile).cloned() {
            if let Page::Profile(user) = p.as_ref() {
                let face = sub(a, 15., 14., 66., 66.);
                self.cover(ui, face, &user.avatar, true, Icon::User);
                let left = 98.;
                let wide = a.width() - left - if tight { PAD } else { exit + 39. };
                let status = self.plan_name();
                if let Some(me) = library::own_profile(user) {
                    // The page of the profile tells who follows the listener and whom they follow.
                    self.ensure(&me);
                    let mut open = hit(ui, "me-face", face, tr("Open profile")).0.clicked();
                    open |= link_text_ex(ui, "me-name", sub(a, left, 10., wide, 32.), &user.display_name, 22., Weight::Bold, WHITE).0;
                    text(ui, sub(a, left, 42., wide, 21.), &status, 13.5, Weight::Regular, MUTED);
                    let line = match self.pages.get(&me).map(AsRef::as_ref) {
                        Some(Page::User(u)) => follow_counts(u.followers, u.following),
                        _ => tr("Open profile").into(),
                    };
                    open |= link_text_ex(ui, "me-counts", sub(a, left, 63., wide, 21.), &line, 13.5, Weight::Regular, MUTED).0;
                    if open {
                        self.go(me)
                    }
                } else {
                    text(ui, sub(a, left, 14., wide, 36.), &user.display_name, 22., Weight::Bold, WHITE);
                    text(ui, sub(a, left, 49., wide, 25.), &status, 14., Weight::Regular, MUTED)
                }
            }
        } else {
            text(ui, sub(a, 18., 14., a.width() - 36. - if tight { 0. } else { exit + 20. }, 66.), tr("Spotify account"), 19., Weight::Semibold, WHITE)
        }
        let b = if tight { sub(a, PAD, 96., a.width() - PAD * 2., 36.) } else { sub(a, a.width() - 19. - exit, 28., exit, 38.) };
        if pill(ui, "exit", b, tr("Sign out"), None, false) {
            self.popup(ui.ctx, Menu::Logout)
        }
    }
    fn plan_name(&self) -> String {
        if self.v.plan.is_empty() { tr("Signed in with Spotify").into() } else { format!("Spotify {}, {}", self.v.plan, self.v.market) }
    }

    fn keyboard_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        s.card_with(ui, "keyboard", "", "", |ui, s| {
            if s.switch(ui, "Media keys", &[], !self.extra.no_keys) {
                self.extra.no_keys ^= true;
                self.save()
            }
            if !self.extra.no_keys && self.v.media_error && !s.searching() {
                note(ui, tr("Media session unavailable. Toggle to retry."))
            }
            if cfg!(windows) {
                if s.switch(ui, "Shortcuts in other windows", &["hotkeys"], self.extra.hotkeys) {
                    self.extra.hotkeys ^= true;
                    self.save()
                }
                if self.extra.hotkeys && !s.searching() {
                    let taken = self.hotkeys.as_ref().map(|h| h.taken.join(", ")).filter(|keys| !keys.is_empty());
                    match taken {
                        Some(keys) => note(ui, &tf("Used by another program: {keys}", &[("keys", &keys)])),
                        None => note(ui, tr("Ctrl+Alt+Shift with Space plays or pauses, with ← and → changes the track, with ↑ and ↓ the volume")),
                    }
                }
            }
        });
        let waiting = self.v.recording.is_some();
        let aside = if waiting { tr("Backspace: no keys · Esc: cancel") } else { tr("Press a line to change its keys") };
        s.card_with(ui, "shortcuts", "Keyboard shortcuts", aside, |ui, s| {
            let found: Vec<_> = shortcuts::Action::all().filter(|a| s.hit(a.label(), &[&self.extra.shortcuts.label(*a)])).collect();
            if !found.is_empty() {
                self.shortcut_lines(ui, &found)
            }
        })
    }

    /// Everything about this build, what it works with and how that stands.
    fn about_settings(&mut self, ui: &mut Ui, s: &mut Lines) {
        if s.hit("About Fourify", &["Check for updates", "version"]) {
            ui.space(6.);
            self.about_head(ui)
        }
        s.card(ui, "Versions", |ui, s| {
            s.fact(ui, "Fourify", updater::CURRENT_VERSION);
            let build = [env!("RUSTIFY_BUILD"), std::env::consts::OS, std::env::consts::ARCH].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>();
            s.fact(ui, "Build", &build.join(" · "));
            s.fact(ui, "SpotiRip-Lossless", &tf("Spotify {version} for Linux", &[("version", rustify_core::spclient::PLAYPLAY_CLIENT)]));
            // yt-dlp is the desktop's way to the audio of YouTube Music; Android asks YouTube
            // itself (`youtube::native`), so there is no yt-dlp to show there.
            if youtube::PLAYS && !cfg!(target_os = "android") {
                use youtube::ytdlp::Status;
                let said = match youtube::ytdlp::status() {
                    Status::Missing => tr("Downloaded before the first song").into(),
                    Status::Installing => tr("Downloading…").into(),
                    Status::Ready(version) => version,
                    Status::Failed(why) => tf("Couldn’t download it: {error}", &[("error", &why)]),
                };
                s.fact(ui, "yt-dlp", &said)
            }
            s.fact(ui, "Spotify Connect", &format!("{} · Spotify {}", connect::SPIRC, rustify_core::client::SPOTIFY_DESKTOP_VERSION));
            s.fact(ui, "YouTube Music", youtube::innertube::CLIENT_VERSION)
        });
        s.card(ui, "Status", |ui, s| self.status_facts(ui, s));
        s.card(ui, "This device", |ui, s| {
            // Asking the system takes a moment, so it is asked once.
            let machine = self.v.machine.get_or_insert_with(debug_info::machine);
            for (label, value) in machine.iter() {
                s.fact(ui, label, value)
            }
            s.fact(ui, "Graphics", &ui.ctx.graphics.clone());
            if s.button(ui, "Debug info", &["Copy debug info", "bug"], tr("Copy"), Some(Icon::Copy)) {
                self.v.copy_debug_info = Some("Debug info copied")
            }
        });
        s.card(ui, "Licenses", |ui, s| {
            s.fact(ui, "Fourify", tr("Independent of Spotify AB"));
            s.fact(ui, "Rustify", &format!("MIT · {RUSTIFY}"));
            s.fact(ui, "SpotiRip-Lossless", "CC BY-NC-SA 4.0 · github.com/mcbabel/SpotiRip-Lossless");
            if s.button(ui, "Source code", &["license"], "GitHub", Some(Icon::Link)) {
                ui.ctx.host_commands.push(HostCommand::OpenUrl(SOURCE.into()))
            }
        })
    }
    fn about_head(&mut self, ui: &mut Ui) {
        let label = tr("Check for updates");
        let w = button_width(ui, label, 14., 54., 120.);
        let narrow = ui.available_width() < w + 270.;
        let a = row(ui, if narrow { 142. } else { 94. });
        ground(ui, a, 18.);
        fourify_mark(ui, a.min + vec2(48., 47.), 56.);
        let words = a.width() - 90. - if narrow { PAD } else { w + 30. };
        text(ui, sub(a, 90., 20., words, 30.), "Fourify", 21., Weight::Bold, WHITE);
        let checking = self.updater.checking();
        // Until it has checked it has nothing to say.
        let status = Some(self.updater.summary()).filter(|s| !s.is_empty()).unwrap_or_else(|| tf("Version {version}", &[("version", updater::CURRENT_VERSION)]));
        text(ui, sub(a, 90., 50., words, 22.), &status, 14., Weight::Regular, MUTED);
        let b = if narrow { sub(a, PAD, 90., a.width() - PAD * 2., 36.) } else { sub(a, a.width() - w - 19., 28., w, 38.) };
        if ui.add_enabled(!checking, |ui| pill(ui, "check-update", b, label, Some(Icon::Download), false)) {
            self.updater.check_now();
        }
    }
    /// How each part stands, as far as Fourify knows.
    fn status_facts(&mut self, ui: &mut Ui, s: &mut Lines) {
        s.fact(ui, "Spotify account", &self.plan_name());
        s.fact(ui, "Spotify Connect", tr(&self.v.connect.status));
        let discord = if !self.extra.discord {
            tr("Off").to_owned()
        } else if !self.extra.own_presence() {
            tr("Shown by Spotify").to_owned()
        } else {
            match &self.presence {
                Some(p) if p.accounts() >= 2 => tf("Connected on {count} accounts", &[("count", &p.accounts().to_string())]),
                Some(p) if p.connected() => tr("Connected").to_owned(),
                _ => tr("Waiting for the Discord desktop app.").to_owned(),
            }
        };
        s.fact(ui, "Discord", &discord);
        if rustify_core::lastfm::available() {
            let now = lastfm::status();
            let said = match now.link {
                lastfm::Link::On(name) if now.waiting > 0 => format!("{name} · {}", tf("Songs waiting to be sent: {count}", &[("count", &now.waiting.to_string())])),
                lastfm::Link::On(name) => name,
                _ => tr("Off").to_owned(),
            };
            s.fact(ui, "Last.fm", &said)
        }
        let now = sync::status();
        let synced = match sync_trouble(&now.phase) {
            Some(why) => why.to_owned(),
            None if now.synced > 0 => tf("Encrypted · last at {time}", &[("time", &synced_at(now.synced))]),
            None => tr("Syncing…").to_owned(),
        };
        s.fact(ui, "Stats sync", &synced);
        if !cfg!(target_os = "android") {
            let works = self.media.is_some() && !self.v.media_error;
            s.fact(ui, "Media keys", if self.extra.no_keys { tr("Off") } else if works { tr("Works") } else { tr("Unavailable") })
        }
        // Another device plays what is shown then.
        let own = &self.local;
        let plays = own.now_playing.as_ref().map(|_| playback::localized_format(&own.format_label)).filter(|f| !f.is_empty());
        s.fact(ui, "Playing format", plays.as_deref().unwrap_or(tr("Nothing playing")));
        s.fact(ui, "Audio engine", own.audio_backend);
        s.fact(ui, "Song server", &rustify_core::access_point::host())
    }
}

/// Last.fm, which keeps a list of the songs one hears.
fn lastfm_settings(ui: &mut Ui, s: &mut Lines) {
    use crate::lastfm::{self, Link};
    const LABEL: &str = "Scrobble to Last.fm";
    if !s.hit(LABEL, &["Last.fm", "scrobble"]) {
        return;
    }
    let now = lastfm::status();
    match &now.link {
        Link::Off | Link::Failed => {
            // Not the Connect of Spotify, with its own word.
            let connect = tr("Connect|account");
            let w = end_width(ui, connect);
            let b = setting_row(ui, tr(LABEL), w);
            if end_button(ui, "lastfm-connect", b, connect) {
                lastfm::connect()
            }
            if now.link == Link::Failed {
                note(ui, tr("Couldn’t reach Last.fm. Try again in a moment."))
            } else if now.revoked {
                note(ui, tr("Last.fm no longer accepts Fourify. Connect again to go on."))
            }
        }
        Link::Asking | Link::Waiting(_) => {
            let waiting = matches!(now.link, Link::Waiting(_));
            let open = if waiting { end_width(ui, tr("Open page")) + 8. } else { 0. };
            let cancel = end_width(ui, tr("Cancel"));
            let b = setting_row(ui, tr(LABEL), open + cancel);
            if waiting && pill(ui, "lastfm-open", sub(b, 0., 0., open - 8., 34.), tr("Open page"), None, false) {
                lastfm::open_again()
            }
            if end_button(ui, "lastfm-cancel", b, tr("Cancel")) {
                lastfm::cancel()
            }
            note(ui, if waiting { tr("Allow Fourify on the Last.fm page that opened in your browser. This page updates on its own.") } else { tr("Asking Last.fm…") })
        }
        Link::On(name) => {
            let w = end_width(ui, tr("Disconnect"));
            let b = setting_row(ui, name, w);
            if end_button(ui, "lastfm-disconnect", b, tr("Disconnect")) {
                lastfm::disconnect()
            }
        }
    }
}

/// The stats sync between the devices of the account (see [`crate::sync`]). Every device takes
/// part: there is no turning it off. One taken out on another device joins again from here.
fn sync_settings(ui: &mut Ui, s: &mut Lines) {
    if !s.hit("Stats sync", &["sync", "devices"]) {
        return;
    }
    let now = sync::status();
    if now.phase == sync::Phase::Removed {
        let again = tr("Join again");
        let w = end_width(ui, again);
        let b = setting_row(ui, tr("This device was removed from sync on another device."), w);
        if end_button(ui, "sync-join", b, again) {
            sync::join_again()
        }
        return;
    }
    for d in &now.devices {
        let name = tr(sync::kind_name(&d.kind));
        if d.here {
            let here = tr("This device");
            let w = ui.ctx.measure(here, 14., Weight::Regular).x + 2.;
            let b = setting_row(ui, name, w);
            right(ui, b, here, 14., Weight::Regular, muted_color());
            continue;
        }
        let w = end_width(ui, tr("Remove"));
        let b = setting_row(ui, name, w);
        if end_button(ui, ("sync-remove", &d.id), b, tr("Remove")) {
            sync::remove(&d.id)
        }
        if !d.shares {
            note(ui, tr("Its plays come here once Fourify opens on it."))
        }
    }
    match sync_trouble(&now.phase) {
        Some(why) => note(ui, why),
        None if now.devices.is_empty() => note(ui, tr("Syncing…")),
        None => (),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_leave_the_menu_and_come_back_once() {
        let mut hidden = Vec::new();
        set_shown(&mut hidden, "Stats", false);
        set_shown(&mut hidden, "Stats", false);
        set_shown(&mut hidden, "Song quiz", false);
        assert_eq!(hidden, ["Stats", "Song quiz"]);
        set_shown(&mut hidden, "Stats", true);
        assert_eq!(hidden, ["Song quiz"]);
        assert!(!library::places().iter().any(|(_, p, _)| ["Home", "Library", "Settings"].contains(p)), "these always stay");
    }
    #[test]
    fn the_account_card_counts_its_people() {
        assert_eq!(follow_counts(6, 5), "6 followers • 5 following");
        assert_eq!(follow_counts(1, 1), "1 follower • 1 following");
    }
    #[test]
    fn a_search_finds_lines_by_their_old_names_and_groups_by_their_title() {
        let mut s = Lines::new("  Zoom LEVEL ");
        assert!(s.searching() && s.hit("Interface size", &["Zoom level", "scale"]) && s.found);
        assert!(!s.hit("Reduce motion", &["animation"]));
        s.named("Lyrics", |s| assert!(!s.hit("Text size", &[]), "another group"));
        let mut s = Lines::new("lyrics");
        s.named("Lyrics", |s| assert!(s.hit("Text size", &[]), "all of the group that is looked for"));
        assert!(!s.hit("Text size", &[]), "and nothing after it");
        let mut s = Lines::new(" ");
        s.named("", |s| assert!(!s.whole));
        assert!(!s.searching() && s.hit("Anything", &[]), "without a search every line is there");
    }
    #[test]
    fn only_trouble_of_the_sync_is_told() {
        use sync::Phase;
        assert!([Phase::Starting, Phase::Working, Phase::Synced].iter().all(|p| sync_trouble(p).is_none()));
        assert!([Phase::Unready, Phase::Unreachable, Phase::Spotify, Phase::Full, Phase::Removed].iter().all(|p| sync_trouble(p).is_some()));
    }
}
