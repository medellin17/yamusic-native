#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
pub mod auth;
#[cfg(windows)]
mod smtc;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
use smtc::worker::SmtcWorker;
#[cfg(windows)]
use std::sync::mpsc::channel;

#[cfg(windows)]
fn attach_console() {
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        // Присоединяемся к консоли родительского процесса (-1 = ATTACH_PARENT_PROCESS)
        AttachConsole(u32::MAX);
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--cli" {
        attach_console();
        run_cli_smoke();
        return Ok(());
    }
    if args.len() > 1 && args[1] == "--token" {
        attach_console();
        run_token_check();
        return Ok(());
    }

    println!("=== Запуск YaMusic Always-On-Display HUD ===");
    let (event_tx, event_rx) = channel();
    let (cmd_tx, cmd_rx) = channel();

    // Запускаем фоновый поток WinRT SMTC
    SmtcWorker::start(event_tx, cmd_rx);

    // Запускаем GUI в основном потоке
    ui::run_gui(event_rx, cmd_tx)?;
    Ok(())
}

#[cfg(windows)]
fn run_token_check() {
    println!("=== YaMusic HUD: Auth Token Extractor ===");
    if let Some(dir) = auth::get_leveldb_dir() {
        println!("[OK] Путь к LevelDB: {}", dir.display());
        if let Some(token) = auth::extract_token() {
            println!("[OK] Авторизация найдена!");
            println!("     Источник: {}", token.source_file);
            println!("     Токен:    {}", token.masked());
            println!("     Длина:    {} символов", token.token.len());
        } else {
            println!("[WARN] Файлы LevelDB найдены, но активный OAuth токен не обнаружен.");
        }
    } else {
        println!("[ERROR] Каталог LevelDB Яндекс Музыки не найден в %APPDATA%.");
    }
}

#[cfg(windows)]
fn run_cli_smoke() {
    println!("=== YaMusic HUD: CLI Smoke Test ===");
    if let Ok(engine) = smtc::engine::SmtcEngine::new() {
        if let Ok(Some(session)) = engine.find_session() {
            let aumid = engine.get_session_aumid(&session);
            println!("[OK] Найдена сессия: {}", aumid);
            if let Ok(track) = engine.read_track_info(&session) {
                println!("🎵 Трек:   {} - {}", track.title, track.artist);
                println!(
                    "▶️ Статус: {}",
                    if track.is_playing {
                        "Playing"
                    } else {
                        "Paused"
                    }
                );
                println!(
                    "🖼️ Обложка: {} байт",
                    track.thumbnail_bytes.map(|b| b.len()).unwrap_or(0)
                );
            }
        } else {
            println!("[INFO] Сессия не найдена.");
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!(
        "yamusic-hud is designed for Windows (WinRT Media Control). Use yamusic-desktop on Linux."
    );
}
