use std::fs;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};

/// Персистентная конфигурация приложения
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct AppConfig {
    /// Уровень громкости (0.0..=1.0)
    pub volume: f32,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self { volume: 0.8 }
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
        let cfg = AppConfig { volume: 0.42 };
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: AppConfig = serde_json::from_str(&json).unwrap();
        assert!((loaded.volume - 0.42).abs() < 1e-4);
    }
}
