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
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui;

const HYPR_POCKET: &str = "special:yamusic";
const IPC_TIMEOUT: Duration = Duration::from_millis(150);

/// Ожидание показа, пришедшее до регистрации UI-колбэка.
static PENDING_SHOW: AtomicBool = AtomicBool::new(false);

/// `pending_start_hide` живёт в UI и не виден из tokio: `show()` ставит токен,
/// `update()` снимает флаг, иначе кадр после показа снова спрячет окно.
static PENDING_START_HIDE_CANCEL: AtomicBool = AtomicBool::new(false);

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
        Backend::Hyprland(_) => show_hyprland(ctx),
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

fn show_hyprland(ctx: Option<&egui::Context>) -> bool {
    let Some(selector) = hud_selector() else {
        return false;
    };
    let Some(address) = selector_address(&selector).map(str::to_string) else {
        return false;
    };

    // Держим мьютекс на весь показ: иначе enter_hud с UI-потока может
    // вклиниться между exit_hud и переносом окна (R-a).
    let mut hud_state = lock_hud_state();
    if hud_state.live {
        exit_hud_locked(&mut hud_state, &selector);
    }

    let Some(snapshot) = own_snapshot() else {
        return false;
    };
    if snapshot.address != address {
        return false;
    }

    if is_special_name(&snapshot.workspace) {
        let monitors = hypr_json("j/monitors");
        let workspaces = hypr_json("j/workspaces");
        let active = monitors
            .as_ref()
            .and_then(|value| monitor_active_workspace_from(value, snapshot.monitor));
        let known = workspaces
            .as_ref()
            .map(|value| workspaces_on_monitor_from(value, snapshot.monitor))
            .unwrap_or_default();
        let last = LAST_WORKSPACE.lock().ok().and_then(|guard| guard.clone());
        let Some(target) = restore_target(last.as_deref(), active.as_deref(), &known) else {
            eprintln!(
                "[WARN] показать окно: на мониторе {} нет обычного workspace",
                snapshot.monitor
            );
            return false;
        };

        let _ = hypr_request(&move_command(&target, &selector, true));
        if wait_for_workspace(&address, |workspace| !is_special_name(workspace)).is_none() {
            eprintln!(
                "[WARN] показать окно: перенос из {} не подтверждён",
                snapshot.workspace
            );
            return false;
        }
    }

    let response = hypr_request(&focus_command(&selector));
    let ok = response.as_deref().map(is_ok_response).unwrap_or(false);
    if ok {
        set_focused(true);
        // Иначе кадр после show() увидит непустой pending_start_hide и спрячет окно.
        PENDING_START_HIDE_CANCEL.store(true, Ordering::SeqCst);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
    ok
}

/// Убирает окно с экрана, не трогая воспроизведение.
pub fn hide(ctx: Option<&egui::Context>) -> bool {
    match detect() {
        Backend::Hyprland(_) => hide_hyprland(),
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

fn hide_hyprland() -> bool {
    let Some(selector) = hud_selector() else {
        return false;
    };
    let Some(address) = selector_address(&selector).map(str::to_string) else {
        return false;
    };

    let mut hud_state = lock_hud_state();
    if hud_state.live {
        exit_hud_locked(&mut hud_state, &selector);
    }

    // Запоминаем только обычный workspace: special-карман точкой возврата не бывает.
    if let Some(workspace) = own_workspace() {
        if let Some(remember) = workspace_to_remember(Some(&workspace)) {
            if let Ok(mut guard) = LAST_WORKSPACE.lock() {
                *guard = Some(remember);
            }
        }
    }

    let _ = hypr_request(&hide_command(&selector));
    let hidden = wait_for_workspace(&address, |workspace| workspace == HYPR_POCKET).is_some();
    if hidden {
        set_focused(false);
    }
    hidden
}

fn is_special_name(workspace: &str) -> bool {
    workspace.starts_with("special:")
}

fn workspace_to_remember(current: Option<&str>) -> Option<String> {
    current
        .filter(|workspace| !is_special_name(workspace))
        .map(str::to_string)
}

/// Только существующий обычный workspace; ничего не выдумываем (F5).
fn restore_target(
    last: Option<&str>,
    active_on_window_monitor: Option<&str>,
    known: &[String],
) -> Option<String> {
    let valid = |workspace: &str| {
        !is_special_name(workspace) && known.iter().any(|known| known == workspace)
    };
    last.filter(|workspace| valid(workspace))
        .or_else(|| active_on_window_monitor.filter(|workspace| valid(workspace)))
        .or_else(|| known.first().map(String::as_str))
        .map(str::to_string)
}

fn monitor_active_workspace_from(
    monitors: &serde_json::Value,
    monitor_id: i64,
) -> Option<String> {
    monitors
        .as_array()?
        .iter()
        .find(|monitor| {
            monitor.get("id").and_then(|value| value.as_i64()) == Some(monitor_id)
        })
        .and_then(|monitor| monitor.get("activeWorkspace")?.get("name")?.as_str())
        .map(str::to_string)
}

fn workspaces_on_monitor_from(
    workspaces: &serde_json::Value,
    monitor_id: i64,
) -> Vec<String> {
    workspaces
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|workspace| {
                    if workspace.get("monitorID").and_then(|value| value.as_i64())
                        != Some(monitor_id)
                    {
                        return None;
                    }
                    let name = workspace.get("name")?.as_str()?;
                    (!is_special_name(name)).then(|| name.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

fn hypr_json(command: &str) -> Option<serde_json::Value> {
    serde_json::from_str(&hypr_request(command)?).ok()
}

/// Композитор обновляет состояние синхронно, но чтение может обогнать
/// обработку команды: 3 попытки по 50 мс вместо ложного провала.
fn wait_for_workspace<F>(address: &str, predicate: F) -> Option<WindowSnapshot>
where
    F: Fn(&str) -> bool,
{
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(snapshot) = own_snapshot() {
            if snapshot.address == address && predicate(&snapshot.workspace) {
                return Some(snapshot);
            }
        }
    }
    None
}

/// Размер капсулы HUD.
const HUD_SIZE: (i64, i64) = (380, 74);

/// HUD на Hyprland. `detect()` делает I/O (read_dir при отсутствии env),
/// поэтому результат кешируется на процесс, а не пересчитывается каждый кадр.
pub fn hud_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| matches!(detect(), Backend::Hyprland(_)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowSnapshot {
    address: String,
    workspace: String,
    monitor: i64,
    size: (i64, i64),
    floating: bool,
}

fn snapshot_from(client: &serde_json::Value) -> Option<WindowSnapshot> {
    let address = client.get("address")?.as_str()?.to_string();
    let workspace = client
        .get("workspace")?
        .get("name")?
        .as_str()?
        .to_string();
    let monitor = client.get("monitor")?.as_i64()?;
    let size = client.get("size")?.as_array()?;
    let width = size.first()?.as_i64()?;
    let height = size.get(1)?.as_i64()?;
    Some(WindowSnapshot {
        address,
        workspace,
        monitor,
        size: (width, height),
        floating: client
            .get("floating")
            .and_then(|value| value.as_bool())
            .unwrap_or(false),
    })
}

fn own_snapshot() -> Option<WindowSnapshot> {
    snapshot_from(&own_client()?)
}

/// `None` — окно ещё не замаплено. `class:` не используем: он уводит
/// чужой экземпляр или старую сборку.
pub fn hud_selector() -> Option<String> {
    own_snapshot().map(|snapshot| format!("address:{}", snapshot.address))
}

fn selector_address(selector: &str) -> Option<&str> {
    selector.strip_prefix("address:")
}

#[derive(Default, Clone, Copy)]
struct HudApplied {
    float_on: bool,
    border: bool,
    rounding: bool,
    no_shadow: bool,
    resized: bool,
}

impl HudApplied {
    fn mark(&mut self, step: usize) {
        match step {
            0 => self.float_on = true,
            1 => self.border = true,
            2 => self.rounding = true,
            3 => self.no_shadow = true,
            4 => self.resized = true,
            // center/alter_zorder откатывать нечем и не нужно.
            _ => {}
        }
    }
}

fn set_prop_command(prop: &str, value: &str, selector: &str) -> String {
    // value — строка: `set_prop` требует string, `value=0` упадёт на типе.
    format!(
        "dispatch hl.dsp.window.set_prop({{ prop = \"{prop}\", value = \"{value}\", window = \"{selector}\" }})"
    )
}

fn resize_command(width: i64, height: i64, selector: &str) -> String {
    format!(
        "dispatch hl.dsp.window.resize({{ x = {width}, y = {height}, relative = false, window = \"{selector}\" }})"
    )
}

fn float_command(action: &str, selector: &str) -> String {
    format!(
        "dispatch hl.dsp.window.float({{ action = \"{action}\", window = \"{selector}\" }})"
    )
}

/// Порядок обязателен: `center` до `float on` → "No floating window found".
fn hud_enter_commands(selector: &str) -> Vec<String> {
    vec![
        float_command("on", selector),
        set_prop_command("border_size", "0", selector),
        set_prop_command("rounding", "0", selector),
        set_prop_command("no_shadow", "1", selector),
        resize_command(HUD_SIZE.0, HUD_SIZE.1, selector),
        format!("dispatch hl.dsp.window.center({{ window = \"{selector}\" }})"),
        format!(
            "dispatch hl.dsp.window.alter_zorder({{ mode = \"top\", window = \"{selector}\" }})"
        ),
    ]
}

/// Свойства снимаются ДО `float off`; размер возвращается тоже до него.
/// `"unset"` — литерал, который понимает `parsePropTrivial`;
/// `max_size unset` не использовать (другой путь парсинга).
fn hud_exit_commands(selector: &str, restore_size: Option<(i64, i64)>) -> Vec<String> {
    let mut commands = vec![
        set_prop_command("border_size", "unset", selector),
        set_prop_command("rounding", "unset", selector),
        set_prop_command("no_shadow", "unset", selector),
    ];
    if let Some((width, height)) = restore_size {
        commands.push(resize_command(width, height, selector));
    }
    commands.push(float_command("off", selector));
    commands
}

/// Откат только применённых шагов: ранний fail не снимает чужие свойства.
fn hud_rollback_commands(
    selector: &str,
    applied: HudApplied,
    previous_size: (i64, i64),
) -> Vec<String> {
    let mut commands = Vec::new();
    if applied.border {
        commands.push(set_prop_command("border_size", "unset", selector));
    }
    if applied.rounding {
        commands.push(set_prop_command("rounding", "unset", selector));
    }
    if applied.no_shadow {
        commands.push(set_prop_command("no_shadow", "unset", selector));
    }
    if applied.resized {
        commands.push(resize_command(
            previous_size.0,
            previous_size.1,
            selector,
        ));
    }
    if applied.float_on {
        commands.push(float_command("off", selector));
    }
    commands
}

#[derive(Default)]
struct HudState {
    /// HUD-свойства реально применены и ещё не сняты.
    live: bool,
    /// Размер окна до входа в HUD — для выхода и отката.
    previous_size: Option<(i64, i64)>,
}

static HUD_STATE: LazyLock<Mutex<HudState>> = LazyLock::new(|| Mutex::new(HudState::default()));

/// `exit_hud` мог случиться вне UI-потока: `update()` обязан вернуть Full.
static HUD_MODE_RESET: AtomicBool = AtomicBool::new(false);

fn lock_hud_state() -> std::sync::MutexGuard<'static, HudState> {
    HUD_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn hud_props_live() -> bool {
    lock_hud_state().live
}

pub fn take_hud_mode_reset() -> bool {
    HUD_MODE_RESET.swap(false, Ordering::SeqCst)
}

fn run_hud_command(command: &str) -> bool {
    hypr_request(command)
        .as_deref()
        .map(is_ok_response)
        .unwrap_or(false)
}

/// Best-effort: откат не должен останавливаться на первой ошибке.
fn run_all(commands: &[String]) -> bool {
    let mut ok = true;
    for command in commands {
        ok &= run_hud_command(command);
    }
    ok
}

/// Тестовый крючок: ломает конкретный шаг, чтобы проверить откат размера.
fn hud_force_fail_step() -> Option<usize> {
    match std::env::var("YAMUSIC_HUD_FORCE_FAIL_AT").ok()?.as_str() {
        "float" => Some(0),
        "border" => Some(1),
        "rounding" => Some(2),
        "no_shadow" => Some(3),
        "resize" => Some(4),
        "center" => Some(5),
        "zorder" => Some(6),
        _ => None,
    }
}

/// true — капсула реально применена; false — вызывающая сторона остаётся в Full.
pub fn enter_hud(selector: &str) -> bool {
    let mut state = lock_hud_state();
    if state.live {
        return true;
    }

    // Селектор и размер берём из одного снимка: окно могло исчезнуть между вызовами.
    let Some(before) = own_snapshot() else {
        return false;
    };
    if selector_address(selector) != Some(before.address.as_str()) {
        return false;
    }

    let previous_size = before.size;
    let force_fail = hud_force_fail_step();
    let mut applied = HudApplied::default();
    for (step, command) in hud_enter_commands(selector).iter().enumerate() {
        if force_fail == Some(step) || !run_hud_command(command) {
            // N2: откат возвращает и размер, иначе Hyprland запомнит 380x74
            // как floating-размер и следующий float откроется капсулой.
            let _ = run_all(&hud_rollback_commands(selector, applied, previous_size));
            return false;
        }
        applied.mark(step);
    }

    // N1: при битом селекторе команды молча отвечают ok. Проверяем состояние.
    let Some(after) = own_snapshot() else {
        let _ = run_all(&hud_rollback_commands(selector, applied, previous_size));
        return false;
    };
    if after.address != before.address || !after.floating || after.size != HUD_SIZE {
        let _ = run_all(&hud_rollback_commands(selector, applied, previous_size));
        return false;
    }

    state.live = true;
    state.previous_size = Some(previous_size);
    HUD_MODE_RESET.store(false, Ordering::SeqCst); // UI сам выставит Hud
    true
}

fn exit_hud_locked(state: &mut HudState, selector: &str) -> bool {
    if !state.live {
        // R-c: не снимаем чужие/ручные свойства, если HUD их не ставил.
        return false;
    }
    let ok = run_all(&hud_exit_commands(selector, state.previous_size));
    // Окно исчезло — снимать нечего; иначе подтверждаем, что float off сработал.
    let confirmed = own_snapshot()
        .map(|snapshot| !snapshot.floating)
        .unwrap_or(true);
    state.live = false;
    state.previous_size = None;
    HUD_MODE_RESET.store(true, Ordering::SeqCst);
    ok && confirmed
}

pub fn exit_hud(selector: &str) -> bool {
    let mut state = lock_hud_state();
    exit_hud_locked(&mut state, selector)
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

pub fn take_start_hide_cancel() -> bool {
    PENDING_START_HIDE_CANCEL.swap(false, Ordering::SeqCst)
}

fn focus_command(selector: &str) -> String {
    format!("dispatch hl.dsp.focus({{ window = \"{selector}\" }})")
}

fn hide_command(selector: &str) -> String {
    move_command(HYPR_POCKET, selector, false)
}

fn move_command(workspace: &str, selector: &str, follow: bool) -> String {
    // Имя workspace приходит из композитора (пользователь может его переименовать):
    // экранируем, чтобы кавычка в имени не ломала Lua-вызов.
    let workspace = workspace.replace('\\', "\\\\").replace('"', "\\\"");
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

    #[test]
    fn move_command_escapes_workspace_quotes() {
        let command = move_command("a\"b", "address:0xabc", false);
        assert!(command.contains("workspace = \"a\\\"b\""));
    }

    #[test]
    fn selector_is_address_only() {
        assert_eq!(selector_address("address:0xabc"), Some("0xabc"));
        assert_eq!(selector_address("class:yamusic"), None);
    }

    #[test]
    fn snapshot_parses_hyprland_client() {
        let client = serde_json::json!({
            "address": "0xabc",
            "workspace": {"name": "3"},
            "monitor": 0,
            "size": [1261, 1390],
            "floating": false
        });
        assert_eq!(
            snapshot_from(&client),
            Some(WindowSnapshot {
                address: "0xabc".into(),
                workspace: "3".into(),
                monitor: 0,
                size: (1261, 1390),
                floating: false,
            })
        );
    }

    #[test]
    fn snapshot_rejects_incomplete_client() {
        let client = serde_json::json!({"address": "0xabc"});
        assert_eq!(snapshot_from(&client), None);
    }

    #[test]
    fn enter_commands_apply_float_and_props_before_geometry() {
        let commands = hud_enter_commands("address:0xabc");
        assert_eq!(commands.len(), 7);
        assert!(commands[0].contains("float"));
        assert!(commands[0].contains("action = \"on\""));
        assert!(commands[1].contains("prop = \"border_size\""));
        assert!(commands[1].contains("value = \"0\""));
        assert!(commands[2].contains("rounding"));
        assert!(commands[3].contains("no_shadow"));
        assert!(commands[4].contains("x = 380"));
        assert!(commands[4].contains("y = 74"));
        assert!(commands[5].contains("center"));
        assert!(commands[6].contains("alter_zorder"));
        assert!(commands.iter().all(|cmd| cmd.contains("address:0xabc")));
    }

    #[test]
    fn exit_commands_unset_before_unfloat_and_restore_size() {
        let commands = hud_exit_commands("address:0xabc", Some((900, 600)));
        assert_eq!(commands.len(), 5);
        assert!(commands[0].contains("border_size"));
        assert!(commands[0].contains("value = \"unset\""));
        assert!(commands[1].contains("rounding"));
        assert!(commands[2].contains("no_shadow"));
        assert!(commands[3].contains("x = 900"));
        assert!(commands[3].contains("y = 600"));
        assert!(commands[4].contains("action = \"off\""));
    }

    #[test]
    fn rollback_only_touches_applied_steps() {
        let applied = HudApplied {
            float_on: true,
            border: true,
            ..Default::default()
        };
        let commands = hud_rollback_commands("address:0xabc", applied, (900, 600));
        assert_eq!(commands.len(), 2);
        assert!(commands[0].contains("border_size"));
        assert!(commands[0].contains("unset"));
        assert!(commands[1].contains("action = \"off\""));

        let resized = HudApplied {
            float_on: true,
            resized: true,
            ..Default::default()
        };
        let commands = hud_rollback_commands("address:0xabc", resized, (900, 600));
        assert_eq!(commands.len(), 2);
        assert!(commands[0].contains("x = 900"));
        assert!(commands[1].contains("action = \"off\""));

        assert!(hud_rollback_commands("address:0xabc", HudApplied::default(), (1, 1)).is_empty());
    }

    #[test]
    fn special_names_are_never_remembered() {
        assert!(is_special_name("special:scratchpad"));
        assert!(!is_special_name("3"));
        assert_eq!(workspace_to_remember(Some("special:scratchpad")), None);
        assert_eq!(workspace_to_remember(Some("3")), Some("3".to_string()));
        assert_eq!(workspace_to_remember(None), None);
    }

    #[test]
    fn restore_target_requires_known_workspace() {
        let known = vec!["3".to_string(), "5".to_string()];
        assert_eq!(
            restore_target(Some("3"), Some("5"), &known),
            Some("3".to_string())
        );
        assert_eq!(
            restore_target(None, Some("5"), &known),
            Some("5".to_string())
        );
        assert_eq!(
            restore_target(None, None, &["3".to_string()]),
            Some("3".to_string())
        );
        assert_eq!(restore_target(None, None, &[]), None);
        assert_eq!(
            restore_target(Some("special:x"), Some("5"), &known),
            Some("5".to_string())
        );
        assert_eq!(restore_target(Some("9"), Some("special:y"), &[]), None);
    }

    #[test]
    fn monitor_join_uses_client_monitor_id() {
        let monitors = serde_json::json!([
            {"id": 0, "activeWorkspace": {"name": "2"}},
            {"id": 1, "activeWorkspace": {"name": "special:x"}}
        ]);
        assert_eq!(
            monitor_active_workspace_from(&monitors, 0),
            Some("2".to_string())
        );
        assert_eq!(monitor_active_workspace_from(&monitors, 9), None);

        let workspaces = serde_json::json!([
            {"name": "2", "monitorID": 0},
            {"name": "special:scratchpad", "monitorID": 0},
            {"name": "5", "monitorID": 1}
        ]);
        assert_eq!(
            workspaces_on_monitor_from(&workspaces, 0),
            vec!["2".to_string()]
        );
        assert!(workspaces_on_monitor_from(&workspaces, 9).is_empty());
    }
}
