//! Single-instance для Unix: файловая блокировка + unix-сокет.
//!
//! Первый процесс держит `flock` и слушает сокет. Второй запуск не поднимает
//! второй плеер, а просит первый показать окно и завершается. Любая ошибка
//! механизма не фатальна: приложение продолжает работать как раньше.

#[cfg(unix)]
mod unix {
    use std::fs::{File, OpenOptions};
    use std::io::{ErrorKind, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use tokio::sync::mpsc::UnboundedSender;

    use crate::core::audio::PlayerCommand;

    const LOCK_FILE: &str = "instance.lock";
    const SOCK_FILE: &str = "instance.sock";
    const MAX_REQUEST: usize = 64;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum LaunchMode {
        /// Обычное GUI: второй запуск показывает окно первого.
        Gui,
        /// Headless (`--play-smoke`): второй запуск — ошибка, окно не трогаем.
        Headless,
    }

    /// Держит блокировку, пока жив. На `Drop` убирает сокет (best effort).
    pub struct PrimaryGuard {
        _lock: File,
        dir: PathBuf,
    }

    impl Drop for PrimaryGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.dir.join(SOCK_FILE));
        }
    }

    /// `Ok(Some)` — мы первичный; `Ok(None)` — вторичный и уже попросил окно
    /// (или сообщил об ошибке для Headless); `Err` — механизм недоступен.
    pub fn acquire(mode: LaunchMode) -> Result<Option<PrimaryGuard>, String> {
        let dir = ensure_dir()?;
        acquire_in(dir, mode)
    }

    fn acquire_in(dir: PathBuf, mode: LaunchMode) -> Result<Option<PrimaryGuard>, String> {
        let lock_path = dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(|e| format!("не удалось открыть {}: {e}", lock_path.display()))?;

        match file.try_lock() {
            Ok(()) => Ok(Some(PrimaryGuard { _lock: file, dir })),
            Err(std::fs::TryLockError::WouldBlock) => match notify_primary(&dir, mode) {
                Ok(()) => Ok(None),
                Err(err) => {
                    // Первичный мог завершиться между try_lock и connect.
                    match file.try_lock() {
                        Ok(()) => Ok(Some(PrimaryGuard { _lock: file, dir })),
                        Err(_) => {
                            eprintln!("[WARN] single-instance: {err}");
                            Ok(None)
                        }
                    }
                }
            },
            Err(std::fs::TryLockError::Error(e)) => Err(format!("flock: {e}")),
        }
    }

    /// Поднимает приёмник `show`/`ping`. `bind` выполняется до spawn потока,
    /// поэтому ошибка возвращается вызывающему, а блокировка не теряется.
    pub fn serve(
        guard: &PrimaryGuard,
        cmd_tx: UnboundedSender<PlayerCommand>,
    ) -> Result<(), String> {
        let sock = guard.dir.join(SOCK_FILE);
        let _ = std::fs::remove_file(&sock);
        let listener =
            UnixListener::bind(&sock).map_err(|e| format!("bind {}: {e}", sock.display()))?;
        let _ = std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600));

        std::thread::Builder::new()
            .name("yamusic-instance".into())
            .spawn(move || accept_loop(listener, cmd_tx))
            .map_err(|e| format!("поток приёмника: {e}"))?;
        Ok(())
    }

    fn accept_loop(listener: UnixListener, cmd_tx: UnboundedSender<PlayerCommand>) {
        for stream in listener.incoming() {
            match stream {
                Ok(s) => handle_connection(s, &cmd_tx),
                Err(e) => {
                    eprintln!("[WARN] single-instance accept: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn handle_connection(mut stream: UnixStream, cmd_tx: &UnboundedSender<PlayerCommand>) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
        let mut buf = [0u8; MAX_REQUEST];
        let n = stream.read(&mut buf).unwrap_or(0);
        let request = String::from_utf8_lossy(&buf[..n]);
        match request.trim() {
            "show" => {
                let _ = cmd_tx.send(PlayerCommand::RaiseWindow);
            }
            "ping" => {}
            _ => {}
        }
        let _ = stream.write_all(b"ok\n");
    }

    fn notify_primary(dir: &Path, mode: LaunchMode) -> Result<(), String> {
        let sock = dir.join(SOCK_FILE);
        let request = match mode {
            LaunchMode::Gui => "show\n",
            LaunchMode::Headless => "ping\n",
        };
        let mut last = String::from("сокет не отвечает");

        for _ in 0..3 {
            match UnixStream::connect(&sock) {
                Ok(mut stream) => {
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                    if let Err(e) = stream.write_all(request.as_bytes()) {
                        last = format!("запись: {e}");
                    } else {
                        let mut response = String::new();
                        let _ = stream.read_to_string(&mut response);
                        if response.trim() == "ok" {
                            return Ok(());
                        }
                        last = format!("ответ: {:?}", response.trim());
                    }
                }
                Err(e) => last = format!("connect: {e}"),
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        Err(last)
    }

    fn ensure_dir() -> Result<PathBuf, String> {
        let dir = resolve_dir(
            std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
        .ok_or("не найден ни XDG_RUNTIME_DIR, ни XDG_CACHE_HOME, ни HOME")?;

        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("{} — symlink, отказываюсь", dir.display()));
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(format!("{} — не каталог", dir.display()));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("create_dir_all {}: {e}", dir.display()))?;
            }
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        }

        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("chmod 0700 {}: {e}", dir.display()))?;
        Ok(dir)
    }

    fn resolve_dir(
        runtime: Option<PathBuf>,
        cache: Option<PathBuf>,
        home: Option<PathBuf>,
    ) -> Option<PathBuf> {
        let usable = |p: &PathBuf| !p.as_os_str().is_empty();

        if let Some(dir) = runtime.filter(usable) {
            return Some(dir.join("yamusic-desktop"));
        }
        if let Some(dir) = cache.filter(usable) {
            return Some(dir.join("yamusic-desktop"));
        }
        home.filter(usable)
            .map(|dir| dir.join(".cache").join("yamusic-desktop"))
    }

    #[cfg(test)]
    mod tests {
        use super::{acquire_in, resolve_dir, serve, LaunchMode};
        use crate::core::audio::PlayerCommand;
        use std::path::PathBuf;
        use std::time::{SystemTime, UNIX_EPOCH};

        fn p(s: &str) -> Option<PathBuf> {
            Some(PathBuf::from(s))
        }

        fn unique_dir() -> PathBuf {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            std::env::temp_dir().join(format!("yamusic-instance-test-{nanos}"))
        }

        #[test]
        fn runtime_dir_wins() {
            assert_eq!(
                resolve_dir(p("/run/user/1000"), p("/home/u/.cache"), p("/home/u")),
                Some(PathBuf::from("/run/user/1000/yamusic-desktop"))
            );
        }

        #[test]
        fn cache_fallback_when_runtime_empty() {
            assert_eq!(
                resolve_dir(p(""), p("/home/u/.cache"), p("/home/u")),
                Some(PathBuf::from("/home/u/.cache/yamusic-desktop"))
            );
        }

        #[test]
        fn home_fallback_when_cache_missing() {
            assert_eq!(
                resolve_dir(None, None, p("/home/u")),
                Some(PathBuf::from("/home/u/.cache/yamusic-desktop"))
            );
        }

        #[test]
        fn no_dirs_at_all() {
            assert_eq!(resolve_dir(None, None, None), None);
        }

        #[test]
        fn secondary_gets_ok_and_primary_raises() {
            let dir = unique_dir();
            std::fs::create_dir_all(&dir).unwrap();

            let guard = acquire_in(dir.clone(), LaunchMode::Gui)
                .expect("первый acquire")
                .expect("должны быть первичным");
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            serve(&guard, tx).expect("serve");

            let second = acquire_in(dir.clone(), LaunchMode::Gui).expect("второй acquire");
            assert!(second.is_none(), "второй не должен стать первичным");
            assert!(matches!(rx.try_recv(), Ok(PlayerCommand::RaiseWindow)));

            drop(guard);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(unix)]
pub use unix::{acquire, serve, LaunchMode, PrimaryGuard};
