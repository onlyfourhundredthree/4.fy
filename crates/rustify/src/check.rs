//! "Check connection" at the end of Settings: which servers can be reached, and what to do about the
//! others. See [`rustify_core::reach`] for how it asks them.
use super::*;
use library::setting_row;
use rustify_core::reach::{self, Place, Reason, Report, State};

/// The check, as Settings shows it.
#[derive(Default)]
pub enum Check {
    #[default]
    Not,
    /// Whether its line is in sight.
    Running(bool),
    Done(Report),
}

fn name(place: Place) -> &'static str {
    match place {
        Place::Pages => tr("Home page and search"),
        Place::SignIn => tr("Sign-in"),
        Place::Songs => tr("Songs, playlists and lyrics"),
        Place::Permit => tr("Permission to play songs"),
        Place::Audio => tr("Audio files"),
        Place::Covers => tr("Covers"),
        Place::Devices => tr("Devices, Spotify Connect"),
        Place::YouTube => "YouTube Music",
        Place::Site => tr("Updates and Jam links"),
    }
}

/// What the listener can do about a server that is missing.
fn advice(host: &str, why: Reason) -> String {
    let pattern = match why {
        Reason::NoName => tr("The DNS of this network doesn’t know {host}. Set the DNS server to 1.1.1.1 in the network settings and try again."),
        Reason::Sunk => tr("An ad blocker, the hosts file or the DNS of this network blocks {host}. Allow this address there."),
        Reason::Silent | Reason::Refused | Reason::Filtered if cfg!(target_os = "android") => {
            tr("The connection to {host} is cut off. It may be a VPN, a private DNS, an ad blocker or the network itself. Turn these off one by one, or switch between Wi-Fi and mobile data.")
        }
        Reason::Silent | Reason::Refused | Reason::Filtered => {
            tr("The connection to {host} is cut off. It may be a VPN, a program like GoodbyeDPI or Zapret, an antivirus or the network itself. Turn these off one by one, or connect through the internet of your phone.")
        }
        Reason::Certificate => tr("Something steps into the secure connection to {host}, often the HTTPS scanning of an antivirus. Turn that off, and check that the date and time are right."),
        Reason::Proxy => tr("The connection goes through a proxy. Check it under Proxy here and in the settings of the system, or turn it off."),
        Reason::Trouble => tr("{host} has a problem of its own right now. Try again later."),
    };
    tf(pattern, &[("host", host)])
}

/// What the check comes to, in a sentence or two.
fn verdict(report: &Report) -> String {
    let places = report.places();
    let shut = |place: &Place| places.iter().find_map(|(p, s)| if let (true, State::Shut(host, why)) = (p == place, s) { Some((*host, *why)) } else { None });
    if places.iter().all(|(_, s)| matches!(s, State::Shut(..))) {
        return match places.first() {
            Some((_, State::Shut(host, Reason::Proxy))) => advice(host, Reason::Proxy),
            _ => tr("No server answers, so there is probably no internet. If other apps have it, a firewall, a VPN or an antivirus keeps Fourify out.").into(),
        };
    }
    // Without one of these no song plays.
    if let Some((host, why)) = [Place::Songs, Place::Permit, Place::Audio].iter().find_map(shut) {
        return format!("{} {}", tr("Songs can’t play."), advice(host, why));
    }
    if let Some((host, why)) = places.iter().find_map(|(p, _)| shut(p)) {
        return advice(host, why);
    }
    if places.iter().any(|(_, s)| *s == State::Detour) {
        return tr("Some of Spotify’s servers can’t be reached from here, and Fourify uses others in their place. Songs play.").into();
    }
    tr("Every server answers. If a song still doesn’t play, copy the result and send it to whoever helps you.").into()
}

/// Whether the system sends connections through a proxy, by the settings that the HTTP client reads
/// too.
fn system_proxy() -> bool {
    let named = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    #[cfg(windows)]
    let named = named
        || windows_registry::CURRENT_USER
            .open(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
            .and_then(|k| k.get_u32("ProxyEnable"))
            .is_ok_and(|on| on != 0);
    named
}

impl Jobs {
    fn check_connection(&self) {
        let j = self.clone();
        tokio::spawn(async move {
            let report = reach::check(youtube::PLAYS, system_proxy()).await;
            j.send(Event::Checked(report));
        });
    }
}

impl Desk {
    /// The line with the button, and below it what the check found.
    pub fn connection_check(&mut self, ui: &mut Ui) {
        let running = matches!(self.v.check, Check::Running(_));
        let label = tr("Check connection");
        let w = button_width(ui, label, 14., 51., 176.);
        let b = setting_row(ui, tr("Something doesn’t load or play?"), w);
        if pill(ui, "check-connection", sub(b, 0., 0., w, 34.), label, Some(Icon::Wifi), false) && !running {
            self.v.check = Check::Running(true);
            self.v.check_new = true;
            self.jobs.check_connection()
        }
        match &mut self.v.check {
            Check::Not => (),
            Check::Running(seen) => {
                let a = row(ui, 34.);
                *seen = ui.clip.intersects(&a);
                if !self.extra.reduce {
                    sized_spinner(ui, a.min + vec2(24., 17.), 0.9, 8.)
                }
                text(ui, sub(a, 42., 0., a.width() - 42., 34.), tr("Asking the servers. This takes 15 seconds at most."), 14., Weight::Regular, MUTED)
            }
            Check::Done(report) => {
                found(ui, report);
                ui.styled_text(&verdict(report), TextStyle::new(14.).wrap(ui.available_width()), text_color());
                if ui.horizontal(|ui| action(ui, tr("Copy result"), Icon::Copy, false)) {
                    self.v.copy_debug_info = Some("Result copied")
                }
            }
        }
        if std::mem::take(&mut self.v.check_new) {
            self.v.check_end = Some(ui.next_pos().y)
        }
    }

    /// Shows the result, and has the page scroll to it if the listener waits for it.
    pub fn checked(&mut self, report: Report) {
        self.v.check_new = self.route == Route::Settings && matches!(self.v.check, Check::Running(true));
        self.v.check = Check::Done(report)
    }
}

/// The places and how each of them is.
fn found(ui: &mut Ui, report: &Report) {
    const LINE: f32 = 30.;
    let places = report.places();
    let a = row(ui, places.len() as f32 * LINE + 16.);
    let theme = css::active();
    let bg = theme.surface_bg.unwrap_or_else(|| Color::white(0.044));
    ui.painter().fill(a, 13., bg.fade(theme.surface_opacity.unwrap_or(1.0)));
    for (i, (place, state)) in places.into_iter().enumerate() {
        let line = sub(a, 15., 8. + i as f32 * LINE, a.width() - 30., LINE);
        let (icon, color, said) = match state {
            State::Open => (Icon::Check, done_color(), tr("Works")),
            State::Detour => (Icon::Check, done_color(), tr("Works through another server")),
            State::Shut(..) => (Icon::Warning, warn_color(), tr("Can’t be reached")),
        };
        ui.painter().icon(vec2(line.left() + 8., line.center().y), 16., icon, color);
        let w = (ui.ctx.measure(said, 14., Weight::Regular).x + 1.).min(line.width() * 0.5);
        text(ui, sub(line, 28., 0., line.width() - 28. - w - 10., LINE), name(place), 14., Weight::Medium, WHITE);
        right(ui, sub(line, line.width() - w, 0., w, LINE), said, 14., Weight::Regular, if matches!(state, State::Shut(..)) { color } else { MUTED })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rustify_core::{proxy::ProxyMode, reach::Asked};

    /// A check in which these servers were missing.
    pub fn report(missing: &[(&str, Reason)]) -> Report {
        let servers = [
            (Place::Pages, "api-partner.spotify.com"),
            (Place::SignIn, "accounts.spotify.com"),
            (Place::Songs, "spclient.wg.spotify.com"),
            (Place::Songs, "gew4-spclient.spotify.com"),
            (Place::Permit, "clienttoken.spotify.com"),
            (Place::Audio, "audio-fa.scdn.co"),
            (Place::Covers, "i.scdn.co"),
            (Place::Devices, "dealer.g2.spotify.com"),
            (Place::YouTube, "music.youtube.com"),
            (Place::Site, "jam.4cord.com"),
        ];
        let asked = servers.map(|(place, host)| {
            let reason = missing.iter().find(|(h, _)| *h == host || *h == "*").map(|(_, why)| *why);
            Asked { place, host: host.into(), status: reason.is_none().then_some(403), reason, took: Duration::from_millis(300) }
        });
        Report { asked: asked.into(), proxy: ProxyMode::Auto }
    }

    #[test]
    fn the_verdict_names_the_server_and_what_to_do() {
        let said = |missing: &[(&str, Reason)]| verdict(&report(missing));
        assert!(said(&[]).starts_with("Every server answers."));
        assert!(said(&[("spclient.wg.spotify.com", Reason::Filtered)]).ends_with("Songs play."), "another server does the same");
        let both = said(&[("spclient.wg.spotify.com", Reason::Filtered), ("gew4-spclient.spotify.com", Reason::Silent)]);
        assert!(both.starts_with("Songs can’t play. The connection to spclient.wg.spotify.com is cut off."), "{both}");
        let blocked = said(&[("i.scdn.co", Reason::Sunk), ("audio-fa.scdn.co", Reason::Sunk)]);
        assert!(blocked.starts_with("Songs can’t play. An ad blocker") && blocked.contains("audio-fa.scdn.co"), "songs come before covers: {blocked}");
        let covers = said(&[("i.scdn.co", Reason::NoName)]);
        assert!(covers.starts_with("The DNS of this network doesn’t know i.scdn.co."), "{covers}");
        assert!(said(&[("*", Reason::NoName)]).starts_with("No server answers"));
        assert!(said(&[("*", Reason::Proxy)]).starts_with("The connection goes through a proxy."));
    }
}
