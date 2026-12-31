//! The Jam card over the devices, and what the window does with what the Jam says.
use super::*;
use jam::{Action, End, Event, Jam, Local, May, Note, Steer};

/// Height of a listener in the list.
const MEMBER: f32 = 26.;

impl Desk {
    /// The name the others see.
    pub(crate) fn jam_name(&self) -> String {
        if let Some(Page::Profile(u)) = self.pages.get(&Route::Profile).map(|p| p.as_ref()) {
            if let Some(n) = [&u.display_name, &u.username].into_iter().find(|n| !n.trim().is_empty()) {
                return n.clone();
            }
        }
        self.jobs.user.clone()
    }

    /// Whether songs asked for go to the host of a Jam instead.
    pub fn jam_guest(&self) -> Option<&Jam> {
        self.jam.as_ref().filter(|j| !j.is_host())
    }

    /// What a guest who follows the host does to the music goes to the host, for everyone, when
    /// the host lets them. Without that, a song of their own takes them their own way and a pause
    /// stays here, but skipping and seeking would only be undone. Whether it was taken care of.
    pub fn jam_steer(&mut self, steer: Steer) -> bool {
        let Some(control) = self.jam_guest().filter(|j| !j.follower.alone).map(|j| j.may.control) else { return false };
        match &steer {
            Steer::Play { .. } | Steer::Pause(_) if !control => return false,
            // A file of this computer, played here alone.
            Steer::Play { tracks, .. } if !tracks.first().is_some_and(|t| jam::shareable(&t.uri)) => return false,
            _ if !control => {
                self.v.jam_notice = Some("The host doesn’t let you control playback");
                return true;
            }
            // At once here, while the host hears of it.
            Steer::Pause(paused) => self.player.send(PlayerCommand::SetPaused(*paused)),
            Steer::Seek(ms) => {
                self.player.seek_ms(*ms);
                if let Some(j) = &mut self.jam {
                    j.follower.hold(Instant::now())
                }
            }
            _ => {}
        }
        if let Some(j) = self.jam_guest() {
            j.steer(steer)
        }
        true
    }

    /// Plays for everyone what a guest asked for.
    fn jam_obey(&mut self, ctx: &mut Context, name: &str, steer: Steer) {
        let changed = |ctx: &mut Context| ctx.toast(Some(Icon::Music), tf("{name} changed the song", &[("name", name)]));
        match steer {
            Steer::Play { label, uri, tracks } => {
                let Some(first) = tracks.first() else { return };
                if self.track_blocked(first) {
                    return ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
                }
                // A Jam shares what plays on this computer, whatever Connect plays elsewhere.
                if uri.is_empty() && tracks.len() == 1 {
                    self.single(&tracks[0])
                } else {
                    self.start(&label, &uri, &tracks, 0)
                }
                changed(ctx)
            }
            Steer::Skip(step) => {
                if step < 0 {
                    self.player.previous()
                } else {
                    self.player.next()
                }
                changed(ctx)
            }
            Steer::Pause(paused) => self.player.send(PlayerCommand::SetPaused(paused)),
            Steer::Seek(ms) => {
                let end = self.player.snapshot().now_playing.as_ref().map_or(0, |t| t.duration_ms);
                if end > 0 {
                    self.player.seek_ms(ms.min(end.saturating_sub(1)))
                }
            }
        }
    }

    /// Tells a guest what the host lets them do now, where that changed.
    fn jam_allowed(ctx: &mut Context, host: &str, was: May, may: May) {
        let said = [
            (was.queue, may.queue, "{name} lets you add songs", "{name} no longer lets you add songs"),
            (was.control, may.control, "{name} lets you control playback", "{name} no longer lets you control playback"),
        ];
        for (was, now, on, off) in said {
            if was != now {
                ctx.toast(Some(Icon::Connect), tf(if now { on } else { off }, &[("name", host)]))
            }
        }
    }

    /// An invite that came in a link waits on the card. Joining tells the host where this computer
    /// is, so a link does not do it without a press of Join.
    fn jam_link(&mut self, ctx: &mut Context, link: &str) {
        let Some(id) = jam::parse_invite(link) else {
            return ctx.toast(Some(Icon::Warning), tr("That isn’t an invite code"));
        };
        let code = jam::code(id);
        if self.v.pane != Pane::Connect {
            self.flip(Pane::Connect)
        }
        match &self.jam {
            Some(j) if j.code.as_deref() == Some(code.as_str()) => {}
            Some(_) => ctx.toast(Some(Icon::Connect), tr("Leave this Jam to join another")),
            None => {
                self.v.jam_invite = code;
                ctx.toast(Some(Icon::Connect), tr("Press Join to listen along"))
            }
        }
    }

    /// A `spotify:` link opened in a browser or in Discord opens its page here, where the Spotify
    /// app would have opened it, and so does a link that the Spotify app on a phone shared. A link
    /// to the app alone only brings the window forward.
    fn outside_link(&mut self, ctx: &mut Context, link: &str) {
        if self.open_invitation(ctx, link) {
            return;
        }
        let link = link.trim();
        if rustify_core::short_link::is_short(link) {
            // Where it leads comes in a moment, as for one pasted into the search.
            if self.v.short_link.as_deref() != Some(link) {
                self.v.short_link = Some(link.to_owned());
                self.jobs.short_link(link.to_owned())
            }
            return;
        }
        match Route::outside(link) {
            Some(r) => {
                self.dj_close();
                self.go(r)
            }
            None if matches!(link.trim().trim_end_matches('/'), "spotify:" | "spotify:home") => {}
            None => ctx.toast(Some(Icon::Warning), tr("Fourify can’t open this link")),
        }
    }

    /// A guest's player would go on to songs of its own at the end of each one, or blend into one
    /// before it ends, and leave the host. While following, it waits for the host's next song.
    fn hold_advance(&mut self) {
        let follow = self.jam_guest().is_some_and(|j| !j.follower.alone);
        match (follow, self.v.jam_advance) {
            (true, None) => {
                let on = self.player.snapshot().auto_advance;
                self.v.jam_advance = Some(on);
                if on {
                    self.player.set_auto_advance(false)
                }
            }
            (false, Some(on)) => {
                self.v.jam_advance = None;
                if on {
                    self.player.set_auto_advance(true)
                }
            }
            _ => {}
        }
    }

    /// Takes in what the Jam says, and keeps a guest at the song of the host.
    pub fn pump_jam(&mut self, ctx: &mut Context) {
        if let Some(link) = instance::take_link() {
            if instance::is_spotify(&link) {
                self.outside_link(ctx, &link)
            } else if instance::is_compare(&link) {
                self.compare_link(ctx, &link)
            } else if instance::is_jam(&link) {
                self.jam_link(ctx, &link)
            } else {
                // Android shares any text with Fourify.
                ctx.toast(Some(Icon::Warning), tr("Fourify can’t open this link"))
            }
        }
        self.pump_compare(ctx);
        self.hold_advance();
        self.settle_pace();
        if let Some(said) = self.v.jam_notice.take() {
            ctx.toast(Some(Icon::Info), tr(said))
        }
        // The stats keep of a song that it was heard together.
        let with = |j: &Jam| if j.is_host() { !j.members.is_empty() } else { j.host.is_some() && !j.follower.alone };
        stats::set_jam(self.jam.as_ref().is_some_and(with));
        let Some(jam) = self.jam.as_mut() else { return };
        let mut asks = Vec::new();
        let mut steers = Vec::new();
        let mut quizzes = Vec::new();
        let mut members = false;
        let mut end = None;
        while let Some(e) = jam.next() {
            match e {
                Event::Hosting { code } => jam.code = Some(code),
                Event::Joined { host } => {
                    ctx.toast(Some(Icon::Connect), tf("You joined {name}’s Jam", &[("name", &host)]));
                    jam.host = Some(host);
                }
                Event::Members(m) => {
                    jam.members = m;
                    members = true
                }
                Event::Quiz { from, msg } => quizzes.push((from, msg)),
                Event::Arrived(name) => ctx.toast(Some(Icon::User), tf("{name} joined the Jam", &[("name", &name)])),
                Event::Left(name) => ctx.toast(Some(Icon::User), tf("{name} left the Jam", &[("name", &name)])),
                Event::Host(s) => jam.shared = Some(s),
                Event::Asked { name, track, next } => asks.push((name, track, next)),
                Event::Steer { name, steer } => steers.push((name, steer)),
                Event::Allowed(may) => {
                    let was = std::mem::replace(&mut jam.may, may);
                    Self::jam_allowed(ctx, jam.host.as_deref().unwrap_or(""), was, may)
                }
                Event::Taste { who, name, taste } => {
                    if taste.is_some() && !jam.tastes.iter().any(|(w, ..)| *w == who) {
                        ctx.toast(Some(Icon::Chart), tf("{name} shared their stats in the Jam", &[("name", &name)]))
                    }
                    jam.take_taste(who, name, taste)
                }
                Event::Ended(e) => end = Some(e),
            }
        }
        let guest = !jam.is_host();
        let action = match &jam.shared {
            Some(s) if guest => jam.follower.step(s, &Local::of(&self.player.snapshot()), Instant::now()),
            _ => None,
        };
        for (name, track, next) in asks {
            if self.track_blocked(&track) {
                ctx.toast(Some(Icon::Warning), tr("This artist is blocked."));
            } else {
                // A Jam shares what plays on this computer, whatever Connect plays elsewhere.
                if next {
                    self.player.play_next(track.clone())
                } else {
                    self.player.add_to_queue(track.clone())
                }
                ctx.toast(Some(Icon::Queue), tf("{name} added {title}", &[("name", &name), ("title", &track.title)]));
            }
        }
        // The music waits for everyone while they play a song quiz.
        if !self.party_hosting() {
            for (name, steer) in steers {
                self.jam_obey(ctx, &name, steer)
            }
        }
        if members {
            self.party_members()
        }
        for (from, msg) in quizzes {
            self.party_news(ctx, from, msg)
        }
        match action {
            Some(Action::Load { track, position_ms, paused }) => self.jam_play(track, position_ms, paused),
            Some(Action::Seek(ms)) => self.player.seek_ms(ms),
            Some(Action::Pause(paused)) => self.player.send(PlayerCommand::SetPaused(paused)),
            None => {}
        }
        if let Some(end) = end {
            self.jam = None;
            let said = match end {
                End::Offline => "Couldn’t reach the Jam servers. Check your connection.",
                End::Unreachable => "Couldn’t reach that Jam. Check the invite code.",
                End::Full => "That Jam is full",
                End::HostEnded => "The Jam ended",
                End::Lost => "Lost the connection to the Jam",
            };
            ctx.toast(Some(Icon::Warning), tr(said));
        } else if guest {
            // A song that is loading gets its place soon after it starts.
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// Plays the song of the host where the host is.
    fn jam_play(&mut self, track: Track, position_ms: u64, paused: bool) {
        if self.track_blocked(&track) {
            return;
        }
        self.dj.cancel();
        self.v.radio_seq = self.v.radio_seq.wrapping_add(1);
        self.v.remote_ab.clear();
        self.v.started = true;
        self.v.pending_play = None;
        self.v.restore = None;
        self.player.send(PlayerCommand::Transfer {
            label: tr("Jam").into(),
            uri: track.uri.clone(),
            tracks: vec![track],
            index: 0,
            position_ms,
            paused,
        });
    }

    /// On top of the devices: start a Jam, join one, or the one this app is in.
    pub fn jam_card(&mut self, ui: &mut Ui) {
        match self.jam.as_ref().map(Jam::is_host) {
            None => self.jam_idle(ui),
            Some(true) => self.jam_hosting(ui),
            Some(false) => self.jam_visiting(ui),
        }
        ui.space(10.);
    }

    fn jam_head(ui: &mut Ui, card: Rect, title: &str, detail: &str) {
        surface(ui, card, 20., 0.18);
        let w = card.width() - 28.;
        ui.painter().icon(vec2(card.left() + 23., card.top() + 25.), 18., Icon::Connect, accent_color());
        text(ui, sub(card, 42., 13., w - 28., 24.), title, 16., Weight::Bold, WHITE);
        text(ui, sub(card, 14., 38., w, 18.), detail, 12.5, Weight::Medium, MUTED);
    }

    /// The listeners, each on a row that leaves `room` free at its end.
    fn jam_members(ui: &mut Ui, card: Rect, y: f32, names: &[(String, Icon)], room: f32) {
        let w = card.width() - 28.;
        text(ui, sub(card, 14., y, w, 18.), tr("LISTENING"), 11.5, Weight::Bold, FAINT);
        if names.is_empty() {
            text(ui, sub(card, 14., y + 20., w, MEMBER), tr("No one has joined yet"), 13., Weight::Medium, MUTED);
        }
        for (i, (name, icon)) in names.iter().enumerate() {
            let a = Self::member_row(card, y, i);
            ui.painter().icon(vec2(a.left() + 9., a.center().y), 15., *icon, muted_color());
            text(ui, sub(a, 26., 0., (a.width() - 26. - room).max(0.), MEMBER), name, 13.5, Weight::Medium, WHITE);
        }
    }

    /// The row of listener `i` in a list that starts at `y`.
    fn member_row(card: Rect, y: f32, i: usize) -> Rect {
        sub(card, 14., y + 20. + i as f32 * MEMBER, card.width() - 28., MEMBER)
    }

    /// How tall the list of `n` listeners is, with its heading.
    fn members_height(n: usize) -> f32 {
        20. + n.max(1) as f32 * MEMBER
    }

    /// A button that cannot be taken back, as wide as `a`.
    fn jam_end(ui: &mut Ui, key: &str, a: Rect, label: &str) -> bool {
        button(ui, key, a, label, Some(Icon::Close), 14., Tone::Danger, false)
    }

    /// The button that shares what was heard here with the others in the Jam, to compare, and
    /// opens what they shared.
    fn jam_compare(&mut self, ui: &mut Ui, a: Rect) {
        let Some(j) = &self.jam else { return };
        let label = match (j.shared_taste, j.tastes.len()) {
            (true, _) => tr("See the comparison").to_owned(),
            (false, 0) => tr("Compare stats").to_owned(),
            (false, n) => i18n::tn("Compare stats · {count} shared", "Compare stats · {count} shared", n as u64),
        };
        if pill(ui, "jam-compare", a, &label, Some(Icon::Chart), false) {
            self.compare_in_jam()
        }
    }

    fn jam_waiting(ui: &mut Ui, card: Rect, label: &str) {
        let a = sub(card, 14., 64., card.width() - 28., 36.);
        spinner(ui, vec2(a.left() + 12., a.center().y), 0.9);
        text(ui, sub(a, 32., 0., a.width() - 32., 36.), label, 13., Weight::Medium, MUTED);
    }

    fn jam_idle(&mut self, ui: &mut Ui) {
        let card = row(ui, 158.);
        Self::jam_head(ui, card, tr("Jam"), tr("Listen together with other Fourify users"));
        let w = card.width() - 28.;
        if pill(ui, "jam-start", sub(card, 14., 64., w, 36.), tr("Start a Jam"), Some(Icon::Plus), false) {
            let name = self.jam_name();
            self.jam = Some(Jam::start(self.player.clone(), &name, ui.ctx.waker()));
        }
        let join = button_width(ui, tr("Join"), 14., 32., 76.).min(w * 0.4);
        let field = sub(card, 14., 108., w - join - 8., 36.);
        let theme = &mut ui.ctx.theme;
        let usual = (std::mem::replace(&mut theme.control_height, 36.), std::mem::replace(&mut theme.body_size, 13.5));
        let r = ui.in_rect("jam-invite", field, |ui| ui.add(TextEdit::new(&mut self.v.jam_invite).hint(tr("Invite code")).width(field.width())));
        (ui.ctx.theme.control_height, ui.ctx.theme.body_size) = usual;
        ui.ctx.access_label(r.id, tr("Invite code"));
        self.v.editing |= r.focused;
        let typed = !self.v.jam_invite.trim().is_empty();
        if pill(ui, "jam-join", sub(card, 14. + w - join, 108., join, 36.), tr("Join"), None, false) && typed {
            let name = self.jam_name();
            match Jam::join(&self.v.jam_invite, &name, ui.ctx.waker()) {
                Some(j) => {
                    self.jam = Some(j);
                    self.v.jam_invite.clear()
                }
                None => ui.ctx.toast(Some(Icon::Warning), tr("That isn’t an invite code")),
            }
        }
    }

    fn jam_hosting(&mut self, ui: &mut Ui) {
        let Some(jam) = &self.jam else { return };
        let code = jam.code.clone();
        let members = jam.members.clone();
        let names: Vec<(String, Icon)> = members.iter().map(|m| (m.name.clone(), Icon::User)).collect();
        let remote = self.remote_target().is_some();
        let Some(code) = code else {
            let card = row(ui, 158.);
            Self::jam_head(ui, card, tr("Your Jam"), tr("Starting the Jam…"));
            Self::jam_waiting(ui, card, tr("Starting the Jam…"));
            if Self::jam_end(ui, "jam-end", sub(card, 14., 108., card.width() - 28., 36.), tr("End Jam")) {
                self.jam = None
            }
            return;
        };
        let list = Self::members_height(names.len());
        // How what each guest may do is set.
        let hint = if members.is_empty() { 0. } else { 22. };
        let tail = 152. + list + hint + if remote { 26. } else { 4. };
        // With someone to compare with.
        let compare = if members.is_empty() { 0. } else { 44. };
        let card = row(ui, tail + compare + 10.);
        Self::jam_head(ui, card, tr("Your Jam"), tr("Others join with this code"));
        let w = card.width() - 28.;
        let field = sub(card, 14., 64., w, 36.);
        ui.painter().fill(field, 12., Color::white(0.06));
        text(ui, sub(field, 12., 0., w - 24., 36.), &code, 13., Weight::Medium, WHITE);
        let half = (w - 8.) * 0.5;
        // The link also goes in the field of the others, and opens Fourify where it can be clicked.
        if pill(ui, "jam-copy", sub(card, 14., 108., half, 36.), tr("Copy link"), Some(Icon::Copy), false) {
            ui.ctx.copy_text(jam::link(&code));
            ui.ctx.toast(Some(Icon::Copy), tr("Invite link copied"));
        }
        let end = Self::jam_end(ui, "jam-end", sub(card, 22. + half, 108., half, 36.), tr("End Jam"));
        Self::jam_members(ui, card, 152., &names, 2. * MEMBER + 4.);
        for (i, m) in members.iter().enumerate() {
            let a = Self::member_row(card, 152., i);
            let toggles = [
                (sub(a, a.width() - 2. * MEMBER - 4., 0., MEMBER, MEMBER), Icon::Queue, tr("Can add songs"), m.may.queue, May { queue: !m.may.queue, ..m.may }),
                (sub(a, a.width() - MEMBER, 0., MEMBER, MEMBER), Icon::SkipForward, tr("Can control playback"), m.may.control, May { control: !m.may.control, ..m.may }),
            ];
            for (b, glyph, label, on, flipped) in toggles {
                if icon(ui, ("jam-may", m.no, label), b, glyph, label, on) {
                    if let Some(j) = &mut self.jam {
                        j.allow(m.no, flipped)
                    }
                }
            }
        }
        if hint > 0. {
            text(ui, sub(card, 14., 152. + list + 4., w, 18.), tr("Choose who can add songs and control playback"), 12., Weight::Medium, MUTED);
        }
        if remote {
            let what = if connect::PHONE { tr("The Jam shares what plays on this phone") } else { tr("The Jam shares what plays on this computer") };
            text(ui, sub(card, 14., 152. + list + hint + 4., w, 20.), what, 12., Weight::Medium, MUTED);
        }
        if compare > 0. {
            self.jam_compare(ui, sub(card, 14., tail + 4., w, 36.))
        }
        if end {
            self.jam = None
        }
    }

    fn jam_visiting(&mut self, ui: &mut Ui) {
        let Some(jam) = &self.jam else { return };
        let Some(host) = jam.host.clone() else {
            let card = row(ui, 158.);
            Self::jam_head(ui, card, tr("Jam"), tr("Joining the Jam…"));
            Self::jam_waiting(ui, card, tr("Joining the Jam…"));
            if Self::jam_end(ui, "jam-leave", sub(card, 14., 108., card.width() - 28., 36.), tr("Leave")) {
                self.jam = None
            }
            return;
        };
        let note = jam.follower.note(jam.shared.as_ref());
        let alone = note == Some(Note::Alone);
        let mut names = vec![(host.clone(), Icon::Connect)];
        names.extend(jam.members.iter().map(|m| (m.name.clone(), Icon::User)));
        let detail = match note {
            None => tr("Listening along").to_owned(),
            Some(Note::Waiting) => tr("Waiting for the host…").to_owned(),
            Some(Note::Silent) => tf("{name} isn’t playing anything", &[("name", &host)]),
            Some(Note::Elsewhere) => tf("{name} is playing a file from their computer", &[("name", &host)]),
            Some(Note::Failed) => tr("This song couldn’t be played here").to_owned(),
            Some(Note::Alone) => tr("You’re listening on your own").to_owned(),
        };
        let top = if alone { 108. } else { 64. };
        let list = Self::members_height(names.len());
        let card = row(ui, top + list + 8. + 44. + 36. + 14.);
        Self::jam_head(ui, card, &tf("{name}’s Jam", &[("name", &host)]), &detail);
        let w = card.width() - 28.;
        if alone && pill(ui, "jam-rejoin", sub(card, 14., 64., w, 36.), tr("Listen along"), Some(Icon::Connect), false) {
            if let Some(j) = &mut self.jam {
                j.follower.rejoin()
            }
        }
        Self::jam_members(ui, card, top, &names, 0.);
        self.jam_compare(ui, sub(card, 14., top + list + 8., w, 36.));
        if Self::jam_end(ui, "jam-leave", sub(card, 14., top + list + 8. + 44., w, 36.), tr("Leave")) {
            self.jam = None
        }
    }
}
