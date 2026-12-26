//! Notifications of new releases by the artists one follows. They are looked for on a task of
//! their own and told by the system, so that they come while Fourify waits in the tray too, where
//! the window draws no frames.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// What the window shares with the task that looks: the artists one follows and whether to look.
#[derive(Default)]
pub struct Watch {
    artists: Mutex<Vec<(String, String)>>,
    on: AtomicBool,
}
impl Watch {
    pub fn artists(&self) -> Vec<(String, String)> {
        self.artists.lock().map(|a| a.clone()).unwrap_or_default()
    }
    pub fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }
}

/// The release the last notification was of, which pressing it opens.
static NOTIFIED: Mutex<Option<String>> = Mutex::new(None);

/// What a notification says of these releases: its title and its line.
pub fn message(news: &[(String, releases::Release)]) -> Option<(String, String)> {
    let (artist, first) = news.first()?;
    if news.len() == 1 {
        let kind = match first.kind.as_str() {
            "SINGLE" => tr("New single"),
            "EP" => tr("New EP"),
            "COMPILATION" => tr("New compilation"),
            _ => tr("New album"),
        };
        return Some((artist.clone(), format!("{kind}: {}", first.name)));
    }
    let title = i18n::tn("{count} new release", "{count} new releases", news.len() as u64);
    let body = news.iter().map(|(artist, r)| format!("{artist} – {}", r.name)).collect::<Vec<_>>().join("\n");
    Some((title, body))
}

/// Tells of new releases with a notification of the system. Returns whether it could.
pub fn tell(news: &[(String, releases::Release)]) -> bool {
    let Some((title, body)) = message(news) else { return false };
    if let Ok(mut n) = NOTIFIED.lock() {
        *n = news.first().map(|(_, r)| r.uri.clone())
    }
    tray::notify(&title, &body)
}

impl Jobs {
    /// Looks for new releases half an hour after another, as long as the window keeps `watch`.
    /// [`releases::Watch::due`] has it ask Spotify twice a day, the first time a while after the
    /// start.
    pub fn watch_releases(&self, watch: Arc<Watch>) {
        let j = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(90)).await;
            while Arc::strong_count(&watch) > 1 {
                let artists = watch.artists();
                if watch.on() && !artists.is_empty() {
                    if let Some(news) = j.look_for_releases(artists).await {
                        if !tell(&news) {
                            // Without the tray icon, the window says it.
                            j.send(Event::Releases(news));
                            tray::wake()
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(30 * 60)).await;
            }
        });
    }

    /// The new releases of these artists, URIs and names, unless they were looked through lately
    /// or nothing came back.
    async fn look_for_releases(&self, artists: Vec<(String, String)>) -> Option<Vec<(String, releases::Release)>> {
        let now = session::now_ms();
        let mut watch = tokio::task::spawn_blocking(releases::load).await.unwrap_or_default();
        if !watch.due(now) {
            return None;
        }
        let followed: HashSet<String> = artists.iter().map(|(uri, _)| uri.clone()).collect();
        let pf = Pathfinder::new(self.api.clone());
        // A few at a time, so that the rest of Fourify is not held up.
        let gate = Arc::new(tokio::sync::Semaphore::new(4));
        let mut asks = tokio::task::JoinSet::new();
        for (uri, name) in artists {
            let (pf, gate) = (pf.clone(), gate.clone());
            asks.spawn(async move {
                let _turn = gate.acquire_owned().await.ok()?;
                let latest = tokio::time::timeout(Duration::from_secs(20), releases::latest(&pf, &uri)).await.ok()?.ok()??;
                Some((uri, name, latest))
            });
        }
        let mut found = Vec::new();
        while let Some(done) = asks.join_next().await {
            if let Ok(Some(f)) = done {
                found.push(f)
            }
        }
        // Offline, say. It is tried again in half an hour.
        if found.is_empty() {
            return None;
        }
        let news = watch.news(&found, (now / 86_400_000) as i64);
        // Artists no longer followed are forgotten; followed again, they are noted anew.
        watch.latest.retain(|artist, _| followed.contains(artist));
        watch.checked_ms = now;
        let _ = tokio::task::spawn_blocking(move || releases::save(&watch)).await;
        (!news.is_empty()).then_some(news)
    }
}

impl Desk {
    /// Gives the task that looks for new releases the artists one follows, starting it the first
    /// time. Only a library that changed is read again.
    pub fn feed_release_watch(&mut self) {
        #[cfg(feature = "lab")]
        if lab::fixture::active() {
            return;
        }
        let watch = match &self.v.release_watch {
            Some(w) => w.clone(),
            None => {
                let w = Arc::new(Watch::default());
                self.jobs.watch_releases(w.clone());
                self.v.release_watch = Some(w.clone());
                w
            }
        };
        watch.on.store(!self.extra.no_release_alerts, Ordering::Relaxed);
        let Some(page) = self.pages.get(&Route::library()) else { return };
        let of = Arc::as_ptr(page) as *const () as usize;
        if self.v.release_library == of {
            return;
        }
        self.v.release_library = of;
        let artists = self.library().iter().filter(|i| i.kind == LibraryKind::Artist).map(|i| (i.uri.clone(), i.name.clone())).collect();
        if let Ok(mut a) = watch.artists.lock() {
            *a = artists
        };
    }

    /// Opens the release of the notification that was pressed.
    pub fn open_notified(&mut self, ctx: &mut Context) {
        if let Some(uri) = NOTIFIED.lock().ok().and_then(|mut n| n.take()) {
            self.v.expanded = false;
            self.open(ctx, &uri)
        }
    }

    /// New releases the system could not tell of, as there is no tray icon.
    pub fn new_releases(&mut self, ctx: &mut Context, news: Vec<(String, releases::Release)>) {
        if let Some((title, body)) = message(&news) {
            ctx.toast(Some(Icon::Bell), format!("{title}: {}", body.replace('\n', ", ")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(name: &str, kind: &str) -> releases::Release {
        releases::Release { uri: format!("spotify:album:{name}"), name: name.into(), kind: kind.into(), date: "2026-12-27".into() }
    }

    #[test]
    fn a_notification_names_the_release_or_counts_them() {
        assert_eq!(message(&[]), None);
        let one = [("Band".to_string(), release("Song", "SINGLE"))];
        assert_eq!(message(&one), Some(("Band".into(), "New single: Song".into())));
        let album = [("Band".to_string(), release("Record", "ALBUM"))];
        assert_eq!(message(&album).unwrap().1, "New album: Record");
        let two = [("Band".to_string(), release("Song", "SINGLE")), ("Other".to_string(), release("Record", "ALBUM"))];
        assert_eq!(message(&two), Some(("2 new releases".into(), "Band – Song\nOther – Record".into())));
    }
}
