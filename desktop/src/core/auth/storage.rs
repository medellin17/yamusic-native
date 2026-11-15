use std::fs;
use std::path::PathBuf;
use serde::{Deserialize, Serialize};

pub const OFFICIAL_DESKTOP_CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StoredAuth {
    pub token: String,
    pub created_at: u64,
}

impl StoredAuth {
    pub fn masked(&self) -> String {
        if self.token.len() > 10 {
            format!("{}...{}", &self.token[..5], &self.token[self.token.len() - 4..])
        } else {
            "***".to_string()
        }
    }
}

/// Возвращает путь к директории конфигурации yamusic-desktop (%APPDATA% на Windows или ~/.config на Linux)
pub fn get_app_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));

    #[cfg(not(target_os = "windows"))]
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|_| PathBuf::from("."));

    let dir = base.join("yamusic-desktop");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

pub fn get_token_file_path() -> PathBuf {
    get_app_dir().join("token.json")
}

/// Загружает сохраненный токен
pub fn load_saved_token() -> Option<StoredAuth> {
    let path = get_token_file_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(path) {
            if let Ok(auth) = serde_json::from_str::<StoredAuth>(&content) {
                return Some(auth);
            }
        }
    }
    None
}

/// Сохраняет токен в %APPDATA%\yamusic-desktop\token.json
pub fn save_token(token: &str) -> std::io::Result<()> {
    let auth = StoredAuth {
        token: token.trim().to_string(),
        created_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    let json = serde_json::to_string_pretty(&auth)?;
    fs::write(get_token_file_path(), json)
}

/// Формирует URL для авторизации через OAuth Яндекса
pub fn get_oauth_authorize_url() -> String {
    format!(
        "https://oauth.yandex.ru/authorize?response_type=token&client_id={}",
        OFFICIAL_DESKTOP_CLIENT_ID
    )
}
