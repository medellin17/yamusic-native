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

/// Описание радиостанции / режима Моей Волны:
/// - Персональная «Моя Волна» (`user:onyourwave`)
/// - Радио по артисту (`artist:{artist_id}`) — треки исполнителя и похожих музыкантов
/// - Радио по жанру (`genre:{genre_id}`)
/// - Радио по настроению (`mood:{mood_id}`)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveStation {
    /// Основная персональная «Моя Волна»
    MyWave,
    /// Радио по конкретному исполнителю («как этот исполнитель»)
    Artist { id: u64, name: String },
    /// Радио по музыкальному жанру
    Genre {
        id: String,
        name: String,
        icon: String,
    },
    /// Радио по настроению
    Mood {
        id: String,
        name: String,
        icon: String,
    },
    /// Радио по занятию
    Activity {
        id: String,
        name: String,
        icon: String,
    },
}

impl Default for WaveStation {
    fn default() -> Self {
        Self::MyWave
    }
}

impl WaveStation {
    pub fn station_id(&self) -> String {
        match self {
            Self::MyWave => "user:onyourwave".to_string(),
            Self::Artist { id, .. } => format!("artist:{id}"),
            Self::Genre { id, .. } => format!("genre:{id}"),
            Self::Mood { id, .. } => format!("mood:{id}"),
            Self::Activity { id, .. } => format!("activity:{id}"),
        }
    }

    pub fn display_title(&self) -> String {
        match self {
            Self::MyWave => "Моя Волна".to_string(),
            Self::Artist { name, .. } => format!("Радио: {name}"),
            Self::Genre { name, .. } => format!("Волна: {name}"),
            Self::Mood { name, .. } => format!("Настроение: {name}"),
            Self::Activity { name, .. } => format!("Занятие: {name}"),
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            Self::MyWave => "Бесконечный персональный поток музыки под ваш вкус".to_string(),
            Self::Artist { name, .. } => {
                format!("Бесконечный поток: треки {name} и похожих исполнителей")
            }
            Self::Genre { name, .. } => format!("Бесконечный радиопоток в жанре {name}"),
            Self::Mood { name, .. } => format!("Музыка под настроение: {name}"),
            Self::Activity { name, .. } => format!("Музыка для занятия: {name}"),
        }
    }

    pub fn icon(&self) -> &str {
        match self {
            Self::MyWave => "🌊",
            Self::Artist { .. } => "♪",
            Self::Genre { icon, .. } => icon.as_str(),
            Self::Mood { icon, .. } => icon.as_str(),
            Self::Activity { icon, .. } => icon.as_str(),
        }
    }

    pub fn is_my_wave(&self) -> bool {
        matches!(self, Self::MyWave)
    }

    /// Популярные жанровые станции
    pub fn popular_genres() -> Vec<WaveStation> {
        vec![
            WaveStation::Genre {
                id: "allrock".into(),
                name: "Рок".into(),
                icon: "🎸".into(),
            },
            WaveStation::Genre {
                id: "pop".into(),
                name: "Поп".into(),
                icon: "✨".into(),
            },
            WaveStation::Genre {
                id: "rap".into(),
                name: "Рэп и хип-хоп".into(),
                icon: "🎤".into(),
            },
            WaveStation::Genre {
                id: "electronics".into(),
                name: "Электроника".into(),
                icon: "🎹".into(),
            },
            WaveStation::Genre {
                id: "metal".into(),
                name: "Метал".into(),
                icon: "⚡".into(),
            },
            WaveStation::Genre {
                id: "indie".into(),
                name: "Инди".into(),
                icon: "🌿".into(),
            },
            WaveStation::Genre {
                id: "dance".into(),
                name: "Танцевальная".into(),
                icon: "🪩".into(),
            },
            WaveStation::Genre {
                id: "jazz".into(),
                name: "Джаз".into(),
                icon: "🎷".into(),
            },
            WaveStation::Genre {
                id: "rnb".into(),
                name: "R&B".into(),
                icon: "💔".into(),
            },
            WaveStation::Genre {
                id: "punk".into(),
                name: "Панк".into(),
                icon: "🥁".into(),
            },
            WaveStation::Genre {
                id: "blues".into(),
                name: "Блюз".into(),
                icon: "🎺".into(),
            },
            WaveStation::Genre {
                id: "classical".into(),
                name: "Классика".into(),
                icon: "🎻".into(),
            },
            WaveStation::Genre {
                id: "reggae".into(),
                name: "Регги".into(),
                icon: "🌴".into(),
            },
            WaveStation::Genre {
                id: "soundtrack".into(),
                name: "Саундтреки".into(),
                icon: "🎬".into(),
            },
            WaveStation::Genre {
                id: "ambient".into(),
                name: "Эмбиент".into(),
                icon: "🌌".into(),
            },
        ]
    }

    /// Популярные станции по настроению
    pub fn popular_moods() -> Vec<WaveStation> {
        vec![
            WaveStation::Mood {
                id: "energetic".into(),
                name: "Бодрое".into(),
                icon: "⚡".into(),
            },
            WaveStation::Mood {
                id: "happy".into(),
                name: "Весёлое".into(),
                icon: "😄".into(),
            },
            WaveStation::Mood {
                id: "calm".into(),
                name: "Спокойное".into(),
                icon: "☕".into(),
            },
            WaveStation::Mood {
                id: "sad".into(),
                name: "Грустное".into(),
                icon: "🌧".into(),
            },
            WaveStation::Mood {
                id: "dark".into(),
                name: "Мрачное".into(),
                icon: "🌑".into(),
            },
        ]
    }
}

#[derive(Debug, Deserialize, Clone, Serialize)]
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

    pub fn contains_track(&self, track_id: u64) -> bool {
        self.tracks
            .iter()
            .any(|item| item.track_id_u64() == Some(track_id))
    }

    pub fn track_position(&self, track_id: u64) -> Option<usize> {
        self.tracks
            .iter()
            .position(|item| item.track_id_u64() == Some(track_id))
    }

    /// Возвращает все позиции трека в плейлисте (в порядке убывания индексов для безопасного удаления)
    pub fn track_positions_descending(&self, track_id: u64) -> Vec<usize> {
        let mut positions: Vec<usize> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                if item.track_id_u64() == Some(track_id) {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect();
        positions.reverse(); // сортируем от большего к меньшему
        positions
    }

    pub fn into_tracks(self) -> Vec<Track> {
        self.tracks
            .into_iter()
            .filter_map(|item| {
                let mut track = item.track?;
                // Пропускаем удалённые треки-заглушки без названия и исполнителей
                if track.title.trim().is_empty() && track.artists.is_empty() {
                    return None;
                }
                if track.chart.is_none() && item.chart.is_some() {
                    track.chart = item.chart;
                }
                Some(track)
            })
            .collect()
    }
}

/// Динамика позиции трека в чарте
#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ChartProgress {
    Same,
    Up,
    Down,
    New,
    #[serde(other)]
    Unknown,
}

impl ChartProgress {
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Up => "▲",
            Self::Down => "▼",
            Self::Same => "―",
            Self::New => "★",
            Self::Unknown => "",
        }
    }
}

/// Метаданные трека в чарте
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct ChartInfo {
    pub position: u32,
    #[serde(default = "default_chart_progress")]
    pub progress: ChartProgress,
    pub listeners: Option<u64>,
    pub shift: Option<i32>,
    #[serde(rename = "bgColor")]
    pub bg_color: Option<String>,
}

fn default_chart_progress() -> ChartProgress {
    ChartProgress::Same
}

/// Элемент меню выбора региона чарта (Россия / Весь мир)
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq, Eq)]
pub struct ChartMenuItem {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub selected: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ChartMenu {
    #[serde(default)]
    pub items: Vec<ChartMenuItem>,
}

/// Ответ эндпоинта GET /landing3/chart
#[derive(Debug, Deserialize, Clone)]
pub struct LandingChartResult {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub block_type: Option<String>,
    pub title: Option<String>,
    #[serde(rename = "chartDescription")]
    pub chart_description: Option<String>,
    pub menu: Option<ChartMenu>,
    pub chart: Playlist,
}

/// Канонические типы персональных умных плейлистов
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PersonalPlaylistType {
    /// «Плейлист дня»
    PlaylistOfTheDay,
    /// «Премьера»
    Premiere,
    /// «Дежавю»
    DejaVu,
    /// «Тайник»
    MissedLikes,
    /// Другой / специализированный
    Other,
}

impl PersonalPlaylistType {
    pub fn title(&self) -> &'static str {
        match self {
            Self::PlaylistOfTheDay => "Плейлист дня",
            Self::Premiere => "Премьера",
            Self::DejaVu => "Дежавю",
            Self::MissedLikes => "Тайник",
            Self::Other => "Подборка",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::PlaylistOfTheDay => "🌅",
            Self::Premiere => "🚀",
            Self::DejaVu => "💫",
            Self::MissedLikes => "🗝️",
            Self::Other => "✨",
        }
    }

    pub fn default_description(&self) -> &'static str {
        match self {
            Self::PlaylistOfTheDay => "Каждый день — персональная подборка свежих и любимых треков",
            Self::Premiere => "Самые яркие новинки по вашему музыкальному вкусу",
            Self::DejaVu => "Треки, которые вы ещё не слушали, но они точно вам понравятся",
            Self::MissedLikes => "Забытые любимые треки из вашей коллекции",
            Self::Other => "Персональная подборка треков от алгоритмов Яндекс Музыки",
        }
    }
}

/// Обертка сгенерированного плейлиста в ответе API
#[derive(Debug, Deserialize, Clone)]
pub struct GeneratedPlaylist {
    #[serde(rename = "type")]
    pub playlist_type: String,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub notify: bool,
    #[serde(rename = "previewDescription")]
    pub preview_description: Option<String>,
    pub data: Playlist,
}

impl GeneratedPlaylist {
    pub fn kind_type(&self) -> PersonalPlaylistType {
        match self.playlist_type.as_str() {
            "playlistOfTheDay" => PersonalPlaylistType::PlaylistOfTheDay,
            "recentTracks" => PersonalPlaylistType::Premiere,
            "neverHeard" => PersonalPlaylistType::DejaVu,
            "missedLikes" => PersonalPlaylistType::MissedLikes,
            _ => {
                let title = self.data.title.to_lowercase();
                if title.contains("дня") {
                    PersonalPlaylistType::PlaylistOfTheDay
                } else if title.contains("премьер") {
                    PersonalPlaylistType::Premiere
                } else if title.contains("дежавю") {
                    PersonalPlaylistType::DejaVu
                } else if title.contains("тайник") {
                    PersonalPlaylistType::MissedLikes
                } else {
                    PersonalPlaylistType::Other
                }
            }
        }
    }
}

/// Модель для парсинга GET /landing3?blocks=personalplaylists
#[derive(Debug, Deserialize)]
pub struct PersonalPlaylistsBlock {
    #[serde(default)]
    pub entities: Vec<PersonalPlaylistEntity>,
}

#[derive(Debug, Deserialize)]
pub struct PersonalPlaylistEntity {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub entity_type: Option<String>,
    pub data: GeneratedPlaylist,
}

#[derive(Debug, Deserialize)]
pub struct LandingPersonalPlaylistsResult {
    #[serde(default)]
    pub blocks: Vec<PersonalPlaylistsBlock>,
}

/// Ответ эндпоинта GET /feed (альтернативный источник)
#[derive(Debug, Deserialize)]
pub struct FeedResult {
    #[serde(rename = "generatedPlaylists", default)]
    pub generated_playlists: Vec<GeneratedPlaylist>,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
pub struct PlaylistCover {
    #[serde(rename = "type")]
    pub cover_type: Option<String>,
    pub uri: Option<String>,
    #[serde(rename = "itemsUri", default)]
    pub items_uri: Vec<String>,
    pub dir: Option<String>,
    pub custom: Option<bool>,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
pub struct PlaylistOwner {
    pub uid: Option<u64>,
    pub login: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: Option<String>,
    pub verified: Option<bool>,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
pub struct PlaylistItem {
    pub id: serde_json::Value,
    pub track: Option<Track>,
    pub timestamp: Option<String>,
    pub recent: Option<bool>,
    #[serde(rename = "originalIndex")]
    pub original_index: Option<u32>,
    pub chart: Option<ChartInfo>,
}

impl PlaylistItem {
    pub fn track_id_u64(&self) -> Option<u64> {
        if let Some(track) = &self.track {
            if let Some(id) = track.id_u64() {
                return Some(id);
            }
        }
        match &self.id {
            serde_json::Value::Number(n) => n.as_u64(),
            serde_json::Value::String(s) => s.parse::<u64>().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize, Clone, Serialize, Default)]
pub struct Track {
    pub id: serde_json::Value,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "durationMs", default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub artists: Vec<Artist>,
    #[serde(default)]
    pub albums: Vec<Album>,
    #[serde(rename = "coverUri")]
    pub cover_uri: Option<String>,
    pub chart: Option<ChartInfo>,
    #[serde(default)]
    pub explicit: Option<bool>,
    #[serde(rename = "contentWarning", default)]
    pub content_warning: Option<String>,
    #[serde(default)]
    pub disclaimers: Option<Vec<String>>,
}

impl Track {
    pub fn is_explicit(&self) -> bool {
        self.explicit.unwrap_or(false)
            || self.content_warning.as_deref() == Some("explicit")
            || self
                .disclaimers
                .as_ref()
                .map(|d| d.iter().any(|s| s == "explicit"))
                .unwrap_or(false)
    }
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

    pub fn artist_names(&self) -> String {
        let resolved = self.resolved_artists();
        if resolved.is_empty() {
            self.artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            resolved
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>()
                .join(", ")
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
        self.cover_uri
            .as_ref()
            .map(|uri| format!("https://{}", uri.replace("%%", &format!("{size}x{size}"))))
    }
}

#[derive(Debug, Deserialize, Clone, Default, Serialize)]
pub struct ArtistCounts {
    #[serde(default)]
    pub tracks: u32,
    #[serde(rename = "directAlbums", default)]
    pub direct_albums: u32,
    #[serde(rename = "alsoAlbums", default)]
    pub also_albums: u32,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
pub struct ArtistCover {
    #[serde(rename = "type")]
    pub cover_type: Option<String>,
    pub uri: Option<String>,
    #[serde(rename = "itemsUri", default)]
    pub items_uri: Vec<String>,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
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
            self.name[..self.name.len() - suffix.len()]
                .trim()
                .to_string()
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

#[derive(Debug, Deserialize, Clone, Serialize)]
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

/// Элемент ответа эндпоинта сохраненных альбомов пользователя (GET /users/{uid}/likes/albums)
#[derive(Debug, Deserialize, Clone)]
pub struct LikedAlbumIdItem {
    pub id: Option<serde_json::Value>,
    pub album: Option<Album>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

/// Элемент ответа эндпоинта сохраненных плейлистов пользователя
/// (GET /users/{uid}/likes/playlists): обёртка `{playlist, timestamp}`
#[derive(Debug, Deserialize, Clone)]
pub struct LikedPlaylistItem {
    pub playlist: Playlist,
    #[serde(default)]
    pub timestamp: Option<String>,
}

impl LikedAlbumIdItem {
    pub fn get_id(&self) -> Option<u64> {
        if let Some(album) = &self.album {
            if let Some(id) = album.id_u64() {
                return Some(id);
            }
        }
        match &self.id {
            Some(serde_json::Value::Number(n)) => n.as_u64(),
            Some(serde_json::Value::String(s)) => s.parse::<u64>().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize, Clone, Serialize)]
pub struct ArtistTracksPage {
    #[serde(default)]
    pub tracks: Vec<Track>,
}

#[derive(Debug, Deserialize, Clone, Serialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaylistVisibility {
    Public,
    Private,
}

impl PlaylistVisibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }
}

/// Элемент трека для операций модификации плейлиста (diff)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffTrackItem {
    pub id: u64,
    #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
    pub album_id: Option<u64>,
}

impl DiffTrackItem {
    pub fn new(id: u64) -> Self {
        Self { id, album_id: None }
    }

    pub fn with_album(id: u64, album_id: u64) -> Self {
        Self {
            id,
            album_id: Some(album_id),
        }
    }
}

/// Дифференциальная операция над плейлистом
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum PlaylistDiffOperation {
    Insert {
        at: usize,
        tracks: Vec<DiffTrackItem>,
    },
    Delete {
        from: usize,
        to: usize,
    },
}

/// Элемент ответа эндпоинта сохраненных исполнителей пользователя (GET /users/{uid}/likes/artists)
#[derive(Debug, Deserialize, Clone)]
pub struct LikedArtistIdItem {
    pub id: Option<serde_json::Value>,
    pub artist: Option<Artist>,
    #[serde(default)]
    pub timestamp: Option<String>,
}

impl LikedArtistIdItem {
    pub fn get_id(&self) -> Option<u64> {
        if let Some(artist) = &self.artist {
            if let Some(id) = artist.id_u64() {
                return Some(id);
            }
        }
        match &self.id {
            Some(serde_json::Value::Number(n)) => n.as_u64(),
            Some(serde_json::Value::String(s)) => s.parse::<u64>().ok(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wave_station_ids_and_titles() {
        let my_wave = WaveStation::MyWave;
        assert_eq!(my_wave.station_id(), "user:onyourwave");
        assert!(my_wave.is_my_wave());
        assert_eq!(my_wave.display_title(), "Моя Волна");
        assert_eq!(my_wave.icon(), "🌊");

        let artist_station = WaveStation::Artist {
            id: 41126,
            name: "Linkin Park".to_string(),
        };
        assert_eq!(artist_station.station_id(), "artist:41126");
        assert!(!artist_station.is_my_wave());
        assert_eq!(artist_station.display_title(), "Радио: Linkin Park");
        assert_eq!(artist_station.icon(), "♪");

        let genre_station = WaveStation::Genre {
            id: "allrock".to_string(),
            name: "Рок".to_string(),
            icon: "🎸".to_string(),
        };
        assert_eq!(genre_station.station_id(), "genre:allrock");
        assert_eq!(genre_station.display_title(), "Волна: Рок");
        assert_eq!(genre_station.icon(), "🎸");

        let mood_station = WaveStation::Mood {
            id: "energetic".to_string(),
            name: "Бодрое".to_string(),
            icon: "⚡".to_string(),
        };
        assert_eq!(mood_station.station_id(), "mood:energetic");
        assert_eq!(mood_station.display_title(), "Настроение: Бодрое");
        assert_eq!(mood_station.icon(), "⚡");
    }

    #[test]
    fn test_popular_stations_non_empty() {
        let genres = WaveStation::popular_genres();
        assert!(genres.len() >= 10);
        assert!(genres.iter().any(|g| g.station_id() == "genre:allrock"));
        assert!(genres.iter().any(|g| g.station_id() == "genre:rap"));

        let moods = WaveStation::popular_moods();
        assert!(moods.len() >= 4);
        assert!(moods.iter().any(|m| m.station_id() == "mood:energetic"));
    }

    #[test]
    fn test_wave_station_serde() {
        let st = WaveStation::Artist {
            id: 12345,
            name: "Queen".into(),
        };
        let json = serde_json::to_string(&st).expect("serialize");
        let parsed: WaveStation = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(st, parsed);
    }

    #[test]
    fn test_chart_progress_icons_and_serde() {
        assert_eq!(ChartProgress::Up.icon(), "▲");
        assert_eq!(ChartProgress::Down.icon(), "▼");
        assert_eq!(ChartProgress::Same.icon(), "―");
        assert_eq!(ChartProgress::New.icon(), "★");

        let json = r#"{"position": 1, "progress": "up", "listeners": 150000, "shift": 3}"#;
        let info: ChartInfo = serde_json::from_str(json).expect("chart info parse");
        assert_eq!(info.position, 1);
        assert_eq!(info.progress, ChartProgress::Up);
        assert_eq!(info.listeners, Some(150000));
        assert_eq!(info.shift, Some(3));
    }

    #[test]
    fn test_generated_playlist_type_detection() {
        let make_gp = |pt: &str, title: &str| GeneratedPlaylist {
            playlist_type: pt.to_string(),
            ready: true,
            notify: false,
            preview_description: None,
            data: Playlist {
                uid: Some(123),
                kind: Some(456),
                title: title.to_string(),
                description: None,
                track_count: 50,
                cover: None,
                og_image: None,
                revision: None,
                snapshot: None,
                duration_ms: None,
                visibility: None,
                owner: None,
                created: None,
                modified: None,
                tracks: vec![],
            },
        };

        let daily = make_gp("playlistOfTheDay", "Плейлист дня");
        assert_eq!(daily.kind_type(), PersonalPlaylistType::PlaylistOfTheDay);
        assert_eq!(daily.kind_type().icon(), "🌅");

        let premiere = make_gp("recentTracks", "Премьера");
        assert_eq!(premiere.kind_type(), PersonalPlaylistType::Premiere);
        assert_eq!(premiere.kind_type().icon(), "🚀");

        let dejavu = make_gp("neverHeard", "Дежавю");
        assert_eq!(dejavu.kind_type(), PersonalPlaylistType::DejaVu);
        assert_eq!(dejavu.kind_type().icon(), "💫");

        let missed = make_gp("missedLikes", "Тайник");
        assert_eq!(missed.kind_type(), PersonalPlaylistType::MissedLikes);
        assert_eq!(missed.kind_type().icon(), "🗝️");

        let fallback = make_gp("customAlgo", "Супер Премьеры месяца");
        assert_eq!(fallback.kind_type(), PersonalPlaylistType::Premiere);
    }

    #[test]
    fn test_track_explicit_detection() {
        let json_explicit_bool = r#"{ "id": 1, "title": "Track 1", "explicit": true }"#;
        let t1: Track = serde_json::from_str(json_explicit_bool).unwrap();
        assert!(t1.is_explicit());

        let json_explicit_cw = r#"{ "id": 2, "title": "Track 2", "contentWarning": "explicit" }"#;
        let t2: Track = serde_json::from_str(json_explicit_cw).unwrap();
        assert!(t2.is_explicit());

        let json_explicit_disclaimer =
            r#"{ "id": 3, "title": "Track 3", "disclaimers": ["explicit", "other"] }"#;
        let t3: Track = serde_json::from_str(json_explicit_disclaimer).unwrap();
        assert!(t3.is_explicit());

        let json_clean = r#"{ "id": 4, "title": "Clean Track" }"#;
        let t4: Track = serde_json::from_str(json_clean).unwrap();
        assert!(!t4.is_explicit());
    }

    #[test]
    fn test_artist_brief_info_last_releases_deserialization() {
        let json = r#"{
            "lastReleases": [
                {"id": 45190511, "title": "GTA VI", "type": "single"},
                {"id": "44144289", "title": "BENZIN"}
            ]
        }"#;
        let info: ArtistBriefInfo = serde_json::from_str(json).expect("ArtistBriefInfo");
        assert_eq!(info.last_releases.len(), 2);
        // id_string нормализует и Number, и String.
        assert_eq!(info.last_releases[0].id_string(), "45190511");
        assert_eq!(info.last_releases[1].id_string(), "44144289");

        // Отсутствующее поле не ломает десериализацию (#[serde(default)]).
        let empty: ArtistBriefInfo = serde_json::from_str("{}").expect("empty brief-info");
        assert!(empty.last_releases.is_empty());
    }
}
