pub mod app;

use std::sync::mpsc::{Receiver, Sender};
use eframe::egui::Vec2;

use app::HudApp;
use crate::smtc::{SmtcCommand, SmtcEvent};

pub fn run_gui(event_rx: Receiver<SmtcEvent>, cmd_tx: Sender<SmtcCommand>) -> eframe::Result {
    let mut options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("YaMusic HUD")
            .with_inner_size(Vec2::new(380.0, 74.0))
            .with_resizable(false)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_active(true),
        ..Default::default()
    };
    options.multisampling = 0; // Устраняет 1-2 секундную задержку поиска MSAA x4 форматов в OpenGL WGL
    options.depth_buffer = 0;
    options.stencil_buffer = 0;

    eframe::run_native(
        "YaMusic HUD",
        options,
        Box::new(|_cc| Ok(Box::new(HudApp::new(event_rx, cmd_tx)))),
    )
}
