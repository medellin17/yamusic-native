pub mod auth_server;
pub mod lastfm;

pub use crate::core::audio::player_service::LastFmTrackState;
pub use lastfm::{LastFmClient, ScrobbleError, ScrobbleItem};
