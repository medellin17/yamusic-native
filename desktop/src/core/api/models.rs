use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
pub struct ApiResponse<T> {
    pub result: T,
}

#[derive(Debug, Deserialize, Clone)]
pub struct AccountStatus {
    pub account: AccountInfo,
    pub permissions: Option<Permissions>,
    pub plus: Option<PlusInfo>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct AccountInfo {
    pub uid: u64,
    pub login: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    #[serde(rename = "serviceAvailable")]
    pub service_available: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Permissions {
    pub until: Option<String>,
    pub values: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct PlusInfo {
    #[serde(rename = "hasPlus")]
    pub has_plus: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DownloadInfoItem {
    pub codec: String,
    #[serde(rename = "bitrateInKbps")]
    pub bitrate_in_kbps: u32,
    #[serde(rename = "downloadInfoUrl")]
    pub download_info_url: String,
    pub direct: bool,
}

#[derive(Debug, Deserialize, Clone)]
pub struct DownloadInfoXml {
    pub host: String,
    pub path: String,
    pub ts: String,
    pub s: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct StationTracksResult {
    #[serde(rename = "radioSessionId")]
    pub radio_session_id: Option<String>,
    #[serde(rename = "batchId")]
    pub batch_id: String,
    pub sequence: Vec<SequenceItem>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SequenceItem {
    #[serde(rename = "type")]
    pub item_type: String,
    pub track: Option<Track>,
    pub liked: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Playlist {
    pub uid: Option<u64>,
    pub kind: Option<u64>,
    pub title: String,
    pub description: Option<String>,
    #[serde(rename = "trackCount", default)]
    pub track_count: u32,
    pub cover: Option<PlaylistCover>,
    #[serde(rename = "ogImage")]
    pub og_image: Option<String>,
    pub revision: Option<u64>,
    pub snapshot: Option<u64>,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: Option<u64>,
    pub visibility: Option<String>,
    pub owner: Option<PlaylistOwner>,
    pub created: Option<String>,
    pub modified: Option<String>,
    #[serde(default)]
    pub tracks: Vec<PlaylistItem>,
}

/// Для обратной совместимости с существующим кодом
pub type PlaylistResult = Playlist;

impl Playlist {
    pub fn kind_id(&self) -> u64 {
        self.kind.unwrap_or(0)
    }

    /// Формирует прямую ссылку на обложку плейлиста заданного размера (pic, mosaic или ogImage)
    pub fn cover_url(&self, size: u32) -> Option<String> {
        let size_str = format!("{size}x{size}");

        if let Some(cover) = &self.cover {
            if let Some(uri) = &cover.uri {
                let formatted = uri.replace("%%", &size_str);
                return Some(if formatted.starts_with("http") {
                    formatted
                } else {
                    format!("https://{formatted}")
                });
            }

            if let Some(first_tile) = cover.items_uri.first() {
                let formatted = first_tile.replace("%%", &size_str);
                return Some(if formatted.starts_with("http") {
                    formatted
                } else {
                    format!("https://{formatted}")
                });
            }
        }

        if let Some(og) = &self.og_image {
            let formatted = og.replace("%%", &size_str);
            return Some(if formatted.starts_with("http") {
                formatted
            } else {
                format!("https://{formatted}")
            });
        }

        None
    }

    pub fn into_tracks(self) -> Vec<Track> {
        self.tracks.into_iter().filter_map(|item| item.track).collect()
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct PlaylistCover {
    #[serde(rename = "type")]
    pub cover_type: Option<String>,
    pub uri: Option<String>,
    #[serde(rename = "itemsUri", default)]
    pub items_uri: Vec<String>,
    pub dir: Option<String>,
    pub custom: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct PlaylistOwner {
    pub uid: Option<u64>,
    pub login: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    pub verified: Option<bool>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct PlaylistItem {
    pub id: serde_json::Value,
    pub track: Option<Track>,
    pub timestamp: Option<String>,
    pub recent: Option<bool>,
    #[serde(rename = "originalIndex")]
    pub original_index: Option<u32>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Track {
    pub id: serde_json::Value,
    pub title: String,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(rename = "coverUri")]
    pub cover_uri: Option<String>,
}

impl Track {
    pub fn id_string(&self) -> String {
        match &self.id {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => self.id.to_string(),
        }
    }

    pub fn artist_names(&self) -> String {
        let resolved = self.resolved_artists();
        if resolved.is_empty() {
            self.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
        } else {
            resolved.into_iter().map(|(name, _)| name).collect::<Vec<_>>().join(", ")
        }
    }

    /// Возвращает плоский список пар `(имя_исполнителя, Option<artist_id>)`,
    /// разворачивая составных артистов (`decomposed`, `feat.`, `&`) в отдельных исполнителей со своими ID.
    pub fn resolved_artists(&self) -> Vec<(String, Option<u64>)> {
        let mut out = Vec::new();
        for artist in &self.artists {
            for (name, id) in artist.resolved_artists() {
                if !name.is_empty() && !out.iter().any(|(n, i)| n == &name && i == &id) {
                    out.push((name, id));
                }
            }
        }
        out
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        self.cover_uri.as_ref().map(|uri| {
            format!("https://{}", uri.replace("%%", &format!("{size}x{size}")))
        })
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct ArtistCounts {
    #[serde(default)]
    pub tracks: u32,
    #[serde(rename = "directAlbums", default)]
    pub direct_albums: u32,
    #[serde(rename = "alsoAlbums", default)]
    pub also_albums: u32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ArtistCover {
    #[serde(rename = "type")]
    pub cover_type: Option<String>,
    pub uri: Option<String>,
    #[serde(rename = "itemsUri", default)]
    pub items_uri: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Artist {
    pub id: serde_json::Value,
    #[serde(default)]
    pub name: String,
    pub cover: Option<ArtistCover>,
    #[serde(rename = "ogImage")]
    pub og_image: Option<String>,
    pub counts: Option<ArtistCounts>,
    #[serde(rename = "likesCount")]
    pub likes_count: Option<u32>,
    #[serde(default)]
    pub genres: Vec<String>,
    pub available: Option<bool>,
    #[serde(rename = "popularTracks", default)]
    pub popular_tracks: Vec<Track>,
    #[serde(default)]
    pub decomposed: Vec<serde_json::Value>,
}

impl Artist {
    pub fn id_string(&self) -> String {
        match &self.id {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => self.id.to_string(),
        }
    }

    pub fn id_u64(&self) -> Option<u64> {
        match &self.id {
            serde_json::Value::Number(n) => n.as_u64(),
            serde_json::Value::String(s) => s.parse::<u64>().ok(),
            _ => None,
        }
    }

    /// Разворачивает составного исполнителя (`decomposed`) в список отдельных `(имя, Option<id>)`
    pub fn resolved_artists(&self) -> Vec<(String, Option<u64>)> {
        let has_decomposed_objects = self.decomposed.iter().any(|v| v.is_object());
        if !has_decomposed_objects {
            return vec![(self.name.clone(), self.id_u64())];
        }

        let mut suffix = String::new();
        for item in &self.decomposed {
            if let Some(s) = item.as_str() {
                suffix.push_str(s);
            } else if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                suffix.push_str(name);
            }
        }

        let primary_name = if !suffix.is_empty() && self.name.ends_with(&suffix) {
            self.name[..self.name.len() - suffix.len()].trim().to_string()
        } else if let Some(first_sep) = self.decomposed.first().and_then(|v| v.as_str()) {
            self.name
                .split(first_sep)
                .next()
                .unwrap_or(&self.name)
                .trim()
                .to_string()
        } else {
            self.name.clone()
        };

        let mut result = Vec::new();
        if !primary_name.is_empty() {
            result.push((primary_name, self.id_u64()));
        }

        for item in &self.decomposed {
            if let Some(obj) = item.as_object() {
                let name = obj
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let id = obj.get("id").and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                });
                if !name.is_empty() {
                    result.push((name, id));
                }
            }
        }

        result
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        let size_str = format!("{size}x{size}");

        if let Some(cover) = &self.cover {
            if let Some(uri) = &cover.uri {
                let formatted = uri.replace("%%", &size_str);
                return Some(if formatted.starts_with("http") {
                    formatted
                } else {
                    format!("https://{formatted}")
                });
            }
            if let Some(first_tile) = cover.items_uri.first() {
                let formatted = first_tile.replace("%%", &size_str);
                return Some(if formatted.starts_with("http") {
                    formatted
                } else {
                    format!("https://{formatted}")
                });
            }
        }

        if let Some(og) = &self.og_image {
            let formatted = og.replace("%%", &size_str);
            return Some(if formatted.starts_with("http") {
                formatted
            } else {
                format!("https://{formatted}")
            });
        }

        None
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct Album {
    pub id: serde_json::Value,
    pub title: Option<String>,
    #[serde(rename = "type")]
    pub album_type: Option<String>,
    pub version: Option<String>,
    pub year: Option<u32>,
    #[serde(rename = "releaseDate")]
    pub release_date: Option<String>,
    #[serde(rename = "coverUri")]
    pub cover_uri: Option<String>,
    #[serde(rename = "ogImage")]
    pub og_image: Option<String>,
    pub genre: Option<String>,
    #[serde(rename = "trackCount", default)]
    pub track_count: u32,
    #[serde(rename = "likesCount")]
    pub likes_count: Option<u32>,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub volumes: Vec<Vec<Track>>,
}

pub type AlbumWithTracks = Album;

impl Album {
    pub fn id_string(&self) -> String {
        match &self.id {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => self.id.to_string(),
        }
    }

    pub fn id_u64(&self) -> Option<u64> {
        match &self.id {
            serde_json::Value::Number(n) => n.as_u64(),
            serde_json::Value::String(s) => s.parse::<u64>().ok(),
            _ => None,
        }
    }

    pub fn title_or_default(&self) -> &str {
        self.title.as_deref().unwrap_or("Без названия")
    }

    pub fn artist_names(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn cover_url(&self, size: u32) -> Option<String> {
        let size_str = format!("{size}x{size}");
        let raw_uri = self.cover_uri.as_ref().or(self.og_image.as_ref())?;
        let formatted = raw_uri.replace("%%", &size_str);
        Some(if formatted.starts_with("http") {
            formatted
        } else {
            format!("https://{formatted}")
        })
    }

    pub fn resolved_artists(&self) -> Vec<(String, Option<u64>)> {
        let mut out = Vec::new();
        for artist in &self.artists {
            for (name, id) in artist.resolved_artists() {
                if !name.is_empty() && !out.iter().any(|(n, i)| n == &name && i == &id) {
                    out.push((name, id));
                }
            }
        }
        out
    }

    pub fn into_tracks(self) -> Vec<Track> {
        let album_cover = self.cover_uri.clone().or_else(|| self.og_image.clone());
        let album_artists = self.artists.clone();
        let stub_album = Album {
            id: self.id.clone(),
            title: self.title.clone(),
            album_type: self.album_type.clone(),
            version: self.version.clone(),
            year: self.year,
            release_date: self.release_date.clone(),
            cover_uri: self.cover_uri.clone(),
            og_image: self.og_image.clone(),
            genre: self.genre.clone(),
            track_count: self.track_count,
            likes_count: self.likes_count,
            artists: Vec::new(),
            volumes: Vec::new(),
        };

        self.volumes
            .into_iter()
            .flatten()
            .map(|mut track| {
                if track.cover_uri.is_none() {
                    track.cover_uri = album_cover.clone();
                }
                if track.artists.is_empty() {
                    track.artists = album_artists.clone();
                }
                if track.albums.is_empty() {
                    track.albums.push(stub_album.clone());
                }
                track
            })
            .collect()
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct ArtistTracksPage {
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ArtistBriefInfo {
    pub artist: Option<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(rename = "alsoAlbums", default)]
    pub also_albums: Vec<Album>,
    #[serde(rename = "lastReleases", default)]
    pub last_releases: Vec<Album>,
    #[serde(rename = "popularTracks", default)]
    pub popular_tracks: Vec<Track>,
    #[serde(default)]
    pub all_tracks: Vec<Track>,
    #[serde(rename = "similarArtists", default)]
    pub similar_artists: Vec<Artist>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SearchResultBlock<T> {
    #[serde(default)]
    pub total: u32,
    #[serde(rename = "perPage", default)]
    pub per_page: u32,
    #[serde(default = "Vec::new")]
    pub results: Vec<T>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SearchBestResult {
    #[serde(rename = "type", default)]
    pub best_type: String,
    #[serde(default)]
    pub result: serde_json::Value,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SearchResult {
    pub text: Option<String>,
    pub best: Option<SearchBestResult>,
    pub tracks: Option<SearchResultBlock<Track>>,
    pub artists: Option<SearchResultBlock<Artist>>,
    pub albums: Option<SearchResultBlock<Album>>,
    pub playlists: Option<SearchResultBlock<Playlist>>,
}


#[derive(Debug, Serialize, Clone)]
#[serde(tag = "type")]
pub enum FeedbackEvent<'a> {
    #[serde(rename = "trackStarted")]
    TrackStarted {
        timestamp: String,
        #[serde(rename = "trackId")]
        track_id: &'a str,
        #[serde(rename = "batchId")]
        batch_id: &'a str,
    },
    #[serde(rename = "trackFinished")]
    TrackFinished {
        timestamp: String,
        #[serde(rename = "trackId")]
        track_id: &'a str,
        #[serde(rename = "batchId")]
        batch_id: &'a str,
        #[serde(rename = "totalPlayedSeconds")]
        total_played_seconds: f64,
    },
    #[serde(rename = "skip")]
    Skip {
        timestamp: String,
        #[serde(rename = "trackId")]
        track_id: &'a str,
        #[serde(rename = "batchId")]
        batch_id: &'a str,
        #[serde(rename = "totalPlayedSeconds")]
        total_played_seconds: f64,
    },
    #[serde(rename = "radioStarted")]
    RadioStarted {
        timestamp: String,
        from: &'a str,
        #[serde(rename = "batchId")]
        batch_id: &'a str,
    },
}
