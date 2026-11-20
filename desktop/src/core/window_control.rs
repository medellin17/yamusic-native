//! Управление окном на Linux: Hyprland IPC и X11-фолбэк.
//!
//! `ViewportCommand::Visible/Focus` на нативном Wayland — no-op (winit 0.30),
//! поэтому показ и скрытие идут через композитор. На Hyprland это
//! `hl.dsp.focus` / `hl.dsp.window.move`; на X11 — обычные viewport-команды.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use eframe::egui;

const HYPR_CLASS: &str = "class:yamusic";
const HYPR_POCKET: &str = "special:yamusic";
const IPC_TIMEOUT: Duration = Duration::from_millis(150);

/// Ожидание показа, пришедшее до регистрации UI-колбэка.
static PENDING_SHOW: AtomicBool = AtomicBool::new(false);

/// Обычный workspace, с которого окно убрали в «карман»: туда и возвращаем.
static LAST_WORKSPACE: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

/// Фокус окна: UI обновляет каждый кадр, hide() принудительно сбрасывает.
/// Уведомления читают это значение, поэтому оно не должно зависеть от кадров.
static FOCUSED: AtomicBool = AtomicBool::new(false);

pub fn set_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::SeqCst);
}

/// На Hyprland спрашиваем композитор: egui на Wayland отдаёт фокус
/// нестабильно (флаг скачет между кадрами). На остальных backend'ах —
/// значение, которое выставил UI.
pub fn is_focused() -> bool {
    if matches!(detect(), Backend::Hyprland(_)) {
        if let Some(focused) = hypr_active_is_ours() {
            return focused;
        }
    }
    FOCUSED.load(Ordering::SeqCst)
}

fn hypr_active_is_ours() -> Option<bool> {
    let own = own_client()?
        .get("address")?
        .as_str()?
        .to_string();
    let response = hypr_request("j/activewindow")?;
    let active: serde_json::Value = serde_json::from_str(&response).ok()?;
    let active = active.get("address")?.as_str()?;
    Some(active == own)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    Hyprland(PathBuf),
    X11,
    Unsupported,
}

pub fn detect() -> Backend {
    detect_from(
        std::env::var("WAYLAND_DISPLAY").ok().filter(|s| !s.is_empty()),
        std::env::var("DISPLAY").ok().filter(|s| !s.is_empty()),
        hypr_socket(),
    )
}

fn detect_from(
    wayland: Option<String>,
    display: Option<String>,
    hypr_socket: Option<PathBuf>,
) -> Backend {
    // WAYLAND_DISPLAY приоритетнее DISPLAY: под XWayland выставлены оба, но
    // X11-ветка на Wayland молча соврёт про успех.
    if wayland.is_some() {
        return match hypr_socket {
            Some(socket) => Backend::Hyprland(socket),
            None => Backend::Unsupported,
        };
    }
    if display.is_some() {
        return Backend::X11;
    }
    Backend::Unsupported
}

pub fn can_hide() -> bool {
    !matches!(detect(), Backend::Unsupported)
}

#[derive(Debug, PartialEq, Eq)]
pub enum CloseAction {
    Hide,
    Quit,
}

/// Скрывать при закрытии можно только если есть куда вернуться: композитор
/// умеет hide и иконка трея действительно зарегистрирована.
pub fn close_action(can_hide: bool, tray_ready: bool, is_playing: bool) -> CloseAction {
    if is_playing && can_hide && tray_ready {
        CloseAction::Hide
    } else {
        CloseAction::Quit
    }
}

/// Показывает и фокусирует окно. `ctx` обязателен только для X11.
pub fn show(ctx: Option<&egui::Context>) -> bool {
    match detect() {
        Backend::Hyprland(_) => {
            let selector = own_selector();
            if is_hidden() {
                let workspace = LAST_WORKSPACE.lock().ok().and_then(|guard| guard.clone());
                if let Some(workspace) = workspace {
                    let _ = hypr_request(&move_command(&workspace, &selector, true));
                }
            }

            let response = hypr_request(&focus_command(&selector));
            let ok = response.as_deref().map(is_ok_response).unwrap_or(false);
            if ok {
                set_focused(true);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            }
            ok
        }
        Backend::X11 => match ctx {
            Some(ctx) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint();
                true
            }
            None => false,
        },
        Backend::Unsupported => false,
    }
}

/// Убирает окно с экрана, не трогая воспроизведение.
pub fn hide(ctx: Option<&egui::Context>) -> bool {
    match detect() {
        Backend::Hyprland(_) => {
            // Запоминаем обычный workspace до переноса в «карман».
            if let Some(workspace) = own_workspace() {
                if workspace != HYPR_POCKET {
                    if let Ok(mut guard) = LAST_WORKSPACE.lock() {
                        *guard = Some(workspace);
                    }
                }
            }
            let hidden = hypr_request(&hide_command(&own_selector()))
                .as_deref()
                .map(is_ok_response)
                .unwrap_or(false);
            if hidden {
                set_focused(false);
            }
            hidden
        }
        Backend::X11 => match ctx {
            Some(ctx) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                set_focused(false);
                true
            }
            None => false,
        },
        Backend::Unsupported => false,
    }
}

/// Клиент Hyprland, принадлежащий текущему процессу (PID, а не класс:
/// класс совпадает у второго запуска и у старой сборки).
fn own_client() -> Option<serde_json::Value> {
    let response = hypr_request("j/clients")?;
    let clients: Vec<serde_json::Value> = serde_json::from_str(&response).ok()?;
    let pid = std::process::id() as i64;
    clients
        .into_iter()
        .find(|client| client.get("pid").and_then(|v| v.as_i64()) == Some(pid))
}

/// Окно текущего процесса уже замаплено композитором.
pub fn own_window_mapped() -> bool {
    own_client().is_some()
}

fn own_workspace() -> Option<String> {
    own_client().and_then(|client| {
        client
            .get("workspace")
            .and_then(|workspace| workspace.get("name"))
            .and_then(|name| name.as_str())
            .map(str::to_string)
    })
}

/// Окно действительно лежит в «кармане». Нужно потому, что `window.move`
/// отвечает `ok` и для ещё не замапленного окна (молча ничего не делает).
pub fn is_hidden() -> bool {
    own_workspace().is_some_and(|workspace| workspace == HYPR_POCKET)
}

/// Вызывается из `PlayerService` (без UI-контекста): если колбэк уже
/// зарегистрирован — показываем, иначе запоминаем и покажем при регистрации.
pub fn request_show(wake: &crate::core::smtc::WakeUi) {
    let guard = wake.lock().unwrap();
    match guard.as_ref() {
        Some(callback) => callback(),
        None => {
            PENDING_SHOW.store(true, Ordering::SeqCst);
        }
    }
}

pub fn take_pending_show() -> bool {
    PENDING_SHOW.swap(false, Ordering::SeqCst)
}

/// Селектор именно своего окна. `class:yamusic` неоднозначен, если запущены
/// два экземпляра (или старая сборка) — тогда команда уводит чужое окно.
fn own_selector() -> String {
    own_client()
        .and_then(|client| {
            client
                .get("address")
                .and_then(|address| address.as_str())
                .map(|address| format!("address:{address}"))
        })
        .unwrap_or_else(|| HYPR_CLASS.to_string())
}

fn focus_command(selector: &str) -> String {
    format!("dispatch hl.dsp.focus({{ window = \"{selector}\" }})")
}

fn hide_command(selector: &str) -> String {
    move_command(HYPR_POCKET, selector, false)
}

fn move_command(workspace: &str, selector: &str, follow: bool) -> String {
    format!(
        "dispatch hl.dsp.window.move({{ workspace = \"{workspace}\", follow = {follow}, window = \"{selector}\" }})"
    )
}

fn is_ok_response(response: &str) -> bool {
    response.trim_start().starts_with("ok")
}

fn hypr_request(command: &str) -> Option<String> {
    let socket = match detect() {
        Backend::Hyprland(socket) => socket,
        _ => return None,
    };

    let mut stream = UnixStream::connect(socket).ok()?;
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    stream.write_all(command.as_bytes()).ok()?;
    // Hyprland отвечает только после EOF: без shutdown запрос получает
    // "unknown request", а с `\n` — тоже.
    stream.shutdown(Shutdown::Write).ok()?;

    let mut buf = [0u8; 512];
    let mut response = String::new();
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => response.push_str(&String::from_utf8_lossy(&buf[..n])),
            Err(_) => break,
        }
    }
    Some(response)
}

fn hypr_socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    let base = runtime.join("hypr");

    if let Ok(signature) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        if !signature.is_empty() {
            let socket = base.join(signature).join(".socket.sock");
            if socket.exists() {
                return Some(socket);
            }
        }
    }

    // Скан нужен при запуске из системы, где переменная не проброшена.
    // Берём только живой инстанс: в каталоге лежит `hyprland.lock` с pid.
    for entry in std::fs::read_dir(&base).ok()?.flatten() {
        let dir = entry.path();
        if !is_live_instance(&dir) {
            continue;
        }
        let socket = dir.join(".socket.sock");
        if socket.exists() {
            return Some(socket);
        }
    }
    None
}

fn is_live_instance(dir: &std::path::Path) -> bool {
    let Ok(lock) = std::fs::read_to_string(dir.join("hyprland.lock")) else {
        return false;
    };
    let pid = lock.lines().next().unwrap_or("").trim();
    if pid.is_empty() {
        return false;
    }
    std::path::Path::new("/proc").join(pid).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn back(socket: Option<&str>) -> Backend {
        detect_from(
            Some("wayland-1".into()),
            None,
            socket.map(PathBuf::from),
        )
    }

    #[test]
    fn hyprland_when_wayland_and_socket() {
        assert!(matches!(back(Some("/run/hypr/x/.socket.sock")), Backend::Hyprland(_)));
    }

    #[test]
    fn wayland_without_socket_is_unsupported() {
        assert_eq!(back(None), Backend::Unsupported);
    }

    #[test]
    fn x11_only_when_no_wayland() {
        assert_eq!(
            detect_from(None, Some(":0".into()), None),
            Backend::X11
        );
    }

    #[test]
    fn both_empty_is_unsupported() {
        assert_eq!(detect_from(None, None, None), Backend::Unsupported);
    }

    #[test]
    fn ok_response_variants() {
        assert!(is_ok_response("ok\n"));
        assert!(is_ok_response("ok"));
        assert!(!is_ok_response("warning: window not found"));
        assert!(!is_ok_response(""));
    }

    #[test]
    fn close_action_requires_tray_and_playback() {
        assert_eq!(close_action(true, true, true), CloseAction::Hide);
        assert_eq!(close_action(true, false, true), CloseAction::Quit);
        assert_eq!(close_action(false, true, true), CloseAction::Quit);
        assert_eq!(close_action(true, true, false), CloseAction::Quit);
        assert_eq!(close_action(false, false, false), CloseAction::Quit);
        assert_eq!(close_action(false, false, true), CloseAction::Quit);
        assert_eq!(close_action(true, false, false), CloseAction::Quit);
        assert_eq!(close_action(false, true, false), CloseAction::Quit);
    }

    #[test]
    fn commands_address_the_player_window() {
        assert!(focus_command("address:0xabc").contains("address:0xabc"));
        let hide = hide_command("address:0xabc");
        assert!(hide.contains("special:yamusic"));
        assert!(hide.contains("follow = false"));
        assert!(hide.contains("window = \"address:0xabc\""));
    }

    #[test]
    fn restore_command_follows_the_window_back() {
        let command = move_command("3", "address:0xabc", true);
        assert!(command.contains("workspace = \"3\""));
        assert!(command.contains("follow = true"));
        assert!(command.contains("window = \"address:0xabc\""));
    }
}
