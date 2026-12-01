#[cfg(target_os = "linux")]
pub mod alloc;
pub mod api;
pub mod auth;
pub mod audio;
pub mod config;
pub mod smtc;
pub mod tray;
pub mod autostart;
#[cfg(unix)]
pub mod instance;
pub mod notifications;
pub mod scrobbler;
#[cfg(target_os = "linux")]
pub mod window_control;
