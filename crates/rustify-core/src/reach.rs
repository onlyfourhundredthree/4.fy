//! Which servers can be reached from here, and what is in the way of the others.
//!
//! Asked from Settings when something does not load. Only servers that Fourify talks to anyway are
//! asked, all at once and without an account. Most of them refuse such a question, which is as good
//! as any other answer: the way there is open.

use crate::access_point::{MAIN, OTHERS, QUESTION};
use crate::proxy::{self, ProxyMode};
use reqwest::{Client, Url};
use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::time::timeout;

/// How long a server has to take the connection, and to answer.
const CONNECT: Duration = Duration::from_secs(7);
const ANSWER: Duration = Duration::from_secs(9);
/// How long the search for the reason may take, for each of its two steps.
const STEP: Duration = Duration::from_secs(3);

/// What servers are there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The home page, search, and the pages of artists and albums.
    Pages,
    SignIn,
    /// Songs, lists, lyrics and devices: the main server, and those that step in for it.
    Songs,
    /// The permission that a song needs before it plays.
    Permit,
    /// The files of the songs.
    Audio,
    Covers,
    /// Spotify Connect.
    Devices,
    YouTube,
    /// The site of Fourify: updates, Jam links and the stats sync.
    Site,
}

/// Without the servers for songs, which are in [`crate::access_point`].
const SERVERS: [(Place, &str); 10] = [
    (Place::Pages, "https://api-partner.spotify.com/"),
    (Place::SignIn, "https://accounts.spotify.com/"),
    (Place::Permit, "https://clienttoken.spotify.com/"),
    (Place::Audio, "https://audio-fa.scdn.co/"),
    (Place::Audio, "https://audio-ak.spotifycdn.com/"),
    (Place::Audio, "https://audio-cf.spotifycdn.com/"),
    (Place::Covers, "https://i.scdn.co/"),
    (Place::Devices, "https://dealer.g2.spotify.com/"),
    (Place::YouTube, "https://music.youtube.com/"),
    (Place::Site, "https://jam.4cord.com/"),
];

/// Why there was no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The DNS does not know the name, or does not answer.
    NoName,
    /// The DNS or the hosts file sends the name to an address where nothing is, as ad blockers do.
    Sunk,
    /// The server's address does not answer.
    Silent,
    /// The address refuses the connection.
    Refused,
    /// The address takes the connection, but it breaks off or goes silent once it says for which
    /// server it is.
    Filtered,
    /// Somebody else answers in the server's name.
    Certificate,
    /// The connection goes through a proxy, and there was none.
    Proxy,
    /// The server is there and has a problem of its own.
    Trouble,
}

impl Reason {
    fn words(self) -> &'static str {
        match self {
            Self::NoName => "the DNS has no address for it",
            Self::Sunk => "the DNS or the hosts file blocks it",
            Self::Silent => "its address does not answer",
            Self::Refused => "its address refuses the connection",
            Self::Filtered => "its address answers, but the secure connection is cut off",
            Self::Certificate => "the certificate is not the server's",
            Self::Proxy => "no connection through the proxy",
            Self::Trouble => "the server has a problem",
        }
    }
}

/// What came of asking one server.
#[derive(Clone, Debug)]
pub struct Asked {
    pub place: Place,
    pub host: String,
    /// The HTTP status, if there was an answer.
    pub status: Option<u16>,
    pub reason: Option<Reason>,
    pub took: Duration,
}

/// How a place is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State<'a> {
    Open,
    /// The first choice cannot be reached, and another server does the same.
    Detour,
    /// Not to be reached: the server that is missing, and why.
    Shut(&'a str, Reason),
}

/// What a check found.
#[derive(Clone, Debug)]
pub struct Report {
    pub asked: Vec<Asked>,
    pub proxy: ProxyMode,
}

impl Report {
    /// The places in the order of [`Place`], each once.
    pub fn places(&self) -> Vec<(Place, State<'_>)> {
        let mut places: Vec<(Place, State)> = Vec::new();
        for a in &self.asked {
            if places.iter().any(|(p, _)| *p == a.place) {
                continue;
            }
            let state = match a.reason {
                None => State::Open,
                // A song is on several servers, and is taken from the first that has it.
                Some(_) if self.asked.iter().any(|b| b.place == a.place && b.reason.is_none()) => State::Detour,
                Some(why) => State::Shut(&a.host, why),
            };
            places.push((a.place, state));
        }
        places
    }

    /// Every server on a line of its own, in English, for a report of a problem. Names nobody.
    pub fn text(&self) -> String {
        self.asked
            .iter()
            .map(|a| {
                let answer = match (a.reason, a.status) {
                    (Some(why), Some(status)) => format!("{} ({status})", why.words()),
                    (Some(why), None) => why.words().to_owned(),
                    (None, status) => format!("answers ({})", status.unwrap_or_default()),
                };
                format!("  - {}: {answer}, {:.1} s\n", a.host, a.took.as_secs_f32())
            })
            .collect()
    }
}

/// Asks every server, YouTube Music only if `youtube`. Takes up to 15 seconds, and one as long as
/// nothing is in the way. `system_proxy` says whether the system sends connections through a proxy.
pub async fn check(youtube: bool, system_proxy: bool) -> Report {
    let settings = proxy::current();
    let proxied = settings.mode.is_manual() || (settings.mode == ProxyMode::Auto && system_proxy);
    let songs = std::iter::once(MAIN).chain(OTHERS).map(|server| (Place::Songs, format!("{server}{QUESTION}")));
    let rest = SERVERS.into_iter().filter(|(place, _)| youtube || *place != Place::YouTube).map(|(place, url)| (place, url.to_owned()));
    let mut list: Vec<(Place, String)> = songs.chain(rest).collect();
    list.sort_by_key(|(place, _)| *place as u8);
    let builder = settings.client_builder().timeout(ANSWER).redirect(reqwest::redirect::Policy::none());
    // The way through a proxy of the listener has a limit of its own.
    let builder = if settings.mode.is_manual() { builder } else { builder.connect_timeout(CONNECT) };
    let mut report = Report { asked: Vec::new(), proxy: settings.mode };
    let Ok(http) = builder.build() else { return report };
    let jobs: Vec<_> = list
        .into_iter()
        .filter_map(|(place, url)| Some((place, Url::parse(&url).ok()?)))
        .map(|(place, url)| tokio::spawn(ask(http.clone(), place, url, proxied)))
        .collect();
    for job in jobs {
        if let Ok(asked) = job.await {
            report.asked.push(asked)
        }
    }
    report
}

async fn ask(http: Client, place: Place, url: Url, proxied: bool) -> Asked {
    let started = Instant::now();
    let answer = http.get(url.clone()).send().await;
    let took = started.elapsed();
    let (status, reason) = match answer {
        Ok(r) if r.status().is_server_error() => (Some(r.status().as_u16()), Some(Reason::Trouble)),
        Ok(r) => (Some(r.status().as_u16()), None),
        Err(e) if foreign_certificate(&e) => (None, Some(Reason::Certificate)),
        // Not looked into without the proxy: that would show the address it is there to hide.
        Err(_) if proxied => (None, Some(Reason::Proxy)),
        Err(_) => (None, Some(why(&url).await)),
    };
    Asked { place, host: url.host_str().unwrap_or_default().to_owned(), status, reason, took }
}

/// What stands in the way of a server that did not answer.
async fn why(url: &Url) -> Reason {
    let name = (url.host_str().unwrap_or_default().to_owned(), url.port_or_known_default().unwrap_or(443));
    match timeout(STEP, tokio::net::lookup_host(name)).await {
        Ok(Ok(found)) => way_to(&found.collect::<Vec<_>>()).await,
        _ => Reason::NoName,
    }
}

async fn way_to(found: &[SocketAddr]) -> Reason {
    if found.is_empty() {
        return Reason::NoName;
    }
    if found.iter().all(|a| nowhere(a.ip())) {
        return Reason::Sunk;
    }
    try_connecting(found).await
}

async fn try_connecting(found: &[SocketAddr]) -> Reason {
    match timeout(STEP, TcpStream::connect(found)).await {
        Ok(Ok(_)) => Reason::Filtered,
        Ok(Err(_)) => Reason::Refused,
        Err(_) => Reason::Silent,
    }
}

/// Whether this is no address of a server out there: this device, its own network, or none.
fn nowhere(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_unspecified() || ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.to_ipv4_mapped().map_or(ip.is_unspecified() || ip.is_loopback(), |ip| nowhere(IpAddr::V4(ip))),
    }
}

/// Whether the connection was given up because of the certificate. Each system has words of its
/// own for that, Windows in the language of the listener, but always with a number.
fn foreign_certificate(e: &reqwest::Error) -> bool {
    let mut e: Option<&dyn Error> = Some(e);
    while let Some(now) = e {
        if about_a_certificate(&now.to_string()) {
            return true;
        }
        e = now.source();
    }
    false
}

fn about_a_certificate(error: &str) -> bool {
    let number = error.rsplit_once("(os error ").and_then(|(_, n)| n.trim_end_matches(')').parse::<i32>().ok());
    // The CERT_E errors of Windows, and those of its secure channel for a wrong name, an unknown
    // authority, an unknown certificate and one that has run out.
    let windows = number.is_some_and(|n| matches!(n as u32, 0x800B_0100..=0x800B_01FF | 0x8009_0322 | 0x8009_0325 | 0x8009_0327 | 0x8009_0328));
    windows || error.to_lowercase().contains("certificate")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn asked(place: Place, host: &str, reason: Option<Reason>) -> Asked {
        Asked { place, host: host.into(), status: reason.is_none().then_some(403), reason, took: Duration::from_millis(420) }
    }

    #[test]
    fn a_place_is_open_as_long_as_one_of_its_servers_is() {
        let report = Report {
            asked: vec![
                asked(Place::Pages, "pages", None),
                asked(Place::Songs, "main", Some(Reason::Filtered)),
                asked(Place::Songs, "spare", None),
                asked(Place::Audio, "a", Some(Reason::Silent)),
                asked(Place::Audio, "b", Some(Reason::Sunk)),
                asked(Place::Covers, "covers", None),
                asked(Place::Covers, "more", Some(Reason::Sunk)),
            ],
            proxy: ProxyMode::Auto,
        };
        assert_eq!(
            report.places(),
            [
                (Place::Pages, State::Open),
                (Place::Songs, State::Detour),
                (Place::Audio, State::Shut("a", Reason::Silent)),
                (Place::Covers, State::Open),
            ]
        );
        let text = report.text();
        assert_eq!(text.lines().count(), 7);
        assert!(text.starts_with("  - pages: answers (403), 0.4 s\n"), "{text}");
        assert!(text.contains("  - main: its address answers, but the secure connection is cut off, 0.4 s\n"), "{text}");
    }

    #[test]
    fn a_blocked_name_leads_nowhere() {
        for ip in ["0.0.0.0", "127.0.0.1", "192.168.1.1", "10.0.0.2", "::", "::1", "::ffff:0.0.0.0"] {
            assert!(nowhere(ip.parse().unwrap()), "{ip}");
        }
        // The last two are what programs for a whole-device proxy hand out for every name.
        for ip in ["35.186.224.24", "2600:1901:1:c36::", "::ffff:1.1.1.1", "198.18.0.7", "198.19.255.1"] {
            assert!(!nowhere(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn the_certificate_is_told_from_other_troubles() {
        // CERT_E_UNTRUSTEDROOT, CERT_E_CN_NO_MATCH, SEC_E_UNTRUSTED_ROOT, SEC_E_CERT_EXPIRED.
        for n in [0x800B_0109_u32, 0x800B_010F, 0x8009_0325, 0x8009_0328] {
            assert!(about_a_certificate(&format!("Güvenilmeyen bir sertifika. (os error {})", n as i32)), "{n:x}");
        }
        assert!(about_a_certificate("invalid peer certificate: UnknownIssuer"));
        for other in ["tcp connect error", "deadline has elapsed", "bağlantı kapatıldı (os error 10054)", "error sending request for url (https://x/)"] {
            assert!(!about_a_certificate(other), "{other}");
        }
    }

    #[tokio::test]
    async fn the_way_to_a_server_is_told_by_its_address() {
        assert_eq!(way_to(&[]).await, Reason::NoName);
        assert_eq!(way_to(&["0.0.0.0:443".parse().unwrap(), "[::1]:443".parse().unwrap()]).await, Reason::Sunk);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let there = listener.local_addr().unwrap();
        assert_eq!(try_connecting(&[there]).await, Reason::Filtered);
        drop(listener);
        assert_eq!(try_connecting(&[there]).await, Reason::Refused);
        assert_eq!(why(&Url::parse("https://nothing.invalid/").unwrap()).await, Reason::NoName);
    }

    #[test]
    fn only_servers_of_the_app_are_asked() {
        for (_, url) in SERVERS {
            let url = Url::parse(url).unwrap();
            assert_eq!(url.scheme(), "https");
            let host = url.host_str().unwrap();
            assert!([".spotify.com", ".scdn.co", ".spotifycdn.com", ".4cord.com", ".youtube.com"].iter().any(|end| host.ends_with(end)), "{host}");
        }
    }

    #[tokio::test]
    #[ignore = "asks the servers, without an account"]
    async fn live_check() {
        let started = Instant::now();
        let report = check(true, false).await;
        eprintln!("{}after {:?}", report.text(), started.elapsed());
        assert_eq!(report.asked.len(), SERVERS.len() + 1 + OTHERS.len());
        assert!(report.places().iter().all(|(_, s)| *s == State::Open), "{:?}", report.places());
        // Another server under the name: it has no certificate for that.
        let spotify = tokio::net::lookup_host(("i.scdn.co", 443)).await.unwrap().next().unwrap();
        let http = Client::builder().no_proxy().resolve("fourify.example", spotify).timeout(ANSWER).build().unwrap();
        let foreign = ask(http, Place::Site, Url::parse("https://fourify.example/").unwrap(), false).await;
        eprintln!("{foreign:?}");
        assert_eq!(foreign.reason, Some(Reason::Certificate));
    }
}
