//! Уведомления о смене трека.
//!
//! Решение «показывать или нет» — чистая функция (тестируется). Отправка на
//! Linux идёт напрямую через `org.freedesktop.Notifications` (zbus), без
//! блокировки командного цикла плеера и без `notify-rust`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NotificationsMode {
    Off,
    #[default]
    WhenFocusedOut,
    Always,
}

/// Невалидное значение не роняет весь `AppConfig` (иначе `load_config`
/// вернул бы дефолты и потерял громкость/трек).
pub fn deserialize_mode<'de, D>(deserializer: D) -> Result<NotificationsMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer).unwrap_or_default();
    Ok(match raw.trim().to_ascii_lowercase().as_str() {
        "off" => NotificationsMode::Off,
        "always" => NotificationsMode::Always,
        _ => NotificationsMode::WhenFocusedOut,
    })
}

pub fn should_notify(
    mode: NotificationsMode,
    focused: bool,
    track_id: &str,
    last_notified: Option<&str>,
) -> bool {
    if mode == NotificationsMode::Off {
        return false;
    }
    if last_notified == Some(track_id) {
        return false;
    }
    match mode {
        NotificationsMode::Off => false,
        NotificationsMode::Always => true,
        NotificationsMode::WhenFocusedOut => !focused,
    }
}

pub fn escape_markup(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use super::escape_markup;

    static CONNECTION: tokio::sync::OnceCell<zbus::Connection> = tokio::sync::OnceCell::const_new();
    static WARNED: AtomicBool = AtomicBool::new(false);

    pub fn spawn_track(title: String, artist: String, replace_id: Arc<AtomicU32>) {
        tokio::spawn(async move {
            let summary = escape_markup(&title);
            let body = escape_markup(&artist);
            let replace = replace_id.load(Ordering::Relaxed);

            match send(&summary, &body, replace).await {
                Ok(id) => replace_id.store(id, Ordering::Relaxed),
                Err(err) => {
                    if !WARNED.swap(true, Ordering::SeqCst) {
                        eprintln!("[WARN] уведомления недоступны: {err}");
                    }
                }
            }
        });
    }

    async fn send(summary: &str, body: &str, replace_id: u32) -> Result<u32, String> {
        let connection = CONNECTION
            .get_or_try_init(|| async {
                zbus::Connection::session().await.map_err(|e| e.to_string())
            })
            .await
            .map_err(|e| format!("session bus: {e}"))?;

        let proxy = zbus::Proxy::new(
            connection,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .await
        .map_err(|e| e.to_string())?;

        let hints: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
        let args = (
            "YaMusic",
            replace_id,
            "yamusic",
            summary,
            body,
            Vec::<&str>::new(),
            hints,
            5000i32,
        );
        let call = proxy.call("Notify", &args);

        match tokio::time::timeout(Duration::from_millis(500), call).await {
            Ok(Ok(id)) => Ok(id),
            Ok(Err(err)) => Err(err.to_string()),
            Err(_) => Err("таймаут org.freedesktop.Notifications".into()),
        }
    }

    #[cfg(test)]
    mod smoke {
        use super::send;

        #[tokio::test]
        #[ignore = "требует живой org.freedesktop.Notifications"]
        async fn notify_smoke() {
            let id = send("YaMusic", "проверка уведомлений", 0)
                .await
                .expect("notify");
            assert!(id > 0);
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::spawn_track;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_never_notifies() {
        assert!(!should_notify(NotificationsMode::Off, false, "1", None));
    }

    #[test]
    fn deduplicates_same_track() {
        assert!(!should_notify(
            NotificationsMode::Always,
            false,
            "1",
            Some("1")
        ));
    }

    #[test]
    fn when_focused_out_checks_focus() {
        assert!(should_notify(
            NotificationsMode::WhenFocusedOut,
            false,
            "1",
            None
        ));
        assert!(!should_notify(
            NotificationsMode::WhenFocusedOut,
            true,
            "1",
            None
        ));
    }

    #[test]
    fn always_ignores_focus() {
        assert!(should_notify(NotificationsMode::Always, true, "1", None));
    }

    #[test]
    fn markup_is_escaped() {
        assert_eq!(escape_markup("A & B <C>"), "A &amp; B &lt;C&gt;");
    }

    #[test]
    fn unknown_mode_falls_back_to_default() {
        let mode: NotificationsMode = serde_json::from_str("\"что-то\"").unwrap_or_default();
        assert_eq!(mode, NotificationsMode::WhenFocusedOut);
    }
}
