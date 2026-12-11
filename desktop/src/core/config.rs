use crate::core::api::Track;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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

/// Путь к файлу кэша id сохраненных альбомов (%APPDATA%\yamusic-desktop\liked_album_ids.json)
pub fn get_liked_album_ids_cache_path() -> PathBuf {
    crate::core::auth::get_app_dir().join("liked_album_ids.json")
}

/// Быстро загружает кэшированный список id сохраненных альбомов с диска (за 2-5 мс)
pub fn load_cached_liked_album_ids() -> Option<Vec<String>> {
    let path = get_liked_album_ids_cache_path();
    if path.exists() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(ids) = serde_json::from_str::<Vec<String>>(&content) {
                return Some(ids);
            }
        }
    }
    None
}

/// Сохраняет актуализированный список id сохраненных альбомов в кэш на диске
pub fn save_cached_liked_album_ids(ids: &[String]) {
    let path = get_liked_album_ids_cache_path();
    if let Ok(json) = serde_json::to_string(ids) {
        let _ = fs::write(path, json);
    }
}

/// Удаляет дисковый кэш id сохраненных альбомов (например, при смене аккаунта)
pub fn clear_cached_liked_album_ids() {
    let path = get_liked_album_ids_cache_path();
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

/// Санитизирует строку для использования в качестве безопасного имени файла на Windows
pub fn sanitize_filename(name: &str) -> String {
    let forbidden = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let filtered: String = name
        .chars()
        .map(|c| {
            if forbidden.contains(&c) || (c as u32) < 32 {
                '_'
            } else {
                c
            }
        })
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

/// Базовый каталог данных приложения по стандарту платформы:
/// `%APPDATA%` на Windows, `$XDG_DATA_HOME` (фоллбэк `~/.local/share`) на Linux.
///
/// Пустая или относительная переменная трактуется как незаданная (требование
/// XDG-спеки): иначе `XDG_DATA_HOME=""` дал бы путь от cwd и «стабильность»
/// превратилась бы в фикцию.
fn get_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var("APPDATA")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| user_home_dir().map(|home| home.join("AppData").join("Roaming")))
        .unwrap_or_else(|| PathBuf::from("."));

    #[cfg(not(target_os = "windows"))]
    let base = std::env::var("XDG_DATA_HOME")
        .ok()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| user_home_dir().map(|home| home.join(".local").join("share")))
        .unwrap_or_else(|| PathBuf::from("."));

    base.join("yamusic-desktop")
}

/// Стабильная локальная папка загрузок треков: `<data>/yamusic-desktop/downloads`.
///
/// Путь больше не зависит от текущей рабочей директории и места установки
/// бинарника: раньше `cargo run` из репозитория писал в `<repo>/downloads`,
/// а установленное приложение — в `~/downloads`, и «скачанное» расползалось
/// по двум папкам. Значение кэшируется на процесс: пересчитывать его на каждый
/// кадр UI (бейдж скачанного трека, статистика в Настройках) незачем.
///
/// Каталог самовосстанавливается: кэш хранит только путь, поэтому после чистки
/// диска он пересоздаётся на следующем вызове, а не после перезапуска плеера.
pub fn get_downloads_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| {
        let dir = resolve_downloads_dir(&get_data_dir());
        // Импорт старых загрузок — отдельным потоком: копирование чужой папки
        // на несколько гигабайт не должно задерживать появление окна.
        std::thread::spawn({
            let dir = dir.clone();
            move || import_legacy_downloads(&dir)
        });
        dir
    });

    if !dir.is_dir() {
        let _ = fs::create_dir_all(dir);
    }
    dir.clone()
}

/// `<data>/downloads` с созданием каталога. Вынесено из геттера, чтобы тесты
/// не трогали реальный `$XDG_DATA_HOME`.
fn resolve_downloads_dir(data_dir: &Path) -> PathBuf {
    let dir = data_dir.join("downloads");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Забирает MP3 из старых cwd-зависимых путей в стабильную папку.
///
/// Только копирование: исходники остаются на месте, чтобы переезд ничего не
/// потерял. Маркер `.migrated_v1` делает импорт однократным (с точностью до
/// бюджета — см. `LEGACY_IMPORT_MAX_FILES`).
///
/// Область поиска намеренно узкая: каталоги `downloads` **репозитория этого
/// приложения** (иначе под импорт попадёт любая пользовательская папка с музыкой)
/// и `~/downloads` — там писал установленный бинарник, когда автозапуск задавал
/// cwd=`$HOME`.
fn import_legacy_downloads(target: &Path) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        push_repo_downloads(&mut candidates, &cwd, 3);
    }
    // <repo>/target/<profile>/yamusic-desktop -> <repo>/downloads
    if let Ok(exe) = std::env::current_exe() {
        push_repo_downloads(&mut candidates, &exe, 4);
    }
    if let Some(home_downloads) = home_downloads_dir() {
        if !candidates.contains(&home_downloads) {
            candidates.push(home_downloads);
        }
    }
    import_legacy_tracks(target, &candidates);
}

/// Признак репозитория именно этого проекта: `Cargo.toml` + каталог `desktop`.
fn is_app_repo(path: &Path) -> bool {
    path.join("Cargo.toml").is_file() && path.join("desktop").is_dir()
}

/// Добавляет `<ancestor>/downloads` только для предков, являющихся репозиторием приложения.
fn push_repo_downloads(out: &mut Vec<PathBuf>, start: &Path, depth: usize) {
    let mut current = Some(start);
    for _ in 0..=depth {
        let Some(path) = current else { break };
        if is_app_repo(path) {
            let candidate = path.join("downloads");
            if candidate.is_dir() && !out.contains(&candidate) {
                out.push(candidate);
            }
        }
        current = path.parent();
    }
}

/// `~/downloads` — путь, куда писал установленный бинарник, запущенный из дома.
fn home_downloads_dir() -> Option<PathBuf> {
    let home = user_home_dir()?;
    let candidate = home.join("downloads");
    candidate.is_dir().then_some(candidate)
}

/// Домашний каталог пользователя: `$HOME`/`%USERPROFILE%`, только абсолютный.
fn user_home_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    let var = std::env::var("USERPROFILE");
    #[cfg(not(target_os = "windows"))]
    let var = std::env::var("HOME");

    var.ok().map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Бюджет однократного импорта: `~/downloads` может оказаться обычной папкой
/// пользователя, и тихое дублирование всей фонотеки недопустимо.
const LEGACY_IMPORT_MAX_FILES: usize = 500;
const LEGACY_IMPORT_MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Копирует `*.mp3` из `candidates` в `target`, пропуская уже существующие файлы.
///
/// Маркер `.migrated_v1` ставится только при полном успехе: сбой копирования
/// (нет прав, диск заполнен) не должен навсегда отменять импорт. Копирование
/// идёт через уникальный `*.part`, чтобы обрыв не оставлял обрезанный «трек»,
/// а два экземпляра приложения не писали в один временный файл.
fn import_legacy_tracks(target: &Path, candidates: &[PathBuf]) {
    let marker = target.join(".migrated_v1");
    if marker.exists() {
        return;
    }

    let mut copied = 0usize;
    let mut copied_bytes: u64 = 0;
    let mut failures = 0usize;
    let mut skipped_oversize = 0usize;
    let mut truncated = false;

    'candidates: for dir in candidates {
        if dir == target || !dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            failures += 1;
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_mp3 = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| ext.eq_ignore_ascii_case("mp3"))
                .unwrap_or(false);
            if !is_mp3 {
                continue;
            }
            let Some(file_name) = path.file_name() else {
                continue;
            };
            let dst = target.join(file_name);
            if dst.exists() {
                continue;
            }
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            // Один гигантский файл не должен стопорить импорт навсегда.
            if size > LEGACY_IMPORT_MAX_BYTES {
                skipped_oversize += 1;
                continue;
            }
            if copied >= LEGACY_IMPORT_MAX_FILES || copied_bytes + size > LEGACY_IMPORT_MAX_BYTES {
                truncated = true;
                break 'candidates;
            }
            match copy_no_clobber(&path, &dst) {
                CopyOutcome::Copied => {
                    copied += 1;
                    copied_bytes += size;
                }
                CopyOutcome::TargetExists => continue,
                CopyOutcome::Failed => failures += 1,
            }
        }
    }

    if failures == 0 && !truncated {
        let _ = fs::write(&marker, format!("copied={copied}\n"));
    }
    if copied > 0 {
        // println! паникует при недоступном stdout — внутри OnceLock это уронило бы
        // инициализацию пути, поэтому пишем через игнорируемую ошибку.
        use std::io::Write;
        let _ = writeln!(
            std::io::stdout(),
            "[OK] Скачанные треки перенесены в {} ({copied} шт., исходники оставлены на месте)",
            target.display()
        );
    }
    if failures > 0 || truncated {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "[WARN] Импорт старых загрузок не завершён (ошибок: {failures}, лимит достигнут: {truncated}), повтор при следующем запуске"
        );
    }
    // Крупные файлы — постоянный пропуск, а не незавершённость: маркер уже стоит,
    // поэтому обещать повтор нельзя.
    if skipped_oversize > 0 {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr(),
            "[WARN] Пропущено файлов крупнее {LEGACY_IMPORT_MAX_BYTES} байт: {skipped_oversize} шт. — они не переносятся"
        );
    }
}

/// Результат копирования одного файла.
enum CopyOutcome {
    Copied,
    /// Цель появилась между проверкой и копированием (скачивание, другой экземпляр).
    TargetExists,
    Failed,
}

/// Копирует файл так, чтобы не затереть уже существующую цель и не оставить мусор.
///
/// Временный файл уникален (pid), а публикация идёт через `hard_link`, который
/// атомарно падает, если цель уже существует: свежескачанный трек с ID3-тегами
/// не будет перезаписан копией из старой папки.
fn copy_no_clobber(src: &Path, dst: &Path) -> CopyOutcome {
    let Some(file_name) = dst.file_name() else {
        return CopyOutcome::Failed;
    };
    // Имя `.part` не должно зависеть от длины трека: у длинных названий
    // `.{name}.{pid}.part` вылезает за NAME_MAX и копирование падает навсегда.
    let partial = dst.with_file_name(format!(
        ".import-{}-{:08x}.part",
        std::process::id(),
        name_hash(file_name)
    ));
    let _ = fs::remove_file(&partial);

    if fs::copy(src, &partial).is_err() {
        let _ = fs::remove_file(&partial);
        return CopyOutcome::Failed;
    }
    normalize_file_permissions(&partial);

    if fs::hard_link(&partial, dst).is_ok() {
        let _ = fs::remove_file(&partial);
        return CopyOutcome::Copied;
    }
    if dst.exists() {
        let _ = fs::remove_file(&partial);
        return CopyOutcome::TargetExists;
    }
    // ФС без жёстких ссылок (exFAT, сетевые шары): публикуем `rename` после
    // повторной проверки — окно гонки здесь в микросекунды, а не в длину копии.
    let renamed = fs::rename(&partial, dst).is_ok();
    if !renamed {
        let _ = fs::remove_file(&partial);
    }
    if renamed && dst.exists() {
        CopyOutcome::Copied
    } else {
        CopyOutcome::Failed
    }
}

/// Короткий детерминированный хеш имени файла — для имени временного `.part`.
fn name_hash(name: &std::ffi::OsStr) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.to_string_lossy().hash(&mut hasher);
    hasher.finish()
}

/// Снимает с перенесённого файла права источника (`0755` на mp3 из репозитория
/// выглядит странно): музыка — обычный файл, а не исполняемый.
#[cfg(unix)]
fn normalize_file_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
}

#[cfg(not(unix))]
fn normalize_file_permissions(_path: &Path) {}

/// Проверяет, скачан ли данный трек в локальную папку загрузок
pub fn is_track_downloaded(track: &Track) -> bool {
    let dir = get_downloads_dir();
    let filename = get_track_filename(track);
    dir.join(filename).exists()
}

/// Возвращает статистику папки загрузок: (количество треков, общий размер в байтах)
pub fn get_downloads_stats() -> (usize, u64) {
    downloads_stats_in(&get_downloads_dir())
}

/// Считает только треки: служебный маркер `.migrated_v1` и недописанные `.part`
/// файлами загрузок не являются. Вынесено ради теста без реального каталога.
fn downloads_stats_in(dir: &Path) -> (usize, u64) {
    let mut count = 0;
    let mut total_size = 0;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.ends_with(".part") {
                continue;
            }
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
    use id3::frame::{Picture, PictureType};
    use id3::{Tag, TagLike, Version};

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

/// Открывает файл или папку в системном файловом менеджере:
/// Проводник Windows, Finder macOS, xdg-open / nautilus / dolphin на Linux.
///
/// На Linux и macOS «показать файл» означает открыть его родительский каталог:
/// портируемого «выделить файл» вне Windows нет.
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
        // Цель обязана быть существующим каталогом: корень ФС и несуществующие
        // относительные пути не открываем — откатываемся на папку загрузок.
        let resolved = reveal_target(path);
        let target = if resolved.is_dir() && resolved.parent().is_some() {
            resolved
        } else {
            get_downloads_dir()
        };
        // Запуск выносится в отдельный поток: обработчик открытия — внешний
        // процесс, и ожидание его завершения не должно задерживать кадр eframe.
        std::thread::spawn(move || reveal_in_file_manager(&target));
    }
}

/// Каталог, который нужно показать: для файла — его родитель, для папки — она сама,
/// для удалённого пути — ближайший существующий родитель.
#[cfg(not(target_os = "windows"))]
fn reveal_target(path: &std::path::Path) -> PathBuf {
    let existing = if path.exists() {
        path.to_path_buf()
    } else {
        let mut dir = path.parent();
        loop {
            match dir {
                Some(d) if d.is_dir() => break d.to_path_buf(),
                Some(d) => dir = d.parent(),
                None => break path.to_path_buf(),
            }
        }
    };

    if existing.is_dir() {
        existing
    } else {
        existing
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or(existing)
    }
}

/// Открывает каталог первым сработавшим способом. Ошибки глушатся намеренно:
/// в худшем случае пользователь просто не увидит окно, но UI не зависнет.
#[cfg(not(target_os = "windows"))]
fn reveal_in_file_manager(dir: &std::path::Path) {
    #[cfg(target_os = "linux")]
    {
        // 1. Системный обработчик по умолчанию. Поведение зависит от состояния DE:
        //    при уже запущенном файловом менеджере xdg-open — короткий DBus-хендофф
        //    (замер на Hyprland: 0.16 с), на холодном старте delegate-скрипт запускает
        //    менеджер в foreground и живёт, пока окно открыто. Поэтому ждём с таймаутом:
        //    ненулевой код = откат, живой процесс = обработчик сработал (иначе открыли
        //    бы второе окно), и он уходит reaper'у.
        for (program, args) in [("xdg-open", &[][..]), ("gio", &["open"][..])] {
            let child = std::process::Command::new(program)
                .args(args)
                .arg(dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(child) = child {
                if wait_launch(child, std::time::Duration::from_millis(1500)) {
                    return;
                }
            }
        }

        // 2. Прямой запуск известных файловых менеджеров: без ожидания, иначе
        //    менеджер, оставшийся на переднем плане, заблокирует поток и откроет
        //    второй экземпляр из следующей ветки списка.
        for manager in ["nautilus", "dolphin", "thunar", "nemo", "pcmanfm", "caja"] {
            let spawned = std::process::Command::new(manager)
                .arg(dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            if let Ok(mut child) = spawned {
                // Без reap завершившийся менеджер остаётся зомби до выхода плеера.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return;
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Ok(mut child) = std::process::Command::new("open").arg(dir).spawn() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

/// Ждёт завершения обработчика не дольше `timeout`.
/// `true` — код возврата 0 либо процесс ещё жив: обработчик держит окно открытым.
/// В обоих «незавершённых» случаях ребёнок отдаётся reaper'у, иначе останется
/// зомби до выхода плеера.
#[cfg(target_os = "linux")]
fn wait_launch(mut child: std::process::Child, timeout: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if std::time::Instant::now() >= deadline => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return true;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return false;
            }
        }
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

    if let (Ok(k), Ok(s)) = (
        std::env::var("LASTFM_API_KEY"),
        std::env::var("LASTFM_SHARED_SECRET"),
    ) {
        if !k.trim().is_empty() && !s.trim().is_empty() {
            return Some((k.trim().to_string(), s.trim().to_string()));
        }
    }

    // Порядок поиска: cwd, родитель cwd (запуск из `desktop/`), каталог конфигурации
    // приложения. Папка загрузок здесь больше не участвует — она переехала из
    // репозитория в XDG data, и `.env` рядом с музыкой смысла не имеет.
    for env_path in [
        std::path::PathBuf::from(".env"),
        std::path::PathBuf::from("../.env"),
        crate::core::auth::get_app_dir().join(".env"),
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
    let Ok(mut items) = serde_json::from_str::<Vec<crate::core::scrobbler::ScrobbleItem>>(&content)
    else {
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

    /// Временный каталог теста, который убирается и при панике.
    struct TempDir(PathBuf);

    impl std::ops::Deref for TempDir {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Уникальный временный каталог теста. Ни один тест не трогает реальный
    /// `$XDG_DATA_HOME`: иначе `cargo test` запускал бы настоящую миграцию музыки.
    fn temp_dir(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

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
        assert_eq!(
            sanitize_filename("Track: Subtitle? *Yes*"),
            "Track_ Subtitle_ _Yes_"
        );
        assert_eq!(sanitize_filename("...trailing dots..."), "trailing dots");
        assert_eq!(sanitize_filename("   "), "track");
    }

    #[test]
    fn test_downloads_dir_created_in_data_dir() {
        let base = temp_dir("yamusic-downloads-dir");
        let dir = resolve_downloads_dir(&base);
        assert_eq!(dir, base.join("downloads"));
        assert!(dir.is_dir(), "каталог загрузок должен создаваться");
    }

    /// Статистика не считает служебный маркер и недописанные `.part` файлы.
    #[test]
    fn test_downloads_stats_skips_service_files() {
        let base = temp_dir("yamusic-stats");
        let dir = resolve_downloads_dir(&base);
        fs::write(dir.join("Трек.mp3"), b"12345").unwrap();
        fs::write(dir.join(".migrated_v1"), b"copied=1\n").unwrap();
        fs::write(dir.join("Трек.mp3.part"), b"partial").unwrap();

        assert_eq!(downloads_stats_in(&dir), (1, 5));
    }

    /// Кнопка «Открыть папку» на Linux/macOS открывает каталог, даже если путь —
    /// файл трека или уже удалённый файл.
    #[test]
    #[cfg(not(target_os = "windows"))]
    fn test_reveal_target_resolves_directory() {
        let base = temp_dir("yamusic-reveal");
        let dir = resolve_downloads_dir(&base);
        assert_eq!(reveal_target(&dir), dir);

        let file = dir.join("_reveal_target_test.mp3");
        assert_eq!(reveal_target(&file), dir);

        let missing = dir.join("_no_such_dir").join("_no_such_file.mp3");
        assert_eq!(reveal_target(&missing), dir);
    }

    /// Обход предков находит `downloads` только в репозитории приложения,
    /// а не в любой пользовательской папке.
    #[test]
    fn test_push_repo_downloads_only_for_app_repo() {
        let base = temp_dir("yamusic-ancestors");

        // Репозиторий приложения: Cargo.toml + desktop/ + downloads/
        let repo = base.join("app");
        let deep = repo.join("target").join("debug").join("deps");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir_all(repo.join("desktop")).unwrap();
        fs::write(repo.join("Cargo.toml"), b"[workspace]").unwrap();
        fs::create_dir_all(repo.join("downloads")).unwrap();

        // Чужая папка с музыкой: та же форма, но без признаков репозитория.
        let foreign = base.join("music");
        let foreign_deep = foreign.join("a");
        fs::create_dir_all(&foreign_deep).unwrap();
        fs::create_dir_all(foreign.join("downloads")).unwrap();

        let mut found = Vec::new();
        push_repo_downloads(&mut found, &deep, 4);
        assert_eq!(
            found,
            vec![repo.join("downloads")],
            "найден downloads репозитория"
        );

        let mut foreign_found = Vec::new();
        push_repo_downloads(&mut foreign_found, &foreign_deep, 3);
        assert!(
            foreign_found.is_empty(),
            "чужой downloads не импортируется: {foreign_found:?}"
        );
    }

    /// Импорт старых загрузок копирует только MP3, не перезаписывает файлы
    /// и выполняется один раз (маркер `.migrated_v1`).
    #[test]
    fn test_import_legacy_tracks_is_idempotent() {
        let base = temp_dir("yamusic-migrate");
        let legacy = base.join("legacy");
        let target = base.join("target");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        fs::write(legacy.join("Старый трек.mp3"), b"id3-old").unwrap();
        fs::write(legacy.join("заметка.txt"), b"skip").unwrap();
        fs::write(target.join("Уже на месте.mp3"), b"keep").unwrap();
        fs::write(legacy.join("Уже на месте.mp3"), b"overwrite?").unwrap();

        import_legacy_tracks(&target, &[legacy.clone()]);

        assert!(
            target.join("Старый трек.mp3").exists(),
            "mp3 должен скопироваться"
        );
        assert!(!target.join("заметка.txt").exists(), "не-MP3 не копируется");
        assert_eq!(
            fs::read(target.join("Уже на месте.mp3")).unwrap(),
            b"keep",
            "существующий файл не перезаписывается"
        );
        let leftovers: Vec<_> = fs::read_dir(&target)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".part"))
            .collect();
        assert!(leftovers.is_empty(), "временные .part не должны оставаться");

        // Второй запуск ничего не делает: маркер уже стоит.
        fs::remove_file(target.join("Старый трек.mp3")).unwrap();
        import_legacy_tracks(&target, &[legacy]);
        assert!(
            !target.join("Старый трек.mp3").exists(),
            "повторный импорт заблокирован маркером"
        );
    }

    /// Сбой копирования не ставит маркер: импорт повторится при следующем запуске.
    /// Источник — каталог с именем `*.mp3`: `fs::copy` падает на нём и под root,
    /// в отличие от `chmod 000`.
    #[test]
    fn test_import_legacy_tracks_keeps_retry_on_failure() {
        let base = temp_dir("yamusic-migrate-fail");
        let legacy = base.join("legacy");
        let target = base.join("target");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        let broken = legacy.join("Нечитаемый.mp3");
        fs::create_dir_all(&broken).unwrap();

        import_legacy_tracks(&target, &[legacy.clone()]);

        assert!(
            !target.join("Нечитаемый.mp3").exists(),
            "копирование обязано провалиться"
        );
        assert!(
            !target.join(".migrated_v1").exists(),
            "маркер не ставится при ошибке — импорт должен повториться"
        );

        // Источник починили — повтор идёт и завершает импорт.
        fs::remove_dir_all(&broken).unwrap();
        fs::write(&broken, b"id3").unwrap();
        import_legacy_tracks(&target, &[legacy]);

        assert!(
            target.join("Нечитаемый.mp3").exists(),
            "повторный импорт копирует файл"
        );
        assert!(
            target.join(".migrated_v1").exists(),
            "успешный импорт ставит маркер"
        );
    }

    /// Достижение лимита не ставит маркер: импорт продолжится при следующем запуске.
    #[test]
    fn test_import_legacy_tracks_respects_budget() {
        let base = temp_dir("yamusic-migrate-budget");
        let legacy = base.join("legacy");
        let target = base.join("target");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        for i in 0..(LEGACY_IMPORT_MAX_FILES + 5) {
            fs::write(legacy.join(format!("Трек {i}.mp3")), b"x").unwrap();
        }

        import_legacy_tracks(&target, &[legacy]);

        let copied = downloads_stats_in(&target).0;
        assert_eq!(copied, LEGACY_IMPORT_MAX_FILES, "больше лимита не копируем");
        assert!(
            !target.join(".migrated_v1").exists(),
            "при усечении маркер не ставится"
        );
    }

    /// Длинное имя трека не ломает импорт: временный `.part` не зависит от длины
    /// названия и не превышает NAME_MAX.
    #[test]
    fn test_import_legacy_tracks_handles_long_file_name() {
        let base = temp_dir("yamusic-migrate-longname");
        let legacy = base.join("legacy");
        let target = base.join("target");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        // 250 симв. + ".mp3" = 254 байта — предел имени каталога (NAME_MAX 255).
        let long_name = format!("{}.mp3", "A".repeat(250));
        fs::write(legacy.join(&long_name), b"id3").unwrap();

        import_legacy_tracks(&target, &[legacy]);

        assert!(
            target.join(&long_name).exists(),
            "длинное имя должно переноситься"
        );
        assert!(
            target.join(".migrated_v1").exists(),
            "перенос длинного имени — успех, маркер ставится"
        );
    }

    /// Один файл больше байтового бюджета не блокирует импорт остальных.
    #[test]
    fn test_import_legacy_tracks_skips_oversize_file() {
        let base = temp_dir("yamusic-migrate-oversize");
        let legacy = base.join("legacy");
        let target = base.join("target");
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&target).unwrap();

        // Разреженный файл: размер больше бюджета, но диск почти не занимает.
        let huge = legacy.join("Концерт.mp3");
        let file = fs::File::create(&huge).unwrap();
        file.set_len(LEGACY_IMPORT_MAX_BYTES + 1).unwrap();
        drop(file);
        fs::write(legacy.join("Обычный трек.mp3"), b"id3").unwrap();

        import_legacy_tracks(&target, &[legacy]);

        assert!(
            !target.join("Концерт.mp3").exists(),
            "oversize-файл пропускается"
        );
        assert!(
            target.join("Обычный трек.mp3").exists(),
            "остальные копируются"
        );
        assert!(
            target.join(".migrated_v1").exists(),
            "пропуск oversize не считается сбоем — маркер ставится"
        );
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
