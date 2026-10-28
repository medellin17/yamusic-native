pub mod engine;
pub mod worker;

#[derive(Debug, Clone, Default)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub thumbnail_bytes: Option<Vec<u8>>,
    pub is_playing: bool,
}

#[derive(Debug, Clone)]
pub enum SmtcEvent {
    TrackChanged(TrackInfo),
    PlaybackStateChanged(bool),
    SessionLost,
    SessionFound(String),
}

#[derive(Debug, Clone, Copy)]
pub enum SmtcCommand {
    Play,
    Pause,
    TogglePlayPause,
    Next,
    Previous,
}
