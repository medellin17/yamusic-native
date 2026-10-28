use std::fs;
use std::path::PathBuf;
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
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            volume: 0.8,
            last_track: None,
            last_position_secs: None,
            last_playlist_tracks: None,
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
    };
    save_config(&initial_config);
    initial_config
}

/// Сохраняет конфигурацию на диск
pub fn save_config(config: &AppConfig) {
    let path = get_config_file_path();
    if let Ok(json) = serde_json::to_string_pretty(config) {
        let _ = fs::write(path, json);
    }
}

/// Удобная функция обновления и сохранения уровня громкости
pub fn save_volume(volume: f32) {
    let mut config = load_config();
    config.volume = volume.clamp(0.0, 1.0);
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
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: AppConfig = serde_json::from_str(&json).unwrap();
        assert!((loaded.volume - 0.42).abs() < 1e-4);
        assert_eq!(loaded.last_position_secs, Some(45.5));
    }
}
