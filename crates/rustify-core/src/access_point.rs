//! Which of Spotify's servers gets the requests for songs, lists, lyrics and devices.
//!
//! They all go to `spclient.wg.spotify.com`. Some networks let nothing through to it, and then no
//! song plays, though the home page still opens, because that comes from another server. Spotify
//! offers the same service at the addresses its own app uses. A request that gets no connection
//! goes to the one of them that answers first, and so do all requests after it, until the app
//! closes or that one cannot be reached either.

use reqwest::{ClientBuilder, Request, RequestBuilder, Response, Url};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

/// Where the requests go as long as nothing is wrong.
pub(crate) const MAIN: &str = rustify_proto::endpoints::SPCLIENT_BASE;
/// From `https://apresolve.spotify.com/?type=spclient`, for Europe, America and Asia.
pub(crate) const OTHERS: [&str; 5] = [
    "https://gew1-spclient.spotify.com",
    "https://gew4-spclient.spotify.com",
    "https://gue1-spclient.spotify.com",
    "https://guc3-spclient.spotify.com",
    "https://gae2-spclient.spotify.com",
];
/// Asks for a list without a sign-in. The refusal comes from the service itself, so the nearest
/// server is the first to answer.
pub(crate) const QUESTION: &str = "/playlist/v2/playlist/x";
/// How long the servers have to answer the question.
const ANSWER: Duration = Duration::from_secs(6);
/// With no answer from any server the network is down. The next search waits this long.
const PAUSE: Duration = Duration::from_secs(10);

static SERVERS: LazyLock<Servers> = LazyLock::new(|| Servers::new(MAIN, &OTHERS));

/// Sends a request. One for Spotify's main server goes to another one if there is no connection.
///
/// # Errors
///
/// Fails like [`RequestBuilder::send`]. Without a connection to any server the error is the one of
/// the first try.
pub async fn send(request: RequestBuilder) -> reqwest::Result<Response> {
    SERVERS.send(request).await
}

/// The host that gets the requests now.
pub fn host() -> String {
    SERVERS.now().host_str().unwrap_or_default().to_owned()
}

/// Starts an HTTP client that waits no longer than `wait` for a connection. Systems give up on a
/// silent server after 20 seconds or more, and [`send`] looks for another one only then.
pub fn client_builder(wait: Duration) -> ClientBuilder {
    let settings = crate::proxy::current();
    let builder = settings.client_builder();
    // The way through a proxy of the listener is longer, and has a limit of its own.
    if settings.mode.is_manual() {
        builder
    } else {
        builder.connect_timeout(wait)
    }
}

struct Servers {
    main: Url,
    others: Vec<Url>,
    now: Mutex<Url>,
    /// When a search found nothing. Held during a search, so that there is only one at a time.
    failed: tokio::sync::Mutex<Option<Instant>>,
}

impl Servers {
    fn new(main: &str, others: &[&str]) -> Self {
        let url = |s: &str| Url::parse(s).expect("a valid address");
        Self { main: url(main), others: others.iter().map(|s| url(s)).collect(), now: Mutex::new(url(main)), failed: Default::default() }
    }

    fn now(&self) -> Url {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    async fn send(&self, request: RequestBuilder) -> reqwest::Result<Response> {
        let (http, request) = request.build_split();
        let mut request = request?;
        if request.url().origin() != self.main.origin() {
            return http.execute(request).await;
        }
        let server = self.now();
        move_to(&mut request, &server);
        let again = request.try_clone();
        let error = match http.execute(request).await {
            // Nothing was sent yet, so nothing can happen twice.
            Err(e) if e.is_connect() => e,
            done => return done,
        };
        let Some(mut again) = again else { return Err(error) };
        let Some(server) = self.instead_of(&server).await else { return Err(error) };
        move_to(&mut again, &server);
        http.execute(again).await
    }

    /// A server that answers, after there was no connection to `server`.
    async fn instead_of(&self, server: &Url) -> Option<Url> {
        let mut failed = self.failed.lock().await;
        // Another request had the same trouble and found one.
        let now = self.now();
        if now != *server {
            return Some(now);
        }
        if failed.is_some_and(|at| at.elapsed() < PAUSE) {
            return None;
        }
        let found = self.first_to_answer().await;
        match &found {
            Some(found) => {
                *failed = None;
                *self.now.lock().unwrap_or_else(|e| e.into_inner()) = found.clone();
            }
            None => *failed = Some(Instant::now()),
        }
        found
    }

    async fn first_to_answer(&self) -> Option<Url> {
        let http = crate::proxy::client_builder().timeout(ANSWER).redirect(reqwest::redirect::Policy::none()).build().ok()?;
        let mut answers = JoinSet::new();
        for server in std::iter::once(&self.main).chain(&self.others) {
            let (http, server) = (http.clone(), server.clone());
            answers.spawn(async move {
                let answer = http.get(server.join(QUESTION).ok()?).send().await.ok()?;
                (!answer.status().is_server_error()).then_some(server)
            });
        }
        while let Some(answer) = answers.join_next().await {
            if let Ok(Some(server)) = answer {
                return Some(server);
            }
        }
        None
    }
}

/// Keeps the path and the question of the request.
fn move_to(request: &mut Request, server: &Url) {
    let mut url = server.clone();
    url.set_path(request.url().path());
    url.set_query(request.url().query());
    *request.url_mut() = url;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::{ProxyMode, ProxySettings};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    type Seen = Arc<Mutex<Vec<String>>>;

    /// Gives every request this status, and tells what arrived.
    fn server(status: &'static str) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let seen = Seen::default();
        let list = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut text = Vec::new();
                let mut part = [0; 4096];
                loop {
                    let n = stream.read(&mut part).unwrap();
                    text.extend_from_slice(&part[..n]);
                    let s = String::from_utf8_lossy(&text).to_lowercase();
                    let Some((head, body)) = s.split_once("\r\n\r\n") else { continue };
                    let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |n| n.parse().unwrap());
                    if n == 0 || body.len() >= length {
                        break;
                    }
                }
                list.lock().unwrap().push(String::from_utf8_lossy(&text).into_owned());
                write!(stream, "HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok").unwrap();
            }
        });
        (address, seen)
    }

    /// Takes connections and stays silent, like a network that swallows what goes to one server.
    fn silent() -> (String, Arc<Mutex<Vec<std::net::TcpStream>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("https://{}", listener.local_addr().unwrap());
        let held = Arc::new(Mutex::new(Vec::new()));
        let list = held.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                list.lock().unwrap().push(stream.unwrap());
            }
        });
        (address, held)
    }

    fn http() -> reqwest::Client {
        let direct = ProxySettings { mode: ProxyMode::Off, ..Default::default() };
        direct.client_builder().connect_timeout(Duration::from_millis(300)).build().unwrap()
    }

    fn asked(seen: &Seen, start: &str) -> usize {
        seen.lock().unwrap().iter().filter(|r| r.starts_with(start)).count()
    }

    #[tokio::test]
    async fn a_silent_server_is_left_for_one_that_answers() {
        let (main, held) = silent();
        let (broken, seen_broken) = server("503 Service Unavailable");
        let (other, seen) = server("200 OK");
        let servers = Servers::new(&main, &[&broken, &other]);
        let post = || http().post(format!("{main}/playplay/v1/key/1?a=b%20c")).bearer_auth("token").body("body");
        // Many at once, as when the app starts: one search is enough for all.
        let answers = tokio::join!(servers.send(post()), servers.send(post()), servers.send(post()));
        for answer in [answers.0, answers.1, answers.2] {
            assert_eq!(answer.unwrap().text().await.unwrap(), "ok");
        }
        assert_eq!(asked(&seen, "POST /playplay/v1/key/1?a=b%20c HTTP/1.1"), 3, "the request keeps its address");
        assert_eq!(asked(&seen, "GET /playlist/v2/playlist/x "), 1, "one search");
        assert_eq!(asked(&seen_broken, "POST"), 0, "a server in trouble is not taken");
        {
            let seen = seen.lock().unwrap();
            let sent = seen.iter().find(|r| r.starts_with("POST")).unwrap();
            assert!(sent.ends_with("\r\n\r\nbody") && sent.to_lowercase().contains("authorization: bearer token"), "{sent}");
            assert!(sent.to_lowercase().contains(&format!("host: {}\r\n", other.strip_prefix("http://").unwrap())), "{sent}");
        }
        // The next request does not try the silent one again.
        let tries = held.lock().unwrap().len();
        servers.send(post()).await.unwrap();
        assert_eq!(held.lock().unwrap().len(), tries);
        assert_eq!(asked(&seen, "POST"), 4);
    }

    #[tokio::test]
    async fn a_server_that_answers_is_kept_whatever_it_says() {
        for status in ["401 Unauthorized", "429 Too Many Requests", "503 Service Unavailable"] {
            let (main, seen) = server(status);
            let (other, seen_other) = server("200 OK");
            let servers = Servers::new(&main, &[&other]);
            let answer = servers.send(http().post(format!("{main}/x")).body("body")).await.unwrap();
            assert_eq!(answer.status().as_str(), &status[..3]);
            assert_eq!((seen.lock().unwrap().len(), seen_other.lock().unwrap().len()), (1, 0), "sent once: {status}");
        }
    }

    #[tokio::test]
    async fn without_a_network_the_first_error_stays_and_searches_pause() {
        // Nobody listens there any more.
        let main = format!("http://{}", TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        let (other, seen) = server("500 Internal Server Error");
        let servers = Servers::new(&main, &[&other]);
        for _ in 0..2 {
            let error = servers.send(http().get(format!("{main}/x"))).await.unwrap_err();
            assert!(error.is_connect() && error.url().unwrap().as_str().ends_with("/x"), "{error:?}");
        }
        assert_eq!(seen.lock().unwrap().len(), 1, "the second request does not search again");
    }

    #[tokio::test]
    async fn requests_to_other_places_stay_where_they_are() {
        let (main, _held) = silent();
        let (other, seen) = server("200 OK");
        let (elsewhere, seen_elsewhere) = server("200 OK");
        let servers = Servers::new(&main, &[&other]);
        servers.send(http().get(format!("{elsewhere}/cover"))).await.unwrap();
        assert_eq!((seen.lock().unwrap().len(), seen_elsewhere.lock().unwrap().len()), (0, 1));
        let (gone, _held) = silent();
        assert!(servers.send(http().get(format!("{gone}/cover"))).await.unwrap_err().is_connect());
        assert_eq!(seen.lock().unwrap().len(), 0, "no search for a cover");
    }

    #[test]
    fn the_token_goes_only_to_spotify() {
        for server in std::iter::once(MAIN).chain(OTHERS) {
            let url = Url::parse(server).unwrap();
            assert_eq!(url.scheme(), "https");
            assert!(url.host_str().unwrap().ends_with(".spotify.com"), "{server}");
        }
    }

    #[tokio::test]
    #[ignore = "asks the servers of Spotify, without an account"]
    async fn live_other_server_has_the_services() {
        let (main, _held) = silent();
        let servers = Servers::new(&main, &OTHERS);
        let id = "0".repeat(40);
        let started = Instant::now();
        for (method, path) in [
            ("POST", format!("/playplay/v1/key/{id}")),
            ("POST", "/extended-metadata/v0/extended-metadata".into()),
            ("GET", format!("/storage-resolve/v2/files/audio/interactive/0/{id}?alt=json")),
            ("GET", "/connect-state/v1/cluster".into()),
        ] {
            let request = http().request(method.parse().unwrap(), format!("{main}{path}")).body("");
            let request = if method == "POST" { request.header("content-length", 0) } else { request };
            let answer = servers.send(request).await.unwrap();
            eprintln!("{} {} after {:?}", answer.status(), answer.url(), started.elapsed());
            assert_eq!(answer.status(), 401, "there, but only for a signed-in listener");
        }
    }
}
