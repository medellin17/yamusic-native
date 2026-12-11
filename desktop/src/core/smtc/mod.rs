use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::core::api::Track;
use crate::core::audio::PlayerCommand;

/// Общий хэндл медиаконтроллера.
///
/// На Linux (`zbus`/MPRIS) контроллер создаётся в `PlayerService` и живёт в `Arc<Mutex<_>>`,
/// чтобы громкость публиковалась из сервиса (он работает и без кадров UI).
/// На остальных ОС — пустая заглушка: Windows-контроллер `!Send` (COM) и живёт только в UI.
#[cfg(target_os = "linux")]
pub type SharedSmtc = Arc<std::sync::Mutex<Option<SmtcService>>>;

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Copy, Default)]
pub struct SharedSmtc;

/// Потокобезопасный мостик в UI: сервис разворачивает и фокусирует окно по MPRIS `Raise`.
/// `None` в headless-режиме и тестах — вызов становится no-op.
pub type WakeUi = Arc<std::sync::Mutex<Option<Box<dyn Fn() + Send + Sync>>>>;

pub fn wake_ui(wake: &WakeUi) {
    match wake.lock().unwrap().as_ref() {
        Some(callback) => {
            println!("[INFO] MPRIS Raise: фокусирую окно");
            callback();
        }
        None => eprintln!("[WARN] MPRIS Raise: UI-контекст ещё не зарегистрирован"),
    }
}

/// Публикация свойств MPRIS (Linux). На остальных ОС — no-op: Windows-контроллер
/// живёт в UI, потому что COM-типы WinRT не являются `Send`.
#[cfg(target_os = "linux")]
pub fn publish_volume(handle: &SharedSmtc, volume: f32) {
    if let Some(smtc) = handle.lock().unwrap().as_mut() {
        smtc.set_volume(volume);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn publish_volume(_handle: &SharedSmtc, _volume: f32) {}

#[cfg(target_os = "linux")]
pub fn publish_track(handle: &SharedSmtc, track: &Track, duration: Duration) {
    if let Some(smtc) = handle.lock().unwrap().as_mut() {
        // На Linux локальный temp-файл не нужен: MPRIS принимает HTTPS `mpris:artUrl`.
        smtc.set_track(track, duration, None);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn publish_track(_handle: &SharedSmtc, _track: &Track, _duration: Duration) {}

#[cfg(target_os = "linux")]
pub fn publish_playback(handle: &SharedSmtc, is_playing: bool, position: Duration) {
    if let Some(smtc) = handle.lock().unwrap().as_mut() {
        smtc.set_playback(is_playing, position);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn publish_playback(_handle: &SharedSmtc, _is_playing: bool, _position: Duration) {}

#[cfg(target_os = "linux")]
pub fn publish_position(handle: &SharedSmtc, is_playing: bool, position: Duration) {
    if let Some(smtc) = handle.lock().unwrap().as_mut() {
        smtc.update_position_throttled(is_playing, position);
    }
}

#[cfg(not(target_os = "linux"))]
pub fn publish_position(_handle: &SharedSmtc, _is_playing: bool, _position: Duration) {}

/// Проверяет, доступен ли сокет session bus.
///
/// `MediaControls::new` на Linux всегда возвращает `Ok` — zbus подключается позже,
/// в фоновом потоке `attach`, где паникует. Поэтому перед созданием контроллера
/// пробуем сам сокет: так ретрай при позднем старте шины имеет смысл.
#[cfg(target_os = "linux")]
pub fn session_bus_reachable() -> bool {
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;

    let socket: Option<PathBuf> = match std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        Ok(addr) => addr
            .split(';')
            .find_map(|part| part.strip_prefix("unix:path="))
            .map(|path| PathBuf::from(path.split(',').next().unwrap_or(path))),
        Err(_) => std::env::var("XDG_RUNTIME_DIR")
            .ok()
            .map(|dir| PathBuf::from(dir).join("bus")),
    };

    match socket {
        Some(path) => UnixStream::connect(path).is_ok(),
        // Экзотический транспорт (abstract socket и т.п.) проверить дёшево нельзя
        None => true,
    }
}

#[cfg(not(target_os = "linux"))]
pub fn session_bus_reachable() -> bool {
    false
}

const POSITION_UPDATE_INTERVAL: Duration = Duration::from_secs(1);

/// Решает, пора ли публиковать позицию (чистая функция для тестов).
fn position_update_due(last: Instant, now: Instant) -> bool {
    now.duration_since(last) >= POSITION_UPDATE_INTERVAL
}

/// Сервис интеграции с Windows SMTC (System Media Transport Controls).
/// Позволяет управлять воспроизведением через аппаратные медиаклавиши клавиатуры,
/// кнопки Bluetooth-гарнитур / наушников, экран блокировки Windows и системный оверлей громкости.
pub struct SmtcService {
    controls: MediaControls,
    current_track_id: String,
    current_title: String,
    current_artist: String,
    current_album: String,
    current_cover_url: Option<String>,
    current_duration: Duration,
    last_position_update: Instant,
    track_generation: Arc<AtomicU64>,
}

impl SmtcService {
    /// Создает и регистрирует SMTC/MPRIS-контроллер для приложения
    pub fn new(
        hwnd: Option<*mut c_void>,
        cmd_tx: UnboundedSender<PlayerCommand>,
    ) -> Result<Self, String> {
        let config = PlatformConfig {
            display_name: "YaMusic",
            dbus_name: "ru.yandex.desktop.music",
            hwnd,
        };

        let mut controls =
            MediaControls::new(config).map_err(|e| format!("SMTC init failed: {e}"))?;

        let tx = cmd_tx.clone();
        controls
            .attach(move |event| {
                match event {
                    MediaControlEvent::Play => {
                        let _ = tx.send(PlayerCommand::Play);
                    }
                    MediaControlEvent::Pause => {
                        let _ = tx.send(PlayerCommand::Pause);
                    }
                    MediaControlEvent::Toggle => {
                        let _ = tx.send(PlayerCommand::TogglePlayPause);
                    }
                    MediaControlEvent::Next => {
                        let _ = tx.send(PlayerCommand::NextTrack);
                    }
                    MediaControlEvent::Previous => {
                        let _ = tx.send(PlayerCommand::PreviousTrack);
                    }
                    MediaControlEvent::Stop => {
                        let _ = tx.send(PlayerCommand::Pause);
                    }
                    MediaControlEvent::SetPosition(MediaPosition(pos)) => {
                        let _ = tx.send(PlayerCommand::Seek(pos));
                    }
                    MediaControlEvent::Seek(dir) => {
                        // Относительная перемотка по аппаратным кнопкам быстрой перемотки (±10 сек)
                        let _ = tx.send(PlayerCommand::SeekBy {
                            forward: matches!(dir, SeekDirection::Forward),
                            amount: Duration::from_secs(10),
                        });
                    }
                    MediaControlEvent::SeekBy(dir, amount) => {
                        let _ = tx.send(PlayerCommand::SeekBy {
                            forward: matches!(dir, SeekDirection::Forward),
                            amount,
                        });
                    }
                    MediaControlEvent::Raise => {
                        let _ = tx.send(PlayerCommand::RaiseWindow);
                    }
                    MediaControlEvent::SetVolume(vol) => {
                        let clamped = (vol as f32).clamp(0.0, 1.0);
                        let _ = tx.send(PlayerCommand::SetVolume(clamped));
                    }
                    _ => {}
                }
            })
            .map_err(|e| format!("SMTC attach failed: {e}"))?;

        Ok(Self {
            controls,
            current_track_id: String::new(),
            current_title: String::new(),
            current_artist: String::new(),
            current_album: String::new(),
            current_cover_url: None,
            current_duration: Duration::ZERO,
            last_position_update: Instant::now() - Duration::from_secs(10),
            track_generation: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Обновляет метаданные текущего трека (название, исполнитель, альбом, обложка)
    pub fn set_track(
        &mut self,
        track: &Track,
        duration: Duration,
        cover_update_tx: Option<std::sync::mpsc::Sender<(String, PathBuf)>>,
    ) {
        let track_id = track.id_string();
        self.current_track_id = track_id.clone();
        self.current_title = track.title.clone();
        self.current_artist = track.artist_names();
        self.current_album = track
            .albums
            .first()
            .and_then(|a| a.title.clone())
            .unwrap_or_default();
        self.current_duration = duration;

        let generation = self.track_generation.fetch_add(1, Ordering::SeqCst) + 1;

        // Прямой HTTPS URL обложки высокого разрешения
        let remote_cover_url = track.cover_url(400);
        self.current_cover_url = remote_cover_url.clone();

        self.apply_metadata();
        self.set_playback(true, Duration::ZERO);

        // Фоновая предзагрузка локального файла обложки в %TEMP% для 100% надежного
        // отображения в SMTC (Windows). На Linux MPRIS использует HTTPS-URL напрямую,
        // поэтому при `None` ничего не скачиваем.
        if let (Some(url), Some(tx)) = (remote_cover_url, cover_update_tx) {
            let gen_arc = self.track_generation.clone();
            let tid = track_id;
            tokio::spawn(async move {
                if let Ok(resp) = reqwest::get(&url).await {
                    if let Ok(bytes) = resp.bytes().await {
                        // Проверяем, что трек не переключился во время скачивания
                        if gen_arc.load(Ordering::SeqCst) == generation {
                            let temp_path =
                                std::env::temp_dir().join(format!("yamusic_smtc_{tid}.jpg"));
                            if std::fs::write(&temp_path, &bytes).is_ok() {
                                let _ = tx.send((tid, temp_path));
                            }
                        }
                    }
                }
            });
        }
    }

    /// Применяет локальный файл обложки к SMTC, если он соответствует текущему треку
    pub fn apply_local_cover(&mut self, track_id: &str, file_path: &PathBuf) {
        if self.current_track_id == track_id {
            if let Some(path_str) = file_path.to_str() {
                let local_url = format!("file://{path_str}");
                self.current_cover_url = Some(local_url);
                self.apply_metadata();
            }
        }
    }

    /// Отправляет актуальные метаданные в Windows DisplayUpdater
    fn apply_metadata(&mut self) {
        let metadata = MediaMetadata {
            title: Some(&self.current_title),
            artist: Some(&self.current_artist),
            album: if !self.current_album.is_empty() {
                Some(&self.current_album)
            } else {
                None
            },
            cover_url: self.current_cover_url.as_deref(),
            duration: if self.current_duration > Duration::ZERO {
                Some(self.current_duration)
            } else {
                None
            },
        };

        if let Err(e) = self.controls.set_metadata(metadata) {
            eprintln!("[WARN] SMTC set_metadata error: {e}");
        }
    }

    /// Обновляет статус воспроизведения (Playing / Paused) и текущую позицию
    pub fn set_playback(&mut self, is_playing: bool, position: Duration) {
        let playback = if is_playing {
            MediaPlayback::Playing {
                progress: Some(MediaPosition(position)),
            }
        } else {
            MediaPlayback::Paused {
                progress: Some(MediaPosition(position)),
            }
        };

        if let Err(e) = self.controls.set_playback(playback) {
            eprintln!("[WARN] SMTC set_playback error: {e}");
        }
    }

    /// Обновляет текущую позицию с троттлингом (не чаще 1 раза в секунду),
    /// чтобы не перегружать системный WinRT COM-мост / MPRIS частыми вызовами
    pub fn update_position_throttled(&mut self, is_playing: bool, position: Duration) {
        let now = Instant::now();
        if position_update_due(self.last_position_update, now) {
            self.last_position_update = now;
            self.set_playback(is_playing, position);
        }
    }

    /// Синхронизирует текущую громкость в системный контроллер (только MPRIS/Linux:
    /// в Windows-бэкенде souvlaki свойства громкости нет)
    pub fn set_volume(&mut self, volume: f32) {
        #[cfg(target_os = "linux")]
        {
            if let Err(e) = self.controls.set_volume(volume as f64) {
                eprintln!("[WARN] MPRIS set_volume: {e}");
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = volume;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_position_update_due_interval() {
        let now = Instant::now();
        assert!(!position_update_due(now, now));
        assert!(!position_update_due(now - Duration::from_millis(999), now));
        assert!(position_update_due(now - Duration::from_secs(1), now));
    }
}
