//! Core transport/client layer for the Rust Spotify engine.
//! Phase 0: token loading, spclient REST, pathfinder persisted GraphQL.

pub mod access_point;
pub mod actions;
pub mod auth;
pub mod blend;
pub mod cache;
pub mod catalog;
pub mod client;
pub mod discord;
pub mod dj;
pub mod downloads;
pub mod error;
pub mod lastfm;
pub mod local_files;
pub mod login;
pub mod lyrics;
pub mod mix;
pub mod pathfinder;
pub mod playlist_extras;
pub mod playplay;
pub mod podcast;
pub mod proxy;
pub mod reach;
pub mod releases;
pub mod short_link;
pub mod spclient;
pub mod time_zone;
pub mod translation;
pub mod user_data;
pub mod weekly;
pub mod youtube;
mod proto;

pub use auth::{AccessToken, AuthSession, Dbrts};
pub use login::{await_device_login, load_stored_session, refresh_stored_session, save_stored_session, start_device_login, StoredSession};
pub use cache::AudioCache;
pub use client::ApiClient;
pub use error::SpotifyError;
pub use pathfinder::Pathfinder;
pub use spclient::{AutoplayContext, SpClient};
