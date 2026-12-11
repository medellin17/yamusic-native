//! SNI-трей для Linux через `ksni 0.3.7` (zbus 5, pure Rust).
//!
//! Готовность трея отслеживается отдельно от результата `spawn`: при
//! `assume_sni_available(true)` отсутствие watcher'а не является ошибкой,
//! поэтому `ready` — единственный достоверный признак «иконка есть».

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ksni::menu::StandardItem;
use ksni::{Handle, Icon, MenuItem, ToolTip, Tray, TrayMethods};
use tokio::sync::mpsc::UnboundedSender;

use crate::core::audio::PlayerCommand;
use crate::core::window_control::{self, Backend};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const UPDATE_TIMEOUT: Duration = Duration::from_millis(200);

/// Глобальный признак «иконка есть»: его читают close-to-tray и `--tray`.
static READY: AtomicBool = AtomicBool::new(false);

pub fn is_ready() -> bool {
    READY.load(Ordering::SeqCst)
}

#[derive(Clone, Default)]
pub struct TrayState {
    pub title: String,
    pub artist: String,
    pub is_playing: bool,
}

pub type SharedTray = Arc<tokio::sync::Mutex<Option<TrayService>>>;

pub struct TrayService {
    handle: Handle<YaTray>,
    ready: Arc<AtomicBool>,
}

pub struct YaTray {
    cmd_tx: UnboundedSender<PlayerCommand>,
    state: TrayState,
    ready: Arc<AtomicBool>,
    can_hide: bool,
}

impl TrayService {
    pub async fn new(
        cmd_tx: UnboundedSender<PlayerCommand>,
        can_hide: bool,
    ) -> Result<Self, String> {
        let present = watcher_present().await;
        let ready = Arc::new(AtomicBool::new(present));
        let tray = YaTray {
            cmd_tx,
            state: TrayState::default(),
            ready: ready.clone(),
            can_hide,
        };

        let handle = tray
            .assume_sni_available(true)
            .spawn()
            .await
            .map_err(|e| format!("ksni: {e}"))?;
        // Публикуем готовность только после успешного spawn: иначе close-to-tray
        // спрячет окно без иконки.
        READY.store(present, Ordering::SeqCst);

        if present {
            eprintln!("[OK] трей зарегистрирован (SNI watcher найден)");
        } else {
            eprintln!("[WARN] SNI-хост не найден — ждём регистрации");
        }
        // Цикл нужен и при готовом трее: после рестарта хоста READY должен
        // восстановиться сам, а не только по watcher_online.
        watch_for_watcher(ready.clone());

        Ok(Self { handle, ready })
    }

    pub fn ready(&self) -> Arc<AtomicBool> {
        self.ready.clone()
    }

    pub async fn update_state(&self, state: TrayState) {
        let _ = tokio::time::timeout(
            UPDATE_TIMEOUT,
            self.handle.update(move |tray| {
                tray.state = state;
            }),
        )
        .await;
    }
}

impl Tray for YaTray {
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "yamusic".into()
    }

    fn title(&self) -> String {
        "YaMusic".into()
    }

    fn icon_name(&self) -> String {
        "yamusic".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![icon()]
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn tool_tip(&self) -> ToolTip {
        let description = match (self.state.title.is_empty(), self.state.artist.is_empty()) {
            (true, _) => "Яндекс Музыка".to_string(),
            (false, true) => self.state.title.clone(),
            (false, false) => format!("{} — {}", self.state.title, self.state.artist),
        };
        ToolTip {
            title: "YaMusic".into(),
            description,
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.cmd_tx.send(PlayerCommand::RaiseWindow);
    }

    fn watcher_online(&self) {
        if !self.ready.swap(true, Ordering::SeqCst) {
            eprintln!("[OK] трей перерегистрирован (SNI-хост снова доступен)");
        }
        READY.store(true, Ordering::SeqCst);
    }

    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        if self.ready.swap(false, Ordering::SeqCst) {
            eprintln!("[WARN] трей отключился (SNI-хост недоступен)");
        }
        READY.store(false, Ordering::SeqCst);
        true
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let play_label = if self.state.is_playing {
            "Пауза"
        } else {
            "Играть"
        };
        let hide_is_useful =
            self.can_hide && matches!(window_control::detect(), Backend::Hyprland(_));

        vec![
            StandardItem {
                label: play_label.into(),
                activate: Box::new(|tray: &mut YaTray| {
                    let _ = tray.cmd_tx.send(PlayerCommand::TogglePlayPause);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Следующий".into(),
                activate: Box::new(|tray: &mut YaTray| {
                    let _ = tray.cmd_tx.send(PlayerCommand::NextTrack);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Предыдущий".into(),
                activate: Box::new(|tray: &mut YaTray| {
                    let _ = tray.cmd_tx.send(PlayerCommand::PreviousTrack);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Показать окно".into(),
                activate: Box::new(|tray: &mut YaTray| {
                    let _ = tray.cmd_tx.send(PlayerCommand::RaiseWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Скрыть окно".into(),
                enabled: hide_is_useful,
                visible: hide_is_useful,
                activate: Box::new(|_tray: &mut YaTray| {
                    let _ = window_control::hide(None);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Выход".into(),
                activate: Box::new(|tray: &mut YaTray| {
                    let _ = tray.cmd_tx.send(PlayerCommand::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

static ICON: LazyLock<Icon> = LazyLock::new(|| {
    let image = image::load_from_memory(include_bytes!("../../../../hud/assets/icon_32x32.png"))
        .expect("icon_32x32.png");
    let (width, height) = (image.width(), image.height());
    let mut data = image.into_rgba8().into_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1); // rgba -> argb32 (network byte order)
    }
    Icon {
        width: width as i32,
        height: height as i32,
        data,
    }
});

fn icon() -> Icon {
    ICON.clone()
}

async fn watcher_present() -> bool {
    let Ok(connection) = zbus::Connection::session().await else {
        return false;
    };
    let Ok(proxy) = zbus::fdo::DBusProxy::new(&connection).await else {
        return false;
    };
    let Ok(name) = zbus::names::BusName::try_from(WATCHER) else {
        return false;
    };
    proxy.name_has_owner(name).await.unwrap_or(false)
}

fn watch_for_watcher(ready: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let mut delay = Duration::from_millis(500);
        loop {
            tokio::time::sleep(delay).await;
            let present = watcher_present().await;
            if present {
                if !ready.swap(true, Ordering::SeqCst) {
                    eprintln!("[OK] SNI-хост снова доступен, трей зарегистрирован");
                }
                READY.store(true, Ordering::SeqCst);
                delay = Duration::from_secs(5);
            } else {
                if ready.swap(false, Ordering::SeqCst) {
                    eprintln!("[WARN] SNI-хост пропал, трей отключён");
                }
                READY.store(false, Ordering::SeqCst);
                delay = Duration::from_secs(2);
            }
        }
    });
}
