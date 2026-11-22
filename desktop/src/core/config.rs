use std::fs;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use crate::core::api::Track;

/// Персистентная конфигурация приложения
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppConfig {
    /// Уровень громкости (0.0..=1.0)
    pub volume: f32,
    /// Последний воспроизводимый трек для восстановления при следующем запуске
    #[serde(default)]
    pub last_track: Option<Track>,
    /// Позиция воспроизведения последнего трека в секундах
    #[serde(default)]
    pub last_position_secs: Option<f64>,
    /// Треки текущей коллекции/плейлиста (если играл плейлист)
    #[serde(default)]
    pub last_playlist_tracks: Option<Vec<Track>>,
    /// Включен ли скробблинг в Last.fm
    #[serde(default)]
    pub lastfm_enabled: bool,
    /// Сессионный ключ Last.fm (sk)
    #[serde(default)]
    pub lastfm_session_key: Option<String>,
    /// Имя пользователя Last.fm
    #[serde(default)]
    pub lastfm_username: Option<String>,
    /// Пользовательский API ключ Last.fm (если переопределен)
    #[serde(default)]
    pub lastfm_api_key: Option<String>,
    /// Пользовательский Shared Secret Last.fm (если переопределен)
    #[serde(default)]
    pub lastfm_api_secret: Option<String>,
    /// Показывать ли индикатор Last.fm в нижней панели плеера
    #[serde(default = "default_true")]
    pub lastfm_show_bar_icon: bool,
    /// Когда показывать уведомление о смене трека
    #[serde(
        default,
        deserialize_with = "crate::core::notifications::deserialize_mode"
    )]
    pub notifications_mode: crate::core::notifications::NotificationsMode,
}

fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            volume: 0.8,
            last_track: None,
            last_position_secs: None,
            last_playlist_tracks: None,
            lastfm_enabled: false,
            lastfm_session_key: None,
            lastfm_username: None,
            lastfm_api_key: None,
            lastfm_api_secret: None,
            lastfm_show_bar_icon: true,
            notifications_mode: crate::core::notifications::NotificationsMode::default(),
        }
    }
}

/// Путь к файлу конфигурации в %APPDATA%\yamusic-desktop\config.json
pub fn get_config_file_path() -> PathBuf {
    crate::core::auth::get_app_dir().join("config.json")
}

/// Загружает конфигурацию из файла (или импортирует из оригинального клиента при первом запуске)
pub fn load_config() -> AppConfig {
    let path = get_config_file_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(config) = serde_json::from_str::<AppConfig>(&content) {
                return config;
            }
        }
    }

    // Первый запуск: бесшовно подхватываем громкость из LevelDB официального клиента Яндекс Музыки
    let initial_volume = crate::core::auth::extract_original_volume().unwrap_or(0.8);
    let initial_config = AppConfig {
        volume: initial_volume,
        last_track: None,
        last_position_secs: None,
        last_playlist_tracks: None,
        ..Default::default()
    };
    save_config(&initial_config);
    initial_config
}

/// Пишет файл через tmp+rename: `_exit` не может показать читателю половину JSON.
fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp"); // config.json -> config.json.tmp
    fs::write(&tmp, contents)?;
    fs::rename(&tmp, path)
}

/// Сохраняет конфигурацию на диск
pub fn save_config(config: &AppConfig) {
    let Ok(json) = serde_json::to_string_pretty(config) else {
        return;
    };
    if let Err(err) = write_atomic(&get_config_file_path(), &json) {
        eprintln!("[WARN] config: не удалось сохранить: {err}");
    }
}

/// Удобная функция обновления и сохранения уровня громкости
pub fn save_volume(volume: f32) {
    let mut config = load_config();
    config.volume = volume.clamp(0.0, 1.0);
    save_config(&config);
}

/// Точечно меняет одно поле конфига поверх актуальных данных с диска.
/// Не перезаписывает поля, сохранённые другими писателями (громкость, Last.fm, трек).
pub fn update_config<F: FnOnce(&mut AppConfig)>(f: F) {
    let mut config = load_config();
    f(&mut config);
    save_config(&config);
}

/// Сохраняет последний трек, позицию прослушивания и треки плейлиста
pub fn save_last_track_state(
    track: Option<&Track>,
    position_secs: f64,
    playlist_tracks: Option<&[Track]>,
) {
    let mut config = load_config();
    config.last_track = track.cloned();
    config.last_position_secs = if track.is_some() {
        Some(position_secs.max(0.0))
    } else {
        None
    };
    config.last_playlist_tracks = playlist_tracks.map(|t| t.to_vec());
    save_config(&config);
}

/// Путь к файлу кэша любимых треков (%APPDATA%\yamusic-desktop\liked_tracks.json)
pub fn get_liked_tracks_cache_path() -> PathBuf {
    crate::core::auth::get_app_dir().join("liked_tracks.json")
}

/// Быстро загружает кэшированный список любимых треков с диска (за 2-5 мс)
pub fn load_cached_liked_tracks() -> Option<Vec<Track>> {
    let path = get_liked_tracks_cache_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(tracks) = serde_json::from_str::<Vec<Track>>(&content) {
                return Some(tracks);
            }
        }
    }
    None
}

/// Сохраняет актуализированный список любимых треков в кэш на диске
pub fn save_cached_liked_tracks(tracks: &[Track]) {
    let path = get_liked_tracks_cache_path();
    if let Ok(json) = serde_json::to_string(tracks) {
        let _ = fs::write(path, json);
    }
}

/// Удаляет дисковый кэш любимых треков (например, при смене аккаунта)
pub fn clear_cached_liked_tracks() {
    let path = get_liked_tracks_cache_path();
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

/// Санитизирует строку для использования в качестве безопасного имени файла на Windows
pub fn sanitize_filename(name: &str) -> String {
    let forbidden = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let filtered: String = name
        .chars()
        .map(|c| if forbidden.contains(&c) || (c as u32) < 32 { '_' } else { c })
        .collect();
    let trimmed = filtered.trim_matches(|c| c == ' ' || c == '.');
    if trimmed.is_empty() {
        "track".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Формирует стандартное имя файла для скачиваемого трека: "Исполнитель - Название.mp3"
pub fn get_track_filename(track: &Track) -> String {
    let artist = sanitize_filename(&track.artist_names());
    let title = sanitize_filename(&track.title);
    if artist.is_empty() || artist == "Неизвестный исполнитель" {
        format!("{title}.mp3")
    } else {
        format!("{artist} - {title}.mp3")
    }
}

/// Возвращает путь к стандартной локальной папке загрузок треков (downloads/ внутри проекта)
pub fn get_downloads_dir() -> PathBuf {
    // 1. Проверяем текущую рабочую директорию (cargo run или запуск из корня)
    if let Ok(cwd) = std::env::current_dir() {
        if cwd.join("Cargo.toml").exists() && cwd.join("desktop").exists() {
            let dir = cwd.join("downloads");
            let _ = fs::create_dir_all(&dir);
            return dir;
        }
    }
    // 2. Проверяем относительно бинарника (target/debug или target/release)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(target_dir) = exe.parent().and_then(|p| p.parent()) {
            if let Some(repo_root) = target_dir.parent() {
                if repo_root.join("Cargo.toml").exists() && repo_root.join("desktop").exists() {
                    let dir = repo_root.join("downloads");
                    let _ = fs::create_dir_all(&dir);
                    return dir;
                }
            }
        }
    }
    // 3. Fallback: папка downloads в текущей директории
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join("downloads");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Проверяет, скачан ли данный трек в локальную папку загрузок
pub fn is_track_downloaded(track: &Track) -> bool {
    let dir = get_downloads_dir();
    let filename = get_track_filename(track);
    dir.join(filename).exists()
}

/// Возвращает статистику папки загрузок: (количество треков, общий размер в байтах)
pub fn get_downloads_stats() -> (usize, u64) {
    let dir = get_downloads_dir();
    let mut count = 0;
    let mut total_size = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    count += 1;
                    total_size += meta.len();
                }
            }
        }
    }
    (count, total_size)
}

/// Удаляет скачанный трек с локального диска
pub fn delete_downloaded_track(track: &Track) -> bool {
    let dir = get_downloads_dir();
    let filename = get_track_filename(track);
    let path = dir.join(filename);
    if path.exists() {
        fs::remove_file(path).is_ok()
    } else {
        false
    }
}

/// Записывает ID3v2.3 теги (название, артист, альбом, год, номер трека, обложка) в MP3 файл
pub fn embed_id3_metadata(file_path: &std::path::Path, track: &Track, cover_bytes: Option<&[u8]>) {
    use id3::{Tag, TagLike, Version};
    use id3::frame::{Picture, PictureType};

    let mut tag = Tag::read_from_path(file_path).unwrap_or_else(|_| Tag::new());
    tag.set_title(track.title.clone());
    tag.set_artist(track.artist_names());
    if let Some(album) = track.albums.first() {
        tag.set_album(album.title_or_default());
        if let Some(year) = album.year {
            tag.set_year(year as i32);
        }
        if let Some(genre) = &album.genre {
            tag.set_genre(genre);
        }
    }
    if let Some(cover) = cover_bytes {
        if !cover.is_empty() {
            tag.add_frame(Picture {
                mime_type: "image/jpeg".to_string(),
                picture_type: PictureType::CoverFront,
                description: "Cover".to_string(),
                data: cover.to_vec(),
            });
        }
    }
    let _ = tag.write_to_path(file_path, Version::Id3v23);
}

/// Открывает файл или папку в Проводнике Windows
pub fn open_in_explorer(path: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("explorer");
        if path.is_file() {
            cmd.raw_arg(format!(r#"/select,"{}""#, path.display()));
        } else if path.exists() {
            cmd.raw_arg(format!(r#""{}""#, path.display()));
        } else if let Some(parent) = path.parent() {
            if parent.exists() {
                cmd.raw_arg(format!(r#""{}""#, parent.display()));
            } else {
                cmd.raw_arg(format!(r#""{}""#, get_downloads_dir().display()));
            }
        } else {
            cmd.raw_arg(format!(r#""{}""#, get_downloads_dir().display()));
        }
        let _ = cmd.spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
    }
}

/// Путь к файлу очереди офлайн-скробблов Last.fm
pub fn get_scrobbles_queue_path() -> PathBuf {
    crate::core::auth::get_app_dir().join("scrobbles_queue.json")
}

/// Загружает API-ключ и секрет Last.fm (AppConfig -> переменные окружения -> .env)
pub fn get_lastfm_credentials(config: &AppConfig) -> Option<(String, String)> {
    if let (Some(k), Some(s)) = (&config.lastfm_api_key, &config.lastfm_api_secret) {
        if !k.trim().is_empty() && !s.trim().is_empty() {
            return Some((k.trim().to_string(), s.trim().to_string()));
        }
    }

    if let (Ok(k), Ok(s)) = (std::env::var("LASTFM_API_KEY"), std::env::var("LASTFM_SHARED_SECRET")) {
        if !k.trim().is_empty() && !s.trim().is_empty() {
            return Some((k.trim().to_string(), s.trim().to_string()));
        }
    }

    // Проверяем наличие .env файла в текущей папке, в корне проекта или в директории данных приложения
    for env_path in [
        std::path::PathBuf::from(".env"),
        std::path::PathBuf::from("../.env"),
        crate::core::auth::get_app_dir().join(".env"),
        get_downloads_dir().parent().map(|p| p.join(".env")).unwrap_or_default(),
    ] {
        if env_path.exists() {
            if let Ok(content) = fs::read_to_string(&env_path) {
                let mut k = None;
                let mut s = None;
                for line in content.lines() {
                    let line = line.trim();
                    if let Some(val) = line.strip_prefix("LASTFM_API_KEY=") {
                        k = Some(val.trim().trim_matches('"').to_string());
                    } else if let Some(val) = line.strip_prefix("LASTFM_SHARED_SECRET=") {
                        s = Some(val.trim().trim_matches('"').to_string());
                    }
                }
                if let (Some(k), Some(s)) = (k, s) {
                    if !k.is_empty() && !s.is_empty() {
                        return Some((k, s));
                    }
                }
            }
        }
    }

    None
}

pub const MAX_SCROBBLES_QUEUE_SIZE: usize = 500;
pub const MAX_SCROBBLE_AGE_SECS: u64 = 14 * 86400; // 14 дней

/// Сохраняет неотправленный скроббл в локальную очередь
pub fn save_failed_scrobble(item: crate::core::scrobbler::ScrobbleItem) {
    let mut items = load_pending_scrobbles();
    items.retain(|it| it != &item);
    items.push(item);

    // Ограничиваем очередь 500 элементами (FIFO)
    if items.len() > MAX_SCROBBLES_QUEUE_SIZE {
        let drain_count = items.len() - MAX_SCROBBLES_QUEUE_SIZE;
        items.drain(0..drain_count);
    }

    let path = get_scrobbles_queue_path();
    if let Ok(json) = serde_json::to_string_pretty(&items) {
        let _ = fs::write(path, json);
    }
}

/// Загружает ожидающие скробблы из очереди с автоматической очисткой устаревших (>14 дней)
pub fn load_pending_scrobbles() -> Vec<crate::core::scrobbler::ScrobbleItem> {
    let path = get_scrobbles_queue_path();
    if !path.exists() {
        return Vec::new();
    }

    let Ok(content) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(mut items) = serde_json::from_str::<Vec<crate::core::scrobbler::ScrobbleItem>>(&content) else {
        return Vec::new();
    };

    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let initial_len = items.len();
    if now_unix > MAX_SCROBBLE_AGE_SECS {
        let min_timestamp = now_unix - MAX_SCROBBLE_AGE_SECS;
        items.retain(|it| it.timestamp >= min_timestamp);
    }

    if items.len() != initial_len {
        let _ = serde_json::to_string_pretty(&items).map(|json| fs::write(&path, json));
    }

    items
}

/// Удаляет успешно отправленные элементы из очереди
pub fn remove_scrobbled_items(count: usize) {
    if count == 0 {
        return;
    }
    let mut items = load_pending_scrobbles();
    if items.is_empty() {
        return;
    }
    let drain_cnt = count.min(items.len());
    items.drain(0..drain_cnt);

    let path = get_scrobbles_queue_path();
    if items.is_empty() {
        let _ = fs::remove_file(path);
    } else if let Ok(json) = serde_json::to_string_pretty(&items) {
        let _ = fs::write(path, json);
    }
}

/// Очищает всю очередь скробблов
pub fn clear_pending_scrobbles() {
    let path = get_scrobbles_queue_path();
    let _ = fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.volume, 0.8);
    }

    #[test]
    fn test_serialize_deserialize() {
        let cfg = AppConfig {
            volume: 0.42,
            last_track: None,
            last_position_secs: Some(45.5),
            last_playlist_tracks: None,
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: AppConfig = serde_json::from_str(&json).unwrap();
        assert!((loaded.volume - 0.42).abs() < 1e-4);
        assert_eq!(loaded.last_position_secs, Some(45.5));
    }

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("Twenty One Pilots"), "Twenty One Pilots");
        assert_eq!(sanitize_filename("AC/DC"), "AC_DC");
        assert_eq!(sanitize_filename("Track: Subtitle? *Yes*"), "Track_ Subtitle_ _Yes_");
        assert_eq!(sanitize_filename("...trailing dots..."), "trailing dots");
        assert_eq!(sanitize_filename("   "), "track");
    }

    #[test]
    fn test_downloads_dir_exists() {
        let dir = get_downloads_dir();
        assert!(dir.exists(), "Downloads dir should be created");
        assert!(dir.is_dir(), "Downloads dir should be a directory");
    }

    #[test]
    fn test_lastfm_config_backwards_compatible() {
        // Старый json без полей Last.fm
        let old_json = r#"{"volume": 0.75}"#;
        let loaded: AppConfig = serde_json::from_str(old_json).unwrap();
        assert_eq!(loaded.volume, 0.75);
        assert!(!loaded.lastfm_enabled);
        assert!(loaded.lastfm_session_key.is_none());
        assert!(loaded.lastfm_show_bar_icon);
    }

    #[test]
    fn test_notifications_mode_tolerant() {
        let cfg: AppConfig =
            serde_json::from_str(r#"{"volume":0.5,"notifications_mode":"мусор"}"#).unwrap();
        assert_eq!(
            cfg.notifications_mode,
            crate::core::notifications::NotificationsMode::WhenFocusedOut
        );

        let cfg: AppConfig =
            serde_json::from_str(r#"{"volume":0.5,"notifications_mode":"off"}"#).unwrap();
        assert_eq!(
            cfg.notifications_mode,
            crate::core::notifications::NotificationsMode::Off
        );

        let cfg: AppConfig = serde_json::from_str(r#"{"volume":0.5}"#).unwrap();
        assert_eq!(
            cfg.notifications_mode,
            crate::core::notifications::NotificationsMode::WhenFocusedOut
        );
    }

    #[test]
    fn test_lastfm_credentials_loaded() {
        let cfg = AppConfig::default();
        let creds = get_lastfm_credentials(&cfg);
        assert!(creds.is_some(), "Credentials should be loaded from .env");
        let (k, s) = creds.unwrap();
        assert_eq!(k.len(), 32);
        assert_eq!(s.len(), 32);
    }

    #[test]
    fn write_atomic_replaces_without_tmp() {
        let dir = std::env::temp_dir().join(format!(
            "yamusic-config-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        write_atomic(&path, "{\"volume\":0.1}").unwrap();
        write_atomic(&path, "{\"volume\":0.2}").unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"volume\":0.2}");
        assert!(!dir.join("config.json.tmp").exists());
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "в каталоге остался лишний файл"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
