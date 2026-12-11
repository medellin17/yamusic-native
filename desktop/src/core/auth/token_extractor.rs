use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Результат извлечения токена Яндекс Музыки
#[derive(Debug, Clone)]
pub struct YandexToken {
    pub token: String,
    pub source_file: String,
}

impl YandexToken {
    /// Маскированная версия токена для безопасного логирования и отображения в UI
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

/// Ищет путь к каталогу LevelDB Яндекс Музыки
pub fn get_leveldb_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let appdata = std::env::var("APPDATA").ok()?;
        let dir = PathBuf::from(appdata)
            .join("YandexMusic")
            .join("Local Storage")
            .join("leveldb");

        if dir.exists() {
            Some(dir)
        } else {
            None
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let config_base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })?;

        let candidates = [
            config_base
                .join("YandexMusic")
                .join("Local Storage")
                .join("leveldb"),
            config_base
                .join("yandex-music")
                .join("Local Storage")
                .join("leveldb"),
            config_base
                .join("Yandex")
                .join("YandexMusic")
                .join("Local Storage")
                .join("leveldb"),
        ];

        for c in candidates {
            if c.exists() {
                return Some(c);
            }
        }
        None
    }
}

/// Извлекает токен Яндекс Музыки из файлов LevelDB
pub fn extract_token() -> Option<YandexToken> {
    let leveldb_dir = get_leveldb_dir()?;
    extract_token_from_dir(&leveldb_dir)
}

/// Сканирует указанную директорию на наличие файлов *.ldb и *.log
pub fn extract_token_from_dir(dir: &Path) -> Option<YandexToken> {
    let entries = std::fs::read_dir(dir).ok()?;

    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            if let Some(ext) = p.extension() {
                ext == "ldb" || ext == "log"
            } else {
                false
            }
        })
        .collect();

    // Сортируем: сначала самые свежие файлы по дате модификации
    files.sort_by(|a, b| {
        let meta_a = a.metadata().and_then(|m| m.modified()).ok();
        let meta_b = b.metadata().and_then(|m| m.modified()).ok();
        meta_b.cmp(&meta_a)
    });

    for file_path in files {
        if let Some(token) = extract_token_from_file(&file_path) {
            let filename = file_path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Some(YandexToken {
                token,
                source_file: filename,
            });
        }
    }

    None
}

/// Читает файл в режиме общего доступа и ищет токен Яндекс Музыки
pub fn extract_token_from_file(path: &Path) -> Option<String> {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return None,
    };

    let mut buffer = Vec::new();
    if file.read_to_end(&mut buffer).is_err() {
        return None;
    }

    find_token_in_bytes(&buffer)
}

/// Ищет подстроку токена (y0_[a-zA-Z0-9_-]{35,65}) в байтовом буфере
pub fn find_token_in_bytes(bytes: &[u8]) -> Option<String> {
    let len = bytes.len();
    if len < 40 {
        return None;
    }

    let mut i = 0;
    while i + 4 < len {
        // Ищем префикс "y0_" или "y0__"
        if bytes[i] == b'y' && bytes[i + 1] == b'0' && bytes[i + 2] == b'_' {
            let start = i;
            let mut curr = start + 3;

            // Пропускаем допустимые символы токена base64 url-safe
            while curr < len {
                let b = bytes[curr];
                if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                    curr += 1;
                } else {
                    break;
                }
            }

            let token_len = curr - start;
            // Токены Яндекса OAuth обычно длиной 45..60 символов
            if token_len >= 40 && token_len <= 70 {
                if let Ok(token_str) = std::str::from_utf8(&bytes[start..curr]) {
                    return Some(token_str.to_string());
                }
            }

            i = curr;
        } else {
            i += 1;
        }
    }

    None
}

/// Извлекает сохраненный уровень громкости из LevelDB официального клиента Яндекс Музыки
pub fn extract_original_volume() -> Option<f32> {
    let leveldb_dir = get_leveldb_dir()?;
    extract_original_volume_from_dir(&leveldb_dir)
}

/// Сканирует директорию LevelDB на наличие ymPlayerVolume
pub fn extract_original_volume_from_dir(dir: &Path) -> Option<f32> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            if let Some(ext) = p.extension() {
                ext == "ldb" || ext == "log"
            } else {
                false
            }
        })
        .collect();

    // Сортируем: сначала самые свежие файлы
    files.sort_by(|a, b| {
        let meta_a = a.metadata().and_then(|m| m.modified()).ok();
        let meta_b = b.metadata().and_then(|m| m.modified()).ok();
        meta_b.cmp(&meta_a)
    });

    for file_path in files {
        if let Ok(mut file) = File::open(&file_path) {
            let mut buffer = Vec::new();
            if file.read_to_end(&mut buffer).is_ok() {
                if let Some(vol) = find_volume_in_bytes(&buffer) {
                    return Some(vol);
                }
            }
        }
    }
    None
}

/// Ищет последнее актуальное значение `ymPlayerVolume` в байтовом буфере
pub fn find_volume_in_bytes(bytes: &[u8]) -> Option<f32> {
    let marker = b"ymPlayerVolume";
    let mut offset = 0;
    let mut last_found = None;

    while let Some(pos) = bytes[offset..]
        .windows(marker.len())
        .position(|w| w == marker)
    {
        let match_pos = offset + pos;
        let window_end = (match_pos + 160).min(bytes.len());
        let slice = &bytes[match_pos..window_end];

        if let Ok(text) = std::str::from_utf8(slice) {
            if let Some(idx) = text.find("\"value\":") {
                let after = text[idx + 8..].trim_start();
                let num_str: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(val) = num_str.parse::<f32>() {
                    if (0.0..=1.0).contains(&val) {
                        last_found = Some(val);
                    }
                }
            }
        }
        offset = match_pos + marker.len();
    }
    last_found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_token_in_bytes() {
        let fake_payload = b"some prefix data {\"oauthToken\":\"y0__test_token_with_valid_length_1234567890abcdef_xyz\"} trailing data";
        let found = find_token_in_bytes(fake_payload);
        assert!(found.is_some());
        assert_eq!(
            found.unwrap(),
            "y0__test_token_with_valid_length_1234567890abcdef_xyz"
        );
    }

    #[test]
    fn test_find_volume_in_bytes() {
        let fake_payload = b"prefix ymPlayerVolumeC {\"value\":0.46,\"expires\":\"2027-10-12T18:41:48.896Z\"} suffix";
        let found = find_volume_in_bytes(fake_payload);
        assert_eq!(found, Some(0.46));
    }

    #[test]
    fn test_masking() {
        let token = YandexToken {
            token: "y0__1234567890abcdefghijklmnopqrstuvwxyz_end".to_string(),
            source_file: "000005.ldb".to_string(),
        };
        let masked = token.masked();
        assert!(masked.starts_with("y0__1..."));
        assert!(masked.ends_with("_end"));
    }

    #[test]
    fn test_real_extraction_if_present() {
        if let Some(token) = extract_token() {
            assert!(token.token.starts_with("y0_"));
            assert!(token.token.len() >= 40);
            assert!(!token.source_file.is_empty());
        }
    }

    #[test]
    fn test_real_volume_extraction_if_present() {
        if let Some(vol) = extract_original_volume() {
            assert!((0.0..=1.0).contains(&vol));
        }
    }
}
