use std::sync::mpsc::{Receiver, Sender};
use std::thread;
use std::time::Duration;

use super::engine::SmtcEngine;
use super::{SmtcCommand, SmtcEvent, TrackInfo};

pub struct SmtcWorker;

impl SmtcWorker {
    pub fn start(event_tx: Sender<SmtcEvent>, cmd_rx: Receiver<SmtcCommand>) {
        thread::spawn(move || {
            let engine = match SmtcEngine::new() {
                Ok(e) => e,
                Err(_) => {
                    let _ = event_tx.send(SmtcEvent::SessionLost);
                    return;
                }
            };

            let mut last_track: Option<TrackInfo> = None;
            let mut had_session = false;

            loop {
                // 1. Проверяем поступившие команды из UI
                while let Ok(cmd) = cmd_rx.try_recv() {
                    if let Ok(Some(session)) = engine.find_session() {
                        let _ = engine.send_command(&session, cmd);
                        // Небольшая задержка перед чтением обновленного состояния
                        thread::sleep(Duration::from_millis(50));
                    }
                }

                // 2. Ищем сессию
                match engine.find_session() {
                    Ok(Some(session)) => {
                        if !had_session {
                            let aumid = engine.get_session_aumid(&session);
                            let _ = event_tx.send(SmtcEvent::SessionFound(aumid));
                            had_session = true;
                        }

                        if let Ok(track) = engine.read_track_info(&session) {
                            let changed = match &last_track {
                                None => true,
                                Some(prev) => {
                                    prev.title != track.title
                                        || prev.artist != track.artist
                                        || prev.is_playing != track.is_playing
                                        || prev.album != track.album
                                }
                            };

                            if changed {
                                last_track = Some(track.clone());
                                let _ = event_tx.send(SmtcEvent::TrackChanged(track));
                            }
                        }
                    }
                    _ => {
                        if had_session {
                            let _ = event_tx.send(SmtcEvent::SessionLost);
                            had_session = false;
                            last_track = None;
                        }
                    }
                }

                thread::sleep(Duration::from_millis(250));
            }
        });
    }
}
