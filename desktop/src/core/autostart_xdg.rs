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
    // окно видимым. Выбор «показывать окно» сохраняется при повторном включении.
    let use_tray = tray_arg(
        crate::core::window_control::can_hide(),
        !uses_tray(),
    );
    write_atomic(&path, &entry_contents(&exe, use_tray))
}

/// Переключатель «показывать окно при автозапуске».
/// Не создаёт файл, если автозапуск выключен: иначе включит его побочно.
/// Существующий `Exec` сохраняется: путь не переписывается на текущий бинарник.
pub fn set_show_window(show: bool) -> Result<(), String> {
    let path = autostart_path()?;
    if !is_autostart_enabled() {
        return Err("автозапуск выключен: сначала включите его".into());
    }
    let contents = std::fs::read_to_string(&path)
        .map_err(|e| format!("прочитать {}: {e}", path.display()))?;
    let use_tray = tray_arg(crate::core::window_control::can_hide(), show);
    let updated = set_exec_tray(&contents, use_tray)
        .ok_or_else(|| format!("в {} нет строки Exec", path.display()))?;
    write_atomic(&path, &updated)
}

/// Нет файла — исторический дефолт «трей»: так автозапуск ведёт себя из коробки.
pub fn uses_tray() -> bool {
    autostart_path()
        .ok()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|contents| uses_tray_in(&contents))
        .unwrap_or(true)
}

pub fn exec_from_file() -> Option<String> {
    let path = autostart_path().ok()?;
    let contents = std::fs::read_to_string(path).ok()?;
    exec_value(&contents).map(str::to_string)
}

fn write_atomic(path: &Path, contents: &str) -> Result<(), String> {
    let tmp = path.with_extension("desktop.tmp");
    std::fs::write(&tmp, contents).map_err(|e| format!("записать {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("переименовать {}: {e}", path.display()))
}

fn exec_value(contents: &str) -> Option<&str> {
    contents
        .lines()
        .find_map(|line| line.trim().strip_prefix("Exec="))
}

/// Меняет только `--tray` в существующей строке Exec, сохраняя путь и остальные строки.
fn set_exec_tray(contents: &str, use_tray: bool) -> Option<String> {
    let mut result = String::new();
    let mut replaced = false;
    for line in contents.lines() {
        if let Some(exec) = line.trim().strip_prefix("Exec=") {
            if !replaced {
                result.push_str(&format!(
                    "Exec={}\n",
                    with_tray_arg(exec, use_tray)
                ));
                replaced = true;
                continue;
            }
        }
        result.push_str(line);
        result.push('\n');
    }
    replaced.then_some(result)
}

fn with_tray_arg(exec: &str, use_tray: bool) -> String {
    let base = exec.trim_end();
    let without = base
        .strip_suffix(" --tray")
        .map(str::trim_end)
        .unwrap_or(base);
    if use_tray {
        format!("{without} --tray")
    } else {
        without.to_string()
    }
}

/// Чистый разбор: `--tray` как отдельный аргумент Exec.
pub fn uses_tray_in(contents: &str) -> bool {
    exec_value(contents)
        .map(|exec| exec.split_whitespace().any(|arg| arg == "--tray"))
        .unwrap_or(true)
}

fn tray_arg(can_hide: bool, show_window: bool) -> bool {
    can_hide && !show_window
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
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yandex Music Native\n\
         Comment=Native Yandex Music client\n\
         {}\n\
         Icon=yamusic\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        exec_line(exe, use_tray)
    )
}

fn exec_line(exe: &Path, use_tray: bool) -> String {
    let args = if use_tray { " --tray" } else { "" };
    format!("Exec={}{}", escape_exec(exe), args)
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

    #[test]
    fn tray_arg_only_when_window_can_be_restored() {
        assert!(tray_arg(true, false));
        assert!(!tray_arg(true, true));
        assert!(!tray_arg(false, false));
        assert!(!tray_arg(false, true));
    }

    #[test]
    fn uses_tray_reads_exec_argument() {
        assert!(uses_tray_in("[Desktop Entry]\nExec=\"/x/y\" --tray\n"));
        assert!(!uses_tray_in("[Desktop Entry]\nExec=\"/x/y\"\n"));
        assert!(uses_tray_in("Type=Application\n")); // нет Exec — безопасный дефолт
    }

    #[test]
    fn exec_line_is_shared_with_entry_contents() {
        let line = exec_line(Path::new("/home/u/yamusic"), true);
        assert_eq!(line, "Exec=\"/home/u/yamusic\" --tray");
        assert!(entry_contents(Path::new("/home/u/yamusic"), true).contains(&line));
    }

    #[test]
    fn show_window_toggle_preserves_exec_path_and_other_lines() {
        let source = "[Desktop Entry]\n\
                      Type=Application\n\
                      Exec=\"/home/u/.local/bin/yamusic\" --tray\n\
                      Icon=yamusic\n";
        let window = set_exec_tray(source, false).unwrap();
        assert!(window.contains("Exec=\"/home/u/.local/bin/yamusic\"\n"));
        assert!(!window.contains("--tray"));
        assert!(window.contains("Icon=yamusic"));

        let tray = set_exec_tray(&window, true).unwrap();
        assert!(tray.contains("Exec=\"/home/u/.local/bin/yamusic\" --tray\n"));
        assert!(tray.contains("Type=Application"));
    }
}
