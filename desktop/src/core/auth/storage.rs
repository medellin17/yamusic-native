use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const OFFICIAL_DESKTOP_CLIENT_ID: &str = "23cabbbdc6cd418abb4b39c32c41195d";

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct StoredAuth {
    pub token: String,
    pub created_at: u64,
}

impl StoredAuth {
    pub fn masked(&self) -> String {
        if self.token.len() > 10 {
            format!(
                "{}...{}",
                &self.token[..5],
                &self.token[self.token.len() - 4..]
            )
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

/// Маркер явного выхода: запрещает повторный авто-импорт токена из LevelDB.
fn get_logged_out_marker_path() -> PathBuf {
    get_app_dir().join("logged_out")
}

pub fn is_logged_out() -> bool {
    get_logged_out_marker_path().exists()
}

fn set_logged_out(logged_out: bool) -> std::io::Result<()> {
    let path = get_logged_out_marker_path();
    if logged_out {
        fs::write(path, b"1")
    } else {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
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
    write_token_file(&get_token_file_path(), &json)?;
    set_logged_out(false)
}

/// Пишет токен с правами 0600 на Unix, чтобы файл не читали другие пользователи.
fn write_token_file(path: &std::path::Path, json: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        // Сначала закрываем доступ, потом пишем: иначе новый токен на мгновение
        // окажется в файле с правами 0644.
        if path.exists() {
            let mut permissions = fs::metadata(path)?.permissions();
            permissions.set_mode(0o600);
            fs::set_permissions(path, permissions)?;
        }

        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;

        // На случай гонки с другим процессом, создавшим файл между проверкой и open.
        let mut permissions = file.metadata()?.permissions();
        permissions.set_mode(0o600);
        fs::set_permissions(path, permissions)?;

        file.write_all(json.as_bytes())?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, json)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn test_token_file_has_private_permissions() {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "yamusic-token-perms-{}-{suffix}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("token.json");

        // Существующий файл с широкими правами должен стать 0600 до записи.
        fs::write(&path, "old").expect("seed file should be written");
        let mut seeded = fs::metadata(&path).unwrap().permissions();
        seeded.set_mode(0o644);
        fs::set_permissions(&path, seeded).unwrap();

        write_token_file(&path, "{}").expect("token file should be written");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let _ = fs::remove_dir_all(&dir);
    }
}

/// Удаляет сохранённый токен и запрещает авто-импорт из LevelDB до следующего входа.
pub fn delete_token() -> std::io::Result<()> {
    let remove_result = match fs::remove_file(get_token_file_path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    let flag_result = set_logged_out(true);
    remove_result.and(flag_result)
}

/// Формирует URL для авторизации через OAuth Яндекса
pub fn get_oauth_authorize_url() -> String {
    format!(
        "https://oauth.yandex.ru/authorize?response_type=token&client_id={}",
        OFFICIAL_DESKTOP_CLIENT_ID
    )
}
