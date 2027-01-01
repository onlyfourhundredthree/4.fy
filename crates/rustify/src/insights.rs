//! The parts of the Stats page beyond the summary: its tabs, the calendar to choose days on, the
//! full lists of songs, artists and albums, and how the listener listens.
//!
//! What they show is worked out in [`crate::ledger`], away from the window, and kept by
//! [`stats::Board`].
use super::*;
use ledger::{Fresh, Habits, Listed, Lists, Share};
use rust_glass::context::Sense;
use stats::{date, stats_empty, stats_wait, RowLook, DAY, ROW};

/// The size of a page that has room for two things next to each other.
pub(crate) const WIDE: f32 = 760.;
/// Nobody asks why song 400 is song 380 now. The places before that one tell how they changed.
const MOVES: u32 = 100;
const UP: Color = Color::hex(0x62d98b);
const DOWN: Color = Color::hex(0xff9a8f);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Overview,
    Songs,
    Artists,
    Albums,
    Habits,
    /// Not of the listener: of everyone who uses Fourify.
    Community,
}
impl Tab {
    const ALL: [Tab; 6] = [Tab::Overview, Tab::Songs, Tab::Artists, Tab::Albums, Tab::Habits, Tab::Community];
    fn label(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Songs => "Songs",
            Tab::Artists => "Artists",
            Tab::Albums => "Albums",
            Tab::Habits => "Habits",
            Tab::Community => "Community",
        }
    }
    /// The list of the tab, if it has one.
    fn list(self, l: &Lists) -> &[Listed] {
        match self {
            Tab::Songs => &l.songs,
            Tab::Artists => &l.artists,
            Tab::Albums => &l.albums,
            Tab::Overview | Tab::Habits | Tab::Community => &[],
        }
    }
    /// "312 songs".
    fn count(self, n: usize) -> String {
        let (one, many) = match self {
            Tab::Artists => ("{count} artist", "{count} artists"),
            Tab::Albums => ("{count} album", "{count} albums"),
            _ => ("{count} song", "{count} songs"),
        };
        i18n::tn(one, many, n as u64)
    }
}

/// The order of a full list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Plays,
    Time,
    Name,
}
impl Order {
    const ALL: [Order; 3] = [Order::Plays, Order::Time, Order::Name];
    fn label(self) -> &'static str {
        match self {
            Order::Plays => "Plays",
            Order::Time => "Time",
            Order::Name => "Name",
        }
    }
    /// Which of the places of a line it shows. By the name it is the one by the plays.
    fn place(self) -> usize {
        usize::from(self == Order::Time)
    }
}

/// What a list shows of its lines, kept until the list, its order or the search changes.
pub struct Found {
    of: Arc<Lists>,
    tab: Tab,
    order: Order,
    query: String,
    lines: Vec<u32>,
}
/// The lines of `all` that have every word of `query`, by their numbers, in `order`.
fn find(all: &[Listed], order: Order, query: &str) -> Vec<u32> {
    let query = ledger::fold(query);
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<u32> = (0..all.len() as u32).filter(|&n| words.iter().all(|w| all[n as usize].words.contains(w))).collect();
    match order {
        // As they are.
        Order::Plays => {}
        Order::Time => found.sort_by_key(|&n| all[n as usize].place[1]),
        // The words begin with the name.
        Order::Name => found.sort_by(|&a, &b| all[a as usize].words.cmp(&all[b as usize].words)),
    }
    found
}

/// How the place of a line changed since the days before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    Up(u32),
    Down(u32),
    New,
}
fn change(l: &Listed, order: Order, compared: bool) -> Option<Moved> {
    let n = order.place();
    let now = l.place[n];
    if !compared || now > MOVES {
        return None;
    }
    match l.was.map(|was| was[n]) {
        None => Some(Moved::New),
        Some(was) if was > now => Some(Moved::Up(was - now)),
        Some(was) if was < now => Some(Moved::Down(now - was)),
        Some(_) => None,
    }
}
/// An arrow and how many places, or that it was not heard before, under the place of a line.
pub fn moved(ui: &mut Ui, a: Rect, moved: Moved) {
    let (icon, n, color) = match moved {
        Moved::New => return center(ui, a, tr("New|rank"), 10.5, Weight::Semibold, accent_color()),
        Moved::Up(n) => (Icon::ArrowUp, n, UP),
        Moved::Down(n) => (Icon::ArrowDown, n, DOWN),
    };
    let label = n.to_string();
    let w = ui.ctx.measure(&label, 11., Weight::Semibold).x.ceil();
    let left = a.center().x - (w + 11.) * 0.5;
    ui.painter().icon(vec2(left + 4., a.center().y), 9., icon, color);
    text(ui, rect(left + 10., a.top(), w + 2., a.height()), &label, 11., Weight::Semibold, color)
}

/// The calendar days are chosen on: first the first one, then the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picker {
    /// The month on show, as `year * 12 + month - 1`.
    month: i64,
    /// The day pressed first, while the other one is still to be.
    first: Option<i64>,
}
impl Picker {
    /// Open on the month of `day`.
    pub fn at(day: i64) -> Self {
        let (y, m, _) = model::civil_from_days(day);
        Self { month: y * 12 + m - 1, first: None }
    }
    /// The days from its first one up to the first one of the next month.
    fn days(self) -> (i64, i64) {
        let first = |n: i64| model::days_from_civil(n.div_euclid(12), n.rem_euclid(12) + 1, 1);
        (first(self.month), first(self.month + 1))
    }
    /// Takes `day`. Returns the days chosen now, and whether both ends are.
    fn press(&mut self, day: i64) -> ((i64, i64), bool) {
        match self.first.take() {
            None => {
                self.first = Some(day);
                ((day, day + 1), false)
            }
            // The last day may be pressed first.
            Some(first) => ((first.min(day), first.max(day) + 1), true),
        }
    }
}

/// "14 h", or "62% · 14 h" of a whole.
fn part(s: Share, whole: u64) -> String {
    let n = (s.ms as f64 * 100. / whole.max(1) as f64).round() as u64;
    // Nothing on the list is nothing at all.
    format!("{} · {}", stats::percent(n.max(1)), history::hours(s.ms))
}
/// How a whole was split, as a bar for each part, in `a`.
fn split(ui: &mut Ui, a: Rect, title: &str, parts: &[(String, Icon, Share)]) {
    let head = sub(a, 0., 0., a.width(), 32.);
    mark_heading(ui, head, title);
    text(ui, head, title, section_size(), Weight::Bold, WHITE);
    let whole: u64 = parts.iter().map(|p| p.2.ms).sum();
    for (n, (label, icon, share)) in parts.iter().enumerate() {
        let b = sub(a, 0., 40. + n as f32 * PART, a.width(), PART);
        ui.painter().icon(vec2(b.left() + 10., b.top() + 15.), 18., *icon, muted_color());
        bar_line(ui, b, label, &part(*share, whole), share.ms as f32 / whole.max(1) as f32)
    }
}
/// A name with its `value`, over a bar that is filled up to `share`, in `b`. There is room for an
/// icon or a number before them.
pub(crate) fn bar_line(ui: &mut Ui, b: Rect, name: &str, value: &str, share: f32) {
    let w = ui.ctx.measure(value, 13.5, Weight::Medium).x.ceil() + 2.;
    text(ui, sub(b, 30., 4., b.width() - w - 42., 22.), name, 14.5, Weight::Medium, WHITE);
    right(ui, sub(b, b.width() - w, 4., w, 22.), value, 13.5, Weight::Medium, MUTED);
    let track = sub(b, 30., 31., b.width() - 30., 6.);
    let filled = (track.width() * share).max(6.).min(track.width());
    let mut p = ui.painter();
    p.fill(track, 3., Color::white(0.09));
    p.fill(sub(track, 0., 0., filled, 6.), 3., accent_color())
}
/// The height of a [`bar_line`], and of all of a [`split`] with `n` parts.
pub(crate) const PART: f32 = 50.;
fn split_height(n: usize) -> f32 {
    40. + n as f32 * PART
}

/// The time heard in each hour of each day of the week, from light to dark.
fn hour_map(ui: &mut Ui, hours: &[[u64; 24]; 7]) {
    const LEFT: f32 = 36.;
    const GAP: f32 = 3.;
    let step = ((ui.available_width() - LEFT + GAP) / 24.).min(43.);
    let (cell, high) = ((step - GAP).max(2.), 22.);
    let a = row(ui, 7. * (high + GAP) + 18.);
    if !a.intersects(&ui.clip) {
        return;
    }
    let grid = rect(a.left() + LEFT, a.top(), 24. * step - GAP, 7. * (high + GAP) - GAP);
    let place = |d: usize, h: usize| rect(grid.left() + h as f32 * step, grid.top() + d as f32 * (high + GAP), cell, high);
    let limits = history::thresholds(hours.iter().flatten().copied());
    let colors = history::shades();
    for (d, day) in hours.iter().enumerate() {
        text(ui, rect(a.left(), place(d, 0).top(), LEFT - 4., high), tr(stats::WEEKDAYS[d]), 11.5, Weight::Medium, MUTED);
        let mut p = ui.painter();
        for (h, &ms) in day.iter().enumerate() {
            p.fill(place(d, h), (cell * 0.24).min(5.), colors[usize::from(history::shade(ms, &limits).min(4))])
        }
    }
    let every = if cell < 24. { 6 } else { 3 };
    for h in (0..24).step_by(every) {
        text(ui, rect(place(0, h).left(), grid.bottom() + 5., 30., 14.), &format!("{h:02}"), 11.5, Weight::Medium, MUTED)
    }
    let id = ui.make_id("stats-hours");
    let r = ui.interact(id, grid, Sense::Click);
    let Some(pointer) = ui.ctx.input.pointer.filter(|_| r.hovered) else { return };
    let (h, d) = (((pointer.x - grid.left()) / step) as usize, ((pointer.y - grid.top()) / (high + GAP)) as usize);
    if h < 24 && d < 7 {
        let c = place(d, h);
        ui.painter().stroke(c, (cell * 0.24).min(5.), 1., WHITE.fade(0.7));
        let heard = if hours[d][h] == 0 { tr("No plays").to_owned() } else { format_duration_long(hours[d][h]) };
        tooltip(ui.ctx, id, c, &format!("{} {} · {heard}", tr(history::LONG_WEEKDAYS[d]), hour_name(h)))
    }
}
/// "21:00 – 22:00".
fn hour_name(h: usize) -> String {
    format!("{h:02}:00 – {:02}:00", (h + 1) % 24)
}
/// The day of the week and the hour of the day most was heard in. Of two the earlier one.
fn busiest(hours: &[[u64; 24]; 7]) -> (usize, usize) {
    let most = |sums: Vec<u64>| sums.iter().enumerate().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0))).map_or(0, |m| m.0);
    (most(hours.iter().map(|d| d.iter().sum()).collect()), most((0..24).map(|h| hours.iter().map(|d| d[h]).sum()).collect()))
}
/// A day, with its year when it is not this one.
fn near(day: i64) -> String {
    date(day, model::civil_from_days(day).0 != model::civil_from_days(stats::today()).0)
}
/// The name of a device as the plays have it.
fn device_name(name: &str) -> (String, Icon) {
    match name {
        "" => (tr("This device").into(), if cfg!(target_os = "android") { Icon::Smartphone } else { Icon::Desktop }),
        "Spotify" => (tr("Spotify on other devices").into(), Icon::Connect),
        "Fourify (Android)" | "Fourify (iOS)" => (name.into(), Icon::Smartphone),
        _ if name.starts_with("Fourify (") => (name.into(), Icon::Desktop),
        _ => (name.into(), Icon::Connect),
    }
}
fn origin_icon(o: ledger::Origin) -> Icon {
    use ledger::Origin::*;
    match o {
        Liked => Icon::Heart,
        Playlist => Icon::List,
        Album => Icon::Library,
        Artist => Icon::User,
        Show => Icon::Mic,
        Files => Icon::Folder,
        Queue => Icon::Queue,
        Autoplay => Icon::Sparkles,
        Alone => Icon::Music,
        Other => Icon::Ellipsis,
    }
}
/// The facts above the habits, each with what it is, its value and more of it, and which of them
/// is the song to open.
fn facts(h: &Habits) -> (Vec<(&'static str, String, String)>, Option<usize>) {
    let all = (h.to - h.from).max(1);
    let plays = |n: u32| i18n::tn("{count} play", "{count} plays", u64::from(n));
    let mut out = Vec::new();
    if all == 1 {
        out.push((tr("Total"), format_duration_long(h.ms), plays(h.plays)))
    } else {
        let days = tf("Days with music: {active}/{days}", &[("active", &h.active.to_string()), ("days", &all.to_string())]);
        out.push((tr("Daily average"), format_duration_long(h.ms / all as u64), days))
    }
    if let Some(s) = h.longest {
        out.push((tr("Longest session"), format_duration_long(s.ms), format!("{} · {}", near(s.from.div_euclid(DAY)), plays(s.plays))))
    }
    let mut song = None;
    if let Some((r, day)) = &h.again {
        song = Route::link(&r.uri).map(|_| out.len());
        out.push((tr("Most in one day"), r.name.clone(), format!("{} · {}", near(*day), plays(r.plays))))
    }
    let (ended, skipped) = h.skipped;
    if ended > 0 {
        let n = (f64::from(skipped) * 100. / f64::from(ended)).round() as u64;
        let of = tf("{skipped} of {count} songs", &[("skipped", &format_count(u64::from(skipped))), ("count", &format_count(u64::from(ended)))]);
        out.push((tr("Skipped"), stats::percent(n), of))
    }
    (out, song)
}

impl Desk {
    /// What the page shows of the days: at a glance, everything of it, or how it was heard.
    pub(crate) fn stats_tabs(&mut self, ui: &mut Ui) {
        let labels = Tab::ALL.map(|t| tr(t.label()));
        let widths: Vec<f32> = labels.iter().map(|l| button_width(ui, l, 14., 30., 0.).ceil()).collect();
        let places = flow(&widths, 8., ui.available_width());
        let a = row(ui, (places.last().map_or(0, |p| p.1) + 1) as f32 * 42. - 8.);
        for (n, (x, line)) in places.into_iter().enumerate() {
            let b = sub(a, x, line as f32 * 42., widths[n], 34.);
            if pill(ui, ("stats-tab", n), b, labels[n], None, self.v.stats.tab == Tab::ALL[n]) && self.v.stats.tab != Tab::ALL[n] {
                self.v.stats.tab = Tab::ALL[n];
                self.v.stats.query.clear()
            }
        }
    }
    /// The days to choose: the last ones up to today, or from one day to another on a calendar.
    pub(crate) fn stats_days(&mut self, ui: &mut Ui, today: i64) {
        const LAST: [i64; 4] = [7, 30, 90, 365];
        ui.space(12.);
        let labels = LAST.map(|n| tf("Last {count} days", &[("count", &n.to_string())]));
        let widths: Vec<f32> = labels.iter().map(|l| button_width(ui, l, 13., 26., 0.).ceil()).collect();
        let places = flow(&widths, 8., ui.available_width());
        let a = row(ui, (places.last().map_or(0, |p| p.1) + 1) as f32 * 38. - 8.);
        for (n, (x, line)) in places.into_iter().enumerate() {
            let days = (today + 1 - LAST[n], today + 1);
            if chip(ui, ("stats-last", n), sub(a, x, line as f32 * 38., widths[n], 30.), &labels[n], 13., self.v.stats.choice.chosen == days) {
                self.v.stats.choice.chosen = days;
                self.v.stats.picker = None
            }
        }
        let Some(mut picker) = self.v.stats.picker else { return };
        ui.space(14.);
        let cell = ((ui.available_width() - 24.) / 7.).min(46.);
        let (first, end) = picker.days();
        // 1970-01-01 was a Thursday, and a week begins on Monday.
        let lead = (first + 3).rem_euclid(7);
        let weeks = (lead + end - first + 6) / 7;
        let a = row(ui, 12. + 36. + 24. + weeks as f32 * 38. + 34.);
        let a = sub(a, 0., 0., 7. * cell + 24., a.height());
        surface(ui, a, 16., 0.);
        let b = sub(a, 12., 12., 7. * cell, a.height() - 12.);
        let name = format!("{} {}", stats::month(picker.month.rem_euclid(12) + 1), picker.month.div_euclid(12));
        text(ui, sub(b, 8., 0., b.width() - 84., 32.), &name, 15., Weight::Semibold, WHITE);
        if icon(ui, "stats-month-before", sub(b, b.width() - 68., 0., 32., 32.), Icon::ChevronLeft, tr("Previous month"), false) && first > 0 {
            picker.month -= 1
        }
        let opacity = ui.opacity;
        if end > today {
            ui.opacity *= 0.35
        }
        let next = icon(ui, "stats-month-after", sub(b, b.width() - 34., 0., 32., 32.), Icon::ChevronRight, tr("Next month"), false);
        ui.opacity = opacity;
        if next && end <= today {
            picker.month += 1
        }
        for d in 0..7 {
            center(ui, sub(b, d as f32 * cell, 38., cell, 18.), tr(stats::WEEKDAYS[d]), 11.5, Weight::Medium, MUTED)
        }
        let (from, to) = self.v.stats.choice.chosen;
        let mut pressed = None;
        for day in first..end {
            let n = lead + day - first;
            let c = sub(b, (n % 7) as f32 * cell, 60. + (n / 7) as f32 * 38., cell, 34.);
            let label = (day - first + 1).to_string();
            // Nothing is heard on a day still to come.
            if day > today {
                center(ui, c, &label, 14., Weight::Regular, MUTED.fade(0.4));
                continue;
            }
            let (r, h) = hit(ui, ("stats-day", day), c, &date(day, true));
            let ends = day == from || day + 1 == to;
            if (from..to).contains(&day) {
                // A band from the first day to the last, which are marked on it.
                let left = if day == from { c.center().x } else { c.left() };
                let right = if day + 1 == to { c.center().x } else { c.right() };
                ui.painter().fill(rect(left, c.top() + 1., right - left, 32.), 0., accent_color().fade(0.22))
            }
            let round = Rect::from_center_size(c.center(), vec2(32., 32.));
            if ends {
                ui.painter().fill(round, Corner::Capsule, accent_color())
            } else if h > 0.01 {
                ui.painter().fill(round, Corner::Capsule, Color::white(0.12 * h))
            }
            if day == today && !ends {
                ui.painter().stroke(round, Corner::Capsule, 1., accent_color().fade(0.7))
            }
            center(ui, c, &label, 14., if ends { Weight::Bold } else { Weight::Medium }, if ends { INK } else { WHITE });
            if r.clicked() {
                pressed = Some(day)
            }
        }
        let hint = if picker.first.is_none() { tr("Choose the first day") } else { tr("Choose the last day") };
        center(ui, sub(b, 0., b.height() - 32., b.width(), 22.), hint, 13., Weight::Regular, MUTED);
        let mut open = true;
        if let Some(day) = pressed {
            let (days, done) = picker.press(day);
            self.v.stats.choice.chosen = days;
            open = !done
        }
        self.v.stats.picker = open.then_some(picker)
    }

    /// Everything heard in the days: the songs, the artists or the albums of `tab`, to search and
    /// to put in order, with how their places changed since the days before.
    pub(crate) fn stats_list(&mut self, ui: &mut Ui, tab: Tab) {
        self.stats_period(ui, None);
        let (lists, busy) = self.v.stats.lists(ui.ctx);
        self.stats_soon(ui, busy);
        let Some(lists) = lists else { return stats_wait(ui) };
        let all = tab.list(&lists);
        if all.is_empty() {
            return stats_empty(ui);
        }
        ui.space(16.);
        let a = row(ui, 36.);
        let sorts = (a.width() * 0.4).clamp(120., 176.);
        let w = (a.width() - sorts - 10.).min(340.);
        self.v.editing |= ui.in_rect("stats-find", sub(a, 0., 0., w, 36.), |ui| ui.add(TextEdit::new(&mut self.v.stats.query).search().hint(tr("Search")).width(w)).focused);
        let labels = Order::ALL.map(|o| tr(o.label()));
        let mut n = self.v.stats.order as usize;
        if ui.in_rect("stats-order", sub(a, w + 10., 1., sorts, 34.), |ui| ComboBox::new(&mut n, &labels).width(sorts).show(ui)) {
            self.v.stats.order = Order::ALL[n.min(2)]
        }
        let (order, query) = (self.v.stats.order, self.v.stats.query.trim());
        let fits = |f: &Found| Arc::ptr_eq(&f.of, &lists) && (f.tab, f.order, f.query.as_str()) == (tab, order, query);
        if !self.v.stats.found.as_ref().is_some_and(fits) {
            let lines = find(all, order, query);
            self.v.stats.found = Some(Found { of: lists.clone(), tab, order, query: query.to_owned(), lines })
        }
        let Some(found) = self.v.stats.found.take() else { return };
        ui.space(12.);
        if found.lines.is_empty() {
            ui.space(12.);
            state(ui, Icon::Search, tr("No results"), &tf("Nothing found for “{query}”", &[("query", &found.query)]), None);
        } else {
            let a = row(ui, 20.);
            text(ui, a, &tab.count(found.lines.len()), 13.5, Weight::Medium, MUTED);
            ui.space(8.);
            // The place of every line, of which only those in view are drawn.
            let area = row(ui, ROW * found.lines.len() as f32);
            let line = |y: f32| ((y - area.top()) / ROW).max(0.);
            let first = line(ui.clip.top()).floor() as usize;
            let last = (line(ui.clip.bottom()).ceil() as usize).min(found.lines.len());
            for i in first..last.max(first) {
                let l = &all[found.lines[i] as usize];
                let look = RowLook { place: l.place[order.place()], moved: change(l, order, lists.compared), round: tab == Tab::Artists, by_time: order == Order::Time, art: None };
                self.stats_row(ui, ("stats-list", tab, i), sub(area, 0., i as f32 * ROW, area.width(), ROW), &l.line, look)
            }
        }
        self.v.stats.found = Some(found)
    }

    /// How the listener listened: when in the week, how long in one go, on what, from where, and
    /// what was new.
    pub(crate) fn stats_habits(&mut self, ui: &mut Ui) {
        self.stats_period(ui, None);
        let (habits, busy) = self.v.stats.habits(ui.ctx);
        self.stats_soon(ui, busy);
        let Some(h) = habits else { return stats_wait(ui) };
        if h.plays == 0 {
            return stats_empty(ui);
        }
        ui.space(18.);
        let (tiles, song) = facts(&h);
        if history::tiles(ui, "stats-facts", &tiles, song) {
            if let Some(route) = h.again.as_ref().and_then(|(r, _)| Route::link(&r.uri)) {
                self.go(route)
            }
        }
        ui.space(30.);
        section_title(ui, tr("Hours of the week"));
        if h.to - h.from >= 7 {
            let (day, hour) = busiest(&h.hours);
            let words = tf("Your busiest day is {weekday}, your busiest hour {hour}", &[("weekday", tr(history::LONG_WEEKDAYS[day])), ("hour", &hour_name(hour))]);
            para(ui, &words)
        }
        ui.space(14.);
        hour_map(ui, &h.hours);
        // Everything on one device is no news.
        let devices: Vec<_> = h.devices.iter().filter(|_| h.devices.len() > 1).take(6).map(|(name, s)| (device_name(name), *s)).map(|((name, icon), s)| (name, icon, s)).collect();
        let origins: Vec<_> = h.origins.iter().map(|&(o, s)| (tr(o.label()).to_owned(), origin_icon(o), s)).collect();
        let mut parts = vec![(tr("Devices you listened on"), devices), (tr("Where the songs came from"), origins)];
        parts.retain(|p| !p.1.is_empty());
        if parts.len() == 2 && ui.available_width() >= WIDE {
            ui.space(30.);
            let a = row(ui, parts.iter().map(|p| split_height(p.1.len())).fold(0., f32::max));
            let w = (a.width() - 48.) * 0.5;
            for (n, (title, parts)) in parts.iter().enumerate() {
                split(ui, sub(a, n as f32 * (w + 48.), 0., w, a.height()), title, parts)
            }
        } else {
            for (title, parts) in &parts {
                ui.space(30.);
                let a = row(ui, split_height(parts.len()));
                split(ui, a, title, parts)
            }
        }
        if !h.playlists.is_empty() {
            ui.space(30.);
            section_title(ui, tr("Top playlists"));
            ui.space(8.);
            for (n, r) in h.playlists.iter().enumerate() {
                let a = row(ui, ROW);
                // The cover it has in the library.
                let art = self.library().iter().find(|i| i.uri == r.uri).map(|i| i.art.clone());
                self.stats_row(ui, ("stats-playlists", n), a, r, RowLook { place: n as u32 + 1, art, ..Default::default() })
            }
        }
        if let Some(f) = h.fresh.as_ref().filter(|f| f.songs + f.artists > 0) {
            self.stats_fresh(ui, f)
        }
        if h.skipped.0 > 0 {
            ui.space(24.);
            para(ui, tr("Skipped songs are counted on this device only."))
        }
    }
    /// What was heard for the first time.
    fn stats_fresh(&mut self, ui: &mut Ui, f: &Fresh) {
        ui.space(30.);
        section_title(ui, tr("Discoveries"));
        let songs = (f.songs > 0).then(|| i18n::tn("{count} new song", "{count} new songs", f.songs as u64));
        let artists = (f.artists > 0).then(|| i18n::tn("{count} new artist", "{count} new artists", f.artists as u64));
        para(ui, &songs.into_iter().chain(artists).collect::<Vec<_>>().join(" · "));
        for (title, list, round) in [(tr("New artists"), &f.top_artists, true), (tr("New songs"), &f.top_songs, false)] {
            if list.is_empty() {
                continue;
            }
            ui.space(16.);
            let a = row(ui, 24.);
            text(ui, a, title, 15., Weight::Semibold, MUTED);
            ui.space(4.);
            for (n, r) in list.iter().enumerate() {
                let a = row(ui, ROW);
                self.stats_row(ui, ("stats-new", round, n), a, r, RowLook { place: n as u32 + 1, round, ..Default::default() })
            }
        }
    }
    /// What the listener and the song or the album `own`, called `name`, have had. Returns whether
    /// there is something to show.
    pub(crate) fn stats_own(&mut self, ui: &mut Ui, own: ledger::Own, name: &str) -> bool {
        let whose = if matches!(own, ledger::Own::Album(_)) { history::Whose::Album } else { history::Whose::Song };
        let Some(m) = self.v.stats.index.own(ui.ctx, own) else { return false };
        if let Some(route) = history::together(ui, whose, name, &m).and_then(|uri| Route::link(&uri)) {
            self.go(route)
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, detail: &str, place: [u32; 2], was: Option<[u32; 2]>) -> Listed {
        let line = stats::Ranked { name: name.into(), detail: detail.into(), ..Default::default() };
        Listed { line, place, was, words: ledger::fold(&format!("{name} {detail}")) }
    }

    #[test]
    fn a_list_is_searched_and_put_in_order() {
        let all = [
            line("Gülümse", "Sezen Aksu", [1, 3], None),
            line("Şımarık", "Tarkan", [2, 1], None),
            line("Ben Sana Vurgunum", "Sezen Aksu", [3, 2], None),
            line("Çember", "Bo", [4, 4], None),
        ];
        assert_eq!(find(&all, Order::Plays, "  "), [0, 1, 2, 3]);
        assert_eq!(find(&all, Order::Time, ""), [1, 2, 0, 3]);
        assert_eq!(find(&all, Order::Name, ""), [2, 3, 0, 1], "Ş is among the S");
        assert_eq!(find(&all, Order::Plays, "sezen"), [0, 2]);
        assert_eq!(find(&all, Order::Plays, "SIMARIK"), [1]);
        assert_eq!(find(&all, Order::Plays, "aksu vurgun"), [2], "every word, in any order");
        assert!(find(&all, Order::Plays, "zeki").is_empty());
    }

    #[test]
    fn a_place_tells_how_it_changed() {
        let of = |place, was| line("", "", place, was);
        assert_eq!(change(&of([2, 9], Some([5, 7])), Order::Plays, true), Some(Moved::Up(3)));
        assert_eq!(change(&of([2, 9], Some([5, 7])), Order::Name, true), Some(Moved::Up(3)));
        assert_eq!(change(&of([2, 9], Some([5, 7])), Order::Time, true), Some(Moved::Down(2)));
        assert_eq!(change(&of([2, 9], Some([2, 7])), Order::Plays, true), None);
        assert_eq!(change(&of([2, 9], None), Order::Plays, true), Some(Moved::New));
        assert_eq!(change(&of([2, 9], None), Order::Plays, false), None, "nothing to compare with");
        assert_eq!(change(&of([101, 9], Some([5, 7])), Order::Plays, true), None, "too far down to tell");
    }

    #[test]
    fn days_are_chosen_from_either_end() {
        let day = |d| model::days_from_civil(2026, 12, d);
        let mut p = Picker::at(day(30));
        assert_eq!(p.days(), (day(1), model::days_from_civil(2027, 1, 1)));
        assert_eq!(p.press(day(20)), ((day(20), day(21)), false));
        assert_eq!(p.press(day(11)), ((day(11), day(21)), true));
        assert_eq!(p.press(day(5)), ((day(5), day(6)), false), "it begins again");
        assert_eq!(p.press(day(5)), ((day(5), day(6)), true), "one day alone");
        let mut january = Picker::at(model::days_from_civil(2027, 1, 9));
        january.month -= 1;
        assert_eq!(january.days(), p.days());
    }

    #[test]
    fn the_facts_of_the_habits() {
        if i18n::current() != i18n::Language::English {
            return;
        }
        let mut hours = [[0; 24]; 7];
        assert_eq!(busiest(&hours), (0, 0));
        hours[4][21] = 50;
        hours[4][9] = 20;
        hours[1][9] = 40;
        assert_eq!(busiest(&hours), (4, 9), "each by its own sum");
        assert_eq!(hour_name(23), "23:00 – 00:00");
        assert_eq!(part(Share { plays: 3, ms: 7_200_000 }, 10_000_000), "72% · 2 h");
        assert_eq!(part(Share { plays: 1, ms: 1 }, 10_000_000).split(' ').next(), Some("1%"));
        let h = Habits { from: 0, to: 10, ms: 36_000_000, plays: 40, active: 4, skipped: (8, 2), ..Default::default() };
        let (tiles, song) = facts(&h);
        assert_eq!(song, None);
        assert_eq!(tiles, [("Daily average", "1 hr 0 min".into(), "Days with music: 4/10".into()), ("Skipped", "25%".into(), "2 of 8 songs".into())]);
        let again = Some((stats::Ranked { uri: "spotify:track:4uLU6hMCjMI75M1A2tKUQC".into(), name: "Song".into(), plays: 3, ..Default::default() }, 3));
        let (tiles, song) = facts(&Habits { to: 1, again, skipped: (0, 0), ..h });
        assert_eq!((tiles[0].0, tiles[1].1.as_str(), song), ("Total", "Song", Some(1)));
    }
}

#[cfg(all(test, feature = "lab"))]
mod frames {
    use super::*;
    use rust_glass::headless::Headless;
    use stats::Play;

    struct Demo(Desk, ImageId);
    impl App for Demo {
        fn update(&mut self, ctx: &mut Context, _: &FrameInfo) {
            background(ctx, self.1, 0x8056fa);
            region(ctx, "page", rect(20., 16., ctx.screen.width() - 40., ctx.screen.height() - 16.), |ui| {
                self.0.stats_page(ui);
                if self.0.v.stats.query == "zzz" {
                    self.0.stats_own(ui, ledger::Own::Song { uri: "spotify:track:s3".into(), song: String::new() }, "Paper Roads");
                    self.0.stats_own(ui, ledger::Own::Album("spotify:album:l1".into()), "Night Drive");
                }
            });
        }
    }

    /// A year and a half of plays up to today, on three devices and from many places.
    fn listening(today: i64) -> Vec<Play> {
        const TITLES: [&str; 12] = ["Midnight City", "Slow Lights", "Ocean Hours", "Paper Roads", "Northern Glow", "Late Bloom", "Şımarık", "Gülümse", "A song with a title much too long to fit in one line of this page at all", "Harbour Glass", "Undertow", "Tidal Year"];
        const ARTISTS: [&str; 6] = ["Night Band", "Ada", "Sezen Aksu", "Tarkan", "Vera Lund", "Juno Vale"];
        let mut seed = 11u64;
        let mut next = move |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut out = Vec::new();
        for day in today - 540..=today {
            let mut minute = 9 * 60 + next(600) as i64;
            for _ in 0..next(if (day + 3).rem_euclid(7) >= 4 { 34 } else { 14 }) {
                // Later days have more songs to choose from.
                let song = (next(12) * next(12) / 11 + if day > today - 60 { next(40) } else { 0 }) as usize;
                let by = ARTISTS[(song * 5 + song / 12) % 6];
                let ms = 120_000 + next(150_000);
                let (source, from, from_name) = [("", "spotify:playlist:p1", "Road trip"), ("", "spotify:playlist:p2", "Gece yolculuğu"), ("", "spotify:album:l1", "Night Drive"), ("queue", "", ""), ("autoplay", "spotify:album:l1", ""), ("", "", ""), ("", "spotify:collection:tracks", "")][next(7) as usize];
                out.push(Play {
                    at: (day * DAY + minute * 60_000 - 180 * 60_000) as u64,
                    ms,
                    tz: 180,
                    uri: format!("spotify:track:s{song}"),
                    title: if song < 12 { TITLES[song].into() } else { format!("Song {song}") },
                    artists: vec![ArtistRef { uri: format!("spotify:artist:{}", by.replace(' ', "")), name: by.into() }],
                    album: Some(AlbumRef { uri: format!("spotify:album:l{}", song % 7), name: ["Glass Arcade", "Night Drive", "Ochre", "Contour Lines", "Last Crossing", "Water", "Ember"][song % 7].into() }),
                    device: ["", "", "", "Fourify (Android)", "Spotify"][next(5) as usize].into(),
                    length: 240_000,
                    source: source.into(),
                    from: from.into(),
                    from_name: from_name.into(),
                    ending: [stats::Ending::Done, stats::Ending::Done, stats::Ending::Done, stats::Ending::Skip][next(4) as usize],
                    ..Default::default()
                });
                minute += 4 + if next(9) == 0 { next(120) as i64 } else { 0 }
            }
        }
        out
    }

    /// Every tab of the page, wide and narrow, as PNGs in `LAB_OUT`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs RUSTIFY_FIXTURE and a GPU"]
    async fn stats_tabs() {
        assert!(crate::lab::fixture::active());
        std::env::set_var("SPOTIFY_ACCESS_TOKEN", "fixture");
        let out = PathBuf::from(std::env::var_os("LAB_OUT").unwrap());
        let today = stats::today();
        let dir = stats::folder();
        let _ = std::fs::remove_dir_all(&dir);
        for p in listening(today).iter().filter(|p| p.at < session::now_ms()) {
            stats::keep(&dir, p).unwrap()
        }
        let only = std::env::var("LAB_ONLY").unwrap_or_default();
        for (tag, w, lang) in [("wide-tr", 1100u32, i18n::Language::Turkish), ("phone-tr", 372, i18n::Language::Turkish), ("wide-en", 1100, i18n::Language::English)] {
            let desk = Desk::new(AuthSession::from_default().await.unwrap());
            let mut host = Headless::new(w, 2_600, 1.).unwrap();
            host.ctx.theme.dark = true;
            Look::of(Skin::Glass, &Default::default()).apply(&mut host.ctx);
            for font in [
                include_bytes!("../../../assets/fonts/SpotifyMixUI-Regular.ttf").as_slice(),
                include_bytes!("../../../assets/fonts/SpotifyMixUI-Bold.ttf").as_slice(),
                include_bytes!("../../../assets/fonts/SpotifyMixUITitle-Bold.ttf").as_slice(),
            ] {
                host.ctx.text.add_font(font.to_vec());
            }
            host.ctx.text.sans = "Spotify Mix UI".into();
            host.ctx.text.title = "Spotify Mix UI Title".into();
            i18n::set(lang);
            community::put(Some(community::demo()), false);
            let g = glow(&mut host.ctx);
            let mut app = Demo(desk, g);
            let week = stats::Choice::of(stats::Span::Week, 0);
            let days = stats::Choice { reach: stats::Reach::Days, back: 0, chosen: (today - 52, today - 7) };
            let all = stats::Choice { reach: stats::Reach::All, ..week };
            for (name, tab, choice, order, query) in [
                ("overview", Tab::Overview, days, Order::Plays, ""),
                ("overview-all", Tab::Overview, all, Order::Plays, ""),
                ("songs", Tab::Songs, stats::Choice::of(stats::Span::Month, 0), Order::Plays, ""),
                ("artists-time", Tab::Artists, week, Order::Time, ""),
                ("songs-search", Tab::Songs, all, Order::Name, "sezen gul"),
                ("albums-none", Tab::Albums, week, Order::Plays, "zzz"),
                ("habits", Tab::Habits, days, Order::Plays, ""),
                ("habits-year", Tab::Habits, stats::Choice::of(stats::Span::Year, 0), Order::Plays, ""),
                ("community", Tab::Community, week, Order::Plays, ""),
            ] {
                if !format!("{name}-{tag}").contains(&only) {
                    continue;
                }
                let board = &mut app.0.v.stats;
                (board.tab, board.choice, board.order, board.query) = (tab, choice, order, query.into());
                board.picker = (name == "overview").then(|| Picker::at(choice.chosen.1 - 1));
                for _ in 0..40 {
                    host.step(&mut app, 1. / 60., &[]);
                    std::thread::sleep(Duration::from_millis(12))
                }
                let frame = image::RgbaImage::from_raw(w, 2_600, host.pixels()).unwrap();
                frame.save(out.join(format!("{name}-{tag}.png"))).unwrap()
            }
        }
        i18n::set(i18n::Language::English);
        let _ = std::fs::remove_dir_all(&dir);
    }
}