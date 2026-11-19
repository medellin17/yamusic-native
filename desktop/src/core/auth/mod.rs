pub mod storage;
pub mod token_extractor;

pub use storage::{
    delete_token, get_app_dir, get_oauth_authorize_url, get_token_file_path, load_saved_token,
    save_token, StoredAuth, OFFICIAL_DESKTOP_CLIENT_ID,
};
pub use token_extractor::{extract_original_volume, extract_token, get_leveldb_dir, YandexToken};

/// Получает актуальный токен: сначала из сохраненных настроек, затем пробует LevelDB.
/// После явного выхода авто-импорт отключён до следующего успешного входа.
pub fn get_best_token() -> Option<String> {
    if storage::is_logged_out() {
        return None;
    }
    if let Some(stored) = load_saved_token() {
        return Some(stored.token);
    }
    extract_token().map(|t| t.token)
}
