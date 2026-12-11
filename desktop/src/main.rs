#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod core;
pub mod ui;

use std::sync::mpsc::channel;
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

use core::api::YandexApiClient;
use core::audio::{AudioWorker, PlayerCommand, PlayerEvent, PlayerService};
use core::auth;

#[cfg(target_os = "windows")]
fn attach_console() {
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        AttachConsole(u32::MAX);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Строго до создания рантайма: `#[tokio::main]` поднимает воркеры по числу
    // ядер, каждый успевает завести свою арену, и `mallopt` их уже не схлопнет.
    #[cfg(target_os = "linux")]
    {
        crate::core::alloc::tune_arenas();
        crate::core::alloc::spawn_periodic_trim();
    }

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "shell32")]
        extern "system" {
            fn SetCurrentProcessExplicitAppUserModelID(AppID: *const u16) -> i32;
        }
        let app_id: Vec<u16> = "ru.yandex.desktop.music\0".encode_utf16().collect();
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(app_id.as_ptr());
        }
    }

    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--auth-url" {
        #[cfg(target_os = "windows")]
        attach_console();
        println!("URL для получения токена в браузере:");
        println!("{}", auth::get_oauth_authorize_url());
        return Ok(());
    }
    if args.len() > 2 && args[1] == "--set-token" {
        #[cfg(target_os = "windows")]
        attach_console();
        let token = &args[2];
        auth::save_token(token)?;
        core::config::clear_cached_liked_tracks();
        println!(
            "[OK] Токен успешно сохранен в: {}",
            auth::get_token_file_path().display()
        );
        return Ok(());
    }
    if args.len() > 1 && args[1] == "--wave-smoke" {
        #[cfg(target_os = "windows")]
        attach_console();
        run_wave_smoke().await;
        return Ok(());
    }
    if args.len() > 1 && args[1] == "--diagnose" {
        #[cfg(target_os = "windows")]
        attach_console();
        println!("platform: {}", std::env::consts::OS);
        #[cfg(target_os = "linux")]
        {
            println!("window backend: {:?}", core::window_control::detect());
            println!("can hide window: {}", core::window_control::can_hide());
            // В CLI трей не создаётся (process-local READY), поэтому не врём.
            println!("tray ready: n/a (создаётся в GUI)");
            println!(
                "autostart entry: {}",
                core::autostart::exec_from_file().unwrap_or_else(|| "нет".into())
            );
            println!("uses_tray: {}", core::autostart::uses_tray());
        }
        println!("autostart: {}", core::autostart::is_autostart_enabled());
        return Ok(());
    }
    if args.len() > 2 && args[1] == "--set-autostart" {
        #[cfg(target_os = "windows")]
        attach_console();
        let enabled = args[2] == "on";
        core::autostart::set_autostart_enabled(enabled).map_err(|e| format!("автозапуск: {e}"))?;
        println!(
            "[OK] автозапуск {}",
            if enabled {
                "включён"
            } else {
                "выключен"
            }
        );
        return Ok(());
    }
    if args.len() > 2 && args[1] == "--set-autostart-show-window" {
        #[cfg(target_os = "windows")]
        attach_console();
        #[cfg(target_os = "linux")]
        {
            let show = args[2] == "on";
            core::autostart::set_show_window(show).map_err(|e| format!("автозапуск: {e}"))?;
            println!(
                "[OK] окно при автозапуске: {}",
                if show {
                    "показывать"
                } else {
                    "трей"
                }
            );
        }
        #[cfg(not(target_os = "linux"))]
        {
            eprintln!("[ERROR] --set-autostart-show-window доступен только на Linux");
        }
        return Ok(());
    }

    // Single-instance (Unix): второй запуск показывает окно первого и выходит.
    let play_smoke = args.len() > 1 && args[1] == "--play-smoke";
    #[cfg(unix)]
    let instance_guard = {
        let mode = if play_smoke {
            core::instance::LaunchMode::Headless
        } else {
            core::instance::LaunchMode::Gui
        };
        match core::instance::acquire(mode) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) if play_smoke => {
                eprintln!(
                    "[ERROR] YaMusic уже запущен: smoke-режим не может занять аудио и MPRIS."
                );
                std::process::exit(2);
            }
            Ok(None) => {
                println!("[INFO] YaMusic уже запущен — окно первого экземпляра поднято.");
                return Ok(());
            }
            Err(e) => {
                eprintln!("[WARN] single-instance недоступен: {e}");
                None
            }
        }
    };

    // Загрузка сохраненной конфигурации (громкость)
    let config = core::config::load_config();
    let initial_volume = config.volume;

    // Инициализация аудиодвижка (rodio в фоновом потоке) с сохраненной громкостью
    let (audio_cmd_tx, audio_cmd_rx) = channel();
    let (audio_event_tx, audio_event_rx) = unbounded_channel();
    AudioWorker::spawn(audio_cmd_rx, audio_event_tx, initial_volume);

    println!(
        "[OK] Аудиодвижок rodio запущен (громкость: {:.0}%).",
        initial_volume * 100.0
    );

    // Инициализация API клиента: сначала ищем сохраненный токен, затем LevelDB.
    // Фактическую валидацию токена и событие AuthStateChanged выполняет PlayerService.
    let token = auth::get_best_token();
    let initial_authenticated = token.is_some();
    let api_client = token.map(YandexApiClient::new);

    // Запуск PlayerService в Tokio рантайме
    let smtc: core::smtc::SharedSmtc = Default::default();
    let wake_ui: core::smtc::WakeUi = Default::default();
    let tray: core::tray::SharedTray = Default::default();
    let (player_cmd_tx, player_event_rx) = PlayerService::spawn(
        api_client,
        audio_cmd_tx,
        audio_event_rx,
        initial_volume,
        smtc.clone(),
        wake_ui.clone(),
        tray.clone(),
    );

    // Трей поднимается в фоне: при отсутствии SNI-хоста приложение живёт без него.
    #[cfg(target_os = "linux")]
    {
        let cell = tray.clone();
        let cmd_tx = player_cmd_tx.clone();
        let can_hide = core::window_control::can_hide();
        tokio::spawn(async move {
            match core::tray::TrayService::new(cmd_tx, can_hide).await {
                Ok(service) => {
                    *cell.lock().await = Some(service);
                }
                Err(e) => eprintln!("[WARN] трей не создан: {e}"),
            }
        });
    }

    // Приёмник второго запуска: сокет поднимается после сервиса, но до UI.
    #[cfg(unix)]
    if let Some(guard) = instance_guard.as_ref() {
        if let Err(e) = core::instance::serve(guard, player_cmd_tx.clone()) {
            eprintln!("[WARN] single-instance: {e}");
        }
    }

    // Восстанавливаем последний прослушанный трек и контекст очереди из конфигурации (на паузе)
    if let Some(mut last_track) = config.last_track {
        if !last_track.is_explicit() {
            let cache_path = core::config::get_liked_tracks_cache_path();
            if let Ok(data) = std::fs::read_to_string(&cache_path) {
                if let Ok(liked) = serde_json::from_str::<Vec<core::api::models::Track>>(&data) {
                    let last_id = last_track.id_string();
                    if let Some(found) = liked.iter().find(|t| t.id_string() == last_id) {
                        last_track.explicit = found.explicit;
                        last_track.content_warning = found.content_warning.clone();
                        last_track.disclaimers = found.disclaimers.clone();
                    }
                }
            }
        }
        let pos = Duration::from_secs_f64(config.last_position_secs.unwrap_or(0.0).max(0.0));
        let _ = player_cmd_tx.send(PlayerCommand::RestoreSavedState {
            track: last_track,
            position: pos,
            playlist_tracks: config.last_playlist_tracks,
        });
    }

    // CLI Smoke тест воспроизведения
    if play_smoke {
        #[cfg(target_os = "windows")]
        attach_console();
        run_play_smoke(player_cmd_tx, player_event_rx).await;
        return Ok(());
    }

    // Без токена окно должно быть видимым, иначе onboarding не покажется.
    // Скрытый старт — только там, где окно реально можно вернуть.
    #[cfg(target_os = "windows")]
    let tray_capable = true;
    #[cfg(target_os = "linux")]
    let tray_capable = core::window_control::can_hide();
    #[cfg(not(any(windows, target_os = "linux")))]
    let tray_capable = false;

    let start_in_tray = tray_capable
        && initial_authenticated
        && args.iter().any(|a| a == "--tray" || a == "--minimized");

    // Запуск GUI приложения eframe/egui
    ui::run_desktop_app(
        player_cmd_tx,
        player_event_rx,
        initial_volume,
        start_in_tray,
        initial_authenticated,
        smtc,
        wake_ui,
    )?;
    Ok(())
}

async fn run_wave_smoke() {
    println!("--- Тестирование Моей Волны через API ---");
    if let Some(token) = auth::get_best_token() {
        let masked = if token.len() > 10 {
            format!("{}...{}", &token[..5], &token[token.len() - 4..])
        } else {
            "***".to_string()
        };
        println!("[OK] Используется токен: {}", masked);
        let client = YandexApiClient::new(token);
        match client.get_wave_tracks(None).await {
            Ok(wave) => {
                println!("[OK] Получена пачка треков: {} шт.", wave.sequence.len());
                for (i, item) in wave.sequence.iter().take(3).enumerate() {
                    if let Some(track) = &item.track {
                        println!("     {}. {} - {}", i + 1, track.title, track.artist_names());
                        if let Ok(url) = client.get_stream_url(&track.id_string()).await {
                            println!(
                                "        Прямой аудиопоток (MP3): {}... (подписан)",
                                &url[..40]
                            );
                        }
                    }
                }
            }
            Err(e) => {
                println!("[ERROR] Не удалось получить треки Моей Волны: {e}");
            }
        }
    } else {
        println!("[ERROR] Токен не найден.");
    }
}

async fn run_play_smoke(
    cmd_tx: tokio::sync::mpsc::UnboundedSender<PlayerCommand>,
    mut event_rx: tokio::sync::mpsc::UnboundedReceiver<PlayerEvent>,
) {
    println!("\n--- Тестирование воспроизведения Моей Волны (Headless Audio Core) ---");
    println!("1. Запуск «Моей Волны» (PlayerCommand::PlayWave)...");
    let _ = cmd_tx.send(PlayerCommand::PlayWave);

    let start_wait = std::time::Instant::now();
    let mut started = false;

    while start_wait.elapsed() < Duration::from_secs(25) {
        if let Ok(event) = tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await {
            if let Some(event) = event {
                match event {
                    PlayerEvent::StatusChanged(msg) => {
                        println!("   [STATUS] {}", msg);
                    }
                    PlayerEvent::TrackStarted { track, duration } => {
                        println!(
                            "   [PLAYING] {} — {} ({:.1}s)",
                            track.title,
                            track.artist_names(),
                            duration.as_secs_f32()
                        );
                        started = true;
                        break;
                    }
                    PlayerEvent::Error(err) => {
                        println!("   [ERROR] {}", err);
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    if !started {
        println!("[FAIL] Таймаут ожидания старта трека.");
        return;
    }

    println!("2. Трек успешно играет в WASAPI! Слушаем 3 секунды...");
    tokio::time::sleep(Duration::from_secs(3)).await;

    println!("3. Проверка переключения: отправка PlayerCommand::NextTrack...");
    let _ = cmd_tx.send(PlayerCommand::NextTrack);

    let mut next_started = false;
    let next_wait = std::time::Instant::now();
    while next_wait.elapsed() < Duration::from_secs(25) {
        if let Ok(event) = tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await {
            if let Some(event) = event {
                match event {
                    PlayerEvent::StatusChanged(msg) => {
                        println!("   [STATUS] {}", msg);
                    }
                    PlayerEvent::TrackStarted { track, duration } => {
                        println!(
                            "   [PLAYING NEXT] {} — {} ({:.1}s)",
                            track.title,
                            track.artist_names(),
                            duration.as_secs_f32()
                        );
                        next_started = true;
                        break;
                    }
                    PlayerEvent::Error(err) => {
                        println!("   [ERROR] {}", err);
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    if next_started {
        println!("4. Второй трек успешно заиграл! Слушаем 2 секунды...");
        tokio::time::sleep(Duration::from_secs(2)).await;
        let _ = cmd_tx.send(PlayerCommand::Pause);
        println!("\n[SUCCESS] Дымовой тест автономного аудиодвижка Моей Волны ПРОЙДЕН на 100%!");
    } else {
        println!("[FAIL] Не удалось переключить трек.");
    }
}
