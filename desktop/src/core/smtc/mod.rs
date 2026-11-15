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

        let mut controls = MediaControls::new(config).map_err(|e| format!("SMTC init failed: {e}"))?;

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
                        match dir {
                            SeekDirection::Forward => {
                                // Обрабатывается в UI или сервисе
                            }
                            SeekDirection::Backward => {}
                        }
                    }
                    MediaControlEvent::SeekBy(dir, amount) => {
                        let _ = (dir, amount);
                    }
                    MediaControlEvent::Raise => {
                        // Запрос фокуса окна приложения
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

        // Фоновая предзагрузка локального файла обложки в %TEMP% для 100% надежного отображения в SMTC
        if let Some(url) = remote_cover_url {
            let gen_arc = self.track_generation.clone();
            let tid = track_id;
            tokio::spawn(async move {
                if let Ok(resp) = reqwest::get(&url).await {
                    if let Ok(bytes) = resp.bytes().await {
                        // Проверяем, что трек не переключился во время скачивания
                        if gen_arc.load(Ordering::SeqCst) == generation {
                            let temp_path = std::env::temp_dir().join(format!("yamusic_smtc_{tid}.jpg"));
                            if std::fs::write(&temp_path, &bytes).is_ok() {
                                if let Some(tx) = cover_update_tx {
                                    let _ = tx.send((tid, temp_path));
                                }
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
    /// чтобы не перегружать системный WinRT COM-мост частыми вызовами
    pub fn update_position_throttled(&mut self, is_playing: bool, position: Duration) {
        if self.last_position_update.elapsed() >= Duration::from_secs(1) {
            self.last_position_update = Instant::now();
            self.set_playback(is_playing, position);
        }
    }

    /// Синхронизирует текущую громкость в системный контроллер (MPRIS)
    pub fn set_volume(&mut self, volume: f32) {
        let _ = self.controls.set_volume(volume as f64);
    }
}
