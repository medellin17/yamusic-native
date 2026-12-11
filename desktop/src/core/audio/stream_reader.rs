use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Общее разделяемое состояние между сетевым писателем Tokio и читателем AudioWorker
pub struct SharedBufferState {
    pub data: Vec<u8>,
    pub total_size: Option<u64>,
    pub is_finished: bool,
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct ProgressiveStreamBuffer {
    pub state: Arc<Mutex<SharedBufferState>>,
    pub condvar: Arc<Condvar>,
    pub aborted: Arc<AtomicBool>,
}

impl ProgressiveStreamBuffer {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(SharedBufferState {
                data: Vec::with_capacity(512 * 1024),
                total_size: None,
                is_finished: false,
                error: None,
            })),
            condvar: Arc::new(Condvar::new()),
            aborted: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Устанавливает ожидаемый размер файла (из заголовка Content-Length)
    pub fn set_total_size(&self, size: u64) {
        if let Ok(mut lock) = self.state.lock() {
            lock.total_size = Some(size);
        }
        self.condvar.notify_all();
    }

    /// Добавляет порцию скачанных байт в буфер и пробуждает читателя
    pub fn append_chunk(&self, chunk: &[u8]) {
        if self.aborted.load(Ordering::Acquire) {
            return;
        }
        {
            if let Ok(mut lock) = self.state.lock() {
                lock.data.extend_from_slice(chunk);
            }
        }
        self.condvar.notify_all();
    }

    /// Помечает загрузку успешно завершенной
    pub fn finish(&self) {
        {
            if let Ok(mut lock) = self.state.lock() {
                lock.is_finished = true;
            }
        }
        self.condvar.notify_all();
    }

    /// Фиксирует ошибку сетевой загрузки
    pub fn set_error(&self, err: String) {
        {
            if let Ok(mut lock) = self.state.lock() {
                lock.error = Some(err);
            }
        }
        self.condvar.notify_all();
    }

    /// Отменяет стрим и немедленно пробуждает ожидающий поток аудиоворкера
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::Release);
        self.condvar.notify_all();
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
    }

    /// Возвращает текущий накопленный размер данных
    pub fn current_len(&self) -> usize {
        self.state.lock().map(|s| s.data.len()).unwrap_or(0)
    }

    /// Создает ридер, реализующий Read + Seek + Send + Sync + 'static
    pub fn reader(&self) -> ProgressiveStreamReader {
        ProgressiveStreamReader {
            buffer: self.clone(),
            cursor: 0,
        }
    }
}

/// Потоковый читатель для передачи в rodio::Decoder
pub struct ProgressiveStreamReader {
    buffer: ProgressiveStreamBuffer,
    cursor: u64,
}

impl Clone for ProgressiveStreamReader {
    fn clone(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            cursor: 0,
        }
    }
}

impl Read for ProgressiveStreamReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }

        let mut lock = self.buffer.state.lock().map_err(|_| {
            io::Error::new(io::ErrorKind::Other, "Shared stream buffer poisoned lock")
        })?;

        loop {
            if self.buffer.is_aborted() {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "Progressive stream playback aborted",
                ));
            }

            if let Some(ref err) = lock.error {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    err.clone(),
                ));
            }

            let available = lock.data.len() as u64;

            // Если курсор находится в пределах уже скачанных данных
            if self.cursor < available {
                let start = self.cursor as usize;
                let end = (start + buf.len()).min(lock.data.len());
                let bytes_to_copy = end - start;
                buf[..bytes_to_copy].copy_from_slice(&lock.data[start..end]);
                self.cursor += bytes_to_copy as u64;
                return Ok(bytes_to_copy);
            }

            // Дошли до конца скачанных байт. Если поток завершён — это настоящий EOF
            if lock.is_finished {
                return Ok(0);
            }

            // Иначе ждем поступления новых данных из сети.
            // Защита от вечного дедлока: таймаут 10 секунд на чанк.
            let wait_res = self
                .buffer
                .condvar
                .wait_timeout(lock, Duration::from_secs(10))
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "Condvar wait poisoned"))?;

            lock = wait_res.0;
            if wait_res.1.timed_out() && !lock.is_finished && !self.buffer.is_aborted() {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Timeout waiting for next audio stream chunk",
                ));
            }
        }
    }
}

impl Seek for ProgressiveStreamReader {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        if self.buffer.is_aborted() {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Seek aborted on stopped stream",
            ));
        }

        let lock = self.buffer.state.lock().map_err(|_| {
            io::Error::new(io::ErrorKind::Other, "Shared stream buffer poisoned lock")
        })?;

        let total_size = lock.total_size.unwrap_or(lock.data.len() as u64);

        let new_pos: i64 = match pos {
            SeekFrom::Start(offset) => offset as i64,
            SeekFrom::Current(offset) => (self.cursor as i64) + offset,
            SeekFrom::End(offset) => (total_size as i64) + offset,
        };

        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Seek before start of stream",
            ));
        }

        self.cursor = new_pos as u64;
        Ok(self.cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_progressive_stream_read_and_seek() {
        let stream = ProgressiveStreamBuffer::new();
        stream.set_total_size(10);
        stream.append_chunk(b"hello");

        let mut reader = stream.reader();
        let mut buf = [0u8; 5];
        let n = reader.read(&mut buf).unwrap();
        assert_eq!(n, 5);
        assert_eq!(&buf, b"hello");

        // Проверяем Seek назад
        let pos = reader.seek(SeekFrom::Start(1)).unwrap();
        assert_eq!(pos, 1);
        let mut b = [0u8; 1];
        reader.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"e");

        // Дописываем оставшуюся часть и закрываем поток
        stream.append_chunk(b"world");
        stream.finish();

        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).unwrap();
        assert_eq!(rest, b"lloworld");
    }

    #[test]
    fn test_progressive_stream_abort() {
        let stream = ProgressiveStreamBuffer::new();
        let mut reader = stream.reader();
        stream.abort();

        let mut buf = [0u8; 10];
        let res = reader.read(&mut buf);
        assert!(res.is_err());
        assert_eq!(res.unwrap_err().kind(), io::ErrorKind::Interrupted);
    }
}
