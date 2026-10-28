use std::io::Cursor;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use rodio::{Decoder, OutputStream, Sink, Source};
use tokio::sync::mpsc::UnboundedSender;

use crate::core::audio::stream_reader::ProgressiveStreamReader;

/// Команды управления аудиодвижком
pub enum AudioCommand {
    /// Воспроизвести трек из готового буфера байтов
    PlayBytes {
        data: Vec<u8>,
        title: String,
        artist: String,
        duration: Option<Duration>,
        playback_id: u64,
    },
    /// Воспроизвести трек через потоковый буфер чанков
    PlayStream {
        reader: ProgressiveStreamReader,
        title: String,
        artist: String,
        duration: Option<Duration>,
        playback_id: u64,
    },
    Pause,
    Resume,
    TogglePlayPause,
    /// Установить уровень громкости от 0.0 до 1.5 (линейный множитель)
    SetVolume(f32),
    /// Перемотать на указанную позицию
    Seek(Duration),
    /// Остановить воспроизведение без генерации события PlaybackEnded (при переключении трека)
    StopImmediate,
    Stop,
}

/// События, испускаемые аудиодвижком в сторону GUI
#[derive(Debug, Clone)]
pub enum AudioEvent {
    PlaybackStarted {
        title: String,
        artist: String,
        duration: Duration,
    },
    PlaybackPaused,
    PlaybackResumed,
    PlaybackEnded {
        playback_id: u64,
    },
    VolumeChanged(f32),
    PositionUpdated(Duration),
    Error(String),
}

pub struct AudioWorker;

impl AudioWorker {
    /// Запускает отдельный поток воспроизведения звука на базе rodio (WASAPI на Windows)
    pub fn spawn(
        cmd_rx: Receiver<AudioCommand>,
        event_tx: UnboundedSender<AudioEvent>,
        initial_volume: f32,
    ) -> std::thread::JoinHandle<()> {
        std::thread::Builder::new()
            .name("yamusic-audio-worker".to_string())
            .spawn(move || {
                Self::run_loop(cmd_rx, event_tx, initial_volume);
            })
            .expect("Failed to spawn audio worker thread")
    }

    #[allow(unused_assignments)]
    fn run_loop(
        cmd_rx: Receiver<AudioCommand>,
        event_tx: UnboundedSender<AudioEvent>,
        initial_volume: f32,
    ) {
        let mut stream_pair = match OutputStream::try_default() {
            Ok(pair) => Some(pair),
            Err(e) => {
                let _ = event_tx.send(AudioEvent::Error(format!("Ошибка инициализации WASAPI: {e}")));
                None
            }
        };

        let mut sink = stream_pair
            .as_ref()
            .and_then(|(_stream, handle)| Sink::try_new(handle).ok());

        let mut is_playing = false;
        let mut current_vol: f32 = initial_volume.clamp(0.0, 1.0);
        let mut current_playback_id: u64 = 0;

        if let Some(s) = &sink {
            // Логарифмический расчёт громкости
            s.set_volume(current_vol.powi(2));
        }

        loop {
            // Опрашиваем команды каждые 50 мс для мгновенного отклика и плавного обновления позиции
            match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(AudioCommand::PlayBytes {
                    data,
                    title,
                    artist,
                    duration,
                    playback_id,
                }) => {
                    current_playback_id = playback_id;
                    // Переинициализируем устройство при необходимости (например, после отключения наушников)
                    if sink.is_none() {
                        if let Ok(pair) = OutputStream::try_default() {
                            sink = Sink::try_new(&pair.1).ok();
                            stream_pair = Some(pair);
                            if let Some(s) = &sink {
                                s.set_volume(current_vol.powi(2));
                            }
                        }
                    }

                    if let Some(s) = &mut sink {
                        s.stop();
                        let cursor = Cursor::new(data);
                        match Decoder::new(cursor) {
                            Ok(source) => {
                                let total_dur = duration
                                    .or_else(|| source.total_duration())
                                    .unwrap_or(Duration::from_secs(180));

                                s.append(source);
                                s.play();
                                is_playing = true;
                                let _ = event_tx.send(AudioEvent::PlaybackStarted {
                                    title,
                                    artist,
                                    duration: total_dur,
                                });
                            }
                            Err(e) => {
                                is_playing = false;
                                let _ = event_tx.send(AudioEvent::Error(format!("Ошибка декодирования: {e}")));
                            }
                        }
                    }
                }
                Ok(AudioCommand::PlayStream {
                    reader,
                    title,
                    artist,
                    duration,
                    playback_id,
                }) => {
                    current_playback_id = playback_id;
                    if sink.is_none() {
                        if let Ok(pair) = OutputStream::try_default() {
                            sink = Sink::try_new(&pair.1).ok();
                            stream_pair = Some(pair);
                            if let Some(s) = &sink {
                                s.set_volume(current_vol.powi(2));
                            }
                        }
                    }

                    if let Some(s) = &mut sink {
                        s.stop();
                        match Decoder::new(reader) {
                            Ok(source) => {
                                let total_dur = duration
                                    .or_else(|| source.total_duration())
                                    .unwrap_or(Duration::from_secs(180));

                                s.append(source);
                                s.play();
                                is_playing = true;
                                let _ = event_tx.send(AudioEvent::PlaybackStarted {
                                    title,
                                    artist,
                                    duration: total_dur,
                                });
                            }
                            Err(e) => {
                                is_playing = false;
                                let _ = event_tx.send(AudioEvent::Error(format!("Ошибка декодирования потока: {e}")));
                            }
                        }
                    }
                }
                Ok(AudioCommand::Pause) => {
                    if let Some(s) = &sink {
                        s.pause();
                        is_playing = false;
                        let _ = event_tx.send(AudioEvent::PlaybackPaused);
                    }
                }
                Ok(AudioCommand::Resume) => {
                    if let Some(s) = &sink {
                        s.play();
                        is_playing = true;
                        let _ = event_tx.send(AudioEvent::PlaybackResumed);
                    }
                }
                Ok(AudioCommand::TogglePlayPause) => {
                    if let Some(s) = &sink {
                        if s.is_paused() {
                            s.play();
                            is_playing = true;
                            let _ = event_tx.send(AudioEvent::PlaybackResumed);
                        } else {
                            s.pause();
                            is_playing = false;
                            let _ = event_tx.send(AudioEvent::PlaybackPaused);
                        }
                    }
                }
                Ok(AudioCommand::SetVolume(vol)) => {
                    current_vol = vol.clamp(0.0, 1.0);
                    if let Some(s) = &sink {
                        s.set_volume(current_vol.powi(2));
                    }
                    let _ = event_tx.send(AudioEvent::VolumeChanged(current_vol));
                }
                Ok(AudioCommand::Seek(pos)) => {
                    if let Some(s) = &sink {
                        if s.try_seek(pos).is_ok() {
                            let _ = event_tx.send(AudioEvent::PositionUpdated(pos));
                        }
                    }
                }
                Ok(AudioCommand::StopImmediate) => {
                    if let Some(s) = &sink {
                        s.stop();
                    }
                    is_playing = false;
                }
                Ok(AudioCommand::Stop) => {
                    if let Some(s) = &sink {
                        s.stop();
                    }
                    is_playing = false;
                    let _ = event_tx.send(AudioEvent::PlaybackEnded {
                        playback_id: current_playback_id,
                    });
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if is_playing {
                        if let Some(s) = &sink {
                            if s.empty() {
                                is_playing = false;
                                let _ = event_tx.send(AudioEvent::PlaybackEnded {
                                    playback_id: current_playback_id,
                                });
                            } else {
                                let _ = event_tx.send(AudioEvent::PositionUpdated(s.get_pos()));
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break;
                }
            }
        }
    }
}
