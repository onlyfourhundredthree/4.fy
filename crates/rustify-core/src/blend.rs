//! Invitations to a Blend. Someone who makes one shares a link to its invitation,
//! `open.spotify.com/blend/taste-match/<id>`, or a short link that leads there. Spotify says
//! what the invitation is now, in words of its own, and joining it hands back the Blend.

use crate::{client::language_code, ApiClient, SpotifyError};
use rustify_proto::endpoints::SPCLIENT_BASE;
use serde_json::Value;

/// Where an invitation stands for the one who opens it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// It can be joined, whether its Blend has been made or not.
    Ready,
    /// It is your own, and no one has joined it yet.
    Pending,
    /// The Blend has all the people it can have.
    Full,
    /// You are in its Blend already.
    Joined,
    /// Its Blend is gone.
    Deleted,
    #[default]
    Other,
}

/// An invitation as Spotify tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Invitation {
    pub stage: Stage,
    pub title: String,
    pub subtitle: String,
    /// What the button that joins it says.
    pub button: String,
    pub footnote: String,
    /// The Blend's playlist, once there is one.
    pub playlist: Option<String>,
}

impl Invitation {
    pub fn parse(v: &Value) -> Option<Self> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let stage = match v.get("page_type")?.as_str()? {
            "READY_TO_JOIN_EMPTY_BLEND" | "READY_TO_JOIN_ALREADY_CREATED_BLEND" => Stage::Ready,
            "PENDING_INVITATION" => Stage::Pending,
            "MAX_MEMBERS" => Stage::Full,
            "ALREADY_JOINED" => Stage::Joined,
            "DELETED" => Stage::Deleted,
            _ => Stage::Other,
        };
        Some(Self {
            stage,
            title: text("title"),
            subtitle: text("subtitle"),
            button: text("button_text"),
            footnote: text("footnote"),
            playlist: playlist_uri(v),
        })
    }
}

fn playlist_uri(v: &Value) -> Option<String> {
    let uri = v.get("playlist_uri")?.as_str()?.trim();
    let id = uri.strip_prefix("spotify:playlist:")?;
    plain(id).then(|| uri.to_owned())
}

/// The invitation that `raw` links to, in any of the forms its link takes:
/// `https://open.spotify.com/blend/taste-match/<id>`, now and then with `intl-xx/` before `blend`
/// or `?si=…` after the id, `spotify:blend:taste-match:<id>` and `spotify://blend/taste-match/<id>`.
pub fn invitation(raw: &str) -> Option<String> {
    match blend_path(raw)?.as_slice() {
        ["taste-match", id] if plain(id) => Some((*id).to_owned()),
        _ => None,
    }
}

/// The playlist of a Blend that `raw` links to, `open.spotify.com/blend/ci/<id>`.
pub fn playlist(raw: &str) -> Option<String> {
    match blend_path(raw)?.as_slice() {
        ["ci", id] if plain(id) => Some(format!("spotify:playlist:{id}")),
        _ => None,
    }
}

/// What comes after `blend` in a link to one of its pages.
fn blend_path(raw: &str) -> Option<Vec<&str>> {
    let bare = raw.trim().split(['?', '#']).next()?;
    let host = bare.strip_prefix("https://").or_else(|| bare.strip_prefix("http://")).unwrap_or(bare);
    let parts: Vec<&str> = if let Some(path) = host.strip_prefix("open.spotify.com/") {
        let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if parts.first().is_some_and(|p| p.starts_with("intl-")) {
            parts.remove(0);
        }
        parts
    } else if let Some(path) = bare.strip_prefix("spotify://") {
        path.split('/').filter(|p| !p.is_empty()).collect()
    } else {
        bare.strip_prefix("spotify:")?.split(':').collect()
    };
    match parts.split_first() {
        Some((&"blend", rest)) => Some(rest.to_vec()),
        _ => None,
    }
}

fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn unexpected(what: &str) -> SpotifyError {
    use serde::de::Error;
    SpotifyError::Json(serde_json::Error::custom(what))
}

/// Asks Spotify what the invitation `id` is, in the language of the app when it has one.
pub async fn view(api: &ApiClient, id: &str) -> Result<Invitation, SpotifyError> {
    if !plain(id) {
        return Err(unexpected("not an invitation"));
    }
    let mut url = format!("{SPCLIENT_BASE}/blend-invitation/v3/view-invitation/{id}");
    if let Some(code) = language_code().filter(|c| c.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')) {
        url.push_str(&format!("?locale={code}"));
    }
    let v = api.get_json(&url).await?;
    Invitation::parse(&v).ok_or_else(|| unexpected("Spotify sent no invitation"))
}

/// Joins the invitation `id`, and hands back the playlist of its Blend.
pub async fn join(api: &ApiClient, id: &str) -> Result<String, SpotifyError> {
    if !plain(id) {
        return Err(unexpected("not an invitation"));
    }
    let v = api.put_json(&format!("{SPCLIENT_BASE}/blend-invitation/v2/join/{id}")).await?;
    playlist_uri(&v).ok_or_else(|| unexpected("Spotify sent no Blend"))
}

/// Makes a new invitation to a Blend of your own, and hands back the link to share. The Blend is
/// made once someone joins.
pub async fn invite(api: &ApiClient) -> Result<String, SpotifyError> {
    let v = api.post_empty(&format!("{SPCLIENT_BASE}/blend-invitation/v1/generate")).await?;
    invite_link(&v).ok_or_else(|| unexpected("Spotify sent no invite"))
}

fn invite_link(v: &Value) -> Option<String> {
    let link = v.get("invite")?.as_str()?.trim();
    let fine = link.starts_with("https://") && link.len() <= 512 && !link.chars().any(|c| c.is_whitespace() || c.is_control());
    fine.then(|| link.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_invitation_is_known_by_its_link() {
        let id = Some("AbC-12_x".to_owned());
        for link in [
            "https://open.spotify.com/blend/taste-match/AbC-12_x",
            " https://open.spotify.com/intl-tr/blend/taste-match/AbC-12_x?si=1f2e&utm_source=copy-link ",
            "open.spotify.com/blend/taste-match/AbC-12_x/",
            "spotify:blend:taste-match:AbC-12_x",
            "spotify://blend/taste-match/AbC-12_x",
            "spotify:blend:taste-match:AbC-12_x?si=x",
        ] {
            assert_eq!(invitation(link), id, "{link}");
        }
        for no in [
            "https://open.spotify.com/blend/taste-match/",
            "https://open.spotify.com/blend/taste-match/a b",
            "https://open.spotify.com/blend/taste-match/a/b",
            "https://open.spotify.com/playlist/37i9dQZF1E",
            "https://open.spotify.com/blend/ci/37i9dQZF1E",
            "https://example.com/blend/taste-match/abc",
            "spotify:taste-match:abc",
            "blend taste-match abc",
        ] {
            assert_eq!(invitation(no), None, "{no}");
        }
        assert_eq!(invitation(&format!("spotify:blend:taste-match:{}", "a".repeat(129))), None, "too long");
    }

    #[test]
    fn a_link_to_a_blends_playlist_opens_the_playlist() {
        assert_eq!(playlist("https://open.spotify.com/blend/ci/37i9dQZF1EJxyz?si=a").as_deref(), Some("spotify:playlist:37i9dQZF1EJxyz"));
        assert_eq!(playlist("spotify:blend:ci:37i9dQZF1EJxyz").as_deref(), Some("spotify:playlist:37i9dQZF1EJxyz"));
        assert_eq!(playlist("https://open.spotify.com/blend/taste-match/abc"), None);
    }

    #[test]
    fn spotify_says_where_an_invitation_stands() {
        let v = json!({
            "page_type": "READY_TO_JOIN_ALREADY_CREATED_BLEND",
            "title": " Ayşe invited you to a Blend ",
            "subtitle": "Mix your tastes into one playlist.",
            "button_text": "Join Blend",
            "footnote": null,
            "members": [],
            "playlist_uri": "spotify:playlist:37i9dQZF1EJxyz",
        });
        assert_eq!(
            Invitation::parse(&v),
            Some(Invitation {
                stage: Stage::Ready,
                title: "Ayşe invited you to a Blend".into(),
                subtitle: "Mix your tastes into one playlist.".into(),
                button: "Join Blend".into(),
                footnote: String::new(),
                playlist: Some("spotify:playlist:37i9dQZF1EJxyz".into()),
            })
        );
        for (kind, stage) in [
            ("READY_TO_JOIN_EMPTY_BLEND", Stage::Ready),
            ("PENDING_INVITATION", Stage::Pending),
            ("MAX_MEMBERS", Stage::Full),
            ("ALREADY_JOINED", Stage::Joined),
            ("DELETED", Stage::Deleted),
            ("SOMETHING_NEW", Stage::Other),
        ] {
            assert_eq!(Invitation::parse(&json!({ "page_type": kind })).map(|i| i.stage), Some(stage), "{kind}");
        }
        assert_eq!(Invitation::parse(&json!({ "title": "x" })), None, "no page_type");
        let odd = Invitation::parse(&json!({ "page_type": "ALREADY_JOINED", "playlist_uri": "spotify:track:x" })).unwrap();
        assert_eq!(odd.playlist, None, "only a playlist is a Blend");
    }

    #[test]
    fn a_new_invitation_is_a_link_to_share() {
        let link = "https://open.spotify.com/blend/taste-match/AbC-12_x?si=1";
        assert_eq!(invite_link(&json!({ "invite": format!(" {link} ") })).as_deref(), Some(link));
        for no in [json!({}), json!({ "invite": "" }), json!({ "invite": "spotify:blend:x" }), json!({ "invite": "https://a b" }), json!({ "invite": 3 })] {
            assert_eq!(invite_link(&no), None, "{no}");
        }
    }
}
