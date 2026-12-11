#[cfg(target_os = "linux")]
pub mod alloc;
pub mod api;
pub mod audio;
pub mod auth;
pub mod autostart;
pub mod config;
#[cfg(unix)]
pub mod instance;
pub mod notifications;
pub mod scrobbler;
pub mod smtc;
pub mod tray;
#[cfg(target_os = "linux")]
pub mod window_control;
