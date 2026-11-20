//! Автозапуск на Linux через XDG: `~/.config/autostart/yamusic-desktop.desktop`.
//!
//! `uwsm` (на этой машине) импортирует такие записи в systemd user units и
//! учитывает `Hidden=true` / `X-GNOME-Autostart-enabled=false`.

use std::path::{Path, PathBuf};

const FILE_NAME: &str = "yamusic-desktop.desktop";

pub fn is_autostart_enabled() -> bool {
    let Ok(path) = autostart_path() else {
        return false;
    };
    match std::fs::read_to_string(path) {
        Ok(contents) => is_enabled_in(&contents),
        Err(_) => false,
    }
}

pub fn set_autostart_enabled(enabled: bool) -> Result<(), String> {
    let path = autostart_path()?;

    if !enabled {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("удалить {}: {e}", path.display())),
        };
    }

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("создать {}: {e}", dir.display()))?;
    }

    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    // `--tray` только там, где окно реально можно вернуть. Готовность трея на
    // момент входа проверяет сам `--tray` и при отсутствии иконки оставляет
    // окно видимым.
    let use_tray = crate::core::window_control::can_hide();
    let contents = entry_contents(&exe, use_tray);

    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, contents).map_err(|e| format!("записать {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("переименовать {}: {e}", path.display()))?;
    Ok(())
}

fn autostart_path() -> Result<PathBuf, String> {
    let config_root = crate::core::auth::storage::get_app_dir()
        .parent()
        .map(Path::to_path_buf)
        .ok_or("не удалось определить каталог ~/.config")?;
    Ok(autostart_path_in(&config_root))
}

fn autostart_path_in(config_root: &Path) -> PathBuf {
    config_root.join("autostart").join(FILE_NAME)
}

fn is_enabled_in(contents: &str) -> bool {
    let mut enabled = true;
    for line in contents.lines() {
        let line = line.trim();
        if line.eq_ignore_ascii_case("Hidden=true")
            || line.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        {
            enabled = false;
        }
    }
    enabled
}

fn entry_contents(exe: &Path, use_tray: bool) -> String {
    let args = if use_tray { " --tray" } else { "" };
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yandex Music Native\n\
         Comment=Native Yandex Music client\n\
         Exec={}{}\n\
         Icon=yamusic\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        escape_exec(exe),
        args
    )
}

/// Desktop Entry: путь в кавычках, `"`, `` ` ``, `$`, `\` экранируются,
/// `%` удваивается (иначе станет field code).
fn escape_exec(exe: &Path) -> String {
    let mut escaped = String::new();
    for ch in exe.to_string_lossy().chars() {
        match ch {
            '"' | '`' | '$' | '\\' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_lives_in_xdg_autostart() {
        assert_eq!(
            autostart_path_in(Path::new("/home/u/.config")),
            PathBuf::from("/home/u/.config/autostart/yamusic-desktop.desktop")
        );
    }

    #[test]
    fn entry_quotes_spaces_and_uses_tray_only_when_safe() {
        let with_tray = entry_contents(Path::new("/home/u/My Apps/yamusic"), true);
        assert!(with_tray.contains("Exec=\"/home/u/My Apps/yamusic\" --tray"));

        let without = entry_contents(Path::new("/home/u/yamusic"), false);
        assert!(without.contains("Exec=\"/home/u/yamusic\"\n"));
        assert!(!without.contains("--tray"));
    }

    #[test]
    fn entry_escapes_report_and_percent() {
        let contents = entry_contents(Path::new("/tmp/a\"b%c\\d$e`f"), false);
        assert!(contents.contains("a\\\"b%%c\\\\d\\$e\\`f"));
    }

    #[test]
    fn hidden_or_disabled_means_off() {
        assert!(is_enabled_in("Type=Application\nExec=yamusic\n"));
        assert!(!is_enabled_in("Type=Application\nHidden=true\n"));
        assert!(!is_enabled_in("X-GNOME-Autostart-enabled=false\n"));
        assert!(!is_enabled_in("hidden=true\n"));
    }
}
