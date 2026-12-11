use std::time::Duration;
use windows::core::{Result, RuntimeType};
use windows::Foundation::{AsyncStatus, IAsyncOperation};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackInfo,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;

use super::{SmtcCommand, TrackInfo};

/// Ожидание завершения WinRT асинхронной операции в текущем потоке
fn wait_operation<T: RuntimeType + 'static>(op: &IAsyncOperation<T>) -> Result<T> {
    let mut spins = 0;
    while op.Status()? == AsyncStatus::Started {
        std::thread::sleep(Duration::from_millis(5));
        spins += 1;
        if spins > 600 {
            // Таймаут 3 секунды
            return Err(windows::core::Error::empty());
        }
    }
    op.GetResults()
}

pub struct SmtcEngine {
    manager: GlobalSystemMediaTransportControlsSessionManager,
}

impl SmtcEngine {
    pub fn new() -> Result<Self> {
        let op = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?;
        let manager = wait_operation(&op)?;
        Ok(Self { manager })
    }

    /// Поиск активной сессии Яндекс Музыки (с фолбэком на любую доступную медиа-сессию, если Яндекс Музыка не найдена)
    pub fn find_session(&self) -> Result<Option<GlobalSystemMediaTransportControlsSession>> {
        // 1. Проверяем текущую активную сессию
        if let Ok(current) = self.manager.GetCurrentSession() {
            if self.is_yandex_session(&current)? {
                return Ok(Some(current));
            }
        }

        // 2. Ищем среди всех запущенных сессий
        if let Ok(sessions) = self.manager.GetSessions() {
            for session in sessions {
                if self.is_yandex_session(&session)? {
                    return Ok(Some(session));
                }
            }
        }

        // 3. Fallback: если Яндекс Музыка не найдена, вернем текущую активную медиа-сессию в Windows (если есть)
        if let Ok(current) = self.manager.GetCurrentSession() {
            return Ok(Some(current));
        }

        Ok(None)
    }

    /// Проверка AUMID (AppUserModelId)
    pub fn is_yandex_session(
        &self,
        session: &GlobalSystemMediaTransportControlsSession,
    ) -> Result<bool> {
        let aumid = session.SourceAppUserModelId()?.to_string();
        let lower = aumid.to_lowercase();
        Ok(aumid == "ru.yandex.desktop.music"
            || lower.contains("yandexmusic")
            || lower.contains("yandex.desktop.music")
            || lower.contains("яндекс музыка")
            || lower.contains("яндекс.музыка"))
    }

    /// Получение идентификатора приложения сессии
    pub fn get_session_aumid(&self, session: &GlobalSystemMediaTransportControlsSession) -> String {
        session
            .SourceAppUserModelId()
            .map(|h| h.to_string())
            .unwrap_or_else(|_| "Unknown".to_string())
    }

    /// Чтение метаданных трека и статуса воспроизведения
    pub fn read_track_info(
        &self,
        session: &GlobalSystemMediaTransportControlsSession,
    ) -> Result<TrackInfo> {
        // Статус воспроизведения
        let pb_info: GlobalSystemMediaTransportControlsSessionPlaybackInfo =
            session.GetPlaybackInfo()?;
        let status = pb_info.PlaybackStatus()?;
        let is_playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;

        // Метаданные (Title, Artist, Album, Thumbnail)
        let props_op = session.TryGetMediaPropertiesAsync()?;
        let props: GlobalSystemMediaTransportControlsSessionMediaProperties =
            wait_operation(&props_op)?;

        let title = props.Title()?.to_string();
        let artist = props.Artist()?.to_string();
        let album = props.AlbumTitle()?.to_string();

        // Чтение обложки (Thumbnail stream)
        let mut thumbnail_bytes = None;
        if let Ok(thumb_ref) = props.Thumbnail() {
            if let Ok(stream_op) = thumb_ref.OpenReadAsync() {
                if let Ok(stream) = wait_operation(&stream_op) {
                    if let Ok(size) = stream.Size() {
                        if size > 0 && size < 10_000_000 {
                            if let Ok(reader) = DataReader::CreateDataReader(&stream) {
                                if let Ok(load_op) = reader.LoadAsync(size as u32) {
                                    let mut spins = 0;
                                    while load_op
                                        .Status()
                                        .map(|s| s == AsyncStatus::Started)
                                        .unwrap_or(false)
                                    {
                                        std::thread::sleep(Duration::from_millis(5));
                                        spins += 1;
                                        if spins > 400 {
                                            break;
                                        }
                                    }
                                    if load_op.GetResults().is_ok() {
                                        let mut buf = vec![0u8; size as usize];
                                        if reader.ReadBytes(&mut buf).is_ok() {
                                            thumbnail_bytes = Some(buf);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok(TrackInfo {
            title,
            artist,
            album,
            thumbnail_bytes,
            is_playing,
        })
    }

    /// Отправка команды управления
    pub fn send_command(
        &self,
        session: &GlobalSystemMediaTransportControlsSession,
        cmd: SmtcCommand,
    ) -> Result<bool> {
        match cmd {
            SmtcCommand::Play => wait_operation(&session.TryPlayAsync()?),
            SmtcCommand::Pause => wait_operation(&session.TryPauseAsync()?),
            SmtcCommand::TogglePlayPause => wait_operation(&session.TryTogglePlayPauseAsync()?),
            SmtcCommand::Next => wait_operation(&session.TrySkipNextAsync()?),
            SmtcCommand::Previous => wait_operation(&session.TrySkipPreviousAsync()?),
        }
    }
}
