//! The short links of Spotify, `spotify.link/<code>`, which its phone app shares. They lead to
//! the address on open.spotify.com in a step or two: either a redirect there, or a page that sends
//! the browser on with a script (`window.top.location = validateProtocol("…")`). Nothing else of
//! the address is read.

use std::time::Duration;

/// Where a short link leads, unless it goes further than this.
const HOPS: usize = 5;
/// A page of spotify.link is a few kilobytes.
const PAGE: usize = 256 * 1024;
const LONG: &str = "https://open.spotify.com/";

/// Whether `raw` is a short link of Spotify, with or without `https://` before it.
pub fn is_short(raw: &str) -> bool {
    let raw = raw.trim();
    let rest = raw.strip_prefix("https://").or_else(|| raw.strip_prefix("http://")).unwrap_or(raw);
    let Some(code) = rest.strip_prefix("spotify.link/").or_else(|| rest.strip_prefix("spotify.app.link/")) else {
        return false;
    };
    let code = code.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    !code.is_empty() && code.len() <= 64 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The address on open.spotify.com that the short link `raw` leads to.
pub async fn resolve(raw: &str) -> Option<String> {
    if !is_short(raw) {
        return None;
    }
    let raw = raw.trim();
    let url = if raw.starts_with("http") { raw.to_owned() } else { format!("https://{raw}") };
    // Not on to open.spotify.com, whose page is large and says nothing more.
    let policy = reqwest::redirect::Policy::custom(|a| {
        if a.url().host_str() == Some("open.spotify.com") || a.previous().len() >= HOPS {
            a.stop()
        } else {
            a.follow()
        }
    });
    let http = crate::proxy::client_builder().timeout(Duration::from_secs(10)).redirect(policy).build().ok()?;
    let resp = http.get(url).send().await.ok()?;
    let to = resp.headers().get(reqwest::header::LOCATION).and_then(|l| l.to_str().ok());
    if let Some(to) = to.filter(|l| l.starts_with(LONG)) {
        return Some(to.to_owned());
    }
    if !resp.status().is_success() {
        return None;
    }
    let mut page = Vec::new();
    let mut resp = resp;
    while let Some(chunk) = resp.chunk().await.ok()? {
        page.extend_from_slice(&chunk);
        if page.len() > PAGE {
            break;
        }
    }
    sent_on(&String::from_utf8_lossy(&page))
}

/// The first address on open.spotify.com that a page of spotify.link names, which is where its
/// script sends the browser.
fn sent_on(page: &str) -> Option<String> {
    let start = page.find(&format!("\"{LONG}"))? + 1;
    let end = start + page[start..].find('"')?;
    let to = page[start..end].replace("&amp;", "&");
    (to.len() > LONG.len()).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_links_are_known_by_their_address() {
        for yes in ["https://spotify.link/hRkBrwub9xb", " spotify.link/hRkBrwub9xb ", "http://spotify.app.link/a1_b-2?_p=c8", "https://spotify.link/abc/"] {
            assert!(is_short(yes), "{yes}");
        }
        for no in ["https://spotify.link/", "https://open.spotify.com/track/x", "spotify.link/a b", "https://spotify.linked/abc", "spotify:track:abc", "a spotify.link/abc"] {
            assert!(!is_short(no), "{no}");
        }
    }

    #[test]
    fn the_page_names_where_it_sends_the_browser() {
        // As a page of spotify.link has it, much shortened.
        let page = r#"<a class="secondary-action" href="https://open.spotify.com/track/7xtG2Kac0KPcd1ThPEGbZw?si=k&amp;nd=1">Open</a>
            <script>window.top.location = validateProtocol("https://open.spotify.com/track/7xtG2Kac0KPcd1ThPEGbZw?si=k&nd=1");</script>"#;
        assert_eq!(sent_on(page).as_deref(), Some("https://open.spotify.com/track/7xtG2Kac0KPcd1ThPEGbZw?si=k&nd=1"));
        let escaped = r#"location = "https:\/\/open.spotify.com\/playlist\/5Feu87dNQukKcbmVZn2twF""#;
        assert_eq!(sent_on(escaped), None, "an escaped address does not begin as one");
        assert_eq!(sent_on(r#"<a href="https://open.spotify.com/">Spotify</a>"#), None, "the front page leads nowhere");
        assert_eq!(sent_on("<html>Not found</html>"), None);
    }

    /// Asks spotify.link for the short link in `SHORT_LINK`.
    #[tokio::test]
    #[ignore = "asks spotify.link over the network"]
    async fn a_short_link_leads_to_open_spotify() {
        let link = std::env::var("SHORT_LINK").expect("SHORT_LINK=https://spotify.link/…");
        let to = resolve(&link).await.expect("it leads somewhere");
        eprintln!("{link} -> {to}");
        assert!(to.starts_with(LONG));
    }
}
