use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::{Decoder, OutputStream, Sink, Source};
use std::io::Cursor;
use std::sync::mpsc::Receiver;
use std::time::Duration;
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
    DeviceChanged(String),
    Error(String),
}

#[derive(Clone)]
enum ActiveSource {
    Bytes(Vec<u8>),
    Stream(ProgressiveStreamReader),
}

#[allow(dead_code)]
#[derive(Clone)]
struct CurrentTrackInfo {
    source: ActiveSource,
    title: String,
    artist: String,
    duration: Option<Duration>,
    playback_id: u64,
}

fn get_current_default_device_name() -> Option<String> {
    rodio::cpal::default_host()
        .default_output_device()
        .and_then(|d| d.name().ok())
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
        let mut current_device_name = get_current_default_device_name();

        let mut stream_pair = match OutputStream::try_default() {
            Ok(pair) => Some(pair),
            Err(e) => {
                let _ = event_tx.send(AudioEvent::Error(format!(
                    "Ошибка инициализации WASAPI: {e}"
                )));
                None
            }
        };

        let mut sink = stream_pair
            .as_ref()
            .and_then(|(_stream, handle)| Sink::try_new(handle).ok());

        let mut is_playing = false;
        let mut current_vol: f32 = initial_volume.clamp(0.0, 1.0);
        let mut current_playback_id: u64 = 0;
        let mut last_known_pos: Duration = Duration::ZERO;
        let mut current_track: Option<CurrentTrackInfo> = None;
        let mut last_device_check = std::time::Instant::now();

        if let Some(s) = &sink {
            // Логарифмический расчёт громкости
            s.set_volume(current_vol.powi(2));
        }

        if let Some(dev) = &current_device_name {
            println!("[AudioWorker] Инициализирован вывод звука: {dev}");
        }

        let migrate_or_recreate_stream =
            |stream_pair: &mut Option<(OutputStream, rodio::OutputStreamHandle)>,
             sink: &mut Option<Sink>,
             current_device_name: &mut Option<String>,
             new_dev_name: Option<String>,
             current_vol: f32,
             current_track: &Option<CurrentTrackInfo>,
             is_playing: &mut bool,
             last_known_pos: Duration,
             event_tx: &UnboundedSender<AudioEvent>| {
                if let Some(s) = sink.take() {
                    s.stop();
                }
                *stream_pair = None;

                match OutputStream::try_default() {
                    Ok(pair) => match Sink::try_new(&pair.1) {
                        Ok(new_sink) => {
                            new_sink.set_volume(current_vol.powi(2));
                            *current_device_name = new_dev_name.clone();

                            if let Some(track) = current_track {
                                if *is_playing {
                                    let appended = match &track.source {
                                        ActiveSource::Bytes(bytes) => {
                                            if let Ok(src) =
                                                Decoder::new(Cursor::new(bytes.clone()))
                                            {
                                                new_sink.append(src);
                                                true
                                            } else {
                                                false
                                            }
                                        }
                                        ActiveSource::Stream(reader) => {
                                            if let Ok(src) = Decoder::new(reader.clone()) {
                                                new_sink.append(src);
                                                true
                                            } else {
                                                false
                                            }
                                        }
                                    };

                                    if appended {
                                        let _ = new_sink.try_seek(last_known_pos);
                                        new_sink.play();
                                        let _ = event_tx
                                            .send(AudioEvent::PositionUpdated(last_known_pos));
                                    }
                                }
                            }

                            *sink = Some(new_sink);
                            *stream_pair = Some(pair);

                            if let Some(dev) = &new_dev_name {
                                println!("[AudioWorker] Аудиопоток успешно переключен на: {dev}");
                                let _ = event_tx.send(AudioEvent::DeviceChanged(dev.clone()));
                            }
                        }
                        Err(e) => {
                            eprintln!("[AudioWorker] Ошибка создания Sink при переключении устройства: {e}");
                        }
                    },
                    Err(e) => {
                        eprintln!("[AudioWorker] Ошибка OutputStream::try_default() при переключении устройства: {e}");
                    }
                }
            };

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
                    last_known_pos = Duration::ZERO;

                    // Проверяем актуальность аудиоустройства перед стартом трека
                    let latest_dev = get_current_default_device_name();
                    if latest_dev != current_device_name || sink.is_none() {
                        migrate_or_recreate_stream(
                            &mut stream_pair,
                            &mut sink,
                            &mut current_device_name,
                            latest_dev,
                            current_vol,
                            &None,
                            &mut false,
                            Duration::ZERO,
                            &event_tx,
                        );
                    }

                    if let Some(s) = &mut sink {
                        s.stop();
                        let cursor = Cursor::new(data.clone());
                        match Decoder::new(cursor) {
                            Ok(source) => {
                                let total_dur = duration
                                    .or_else(|| source.total_duration())
                                    .unwrap_or(Duration::from_secs(180));

                                s.append(source);
                                s.play();
                                is_playing = true;
                                current_track = Some(CurrentTrackInfo {
                                    source: ActiveSource::Bytes(data),
                                    title: title.clone(),
                                    artist: artist.clone(),
                                    duration,
                                    playback_id,
                                });
                                let _ = event_tx.send(AudioEvent::PlaybackStarted {
                                    title,
                                    artist,
                                    duration: total_dur,
                                });
                            }
                            Err(e) => {
                                is_playing = false;
                                current_track = None;
                                let _ = event_tx
                                    .send(AudioEvent::Error(format!("Ошибка декодирования: {e}")));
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
                    last_known_pos = Duration::ZERO;

                    // Проверяем актуальность аудиоустройства перед стартом стрима
                    let latest_dev = get_current_default_device_name();
                    if latest_dev != current_device_name || sink.is_none() {
                        migrate_or_recreate_stream(
                            &mut stream_pair,
                            &mut sink,
                            &mut current_device_name,
                            latest_dev,
                            current_vol,
                            &None,
                            &mut false,
                            Duration::ZERO,
                            &event_tx,
                        );
                    }

                    if let Some(s) = &mut sink {
                        s.stop();
                        match Decoder::new(reader.clone()) {
                            Ok(source) => {
                                let total_dur = duration
                                    .or_else(|| source.total_duration())
                                    .unwrap_or(Duration::from_secs(180));

                                s.append(source);
                                s.play();
                                is_playing = true;
                                current_track = Some(CurrentTrackInfo {
                                    source: ActiveSource::Stream(reader),
                                    title: title.clone(),
                                    artist: artist.clone(),
                                    duration,
                                    playback_id,
                                });
                                let _ = event_tx.send(AudioEvent::PlaybackStarted {
                                    title,
                                    artist,
                                    duration: total_dur,
                                });
                            }
                            Err(e) => {
                                is_playing = false;
                                current_track = None;
                                let _ = event_tx.send(AudioEvent::Error(format!(
                                    "Ошибка декодирования потока: {e}"
                                )));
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
                    // При выходе из паузы проверяем смену устройства
                    let latest_dev = get_current_default_device_name();
                    if latest_dev != current_device_name || sink.is_none() {
                        migrate_or_recreate_stream(
                            &mut stream_pair,
                            &mut sink,
                            &mut current_device_name,
                            latest_dev,
                            current_vol,
                            &current_track,
                            &mut is_playing,
                            last_known_pos,
                            &event_tx,
                        );
                    }
                    if let Some(s) = &sink {
                        s.play();
                        is_playing = true;
                        let _ = event_tx.send(AudioEvent::PlaybackResumed);
                    }
                }
                Ok(AudioCommand::TogglePlayPause) => {
                    if is_playing {
                        if let Some(s) = &sink {
                            s.pause();
                            is_playing = false;
                            let _ = event_tx.send(AudioEvent::PlaybackPaused);
                        }
                    } else {
                        let latest_dev = get_current_default_device_name();
                        if latest_dev != current_device_name || sink.is_none() {
                            migrate_or_recreate_stream(
                                &mut stream_pair,
                                &mut sink,
                                &mut current_device_name,
                                latest_dev,
                                current_vol,
                                &current_track,
                                &mut is_playing,
                                last_known_pos,
                                &event_tx,
                            );
                        }
                        if let Some(s) = &sink {
                            s.play();
                            is_playing = true;
                            let _ = event_tx.send(AudioEvent::PlaybackResumed);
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
                    last_known_pos = pos;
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
                    current_track = None;
                    last_known_pos = Duration::ZERO;
                }
                Ok(AudioCommand::Stop) => {
                    if let Some(s) = &sink {
                        s.stop();
                    }
                    is_playing = false;
                    current_track = None;
                    last_known_pos = Duration::ZERO;
                    let _ = event_tx.send(AudioEvent::PlaybackEnded {
                        playback_id: current_playback_id,
                    });
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if is_playing {
                        if let Some(s) = &sink {
                            if s.empty() {
                                // Перед объявлением завершения проверяем: возможно, устройство изменилось/отвалилось?
                                let latest_dev = get_current_default_device_name();
                                if latest_dev != current_device_name && current_track.is_some() {
                                    migrate_or_recreate_stream(
                                        &mut stream_pair,
                                        &mut sink,
                                        &mut current_device_name,
                                        latest_dev,
                                        current_vol,
                                        &current_track,
                                        &mut is_playing,
                                        last_known_pos,
                                        &event_tx,
                                    );
                                    continue;
                                }

                                is_playing = false;
                                current_track = None;
                                last_known_pos = Duration::ZERO;
                                let _ = event_tx.send(AudioEvent::PlaybackEnded {
                                    playback_id: current_playback_id,
                                });
                            } else {
                                let pos = s.get_pos();
                                last_known_pos = pos;
                                let _ = event_tx.send(AudioEvent::PositionUpdated(pos));
                            }
                        }
                    }

                    // Периодическая проверка смены аудиоустройства (раз в 500 мс)
                    if last_device_check.elapsed() >= Duration::from_millis(500) {
                        last_device_check = std::time::Instant::now();
                        let latest_dev = get_current_default_device_name();
                        if latest_dev != current_device_name || sink.is_none() {
                            migrate_or_recreate_stream(
                                &mut stream_pair,
                                &mut sink,
                                &mut current_device_name,
                                latest_dev,
                                current_vol,
                                &current_track,
                                &mut is_playing,
                                last_known_pos,
                                &event_tx,
                            );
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

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::cpal::traits::{DeviceTrait, HostTrait};

    #[test]
    fn test_inspect_default_audio_device() {
        let host = rodio::cpal::default_host();
        println!("Default host ID: {:?}", host.id());
        if let Some(dev) = host.default_output_device() {
            println!("Default output device name: {:?}", dev.name());
        } else {
            println!("No default output device found!");
        }

        let devices = host
            .output_devices()
            .map(|d| d.filter_map(|dev| dev.name().ok()).collect::<Vec<_>>())
            .unwrap_or_default();
        println!("Available output devices: {:?}", devices);
    }

    #[test]
    fn test_recreate_output_stream_cycle() {
        for i in 1..=3 {
            println!("Cycle {i}: opening OutputStream::try_default()...");
            let stream_pair = OutputStream::try_default();
            assert!(
                stream_pair.is_ok(),
                "Failed to create OutputStream on cycle {i}: {:?}",
                stream_pair.err()
            );
            let (stream, handle) = stream_pair.unwrap();
            let sink = Sink::try_new(&handle);
            assert!(
                sink.is_ok(),
                "Failed to create Sink on cycle {i}: {:?}",
                sink.err()
            );
            let sink = sink.unwrap();
            sink.set_volume(0.5);
            println!("Cycle {i}: successfully created OutputStream and Sink, now dropping...");
            drop(sink);
            drop(stream);
        }
        println!("All 3 cycles of recreate succeeded!");
    }

    fn make_test_wav_bytes(duration_secs: u32) -> Vec<u8> {
        let sample_rate: u32 = 44100;
        let num_channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let bytes_per_sample = (bits_per_sample / 8) * num_channels;
        let num_samples = sample_rate * duration_secs;
        let data_size = num_samples * bytes_per_sample as u32;
        let file_size = 36 + data_size;

        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&file_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes());
        buf.extend_from_slice(&num_channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * bytes_per_sample as u32).to_le_bytes());
        buf.extend_from_slice(&bytes_per_sample.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        buf.resize(44 + data_size as usize, 0);
        buf
    }

    #[test]
    fn test_hot_migration_device_switch() {
        let wav = make_test_wav_bytes(5);
        let cursor = Cursor::new(wav.clone());
        let decoder = Decoder::new(cursor).expect("valid wav decoder");

        // 1. Исходный поток ("Устройство 1")
        let (stream1, handle1) = OutputStream::try_default().expect("stream 1");
        let sink1 = Sink::try_new(&handle1).expect("sink 1");
        sink1.append(decoder);
        sink1.play();

        // Симулируем воспроизведение до 2 секунд
        let simulated_pos = Duration::from_secs(2);
        sink1.try_seek(simulated_pos).expect("seek on sink 1");

        // 2. Симулируем смену устройства: старый sink и поток останавливаются и удаляются
        drop(sink1);
        drop(stream1);

        // 3. Открываем новое устройство ("Устройство 2") и восстанавливаем позицию
        let (stream2, handle2) = OutputStream::try_default().expect("stream 2");
        let sink2 = Sink::try_new(&handle2).expect("sink 2");
        let new_decoder = Decoder::new(Cursor::new(wav)).expect("new wav decoder");
        sink2.append(new_decoder);
        assert!(
            sink2.try_seek(simulated_pos).is_ok(),
            "Failed to seek migrated stream to {simulated_pos:?}"
        );
        sink2.play();

        println!("Hot migration test successfully migrated audio playback to new stream at position {simulated_pos:?}!");
        drop(sink2);
        drop(stream2);
    }
}
