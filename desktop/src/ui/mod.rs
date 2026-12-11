mod image_cache;

use eframe::egui::{
    self, Color32, FontId, Pos2, Rect, Rounding, Sense, Stroke, TextureHandle, Vec2,
};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::core::api::{
    Album, Artist, ArtistBriefInfo, ChartProgress, GeneratedPlaylist, Playlist, SearchResult,
    Track, WaveStation,
};
use crate::core::audio::{PlaybackMode, PlayerCommand, PlayerEvent, RepeatMode};
use image_cache::ImageCache;

#[derive(PartialEq, Clone, Copy)]
pub enum WindowMode {
    Full,
    Hud,
}

#[derive(Clone, Copy, Debug)]
pub struct AutoScrollState {
    pub anchor_pos: Pos2,
    pub start_time: Instant,
    pub did_drag: bool,
    pub target_scroll_id: Option<egui::Id>,
}

pub fn run_desktop_app(
    player_cmd_tx: UnboundedSender<PlayerCommand>,
    player_event_rx: UnboundedReceiver<PlayerEvent>,
    initial_volume: f32,
    start_in_tray: bool,
    initial_authenticated: bool,
    smtc: crate::core::smtc::SharedSmtc,
    wake_ui: crate::core::smtc::WakeUi,
) -> eframe::Result {
    let icon_bytes = include_bytes!("../../../hud/assets/icon_48x48.png");
    let icon_data = if let Ok(img) = image::load_from_memory(icon_bytes) {
        let rgba = img.to_rgba8();
        let (width, height) = rgba.dimensions();
        Some(egui::IconData {
            rgba: rgba.into_raw(),
            width,
            height,
        })
    } else {
        None
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("yamusic")
        .with_inner_size([1040.0, 640.0])
        .with_min_inner_size([880.0, 500.0])
        .with_transparent(true)
        .with_visible(!start_in_tray)
        .with_title("YaMusic — Native Rust Client");

    if let Some(icon) = icon_data {
        viewport = viewport.with_icon(icon);
    }

    let mut options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    options.multisampling = 0;
    options.depth_buffer = 0;
    options.stencil_buffer = 0;

    eframe::run_native(
        "YaMusic Desktop",
        options,
        Box::new(move |cc| {
            {
                let ctx = cc.egui_ctx.clone();
                #[cfg(target_os = "linux")]
                let ctx_for_pending = ctx.clone();
                *wake_ui.lock().unwrap() = Some(Box::new(move || {
                    // MPRIS/трей `Raise`: на Wayland окно двигает только композитор.
                    #[cfg(target_os = "linux")]
                    {
                        crate::core::window_control::show(Some(&ctx));
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                }));
                // Показ, пришедший до регистрации колбэка (второй запуск).
                #[cfg(target_os = "linux")]
                if crate::core::window_control::take_pending_show() {
                    crate::core::window_control::show(Some(&ctx_for_pending));
                }
            }
            Ok(Box::new(DesktopApp::new(
                player_cmd_tx,
                player_event_rx,
                initial_volume,
                initial_authenticated,
                smtc,
                start_in_tray,
            )))
        }),
    )
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum CollectionSubTab {
    Liked,
    Playlists,
    Albums,
    Artists,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum ChartSubTab {
    Chart,
    PersonalPlaylists,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum QueueSubTab {
    Queue,
    History,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum WaveSubTab {
    Genres,
    Moods,
    Artists,
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Tab {
    MyWave,
    Search,
    Chart,
    Playlists,
    Album,
    Artist,
    Settings,
}

#[derive(Clone)]
struct NavSnapshot {
    active_tab: Tab,
    collection_subtab: CollectionSubTab,
    chart_subtab: ChartSubTab,
    chart_region: String,
    wave_subtab: WaveSubTab,
    current_station: WaveStation,
    selected_playlist: Option<(Playlist, Vec<Track>)>,
    selected_personal_playlist: Option<(GeneratedPlaylist, Vec<Track>)>,
    selected_album: Option<(Album, Vec<Track>)>,
    selected_artist: Option<ArtistBriefInfo>,
    artist_show_all_tracks: bool,
    search_query: String,
    search_results: Option<SearchResult>,
}

/// Накопленный результат контекстного меню трека. Меню навешивается на фон строки
/// и на её дочерние кнопки, поэтому результаты объединяются.
#[derive(Default)]
struct TrackMenuResult {
    like: bool,
    album: Option<u64>,
    artist: Option<u64>,
    remove_queue: Option<usize>,
}

impl TrackMenuResult {
    fn merge(&mut self, menu: (bool, Option<u64>, Option<u64>, Option<usize>)) {
        let (like, album, artist, remove_queue) = menu;
        self.like |= like;
        if album.is_some() {
            self.album = album;
        }
        if artist.is_some() {
            self.artist = artist;
        }
        if remove_queue.is_some() {
            self.remove_queue = remove_queue;
        }
    }
}

/// Можно ли спрятать окно так, чтобы пользователь смог его вернуть.
fn can_hide_to_tray() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::core::window_control::can_hide() && crate::core::tray::is_ready()
    }
    #[cfg(target_os = "windows")]
    {
        true
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

pub struct DesktopApp {
    player_cmd_tx: UnboundedSender<PlayerCommand>,
    player_event_rx: UnboundedReceiver<PlayerEvent>,

    // Контекст и состояние воспроизведения
    /// `--tray`: окно нужно спрятать, как только трей реально готов.
    #[cfg(target_os = "linux")]
    pending_start_hide: bool,
    #[cfg(target_os = "linux")]
    pending_start_hide_deadline: Option<Instant>,
    #[cfg(target_os = "linux")]
    pending_start_hide_since: Instant,
    playback_mode: PlaybackMode,
    current_station: WaveStation,
    wave_subtab: WaveSubTab,
    current_title: String,
    current_artist: String,
    current_track: Option<Track>,
    current_track_id: Option<String>,
    current_cover_url: Option<String>,
    is_playing: bool,
    position: Duration,
    duration: Duration,
    volume: f32,
    is_shuffle: bool,
    repeat_mode: RepeatMode,

    // Интерактивная перемотка
    is_seeking: bool,
    seek_target_sec: f32,

    // Коллекция треков ("Мне нравится")
    liked_tracks: Vec<Track>,
    liked_track_ids: HashSet<String>,
    is_loading_collection: bool,
    collection_loaded: bool,

    // Пользовательские плейлисты
    collection_subtab: CollectionSubTab,
    user_playlists: Vec<Playlist>,
    /// Сохранённые чужие плейлисты («Понравившиеся»): отдельная секция,
    /// в меню «добавить трек в плейлист» не попадают — они не редактируемые.
    liked_playlists: Vec<Playlist>,
    is_loading_playlists: bool,
    playlists_loaded: bool,
    selected_playlist: Option<(Playlist, Vec<Track>)>,
    is_loading_playlist_details: bool,
    create_playlist_dialog_open: bool,
    request_create_playlist_focus: bool,
    new_playlist_title: String,
    pending_add_to_playlist_track: Option<Track>,

    // Сохраненные исполнители
    liked_artists: Vec<Artist>,
    is_loading_artists: bool,
    artists_loaded: bool,

    // Сохраненные альбомы
    liked_albums: Vec<Album>,
    is_loading_albums: bool,
    albums_loaded: bool,
    /// Идентификаторы сохраненных альбомов (источник истины для сердец;
    /// поле `liked` в ответах API отсутствует)
    liked_album_ids: HashSet<String>,

    // Чарты и умные подборки дня
    chart_subtab: ChartSubTab,
    chart_region: String,
    chart_playlist: Option<Playlist>,
    is_loading_chart: bool,
    chart_loaded: bool,
    personal_playlists: Vec<GeneratedPlaylist>,
    is_loading_personal: bool,
    personal_loaded: bool,
    selected_personal_playlist: Option<(GeneratedPlaylist, Vec<Track>)>,
    is_loading_personal_tracks: bool,
    personal_scroll_offset: f32,
    pending_carousel_scroll: Option<f32>,

    // Очередь воспроизведения и история
    queue_tracks: Vec<Track>,
    history_tracks: Vec<Track>,
    playlist_previous_tracks: Vec<Track>,
    is_queue_open: bool,
    queue_subtab: QueueSubTab,

    // Альбомы и исполнители
    selected_album: Option<(Album, Vec<Track>)>,
    selected_artist: Option<ArtistBriefInfo>,
    artist_show_all_tracks: bool,
    is_loading_details: bool,

    // Стек истории навигации (Назад / Вперёд)
    nav_back_stack: Vec<NavSnapshot>,
    nav_forward_stack: Vec<NavSnapshot>,
    pending_alt_nav: std::sync::Arc<std::sync::atomic::AtomicU8>,
    hotkey_watcher_started: bool,
    last_alt_nav_time: Instant,

    // Глобальный поиск
    search_query: String,
    search_results: Option<SearchResult>,
    is_searching: bool,
    request_search_focus: bool,

    // Кэш обложек альбомов
    image_cache: ImageCache,

    // Режим окна (Полный плеер vs Плавающий HUD)
    window_mode: WindowMode,
    /// На Hyprland вход в HUD отложен на кадр: сначала применяется MinInnerSize.
    #[cfg(target_os = "linux")]
    pending_hud_enter: bool,
    hud_anim_progress: f32,
    hud_last_hover_time: Instant,
    hud_is_hovered: bool,
    hud_volume_toast: Option<Instant>,
    /// Единоразовый WARN, если композитор не уменьшил окно (не спамить каждый кадр).
    hud_geometry_warned: bool,
    /// Первый кадр HUD видит размер предыдущего кадра — проверку откладываем.
    hud_entered_at: Instant,
    saved_unmute_volume: f32,
    yandex_icon_texture: Option<TextureHandle>,

    // Авторизация Яндекс Музыки
    is_authenticated: bool,
    account_name: Option<String>,
    has_plus: bool,
    auth_token_input: String,
    auth_error: Option<String>,
    is_authenticating: bool,
    auth_url: String,
    auth_link_copied_at: Option<Instant>,

    // Активный раздел
    active_tab: Tab,
    status_text: String,
    menu_was_open: bool,
    suppress_row_clicks: bool,
    suppress_row_frames: u8,

    // Режим autoscroll при клике колесиком мыши (MMB)
    autoscroll: Option<AutoScrollState>,
    content_scroll_id: Option<egui::Id>,
    queue_scroll_id: Option<egui::Id>,

    #[cfg(not(target_os = "linux"))]
    smtc: Option<crate::core::smtc::SmtcService>,
    #[cfg(target_os = "windows")]
    smtc_cover_tx: std::sync::mpsc::Sender<(String, std::path::PathBuf)>,
    #[cfg(target_os = "windows")]
    smtc_cover_rx: std::sync::mpsc::Receiver<(String, std::path::PathBuf)>,
    #[cfg(target_os = "windows")]
    tray: Option<crate::core::tray::TrayService>,
    #[cfg(target_os = "windows")]
    app_hwnd: Option<isize>,

    // Last.fm интеграция
    app_config: crate::core::config::AppConfig,
    lastfm_state: crate::core::scrobbler::LastFmTrackState,
    lastfm_auth_pending: bool,
    lastfm_auth_token: Option<String>,
    lastfm_auth_url: Option<String>,
}

#[cfg(target_os = "windows")]
mod win_overlay {
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: i32 = 0x00000080;
    const WS_EX_APPWINDOW: i32 = 0x00040000;
    const HWND_TOPMOST: isize = -1;
    const HWND_NOTOPMOST: isize = -2;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_FRAMECHANGED: u32 = 0x0020;
    const SW_RESTORE: i32 = 9;
    const SW_SHOW: i32 = 5;
    const SW_SHOWNOACTIVATE: i32 = 4;

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        fn SetWindowLongW(hwnd: isize, index: i32, new_long: i32) -> i32;
        fn SetWindowPos(
            hwnd: isize,
            insert_after: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> i32;
        fn ShowWindow(hwnd: isize, cmd_show: i32) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
    }

    /// Переводит окно в режим оверлея: AlwaysOnTop + ToolWindow (скрывает из Alt+Tab и таскбара, защищает от минимизации)
    pub fn apply_hud_overlay_style(hwnd: isize) {
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                (ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW,
            );
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Возвращает окно в стандартный режим полноценного приложения (с таскбаром и Alt+Tab)
    pub fn restore_full_window_style(hwnd: isize) {
        unsafe {
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            SetWindowLongW(
                hwnd,
                GWL_EXSTYLE,
                (ex & !WS_EX_TOOLWINDOW) | WS_EX_APPWINDOW,
            );
            ShowWindow(hwnd, SW_SHOW);
            SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Проверяет, не свернуто ли окно Windows, и если свернуто — мгновенно восстанавливает его поверх окон
    pub fn ensure_hud_visible_and_topmost(hwnd: isize) {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    dw_extra_info: usize,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct WinMsg {
    hwnd: isize,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
}

#[cfg(target_os = "windows")]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(vkey: i32) -> i16;
    fn GetKeyState(vkey: i32) -> i16;
    fn GetForegroundWindow() -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, lpdwprocessid: *mut u32) -> u32;
    fn SetWindowsHookExW(
        id_hook: i32,
        lpfn: unsafe extern "system" fn(i32, usize, isize) -> isize,
        hmod: isize,
        dw_thread_id: u32,
    ) -> isize;
    fn CallNextHookEx(hhk: isize, n_code: i32, w_param: usize, l_param: isize) -> isize;
    fn GetMessageW(
        lp_msg: *mut std::ffi::c_void,
        h_wnd: isize,
        w_msg_filter_min: u32,
        w_msg_filter_max: u32,
    ) -> i32;
}

#[cfg(target_os = "windows")]
static GLOBAL_NAV_SIGNAL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
#[cfg(target_os = "windows")]
static GLOBAL_EGUI_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();
#[cfg(target_os = "windows")]
static HOOK_LEFT_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "windows")]
static HOOK_RIGHT_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "windows")]
static HOOK_UP_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "windows")]
static HOOK_DOWN_HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "windows")]
unsafe extern "system" fn ll_keyboard_proc(n_code: i32, w_param: usize, l_param: isize) -> isize {
    if n_code >= 0 && l_param != 0 {
        let kb = &*(l_param as *const KbdLlHookStruct);
        let msg = w_param as u32;
        let is_down = msg == 0x0100 || msg == 0x0104;
        let is_up = msg == 0x0101 || msg == 0x0105;
        let alt_down = (kb.flags & 0x20) != 0
            || is_win_vk_down(0x12)
            || is_win_vk_down(0xA4)
            || is_win_vk_down(0xA5);

        let is_left_vk = kb.vk_code == 0x25 || kb.vk_code == 0x64 || kb.vk_code == 0xA6;
        let is_right_vk = kb.vk_code == 0x27 || kb.vk_code == 0x66 || kb.vk_code == 0xA7;
        let is_up_vk = kb.vk_code == 0x26 || kb.vk_code == 0x68;
        let is_down_vk = kb.vk_code == 0x28 || kb.vk_code == 0x62;

        if is_up {
            if is_left_vk {
                HOOK_LEFT_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            if is_right_vk {
                HOOK_RIGHT_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            if is_up_vk {
                HOOK_UP_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            if is_down_vk {
                HOOK_DOWN_HELD.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        } else if is_down && is_current_process_foreground() {
            if (is_left_vk && (alt_down || kb.vk_code == 0xA6))
                && !HOOK_LEFT_HELD.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                GLOBAL_NAV_SIGNAL.store(1, std::sync::atomic::Ordering::SeqCst);
                if let Some(ctx) = GLOBAL_EGUI_CTX.get() {
                    ctx.request_repaint();
                }
                return 1;
            }
            if (is_right_vk && (alt_down || kb.vk_code == 0xA7))
                && !HOOK_RIGHT_HELD.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                GLOBAL_NAV_SIGNAL.store(2, std::sync::atomic::Ordering::SeqCst);
                if let Some(ctx) = GLOBAL_EGUI_CTX.get() {
                    ctx.request_repaint();
                }
                return 1;
            }
            if (is_up_vk && alt_down)
                && !HOOK_UP_HELD.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                GLOBAL_NAV_SIGNAL.store(3, std::sync::atomic::Ordering::SeqCst);
                if let Some(ctx) = GLOBAL_EGUI_CTX.get() {
                    ctx.request_repaint();
                }
                return 1;
            }
            if (is_down_vk && alt_down)
                && !HOOK_DOWN_HELD.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                GLOBAL_NAV_SIGNAL.store(4, std::sync::atomic::Ordering::SeqCst);
                if let Some(ctx) = GLOBAL_EGUI_CTX.get() {
                    ctx.request_repaint();
                }
                return 1;
            }
        }
    }
    CallNextHookEx(0, n_code, w_param, l_param)
}

fn is_win_vk_down(vkey: i32) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        (GetAsyncKeyState(vkey) as u16 & 0x8000) != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = vkey;
        false
    }
}

fn is_win_vk_down_any(vkey: i32) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        ((GetAsyncKeyState(vkey) as u16 & 0x8000) != 0)
            || ((GetKeyState(vkey) as u16 & 0x8000) != 0)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = vkey;
        false
    }
}

fn is_current_process_foreground() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd == 0 {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid == std::process::id()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Релизы из `brief-info.lastReleases`, которых ещё нет в дискографии (`albums` + `alsoAlbums`).
/// Порядок `lastReleases` сохраняется; дубли отсекаются и внутри `lastReleases`.
/// Чистая функция без `self`/`egui` — покрывается unit-тестами.
fn compute_new_releases<'a>(
    discography: &[&'a Album],
    last_releases: &'a [Album],
) -> Vec<&'a Album> {
    let mut seen: HashSet<String> = discography.iter().map(|a| a.id_string()).collect();
    last_releases
        .iter()
        .filter(|a| seen.insert(a.id_string()))
        .collect()
}

impl DesktopApp {
    pub fn new(
        player_cmd_tx: UnboundedSender<PlayerCommand>,
        player_event_rx: UnboundedReceiver<PlayerEvent>,
        initial_volume: f32,
        initial_authenticated: bool,
        smtc: crate::core::smtc::SharedSmtc,
        start_in_tray: bool,
    ) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = start_in_tray;
        // Запускаем фоновую синхронизацию любимых треков, пользовательских плейлистов,
        // id сохраненных альбомов и получение очереди
        let _ = player_cmd_tx.send(PlayerCommand::LoadLikedTracks);
        let _ = player_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
        let _ = player_cmd_tx.send(PlayerCommand::LoadLikedAlbumIds);
        let _ = player_cmd_tx.send(PlayerCommand::GetQueueState);

        #[cfg(target_os = "linux")]
        let _ = smtc;
        #[cfg(target_os = "windows")]
        let (smtc_cover_tx, smtc_cover_rx) = std::sync::mpsc::channel();

        let app_config = crate::core::config::load_config();
        let lastfm_state = if app_config.lastfm_enabled {
            crate::core::scrobbler::LastFmTrackState::Idle
        } else {
            crate::core::scrobbler::LastFmTrackState::Disabled
        };

        Self {
            player_cmd_tx,
            player_event_rx,
            playback_mode: PlaybackMode::Wave,
            current_station: WaveStation::MyWave,
            wave_subtab: WaveSubTab::Genres,
            current_title: "Моя Волна".to_string(),
            current_artist: "Яндекс Музыка".to_string(),
            current_track: None,
            current_track_id: None,
            current_cover_url: None,
            is_playing: false,
            #[cfg(target_os = "linux")]
            pending_start_hide: start_in_tray,
            #[cfg(target_os = "linux")]
            pending_start_hide_deadline: None,
            #[cfg(target_os = "linux")]
            pending_start_hide_since: Instant::now(),
            position: Duration::ZERO,
            duration: Duration::from_secs(180),
            volume: initial_volume.clamp(0.0, 1.0),
            is_shuffle: false,
            repeat_mode: RepeatMode::Off,
            is_seeking: false,
            seek_target_sec: 0.0,
            liked_tracks: Vec::new(),
            liked_track_ids: HashSet::new(),
            is_loading_collection: true,
            collection_loaded: false,
            collection_subtab: CollectionSubTab::Liked,
            user_playlists: Vec::new(),
            liked_playlists: Vec::new(),
            is_loading_playlists: false,
            playlists_loaded: false,
            selected_playlist: None,
            is_loading_playlist_details: false,
            create_playlist_dialog_open: false,
            request_create_playlist_focus: false,
            new_playlist_title: String::new(),
            pending_add_to_playlist_track: None,
            liked_artists: Vec::new(),
            is_loading_artists: false,
            artists_loaded: false,
            liked_albums: Vec::new(),
            is_loading_albums: false,
            albums_loaded: false,
            liked_album_ids: HashSet::new(),
            chart_subtab: ChartSubTab::Chart,
            chart_region: "russia".to_string(),
            chart_playlist: None,
            is_loading_chart: false,
            chart_loaded: false,
            personal_playlists: Vec::new(),
            is_loading_personal: false,
            personal_loaded: false,
            selected_personal_playlist: None,
            is_loading_personal_tracks: false,
            personal_scroll_offset: 0.0,
            pending_carousel_scroll: None,
            queue_tracks: Vec::new(),
            history_tracks: Vec::new(),
            playlist_previous_tracks: Vec::new(),
            is_queue_open: false,
            queue_subtab: QueueSubTab::Queue,
            selected_album: None,
            selected_artist: None,
            artist_show_all_tracks: false,
            is_loading_details: false,
            nav_back_stack: Vec::new(),
            nav_forward_stack: Vec::new(),
            pending_alt_nav: std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0)),
            hotkey_watcher_started: false,
            last_alt_nav_time: Instant::now() - Duration::from_secs(5),
            search_query: String::new(),
            search_results: None,
            is_searching: false,
            request_search_focus: false,
            image_cache: ImageCache::new(),
            window_mode: WindowMode::Full,
            #[cfg(target_os = "linux")]
            pending_hud_enter: false,
            hud_anim_progress: 0.0,
            hud_last_hover_time: Instant::now() - Duration::from_secs(5),
            hud_is_hovered: false,
            hud_volume_toast: None,
            hud_geometry_warned: false,
            hud_entered_at: Instant::now(),
            saved_unmute_volume: if initial_volume > 0.05 {
                initial_volume
            } else {
                0.7
            },
            yandex_icon_texture: None,
            is_authenticated: initial_authenticated,
            account_name: None,
            has_plus: false,
            auth_token_input: String::new(),
            auth_error: None,
            is_authenticating: false,
            auth_url: crate::core::auth::get_oauth_authorize_url(),
            auth_link_copied_at: None,
            active_tab: Tab::MyWave,
            status_text: "Синхронизация библиотеки...".to_string(),
            menu_was_open: false,
            suppress_row_clicks: false,
            suppress_row_frames: 0,
            autoscroll: None,
            content_scroll_id: None,
            queue_scroll_id: None,

            #[cfg(not(target_os = "linux"))]
            smtc: {
                let _ = smtc;
                None
            },
            #[cfg(target_os = "windows")]
            smtc_cover_tx,
            #[cfg(target_os = "windows")]
            smtc_cover_rx,
            #[cfg(target_os = "windows")]
            tray: None,
            #[cfg(target_os = "windows")]
            app_hwnd: None,

            app_config,
            lastfm_state,
            lastfm_auth_pending: false,
            lastfm_auth_token: None,
            lastfm_auth_url: None,
        }
    }

    /// Доступ к медиаконтроллеру без платформенных `cfg` в местах вызова.
    /// На Linux контроллер принадлежит `PlayerService`; UI в MPRIS не пишет.
    #[cfg(target_os = "windows")]
    fn with_smtc<R>(
        &mut self,
        f: impl FnOnce(&mut crate::core::smtc::SmtcService) -> R,
    ) -> Option<R> {
        self.smtc.as_mut().map(f)
    }

    /// Сбрасывает всё, что привязано к аккаунту, при выходе/смене сессии.
    /// Очередь, история и текущий трек не трогаются: звук может продолжаться.
    fn reset_account_scoped_state(&mut self) {
        self.liked_tracks.clear();
        self.liked_track_ids.clear();
        self.user_playlists.clear();
        self.liked_playlists.clear();
        self.selected_playlist = None;
        self.liked_albums.clear();
        self.liked_album_ids.clear();
        self.liked_artists.clear();
        self.selected_album = None;
        self.selected_artist = None;
        self.artist_show_all_tracks = false;
        self.personal_playlists.clear();
        self.selected_personal_playlist = None;

        self.collection_loaded = false;
        self.playlists_loaded = false;
        self.albums_loaded = false;
        self.artists_loaded = false;
        self.personal_loaded = false;

        self.is_loading_collection = false;
        self.is_loading_playlists = false;
        self.is_loading_albums = false;
        self.is_loading_artists = false;
        self.is_loading_personal = false;
        self.is_loading_personal_tracks = false;
        self.is_loading_details = false;
        self.is_loading_playlist_details = false;

        // Снапшоты навигации содержат выбранные плейлисты/подборки прошлого аккаунта.
        self.nav_back_stack.clear();
        self.nav_forward_stack.clear();
        self.pending_alt_nav
            .store(0, std::sync::atomic::Ordering::SeqCst);
        self.collection_subtab = CollectionSubTab::Liked;

        self.account_name = None;
        self.has_plus = false;
    }

    fn capture_nav_snapshot(&self) -> NavSnapshot {
        NavSnapshot {
            active_tab: self.active_tab,
            collection_subtab: self.collection_subtab,
            chart_subtab: self.chart_subtab,
            chart_region: self.chart_region.clone(),
            wave_subtab: self.wave_subtab,
            current_station: self.current_station.clone(),
            selected_playlist: self.selected_playlist.clone(),
            selected_personal_playlist: self.selected_personal_playlist.clone(),
            selected_album: self.selected_album.clone(),
            selected_artist: self.selected_artist.clone(),
            artist_show_all_tracks: self.artist_show_all_tracks,
            search_query: self.search_query.clone(),
            search_results: self.search_results.clone(),
        }
    }

    fn restore_nav_snapshot(&mut self, snap: NavSnapshot) {
        self.active_tab = snap.active_tab;
        self.collection_subtab = snap.collection_subtab;
        self.chart_subtab = snap.chart_subtab;
        self.chart_region = snap.chart_region;
        self.wave_subtab = snap.wave_subtab;
        self.current_station = snap.current_station;
        self.selected_playlist = snap.selected_playlist;
        self.selected_personal_playlist = snap.selected_personal_playlist;
        self.selected_album = snap.selected_album;
        self.selected_artist = snap.selected_artist;
        self.artist_show_all_tracks = snap.artist_show_all_tracks;
        self.search_query = snap.search_query;
        self.search_results = snap.search_results;
        self.is_loading_details = false;
        self.is_searching = false;
        self.is_loading_personal_tracks = false;
    }

    fn push_nav_history(&mut self) {
        let snap = self.capture_nav_snapshot();
        if self.nav_back_stack.len() >= 40 {
            self.nav_back_stack.remove(0);
        }
        self.nav_back_stack.push(snap);
        self.nav_forward_stack.clear();
    }

    pub fn navigate_back(&mut self) {
        if let Some(prev) = self.nav_back_stack.pop() {
            let current = self.capture_nav_snapshot();
            self.nav_forward_stack.push(current);
            self.restore_nav_snapshot(prev);
        }
    }

    pub fn navigate_forward(&mut self) {
        if let Some(next) = self.nav_forward_stack.pop() {
            let current = self.capture_nav_snapshot();
            self.nav_back_stack.push(current);
            self.restore_nav_snapshot(next);
        }
    }

    pub fn switch_tab(&mut self, tab: Tab) {
        if self.active_tab != tab {
            self.push_nav_history();
            self.active_tab = tab;
        }
    }

    pub fn trigger_search(&mut self) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        if self.active_tab != Tab::Search || self.search_results.is_some() {
            self.push_nav_history();
        }
        self.is_searching = true;
        self.active_tab = Tab::Search;
        let _ = self
            .player_cmd_tx
            .send(PlayerCommand::SearchQuery { query: q });
    }

    pub fn open_album(&mut self, album_id: u64) {
        if self.active_tab == Tab::Album {
            if let Some((alb, _)) = &self.selected_album {
                if alb.id_u64() == Some(album_id) {
                    return;
                }
            }
        }
        self.push_nav_history();
        self.is_loading_details = true;
        self.selected_album = None;
        self.active_tab = Tab::Album;
        let _ = self
            .player_cmd_tx
            .send(PlayerCommand::LoadAlbumDetails { album_id });
    }

    pub fn open_artist(&mut self, artist_id: u64) {
        if self.active_tab == Tab::Artist {
            if let Some(info) = &self.selected_artist {
                if info.artist.as_ref().and_then(|a| a.id_u64()) == Some(artist_id) {
                    return;
                }
            }
        }
        self.push_nav_history();
        self.is_loading_details = true;
        self.selected_artist = None;
        self.artist_show_all_tracks = false;
        self.active_tab = Tab::Artist;
        let _ = self
            .player_cmd_tx
            .send(PlayerCommand::LoadArtistDetails { artist_id });
    }

    pub fn switch_to_hud(&mut self, ctx: &egui::Context) {
        if self.window_mode == WindowMode::Hud {
            return;
        }

        #[cfg(target_os = "linux")]
        if crate::core::window_control::hud_supported() {
            if self.pending_hud_enter {
                return;
            }
            // winit ставит xdg min_size=880x500 при создании окна; без снижения
            // композиторный resize до 380x74 откатывается назад. ViewportCommand
            // применяется в конце кадра, поэтому вход в HUD — следующим кадром.
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(380.0, 74.0)));
            self.pending_hud_enter = true;
            ctx.request_repaint();
            return;
        }

        // X11 / не-Hyprland Wayland / Windows — прежний путь без изменений.
        self.window_mode = WindowMode::Hud;
        self.hud_anim_progress = 0.0;
        self.hud_last_hover_time = Instant::now() - Duration::from_secs(5);
        self.hud_geometry_warned = false;
        self.hud_entered_at = Instant::now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(380.0, 74.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);

        #[cfg(target_os = "windows")]
        if let Some(hwnd) = self.app_hwnd {
            win_overlay::apply_hud_overlay_style(hwnd);
        }
    }

    pub fn switch_to_full(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        if crate::core::window_control::hud_supported() {
            let was_pending = self.pending_hud_enter;
            self.pending_hud_enter = false;
            if self.window_mode == WindowMode::Full
                && !crate::core::window_control::hud_props_live()
            {
                if was_pending {
                    // Отменили вход до применения MinInnerSize — вернуть хинт.
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(
                        880.0, 500.0,
                    )));
                }
                return;
            }
            if let Some(selector) = crate::core::window_control::hud_selector() {
                let _ = crate::core::window_control::exit_hud(&selector);
            }
            self.window_mode = WindowMode::Full;
            self.hud_is_hovered = false;
            self.hud_anim_progress = 0.0;
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(880.0, 500.0)));
            ctx.request_repaint();
            return; // на Hyprland остальные ViewportCommand — no-op или вред
        }

        if self.window_mode == WindowMode::Full {
            return;
        }
        self.window_mode = WindowMode::Full;
        self.hud_is_hovered = false;
        // F3: max снимаем ДО Resizable(true), иначе winit перечитает залипший max.
        ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(Vec2::splat(
            f32::INFINITY,
        )));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(880.0, 500.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::Resizable(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::Normal,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(1040.0, 640.0)));

        #[cfg(target_os = "windows")]
        if let Some(hwnd) = self.app_hwnd {
            win_overlay::restore_full_window_style(hwnd);
        }
    }

    fn ensure_yandex_icon(&mut self, ctx: &egui::Context) {
        if self.yandex_icon_texture.is_none() {
            let icon_bytes = include_bytes!("../../../hud/assets/icon_48x48.png");
            if let Ok(img) = image::load_from_memory(icon_bytes) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let pixels = rgba.as_flat_samples();
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_slice());
                self.yandex_icon_texture = Some(ctx.load_texture(
                    "yandex_icon",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    /// Кнопка лайка без неподдерживаемых в шрифтах egui глифов (U+FE0F / U+1F90D -> □)
    fn render_like_button(ui: &mut egui::Ui, is_liked: bool, font_size: f32) -> (bool, bool) {
        let heart_color = if is_liked {
            Color32::from_rgb(255, 65, 95)
        } else {
            Color32::from_rgb(90, 96, 115)
        };
        let btn = egui::Button::new(
            egui::RichText::new("♥")
                .font(FontId::proportional(font_size))
                .color(heart_color),
        )
        .fill(Color32::TRANSPARENT)
        .min_size(Vec2::new(26.0, 26.0));

        let resp = ui.add(btn);
        let hovered = resp.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let clicked = resp
            .on_hover_text(if is_liked {
                "Удалить из «Мне нравится»"
            } else {
                "Добавить в «Мне нравится»"
            })
            .clicked_by(egui::PointerButton::Primary);
        (clicked, hovered)
    }

    /// Регистрирует клик по всей карточке альбома ДО её содержимого.
    /// В egui клик достаётся последнему зарегистрированному виджету, поэтому
    /// фоновая зона карточки должна быть добавлена раньше сердца и других кнопок,
    /// иначе она перехватывает их клики (см. `render_album_heart`).
    /// Курсор компоновки не двигает — карточка рендерится сразу после этого.
    fn begin_album_card_click(ui: &mut egui::Ui, size: Vec2, id_salt: &str) -> egui::Response {
        let rect = Rect::from_min_size(ui.cursor().min, size);
        ui.interact(rect, ui.id().with(id_salt), egui::Sense::click())
    }

    /// Рендерит сетку карточек альбомов. Возвращает `(open_album_id, toggle_like)`:
    /// id альбома, по которому кликнули (не по сердцу), и альбом с нажатым сердцем.
    /// Принимает срез ссылок, чтобы не клонировать `Album` каждый кадр (immediate-mode).
    /// `id_salt` обязан быть уникальным для каждой сетки, иначе egui склеит клики
    /// карточек с одинаковым (idx, album_id) между блоками.
    fn render_album_grid(
        &mut self,
        ui: &mut egui::Ui,
        albums: &[&Album],
        id_salt: &str,
    ) -> (Option<u64>, Option<Album>) {
        let mut open_alb_id = None;
        let mut toggle_album_like = None;

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(14.0, 14.0);

            for (idx, alb) in albums.iter().enumerate() {
                ui.push_id((id_salt, idx, alb.id_u64()), |ui| {
                    let card_w = 160.0;
                    let card_h = 215.0;
                    let is_liked = self.liked_album_ids.contains(&alb.id_string());
                    let mut heart_clicked = false;
                    let card_resp = Self::begin_album_card_click(
                        ui,
                        Vec2::new(card_w + 20.0, card_h + 20.0),
                        "album_card_click",
                    );

                    let frame = egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 7))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(10.0));

                    let _frame = frame.show(ui, |ui| {
                        ui.set_width(card_w);
                        ui.set_height(card_h);
                        ui.vertical(|ui| {
                            let cover_rect =
                                Rect::from_min_size(ui.cursor().min, Vec2::new(140.0, 140.0));
                            let mut rendered_cover = false;
                            if let Some(c_url) = alb.cover_url(200) {
                                if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                    ui.painter().image(
                                        tex.id(),
                                        cover_rect,
                                        Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        Color32::WHITE,
                                    );
                                    rendered_cover = true;
                                }
                            }
                            if !rendered_cover {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    Rounding::same(6.0),
                                    Color32::from_rgb(32, 35, 45),
                                );
                                ui.painter().text(
                                    cover_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "💿",
                                    FontId::proportional(36.0),
                                    Color32::from_rgb(255, 204, 0),
                                );
                            }
                            heart_clicked = Self::render_album_heart(
                                ui,
                                cover_rect,
                                is_liked,
                                self.is_authenticated,
                            );

                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(alb.title_or_default())
                                        .font(FontId::proportional(13.5))
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .truncate(),
                            );
                            let year_text = alb
                                .year
                                .map(|y| y.to_string())
                                .unwrap_or_else(|| "Альбом".to_string());
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} • {} тр.",
                                    year_text, alb.track_count
                                ))
                                .font(FontId::proportional(11.5))
                                .color(Color32::from_rgb(140, 145, 160)),
                            );
                        });
                    });

                    if card_resp.clicked() && !heart_clicked {
                        if let Some(id) = alb.id_u64() {
                            open_alb_id = Some(id);
                        }
                    }
                    if heart_clicked {
                        toggle_album_like = Some((*alb).clone());
                    }
                });
            }
        });

        (open_alb_id, toggle_album_like)
    }

    /// Рендерит сердце сохранения альбома в правом верхнем углу обложки.
    /// Возвращает, было ли сердце нажато в этом кадре. Клик по сердцу НЕ должен
    /// открывать альбом — вызывающий гасит клик карточки этим флагом
    /// (приём из `render_track_row`: `!sub_clicked`).
    ///
    /// Rect сердца выделяется ДО rect обложки: `allocate_rect` продвигает
    /// курсор компоновки за указанный rect, поэтому после обоих вызовов курсор
    /// остаётся после обложки (как было с `allocate_exact_size`).
    fn render_album_heart(
        ui: &mut egui::Ui,
        cover_rect: Rect,
        is_liked: bool,
        is_authenticated: bool,
    ) -> bool {
        let heart_rect = Rect::from_min_size(
            cover_rect.min + Vec2::new(cover_rect.width() - 40.0, 8.0),
            Vec2::new(32.0, 32.0),
        );
        if !is_authenticated {
            // Без входа сердце не рисуем, но область обложки всё равно занимаем.
            ui.allocate_rect(cover_rect, egui::Sense::hover());
            return false;
        }
        let heart_resp = ui.allocate_rect(heart_rect, egui::Sense::hover() | egui::Sense::click());
        ui.allocate_rect(cover_rect, egui::Sense::hover());
        let heart_color = if is_liked {
            Color32::from_rgb(255, 65, 95)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 190)
        };
        ui.painter().text(
            heart_rect.center(),
            egui::Align2::CENTER_CENTER,
            "♥",
            FontId::proportional(18.0),
            heart_color,
        );
        if heart_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        heart_resp
            .on_hover_text(if is_liked {
                "Удалить альбом из сохранённых"
            } else {
                "Сохранить альбом в «Мои альбомы»"
            })
            .clicked()
    }

    /// Рендерит фирменный значок скачанного трека: зелёная стрелка вниз с горизонтальной черточкой (как в Spotify / YM)
    fn render_downloaded_badge(ui: &mut egui::Ui, size: f32) -> (bool, bool) {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
        let hovered = resp.hovered();
        let clicked = resp.clicked_by(egui::PointerButton::Primary);
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let resp = resp
            .on_hover_text("✓ Трек скачан на этот компьютер (кликните, чтобы показать в папке)");
        let clicked = clicked || resp.clicked_by(egui::PointerButton::Primary);

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let color = if hovered {
                Color32::from_rgb(110, 240, 140)
            } else {
                Color32::from_rgb(70, 215, 115)
            };
            let stroke = egui::Stroke::new(1.6, color);

            let center_x = rect.center().x;
            let top_y = rect.min.y + size * 0.15;
            let arrow_tip_y = rect.max.y - size * 0.35;
            // Вертикальный стержень стрелки
            painter.line_segment(
                [
                    egui::pos2(center_x, top_y),
                    egui::pos2(center_x, arrow_tip_y),
                ],
                stroke,
            );

            // Наконечник стрелки (крылья галочки вниз)
            let head_size = size * 0.28;
            painter.line_segment(
                [
                    egui::pos2(center_x - head_size, arrow_tip_y - head_size),
                    egui::pos2(center_x, arrow_tip_y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(center_x + head_size, arrow_tip_y - head_size),
                    egui::pos2(center_x, arrow_tip_y),
                ],
                stroke,
            );

            // Горизонтальная черточка снизу
            let bar_y = rect.max.y - size * 0.15;
            let bar_half_w = size * 0.35;
            painter.line_segment(
                [
                    egui::pos2(center_x - bar_half_w, bar_y),
                    egui::pos2(center_x + bar_half_w, bar_y),
                ],
                stroke,
            );
        }
        (clicked, hovered)
    }

    /// Рендерит компактный бейдж [E] (Explicit / ненормативная лексика)
    fn render_explicit_badge(ui: &mut egui::Ui, is_light: bool) {
        let size = Vec2::new(14.0, 14.0);
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
        resp.on_hover_text("Ненормативная лексика (Explicit)");

        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            let (bg_color, stroke_color, text_color) = if is_light {
                (
                    Color32::from_rgba_unmultiplied(0, 0, 0, 18),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 42),
                    Color32::from_rgb(35, 40, 50),
                )
            } else {
                (
                    Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                    Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                    Color32::from_rgb(175, 180, 195),
                )
            };

            painter.rect(
                rect,
                Rounding::same(3.0),
                bg_color,
                Stroke::new(0.8, stroke_color),
            );

            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "E",
                FontId::monospace(9.0),
                text_color,
            );
        }
    }

    fn is_current_track_explicit(&self) -> bool {
        if let Some(track) = &self.current_track {
            if track.is_explicit() {
                return true;
            }
            let cur_id = track.id_string();
            if let Some(found) = self.liked_tracks.iter().find(|t| t.id_string() == cur_id) {
                if found.is_explicit() {
                    return true;
                }
            }
            if let Some(found) = self.queue_tracks.iter().find(|t| t.id_string() == cur_id) {
                if found.is_explicit() {
                    return true;
                }
            }
            if let Some(found) = self
                .playlist_previous_tracks
                .iter()
                .find(|t| t.id_string() == cur_id)
            {
                if found.is_explicit() {
                    return true;
                }
            }
        }
        false
    }

    /// Рендерит список исполнителей трека (включая `decomposed` / `feat.`), где каждый исполнитель — отдельная кликабельная ссылка.
    /// Если исполнителей слишком много для ширины колонки (например, 9 артистов в `KONSTRUKT`),
    /// выводит помещающихся исполнителей без наложения и компактную кнопку `+N` с выпадающим списком всех артистов.
    /// Возвращает `(кликнутый id, был клик, было наведение, ответы виджетов)`:
    /// ответы нужны вызывающему, чтобы навесить на ссылки контекстное меню строки.
    fn render_artist_links(
        ui: &mut egui::Ui,
        track: Option<&crate::core::api::models::Track>,
        fallback_text: &str,
        size: Vec2,
        font_size: f32,
        fixed_width: bool,
    ) -> (Option<u64>, bool, bool, Vec<egui::Response>) {
        let mut clicked_artist_id = None;
        let mut any_clicked = false;
        let mut any_hovered = false;
        let mut responses: Vec<egui::Response> = Vec::new();
        let resolved = track.map(|t| t.resolved_artists()).unwrap_or_default();

        let mut render_items = |ui: &mut egui::Ui| {
            ui.spacing_mut().item_spacing.x = 0.0;

            if resolved.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(fallback_text)
                            .color(Color32::from_rgb(150, 155, 170))
                            .font(FontId::proportional(font_size)),
                    )
                    .truncate(),
                );
                return;
            }

            let max_w = size.x.max(80.0);
            let badge_reserve = if resolved.len() > 1 { 34.0 } else { 0.0 };
            let mut used_w = 0.0_f32;
            let mut hidden_start: Option<usize> = None;

            for (idx, (artist_name, artist_id)) in resolved.iter().enumerate() {
                let has_more = idx + 1 < resolved.len();
                let limit_w = if has_more {
                    (max_w - badge_reserve).max(45.0)
                } else {
                    max_w
                };

                let comma_w = if idx > 0 { 10.0 } else { 0.0 };
                let text_w = ui.fonts(|f| {
                    f.layout_no_wrap(
                        artist_name.clone(),
                        FontId::proportional(font_size),
                        Color32::WHITE,
                    )
                    .size()
                    .x
                }) + 4.0;

                if idx > 0 && used_w + comma_w + text_w > limit_w {
                    hidden_start = Some(idx);
                    break;
                }

                if idx > 0 {
                    ui.label(
                        egui::RichText::new(", ")
                            .color(Color32::from_rgb(120, 125, 140))
                            .font(FontId::proportional(font_size)),
                    );
                    used_w += comma_w;
                }

                let display_name = if idx == 0 && text_w > limit_w {
                    let mut chars: Vec<char> = artist_name.chars().collect();
                    if chars.len() > 14 {
                        chars.truncate(13);
                        format!("{}…", chars.into_iter().collect::<String>())
                    } else {
                        artist_name.clone()
                    }
                } else {
                    artist_name.clone()
                };

                ui.push_id(("artist_btn", idx, artist_id.unwrap_or(0)), |ui| {
                    let btn = egui::Button::new(
                        egui::RichText::new(&display_name)
                            .color(Color32::from_rgb(160, 165, 185))
                            .font(FontId::proportional(font_size)),
                    )
                    .fill(Color32::TRANSPARENT)
                    .frame(false);

                    let resp = ui.add(btn);
                    if resp.hovered() {
                        any_hovered = true;
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    responses.push(resp.clone());
                    if resp
                        .on_hover_text(format!("Перейти к исполнителю: {}", artist_name))
                        .clicked_by(egui::PointerButton::Primary)
                    {
                        clicked_artist_id = *artist_id;
                        any_clicked = true;
                    }
                });

                used_w += text_w.min(limit_w);
            }

            if let Some(start_idx) = hidden_start {
                let remaining = resolved.len().saturating_sub(start_idx);
                let all_names = resolved
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");

                ui.add_space(4.0);
                ui.push_id(("more_artists_menu", start_idx, resolved.len()), |ui| {
                    let menu_resp = ui.menu_button(
                        egui::RichText::new(format!("+{remaining}"))
                            .font(FontId::proportional((font_size - 1.0).max(10.5)))
                            .color(Color32::from_rgb(255, 204, 0))
                            .strong(),
                        |ui| {
                            ui.set_min_width(180.0);
                            ui.label(
                                egui::RichText::new("Все исполнители трека:")
                                    .font(FontId::proportional(11.5))
                                    .color(Color32::from_rgb(140, 145, 160)),
                            );
                            ui.separator();
                            for (a_idx, (a_name, a_id)) in resolved.iter().enumerate() {
                                ui.push_id(("popup_artist_item", a_idx, a_id.unwrap_or(0)), |ui| {
                                    let item_btn = egui::Button::new(
                                        egui::RichText::new(a_name)
                                            .font(FontId::proportional(13.5))
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .min_size(Vec2::new(170.0, 24.0));

                                    if ui.add(item_btn).clicked() {
                                        clicked_artist_id = *a_id;
                                        any_clicked = true;
                                        ui.close_menu();
                                    }
                                });
                            }
                        },
                    );
                    if menu_resp.response.hovered() {
                        any_hovered = true;
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    menu_resp
                        .response
                        .on_hover_text(format!("Все исполнители: {all_names}"));
                });
            }
        };

        if fixed_width {
            ui.allocate_ui_with_layout(
                size,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_size(size);
                    ui.set_max_size(size);
                    render_items(ui);
                },
            );
        } else {
            render_items(ui);
        }

        (clicked_artist_id, any_clicked, any_hovered, responses)
    }

    /// Сетка карточек плейлистов. Возвращает (kind, owner_uid) открытого плейлиста:
    /// сохранённые чужие открываются только по uid владельца.
    fn render_playlist_cards(
        ui: &mut egui::Ui,
        image_cache: &mut ImageCache,
        playlists: &[Playlist],
    ) -> Option<(u64, Option<u64>)> {
        let mut open_playlist = None;
        let avail_w = ui.available_width();
        let card_w = 170.0;
        let spacing = 16.0;
        let cols = ((avail_w + spacing) / (card_w + spacing)).floor().max(1.0) as usize;

        for chunk in playlists.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(spacing, 0.0);

                for pl in chunk {
                    let card_h = 225.0;

                    let frame = egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 7))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::same(10.0));

                    let card_resp = frame.show(ui, |ui| {
                        ui.set_width(card_w);
                        ui.set_height(card_h);
                        ui.vertical(|ui| {
                            // Обложка плейлиста (150x150)
                            let cover_rect =
                                Rect::from_min_size(ui.cursor().min, Vec2::new(150.0, 150.0));
                            let mut rendered_cover = false;
                            if let Some(c_url) = pl.cover_url(200) {
                                if let Some(tex) = image_cache.get_or_load(&c_url) {
                                    ui.painter().image(
                                        tex.id(),
                                        cover_rect,
                                        Rect::from_min_max(
                                            egui::pos2(0.0, 0.0),
                                            egui::pos2(1.0, 1.0),
                                        ),
                                        Color32::WHITE,
                                    );
                                    rendered_cover = true;
                                }
                            }
                            if !rendered_cover {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    Rounding::same(6.0),
                                    Color32::from_rgb(32, 35, 45),
                                );
                                ui.painter().text(
                                    cover_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "📁",
                                    FontId::proportional(40.0),
                                    Color32::from_rgb(255, 204, 0),
                                );
                            }
                            ui.allocate_exact_size(Vec2::new(150.0, 150.0), egui::Sense::hover());

                            ui.add_space(8.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&pl.title)
                                        .font(FontId::proportional(14.0))
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .truncate(),
                            );
                            ui.label(
                                egui::RichText::new(format!("{} треков", pl.track_count))
                                    .font(FontId::proportional(12.0))
                                    .color(Color32::from_rgb(140, 145, 160)),
                            );
                        });
                    });

                    if card_resp.response.interact(egui::Sense::click()).clicked() {
                        open_playlist = Some((pl.kind_id(), pl.uid));
                    }
                }
            });
            ui.add_space(spacing);
        }

        open_playlist
    }

    /// Отрисовывает унифицированное контекстное меню для любого трека (ПКМ).
    /// Возвращает `(лайк, альбом, исполнитель, индекс удаления из очереди)`.
    fn render_track_context_menu(
        &mut self,
        ui: &mut egui::Ui,
        track: &Track,
        is_liked: bool,
        extra_remove_queue: Option<usize>,
        playlist_kind_context: Option<u64>,
    ) -> (bool, Option<u64>, Option<u64>, Option<usize>) {
        let mut like_clicked = false;
        let mut open_album = None;
        let mut open_artist = None;
        let mut remove_queue_idx = None;

        let ctx_track = track.clone();
        let track_u64 = ctx_track.id_u64();
        if self.user_playlists.is_empty() && !self.is_loading_playlists {
            self.is_loading_playlists = true;
            let _ = self.player_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
        }

        // Подготавливаем список плейлистов со статусом наличия трека
        let user_pls_info: Vec<(u64, String, bool)> = self
            .user_playlists
            .iter()
            .map(|p| {
                let in_pl = track_u64.map(|id| p.contains_track(id)).unwrap_or(false);
                (p.kind_id(), p.title.clone(), in_pl)
            })
            .collect();

        ui.set_min_width(200.0);
        if ui.button("▶  Играть следующим").clicked() {
            let _ = self
                .player_cmd_tx
                .send(PlayerCommand::EnqueueNext(ctx_track.clone()));
            ui.close_menu();
        }
        if ui.button("➕  Добавить в очередь").clicked() {
            let _ = self
                .player_cmd_tx
                .send(PlayerCommand::EnqueueLast(ctx_track.clone()));
            ui.close_menu();
        }

        ui.menu_button("📁  Плейлисты ▶", |ui| {
            ui.set_min_width(220.0);
            let create_resp = ui.button("✨  Создать новый плейлист...");
            if create_resp.clicked() {
                self.pending_add_to_playlist_track = Some(ctx_track.clone());
                self.create_playlist_dialog_open = true;
                self.request_create_playlist_focus = true;
                ui.close_menu();
            }
            if !user_pls_info.is_empty() {
                ui.separator();
                for (kind, title, in_pl) in &user_pls_info {
                    let label = if *in_pl {
                        format!("✓  {title} (добавлен)")
                    } else {
                        format!("➕  {title}")
                    };
                    let text_color = if *in_pl {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::WHITE
                    };
                    let btn = egui::Button::new(egui::RichText::new(label).color(text_color));
                    let btn_resp = ui.add(btn);
                    if btn_resp.clicked()
                        || (btn_resp.hovered()
                            && ui
                                .input(|i| i.pointer.button_released(egui::PointerButton::Primary)))
                    {
                        self.suppress_row_frames = 10;
                        self.suppress_row_clicks = true;
                        if let Some(track_id) = track_u64 {
                            if *in_pl {
                                // Оптимистично удаляем из локального списка сразу
                                if let Some(pl) = self
                                    .user_playlists
                                    .iter_mut()
                                    .find(|p| p.kind_id() == *kind)
                                {
                                    pl.tracks
                                        .retain(|item| item.track_id_u64() != Some(track_id));
                                    pl.track_count = pl.tracks.len() as u32;
                                }
                                if let Some((pl, tracks)) = &mut self.selected_playlist {
                                    if pl.kind_id() == *kind {
                                        tracks.retain(|t| t.id_u64() != Some(track_id));
                                        pl.track_count = tracks.len() as u32;
                                    }
                                }
                                self.status_text = format!("Удаление трека из «{title}»...");
                                let _ = self.player_cmd_tx.send(
                                    PlayerCommand::RemoveTrackFromPlaylist {
                                        kind: *kind,
                                        track_id,
                                    },
                                );
                            } else {
                                // Оптимистично добавляем в локальный список сразу
                                if let Some(pl) = self
                                    .user_playlists
                                    .iter_mut()
                                    .find(|p| p.kind_id() == *kind)
                                {
                                    if !pl.contains_track(track_id) {
                                        pl.tracks.insert(
                                            0,
                                            crate::core::api::PlaylistItem {
                                                id: serde_json::Value::Number(
                                                    serde_json::Number::from(track_id),
                                                ),
                                                track: Some(ctx_track.clone()),
                                                timestamp: None,
                                                recent: None,
                                                original_index: None,
                                                chart: None,
                                            },
                                        );
                                        pl.track_count = pl.tracks.len() as u32;
                                    }
                                }
                                if let Some((pl, tracks)) = &mut self.selected_playlist {
                                    if pl.kind_id() == *kind {
                                        if !tracks.iter().any(|t| t.id_u64() == Some(track_id)) {
                                            tracks.insert(0, ctx_track.clone());
                                            pl.track_count = tracks.len() as u32;
                                        }
                                    }
                                }
                                self.status_text = format!("Добавление трека в «{title}»...");
                                let album_id = ctx_track.albums.first().and_then(|a| a.id_u64());
                                let _ =
                                    self.player_cmd_tx.send(PlayerCommand::AddTrackToPlaylist {
                                        kind: *kind,
                                        track_id,
                                        album_id,
                                    });
                            }
                        } else {
                            eprintln!("Ошибка: идентификатор трека не определен");
                        }
                        ui.close_menu();
                    }
                }
            } else if self.is_loading_playlists {
                ui.separator();
                ui.label(
                    egui::RichText::new("Загрузка плейлистов...")
                        .font(FontId::proportional(12.0))
                        .color(Color32::from_rgb(140, 145, 160)),
                );
            }
        });

        // Если открыт конкретный плейлист — добавляем быструю кнопку удаления трека из текущего плейлиста
        if let Some(cur_pl_kind) = playlist_kind_context {
            if let Some(track_id) = track_u64 {
                if ui.button("🗑  Удалить из этого плейлиста").clicked() {
                    if let Some(pl) = self
                        .user_playlists
                        .iter_mut()
                        .find(|p| p.kind_id() == cur_pl_kind)
                    {
                        pl.tracks
                            .retain(|item| item.track_id_u64() != Some(track_id));
                        pl.track_count = pl.tracks.len() as u32;
                    }
                    if let Some((pl, tracks)) = &mut self.selected_playlist {
                        if pl.kind_id() == cur_pl_kind {
                            tracks.retain(|t| t.id_u64() != Some(track_id));
                            pl.track_count = tracks.len() as u32;
                        }
                    }
                    let _ = self
                        .player_cmd_tx
                        .send(PlayerCommand::RemoveTrackFromPlaylist {
                            kind: cur_pl_kind,
                            track_id,
                        });
                    ui.close_menu();
                }
            }
        }

        ui.separator();
        let like_label = if is_liked {
            "💔  Удалить из «Мне нравится»"
        } else {
            "❤️  Добавить в «Мне нравится»"
        };
        if ui.button(like_label).clicked() {
            like_clicked = true;
            ui.close_menu();
        }
        if let Some(alb_id) = ctx_track.albums.first().and_then(|a| a.id_u64()) {
            if ui.button("💿  Перейти к альбому").clicked() {
                open_album = Some(alb_id);
                ui.close_menu();
            }
        }

        // Переход к исполнителю: один артист — обычный пункт, несколько — подменю
        // (составные вида «А & Б» разворачиваются в отдельных исполнителей).
        let resolved_artists = ctx_track.resolved_artists();
        let clickable_artists: Vec<(&str, u64)> = resolved_artists
            .iter()
            .filter_map(|(name, id)| id.map(|id| (name.as_str(), id)))
            .collect();
        match clickable_artists.as_slice() {
            [] => {}
            [(_, artist_id)] => {
                if ui.button("🎤  Перейти к исполнителю").clicked() {
                    open_artist = Some(*artist_id);
                    ui.close_menu();
                }
            }
            _ => {
                ui.menu_button("🎤  Перейти к исполнителю ▶", |ui| {
                    ui.set_min_width(200.0);
                    for (idx, (name, artist_id)) in clickable_artists.iter().enumerate() {
                        ui.push_id(("menu_artist", idx, artist_id), |ui| {
                            if ui
                                .add(egui::Button::new(
                                    egui::RichText::new(*name)
                                        .font(FontId::proportional(13.5))
                                        .color(Color32::WHITE),
                                ))
                                .clicked()
                            {
                                open_artist = Some(*artist_id);
                                ui.close_menu();
                            }
                        });
                    }
                });
            }
        }

        let is_dl = crate::core::config::is_track_downloaded(&ctx_track);
        if is_dl {
            let file_path = crate::core::config::get_downloads_dir()
                .join(crate::core::config::get_track_filename(&ctx_track));
            if ui.button("📂  Показать файл в папке").clicked() {
                crate::core::config::open_in_explorer(&file_path);
                ui.close_menu();
            }
            if ui.button("🗑  Удалить скачанный файл с ПК").clicked() {
                if crate::core::config::delete_downloaded_track(&ctx_track) {
                    self.status_text = format!("Удален файл трека: {}", ctx_track.title);
                }
                ui.close_menu();
            }
        } else {
            if ui.button("💾  Скачать трек").clicked() {
                self.status_text = format!("Скачивание: {}...", ctx_track.title);
                let _ = self
                    .player_cmd_tx
                    .send(PlayerCommand::DownloadTrack(ctx_track.clone()));
                ui.close_menu();
            }
        }
        if ui.button("📁  Перейти в папку загрузок").clicked() {
            crate::core::config::open_in_explorer(&crate::core::config::get_downloads_dir());
            ui.close_menu();
        }
        if let Some(q_idx) = extra_remove_queue {
            ui.separator();
            if ui.button("🗑  Удалить из очереди").clicked() {
                remove_queue_idx = Some(q_idx);
                ui.close_menu();
            }
        }

        (like_clicked, open_album, open_artist, remove_queue_idx)
    }

    /// Навешивает контекстное меню трека на конкретный виджет строки (фон или дочернюю кнопку)
    /// и накапливает результат в `out`.
    ///
    /// Меню нужно вешать на фон строки и на каждую дочернюю кнопку отдельно: фон
    /// регистрируется первым (см. `render_track_row`), поэтому поверх дочерних виджетов
    /// он не «наведён» и его `Response::context_menu` там не сработает.
    fn attach_track_menu(
        &mut self,
        resp: &egui::Response,
        track: &Track,
        is_liked: bool,
        extra_remove_queue: Option<usize>,
        playlist_kind_context: Option<u64>,
        out: &mut TrackMenuResult,
    ) {
        resp.context_menu(|ui| {
            out.merge(self.render_track_context_menu(
                ui,
                track,
                is_liked,
                extra_remove_queue,
                playlist_kind_context,
            ));
        });
    }

    /// Единый рендер строки трека для всех таблиц (Коллекция, Плейлисты, Альбом, Топ артиста, Все треки артиста).
    /// Зона клика строки регистрируется ДО содержимого (см. `begin_album_card_click`),
    /// поэтому дочерние кнопки (исполнители, лайк, альбом) получают клик и наведение.
    fn render_track_row(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        track: &Track,
        show_cover: bool,
        show_album_col: bool,
        title_w: f32,
        artist_w: f32,
        playlist_kind_context: Option<u64>,
    ) -> (bool, bool, Option<u64>, Option<u64>) {
        let mut play_clicked = false;
        let mut like_clicked = false;
        let mut open_album = None;
        let mut open_artist = None;

        let track_id_str = track.id_string();
        let is_current = self.current_track_id.as_deref() == Some(&track_id_str);
        let is_liked = self.liked_track_ids.contains(&track_id_str);

        ui.push_id(("track_row", i, &track_id_str), |ui| {
            let bg_color = if is_current {
                Color32::from_rgba_unmultiplied(255, 204, 0, 28)
            } else if i % 2 == 0 {
                Color32::from_rgba_unmultiplied(255, 255, 255, 5)
            } else {
                Color32::TRANSPARENT
            };

            let frame = egui::Frame::none()
                .fill(bg_color)
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(8.0, 5.0));

            // Зона клика по строке регистрируется ДО содержимого: в egui клик и наведение
            // достаются последнему зарегистрированному виджету, поэтому фон, добавленный
            // после кнопок, перехватывал бы клики по исполнителям, сердцу, альбому
            // (тот же капкан задокументирован в `begin_album_card_click`).
            let content_h = if show_cover { 30.0 } else { 28.0 };
            let row_rect = Rect::from_min_size(
                ui.cursor().min,
                Vec2::new(ui.available_width(), content_h + 10.0),
            );
            let row_resp = ui.interact(row_rect, ui.id().with("row_click"), Sense::click());

            let mut sub_clicked = false;
            let mut sub_hovered = false;
            let mut menu_res = TrackMenuResult::default();

            let _ = frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    // 1. Номер трека / индикатор воспроизведения (кликабелен для запуска трека)
                    let num_text = if is_current && self.is_playing {
                        egui::RichText::new("▶").color(Color32::from_rgb(255, 204, 0))
                    } else {
                        egui::RichText::new(format!("{}", i + 1))
                            .color(Color32::from_rgb(120, 125, 140))
                    };
                    let num_btn = egui::Button::new(num_text)
                        .fill(Color32::TRANSPARENT)
                        .frame(false);
                    if ui
                        .add_sized(Vec2::new(26.0, 28.0), num_btn)
                        .clicked_by(egui::PointerButton::Primary)
                    {
                        play_clicked = true;
                    }

                    // 2. Мини-обложка (опционально)
                    if show_cover {
                        let mini_cover_rect =
                            Rect::from_min_size(ui.cursor().min, Vec2::new(30.0, 30.0));
                        let mut has_cover = false;
                        if let Some(cover_url) = track.cover_url(100) {
                            if let Some(tex) = self.image_cache.get_or_load(&cover_url) {
                                ui.painter().image(
                                    tex.id(),
                                    mini_cover_rect,
                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                has_cover = true;
                            }
                        }
                        if !has_cover {
                            ui.painter().rect_filled(
                                mini_cover_rect,
                                Rounding::same(4.0),
                                Color32::from_rgb(32, 35, 45),
                            );
                        }
                        let (_, cov_resp) =
                            ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::click());
                        self.attach_track_menu(
                            &cov_resp,
                            track,
                            is_liked,
                            None,
                            playlist_kind_context,
                            &mut menu_res,
                        );
                        if let Some(alb_id) = track.albums.first().and_then(|a| a.id_u64()) {
                            if cov_resp.hovered() {
                                sub_hovered = true;
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if cov_resp
                                .on_hover_text("Открыть альбом")
                                .clicked_by(egui::PointerButton::Primary)
                            {
                                open_album = Some(alb_id);
                                sub_clicked = true;
                            }
                        }
                        ui.add_space(8.0);
                    }

                    // 3. Название трека (кликабельно для запуска трека)
                    let title_color = if is_current {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::WHITE
                    };
                    let is_exp = track.is_explicit();
                    let effective_title_w = if is_exp {
                        (title_w - 20.0).max(40.0)
                    } else {
                        title_w
                    };

                    let title_btn = egui::Button::new(
                        egui::RichText::new(&track.title)
                            .color(title_color)
                            .font(FontId::proportional(14.0))
                            .strong(),
                    )
                    .fill(Color32::TRANSPARENT)
                    .frame(false)
                    .truncate();

                    let title_resp = ui.add_sized(Vec2::new(effective_title_w, 28.0), title_btn);
                    if title_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if title_resp.clicked_by(egui::PointerButton::Primary) {
                        play_clicked = true;
                    }
                    self.attach_track_menu(
                        &title_resp,
                        track,
                        is_liked,
                        None,
                        playlist_kind_context,
                        &mut menu_res,
                    );

                    if is_exp {
                        ui.add_space(2.0);
                        Self::render_explicit_badge(ui, false);
                        ui.add_space(4.0);
                    }

                    // 4. Исполнители (индивидуальные ссылки + выпадающее меню `+N`, если их много)
                    let (clicked_art_id, art_clicked, art_hovered, art_responses) =
                        Self::render_artist_links(
                            ui,
                            Some(track),
                            &track.artist_names(),
                            Vec2::new(artist_w, 28.0),
                            12.5,
                            true,
                        );
                    if art_hovered {
                        sub_hovered = true;
                    }
                    if art_clicked {
                        open_artist = clicked_art_id;
                        sub_clicked = true;
                    }
                    for art_resp in &art_responses {
                        self.attach_track_menu(
                            art_resp,
                            track,
                            is_liked,
                            None,
                            playlist_kind_context,
                            &mut menu_res,
                        );
                    }

                    // 5. Альбом (опционально)
                    if show_album_col {
                        let alb_title = track
                            .albums
                            .first()
                            .map(|a| a.title_or_default())
                            .unwrap_or("");
                        let alb_btn = egui::Button::new(
                            egui::RichText::new(alb_title)
                                .color(Color32::from_rgb(140, 145, 160))
                                .font(FontId::proportional(13.0)),
                        )
                        .fill(Color32::TRANSPARENT)
                        .frame(false)
                        .truncate();
                        let alb_resp = ui.add_sized(Vec2::new(145.0, 28.0), alb_btn);
                        self.attach_track_menu(
                            &alb_resp,
                            track,
                            is_liked,
                            None,
                            playlist_kind_context,
                            &mut menu_res,
                        );
                        if let Some(alb_id) = track.albums.first().and_then(|a| a.id_u64()) {
                            if alb_resp.hovered() {
                                sub_hovered = true;
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if alb_resp
                                .on_hover_text("Перейти к альбому")
                                .clicked_by(egui::PointerButton::Primary)
                            {
                                open_album = Some(alb_id);
                                sub_clicked = true;
                            }
                        }
                    }

                    // 6. Кнопка лайка (работает сразу в строке без запуска трека)
                    ui.push_id("row_like_btn", |ui| {
                        let (h_clicked, h_hovered) = Self::render_like_button(ui, is_liked, 14.0);
                        if h_hovered {
                            sub_hovered = true;
                        }
                        if h_clicked {
                            like_clicked = true;
                            sub_clicked = true;
                        }
                    });

                    // 6.1. Значок скачанного трека (зеленая стрелка вниз с черточкой)
                    if crate::core::config::is_track_downloaded(track) {
                        ui.push_id("row_dl_badge", |ui| {
                            let (dl_clicked, dl_hovered) = Self::render_downloaded_badge(ui, 14.0);
                            if dl_hovered {
                                sub_hovered = true;
                            }
                            if dl_clicked {
                                sub_clicked = true;
                                let file_path = crate::core::config::get_downloads_dir()
                                    .join(crate::core::config::get_track_filename(track));
                                crate::core::config::open_in_explorer(&file_path);
                            }
                        });
                    }

                    // 6.5. Кнопка быстрого добавления в очередь (➕)
                    ui.push_id("row_queue_btn", |ui| {
                        let q_btn = egui::Button::new(
                            egui::RichText::new("➕")
                                .font(FontId::proportional(11.0))
                                .color(Color32::from_rgb(140, 145, 160)),
                        )
                        .fill(Color32::TRANSPARENT)
                        .frame(false);
                        let q_resp = ui.add(q_btn).on_hover_text(
                            "Добавить в очередь воспроизведения (или ПКМ по строке)",
                        );
                        if q_resp.hovered() {
                            sub_hovered = true;
                        }
                        if q_resp.clicked_by(egui::PointerButton::Primary) {
                            let _ = self
                                .player_cmd_tx
                                .send(PlayerCommand::EnqueueLast(track.clone()));
                            sub_clicked = true;
                        }
                    });

                    // 7. Длительность трека справа
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let dur_secs = track.duration_ms / 1000;
                        let dur_text = format!("{:02}:{:02}", dur_secs / 60, dur_secs % 60);
                        ui.label(
                            egui::RichText::new(dur_text)
                                .color(Color32::from_rgb(120, 125, 140))
                                .font(FontId::monospace(12.0)),
                        );
                    });
                });
            });

            // ПКМ по строке: меню на фоне (свободные места) и на широких дочерних
            // кнопках — поверх кнопки фон не «наведён», и его меню там не откроется.
            self.attach_track_menu(
                &row_resp,
                track,
                is_liked,
                None,
                playlist_kind_context,
                &mut menu_res,
            );

            if menu_res.like {
                like_clicked = true;
            }
            if menu_res.album.is_some() {
                open_album = menu_res.album;
            }
            if menu_res.artist.is_some() {
                open_artist = menu_res.artist;
            }

            // Клик по свободному месту строки (вне кнопок лайка/артиста/альбома) также запускает трек
            let bg_clicked =
                !sub_clicked && !sub_hovered && row_resp.clicked_by(egui::PointerButton::Primary);

            if !self.suppress_row_clicks && !sub_clicked && (play_clicked || bg_clicked) {
                play_clicked = true;
            }
        });

        (play_clicked, like_clicked, open_album, open_artist)
    }

    /// Специализированный рендер строки трека чарта с бейджем позиции №1..100, стрелкой динамики (▲/▼/―/★)
    /// и количеством слушателей за день.
    fn render_chart_track_row(
        &mut self,
        ui: &mut egui::Ui,
        i: usize,
        track: &Track,
        title_w: f32,
        artist_w: f32,
    ) -> (bool, bool, Option<u64>, Option<u64>) {
        let mut play_clicked = false;
        let mut like_clicked = false;
        let mut open_album = None;
        let mut open_artist = None;

        let track_id_str = track.id_string();
        let is_current = self.current_track_id.as_deref() == Some(&track_id_str);
        let is_liked = self.liked_track_ids.contains(&track_id_str);

        let chart_info = track.chart.as_ref();
        let position = chart_info.map(|c| c.position).unwrap_or((i + 1) as u32);
        let progress = chart_info
            .map(|c| c.progress)
            .unwrap_or(ChartProgress::Same);
        let shift = chart_info.and_then(|c| c.shift).unwrap_or(0);
        let listeners = chart_info.and_then(|c| c.listeners);

        ui.push_id(("chart_row", i, &track_id_str), |ui| {
            let bg_color = if is_current {
                Color32::from_rgba_unmultiplied(255, 204, 0, 28)
            } else if i % 2 == 0 {
                Color32::from_rgba_unmultiplied(255, 255, 255, 5)
            } else {
                Color32::TRANSPARENT
            };

            let frame = egui::Frame::none()
                .fill(bg_color)
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(8.0, 5.0));

            // Зона клика строки регистрируется ДО содержимого (см. `begin_album_card_click`),
            // иначе строка перехватывает клики по исполнителям/сердцу/альбому.
            let row_rect =
                Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 40.0));
            let row_resp = ui.interact(row_rect, ui.id().with("row_click"), Sense::click());

            let mut sub_clicked = false;
            let mut sub_hovered = false;
            let mut menu_res = TrackMenuResult::default();

            let _ = frame.show(ui, |ui| {
                ui.horizontal(|ui| {
                    // 1. Позиция в чарте (1..100) с динамикой (▲, ▼, ―, ★)
                    let (prog_icon, prog_color, prog_tip) = match progress {
                        ChartProgress::Up => (
                            "▲",
                            Color32::from_rgb(0, 230, 118),
                            if shift > 0 {
                                format!("Поднялся на +{shift}")
                            } else {
                                "Поднялся в чарте".to_string()
                            },
                        ),
                        ChartProgress::Down => (
                            "▼",
                            Color32::from_rgb(255, 82, 82),
                            if shift < 0 {
                                format!("Опустился на {shift}")
                            } else {
                                "Опустился в чарте".to_string()
                            },
                        ),
                        ChartProgress::New => (
                            "★",
                            Color32::from_rgb(255, 215, 0),
                            "Новинка чарта!".to_string(),
                        ),
                        ChartProgress::Same | ChartProgress::Unknown => (
                            "―",
                            Color32::from_rgb(110, 115, 130),
                            "Без изменений".to_string(),
                        ),
                    };

                    let (pos_color, is_top3) = match position {
                        1 => (Color32::from_rgb(255, 215, 0), true),   // Золото
                        2 => (Color32::from_rgb(220, 225, 235), true), // Серебро
                        3 => (Color32::from_rgb(205, 127, 50), true),  // Бронза
                        _ => (Color32::from_rgb(150, 155, 170), false),
                    };

                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;

                        // Номер или индикатор воспроизведения
                        if is_current && self.is_playing {
                            let play_icon_btn = egui::Button::new(
                                egui::RichText::new("▶")
                                    .color(Color32::from_rgb(255, 204, 0))
                                    .font(FontId::proportional(14.0))
                                    .strong(),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false);
                            if ui
                                .add_sized(Vec2::new(26.0, 28.0), play_icon_btn)
                                .clicked_by(egui::PointerButton::Primary)
                            {
                                play_clicked = true;
                            }
                        } else {
                            let pos_text = egui::RichText::new(format!("{position:2}"))
                                .color(pos_color)
                                .font(FontId::monospace(if is_top3 { 13.5 } else { 12.5 }))
                                .strong();
                            let num_btn = egui::Button::new(pos_text)
                                .fill(Color32::TRANSPARENT)
                                .frame(false);
                            if ui
                                .add_sized(Vec2::new(26.0, 28.0), num_btn)
                                .clicked_by(egui::PointerButton::Primary)
                            {
                                play_clicked = true;
                            }
                        }

                        // Иконка динамики
                        ui.add_sized(
                            Vec2::new(14.0, 28.0),
                            egui::Label::new(
                                egui::RichText::new(prog_icon)
                                    .color(prog_color)
                                    .font(FontId::proportional(11.0))
                                    .strong(),
                            ),
                        )
                        .on_hover_text(prog_tip);
                    });

                    ui.add_space(4.0);

                    // 2. Мини-обложка трека
                    let mini_cover_rect =
                        Rect::from_min_size(ui.cursor().min, Vec2::new(30.0, 30.0));
                    let mut has_cover = false;
                    if let Some(cover_url) = track.cover_url(100) {
                        if let Some(tex) = self.image_cache.get_or_load(&cover_url) {
                            ui.painter().image(
                                tex.id(),
                                mini_cover_rect,
                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                Color32::WHITE,
                            );
                            has_cover = true;
                        }
                    }
                    if !has_cover {
                        ui.painter().rect_filled(
                            mini_cover_rect,
                            Rounding::same(4.0),
                            Color32::from_rgb(32, 35, 45),
                        );
                    }
                    let (_, cov_resp) =
                        ui.allocate_exact_size(Vec2::new(30.0, 30.0), egui::Sense::click());
                    self.attach_track_menu(&cov_resp, track, is_liked, None, None, &mut menu_res);
                    if let Some(alb_id) = track.albums.first().and_then(|a| a.id_u64()) {
                        if cov_resp.hovered() {
                            sub_hovered = true;
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if cov_resp
                            .on_hover_text("Открыть альбом")
                            .clicked_by(egui::PointerButton::Primary)
                        {
                            open_album = Some(alb_id);
                            sub_clicked = true;
                        }
                    }
                    ui.add_space(8.0);

                    // 3. Название трека
                    let title_color = if is_current {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::WHITE
                    };
                    let is_exp = track.is_explicit();
                    let effective_title_w = if is_exp {
                        (title_w - 20.0).max(40.0)
                    } else {
                        title_w
                    };

                    let title_btn = egui::Button::new(
                        egui::RichText::new(&track.title)
                            .color(title_color)
                            .font(FontId::proportional(14.0))
                            .strong(),
                    )
                    .fill(Color32::TRANSPARENT)
                    .frame(false)
                    .truncate();

                    let title_resp = ui.add_sized(Vec2::new(effective_title_w, 28.0), title_btn);
                    if title_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if title_resp.clicked_by(egui::PointerButton::Primary) {
                        play_clicked = true;
                    }
                    self.attach_track_menu(&title_resp, track, is_liked, None, None, &mut menu_res);

                    if is_exp {
                        ui.add_space(2.0);
                        Self::render_explicit_badge(ui, false);
                        ui.add_space(4.0);
                    }

                    // 4. Исполнители (индивидуальные ссылки)
                    let (clicked_art_id, art_clicked, art_hovered, art_responses) =
                        Self::render_artist_links(
                            ui,
                            Some(track),
                            &track.artist_names(),
                            Vec2::new(artist_w, 28.0),
                            12.5,
                            true,
                        );
                    if art_hovered {
                        sub_hovered = true;
                    }
                    if art_clicked {
                        open_artist = clicked_art_id;
                        sub_clicked = true;
                    }
                    for art_resp in &art_responses {
                        self.attach_track_menu(
                            art_resp,
                            track,
                            is_liked,
                            None,
                            None,
                            &mut menu_res,
                        );
                    }

                    // 5. Слушатели за день (если есть) или название альбома
                    let info_text = if let Some(cnt) = listeners {
                        if cnt >= 1_000_000 {
                            format!("{:.1}M слуш.", cnt as f64 / 1_000_000.0)
                        } else if cnt >= 1_000 {
                            format!("{}K слуш.", cnt / 1_000)
                        } else {
                            format!("{cnt} слуш.")
                        }
                    } else {
                        track
                            .albums
                            .first()
                            .map(|a| a.title_or_default())
                            .unwrap_or("")
                            .to_string()
                    };

                    ui.add_sized(
                        Vec2::new(105.0, 28.0),
                        egui::Label::new(
                            egui::RichText::new(info_text)
                                .color(Color32::from_rgb(140, 145, 160))
                                .font(FontId::proportional(12.0)),
                        )
                        .truncate(),
                    );

                    // 6. Кнопка лайка
                    ui.push_id("chart_like_btn", |ui| {
                        let (h_clicked, h_hovered) = Self::render_like_button(ui, is_liked, 14.0);
                        if h_hovered {
                            sub_hovered = true;
                        }
                        if h_clicked {
                            like_clicked = true;
                            sub_clicked = true;
                        }
                    });

                    // 6.1. Значок скачанного трека
                    if crate::core::config::is_track_downloaded(track) {
                        ui.push_id("chart_dl_badge", |ui| {
                            let (dl_clicked, dl_hovered) = Self::render_downloaded_badge(ui, 14.0);
                            if dl_hovered {
                                sub_hovered = true;
                            }
                            if dl_clicked {
                                sub_clicked = true;
                                let file_path = crate::core::config::get_downloads_dir()
                                    .join(crate::core::config::get_track_filename(track));
                                crate::core::config::open_in_explorer(&file_path);
                            }
                        });
                    }

                    // 6.5. Кнопка быстрого добавления в очередь (➕)
                    ui.push_id("chart_queue_btn", |ui| {
                        let q_btn = egui::Button::new(
                            egui::RichText::new("➕")
                                .font(FontId::proportional(11.0))
                                .color(Color32::from_rgb(140, 145, 160)),
                        )
                        .fill(Color32::TRANSPARENT)
                        .frame(false);
                        let q_resp = ui.add(q_btn).on_hover_text(
                            "Добавить в очередь воспроизведения (или ПКМ по строке)",
                        );
                        if q_resp.hovered() {
                            sub_hovered = true;
                        }
                        if q_resp.clicked_by(egui::PointerButton::Primary) {
                            let _ = self
                                .player_cmd_tx
                                .send(PlayerCommand::EnqueueLast(track.clone()));
                            sub_clicked = true;
                        }
                    });

                    // 7. Длительность трека
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let dur_secs = track.duration_ms / 1000;
                        let dur_text = format!("{:02}:{:02}", dur_secs / 60, dur_secs % 60);
                        ui.label(
                            egui::RichText::new(dur_text)
                                .color(Color32::from_rgb(120, 125, 140))
                                .font(FontId::monospace(12.0)),
                        );
                    });
                });
            });

            // ПКМ по строке: меню на фоне (свободные места) и на широких дочерних
            // кнопках — поверх кнопки фон не «наведён», и его меню там не откроется.
            self.attach_track_menu(&row_resp, track, is_liked, None, None, &mut menu_res);

            if menu_res.like {
                like_clicked = true;
            }
            if menu_res.album.is_some() {
                open_album = menu_res.album;
            }
            if menu_res.artist.is_some() {
                open_artist = menu_res.artist;
            }

            // Клик по всей строке
            let bg_clicked =
                !sub_clicked && !sub_hovered && row_resp.clicked_by(egui::PointerButton::Primary);

            if !self.suppress_row_clicks && !sub_clicked && (play_clicked || bg_clicked) {
                play_clicked = true;
            }
        });

        (play_clicked, like_clicked, open_album, open_artist)
    }
}

impl eframe::App for DesktopApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.window_mode == WindowMode::Hud {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [14.0 / 255.0, 15.0 / 255.0, 19.0 / 255.0, 1.0]
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(not(target_os = "windows"))]
        let _ = frame;

        // Фокус нужен уведомлениям: после скрытия окна кадры прекращаются,
        // поэтому значение должно быть выставлено до этого.
        #[cfg(target_os = "linux")]
        // `ViewportInfo::focused` на Wayland приходит как None, поэтому берём
        // `InputState::focused` — его выставляет egui-winit по событиям окна.
        crate::core::window_control::set_focused(ctx.input(|i| i.focused));

        // HUD снят вне UI-потока (hide/show из трея): возвращаем полный режим,
        // иначе прозрачное окно нарисует капсулу посреди полного UI (B5).
        #[cfg(target_os = "linux")]
        if crate::core::window_control::take_hud_mode_reset() {
            self.window_mode = WindowMode::Full;
            self.hud_is_hovered = false;
            self.hud_anim_progress = 0.0;
            self.hud_volume_toast = None;
            ctx.request_repaint();
        }
        // show() из tokio отменяет отложенное скрытие: иначе следующий кадр
        // снова спрячет только что показанное окно.
        #[cfg(target_os = "linux")]
        if crate::core::window_control::take_start_hide_cancel() {
            self.pending_start_hide = false;
        }

        // Вход в HUD на Hyprland: предыдущий кадр применил MinInnerSize(380,74),
        // теперь композиторный resize не откатится к xdg min_size=880x500.
        #[cfg(target_os = "linux")]
        if self.pending_hud_enter {
            self.pending_hud_enter = false;
            if self.window_mode == WindowMode::Full {
                let ok = crate::core::window_control::hud_selector()
                    .map(|selector| crate::core::window_control::enter_hud(&selector))
                    .unwrap_or(false);
                if ok {
                    self.window_mode = WindowMode::Hud;
                    self.hud_anim_progress = 0.0;
                    self.hud_last_hover_time = Instant::now() - Duration::from_secs(5);
                    self.hud_geometry_warned = false;
                    self.hud_entered_at = Instant::now();
                    ctx.request_repaint();
                } else {
                    eprintln!("[WARN] HUD: композитор не применил капсулу, остаёмся в полном окне");
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(
                        880.0, 500.0,
                    )));
                }
            }
        }

        // `--tray`: прячем окно, только когда иконка уже зарегистрирована.
        #[cfg(target_os = "linux")]
        if self.pending_start_hide {
            if crate::core::window_control::is_hidden() {
                self.pending_start_hide = false;
            } else if !crate::core::window_control::own_window_mapped() {
                // Окно ещё не замаплено: `window.move` вернёт `ok` впустую.
                if self.pending_start_hide_since.elapsed() > Duration::from_secs(20) {
                    self.pending_start_hide = false;
                    eprintln!("[WARN] --tray: окно не появилось, скрывать нечего");
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            } else {
                let deadline = *self
                    .pending_start_hide_deadline
                    .get_or_insert_with(|| Instant::now() + Duration::from_secs(6));

                if crate::core::tray::is_ready() {
                    let _ = crate::core::window_control::hide(Some(ctx));
                    if crate::core::window_control::is_hidden() {
                        self.pending_start_hide = false;
                    } else if Instant::now() >= deadline {
                        self.pending_start_hide = false;
                        eprintln!("[WARN] --tray: не удалось скрыть окно, остаётся видимым");
                    } else {
                        ctx.request_repaint_after(Duration::from_millis(100));
                    }
                } else if Instant::now() >= deadline {
                    self.pending_start_hide = false;
                    eprintln!("[WARN] --tray: трей не готов, окно остаётся видимым");
                } else {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }

        let menu_open_at_start = ctx.is_context_menu_open();
        if menu_open_at_start {
            self.suppress_row_frames = 5;
        } else if self.suppress_row_frames > 0 {
            self.suppress_row_frames -= 1;
        }
        self.suppress_row_clicks =
            menu_open_at_start || self.menu_was_open || (self.suppress_row_frames > 0);
        self.menu_was_open = menu_open_at_start;
        // Инициализация Windows SMTC и системного трея при первом появлении окна
        #[cfg(target_os = "windows")]
        if self.smtc.is_none() || self.tray.is_none() {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = frame.window_handle() {
                if let RawWindowHandle::Win32(win32) = handle.as_raw() {
                    let hwnd_ptr = win32.hwnd.get() as *mut std::ffi::c_void;
                    let app_hwnd_isize = win32.hwnd.get() as isize;
                    self.app_hwnd = Some(app_hwnd_isize);

                    if self.smtc.is_none() {
                        match crate::core::smtc::SmtcService::new(
                            Some(hwnd_ptr),
                            self.player_cmd_tx.clone(),
                        ) {
                            Ok(mut smtc) => {
                                println!("[OK] Windows SMTC (System Media Transport Controls) успешно подключен.");
                                if let Some(track) = &self.current_track {
                                    smtc.set_track(
                                        track,
                                        self.duration,
                                        Some(self.smtc_cover_tx.clone()),
                                    );
                                    smtc.set_playback(self.is_playing, self.position);
                                }
                                self.smtc = Some(smtc);
                            }
                            Err(e) => {
                                eprintln!("[WARN] Не удалось инициализировать SMTC: {e}");
                            }
                        }
                    }

                    if self.tray.is_none() {
                        match crate::core::tray::TrayService::new(
                            app_hwnd_isize,
                            ctx.clone(),
                            self.player_cmd_tx.clone(),
                        ) {
                            Ok(tray) => {
                                println!(
                                    "[OK] Системный трей Windows (Tray Icon) успешно активирован."
                                );
                                tray.update_tooltip(&format!(
                                    "{} • {}",
                                    self.current_title, self.current_artist
                                ));
                                self.tray = Some(tray);
                            }
                            Err(e) => {
                                eprintln!("[WARN] Не удалось инициализировать системный трей: {e}");
                            }
                        }
                    }
                }
            }
        }

        // Инициализацию Linux MPRIS и публикацию метаданных/статуса/позиции выполняет
        // PlayerService: он работает и без кадров UI.

        // Обработка нажатия на крестик [X]:
        // Если музыка играет — сворачиваем в системный трей, продолжая играть.
        // Если музыка на паузе / остановлена — закрываем приложение полностью.
        if ctx.input(|i| i.viewport().close_requested()) {
            #[cfg(target_os = "windows")]
            if self.is_playing {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                if let Some(tray) = &self.tray {
                    tray.hide_window();
                }
            }
            #[cfg(target_os = "linux")]
            {
                use crate::core::window_control::{
                    can_hide, close_action, hide, is_hidden, CloseAction,
                };
                if close_action(can_hide(), crate::core::tray::is_ready(), self.is_playing)
                    == CloseAction::Hide
                    && hide(Some(ctx))
                    && is_hidden()
                {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
                // hide() не удался или трея нет — закрытие не отменяем.
            }
            #[cfg(not(any(windows, target_os = "linux")))]
            if self.is_playing {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
        }

        // Прием локально предзагруженных файлов обложек для Windows SMTC / MPRIS
        #[cfg(target_os = "windows")]
        while let Ok((track_id, path)) = self.smtc_cover_rx.try_recv() {
            self.with_smtc(|smtc| smtc.apply_local_cover(&track_id, &path));
        }

        // Обновляем загруженные GPU-текстуры обложек
        self.image_cache.update(ctx);
        self.ensure_yandex_icon(ctx);

        // Читаем входящие события из аудиосервиса
        while let Ok(event) = self.player_event_rx.try_recv() {
            // Пока идёт онбординг, не применяем данные прошлого аккаунта.
            let account_scoped = match &event {
                PlayerEvent::LikedTracksLoaded(_)
                | PlayerEvent::UserPlaylistsLoaded { .. }
                | PlayerEvent::LikedAlbumsLoaded(_)
                | PlayerEvent::LikedAlbumIdsLoaded(_)
                | PlayerEvent::AlbumLikeChanged { .. }
                | PlayerEvent::LikedArtistsLoaded(_)
                | PlayerEvent::PlaylistCreated(_)
                | PlayerEvent::TrackAddedToPlaylist { .. }
                | PlayerEvent::TrackRemovedFromPlaylist { .. }
                | PlayerEvent::PlaylistDetailsLoaded { .. }
                | PlayerEvent::PersonalPlaylistsLoaded(_)
                | PlayerEvent::GeneratedPlaylistTracksLoaded { .. }
                | PlayerEvent::LikeStatusChanged { .. } => true,
                _ => false,
            };
            if !self.is_authenticated && account_scoped {
                continue;
            }

            match event {
                PlayerEvent::TrackStarted { track, duration } => {
                    self.current_artist = track.artist_names();
                    self.current_track_id = Some(track.id_string());
                    self.current_title = track.title.clone();
                    self.current_cover_url = track.cover_url(200);
                    self.current_track = Some(track.clone());
                    self.duration = duration;
                    self.is_playing = true;
                    self.position = Duration::ZERO;
                    self.is_seeking = false;

                    #[cfg(target_os = "windows")]
                    {
                        let cover_tx = self.smtc_cover_tx.clone();
                        self.with_smtc(|smtc| smtc.set_track(&track, duration, Some(cover_tx)));
                    }

                    #[cfg(target_os = "windows")]
                    if let Some(tray) = &self.tray {
                        tray.update_tooltip(&format!(
                            "{} • {}",
                            self.current_title, self.current_artist
                        ));
                        if !tray.is_window_visible() {
                            tray.show_notification(
                                &self.current_title,
                                &format!("{}\nYaMusic Desktop", self.current_artist),
                            );
                        }
                    }
                }
                PlayerEvent::LikedTracksLoaded(tracks) => {
                    self.liked_track_ids = tracks.iter().map(|t| t.id_string()).collect();
                    if let Some(cur) = &mut self.current_track {
                        let cur_id = cur.id_string();
                        if let Some(found) = tracks.iter().find(|t| t.id_string() == cur_id) {
                            cur.explicit = found.explicit;
                            cur.content_warning = found.content_warning.clone();
                            cur.disclaimers = found.disclaimers.clone();
                        }
                    }
                    self.liked_tracks = tracks;
                    self.is_loading_collection = false;
                    self.collection_loaded = true;
                }
                PlayerEvent::LikeStatusChanged { track, is_liked } => {
                    let track_id = track.id_string();
                    if is_liked {
                        self.liked_track_ids.insert(track_id.clone());
                        if !self.liked_tracks.iter().any(|t| t.id_string() == track_id) {
                            self.liked_tracks.insert(0, track);
                        }
                    } else {
                        self.liked_track_ids.remove(&track_id);
                        self.liked_tracks.retain(|t| t.id_string() != track_id);
                    }
                }
                PlayerEvent::PlaybackStateChanged { is_playing } => {
                    self.is_playing = is_playing;

                    #[cfg(target_os = "windows")]
                    {
                        let position = self.position;
                        self.with_smtc(|smtc| smtc.set_playback(is_playing, position));
                    }
                }
                PlayerEvent::ModeChanged(mode) => {
                    self.playback_mode = mode;
                }
                PlayerEvent::StationChanged(station) => {
                    self.current_station = station;
                }
                PlayerEvent::PositionUpdated(pos) => {
                    if !self.is_seeking {
                        self.position = pos;
                    }

                    #[cfg(target_os = "windows")]
                    {
                        let is_playing = self.is_playing;
                        self.with_smtc(|smtc| smtc.update_position_throttled(is_playing, pos));
                    }
                }
                PlayerEvent::VolumeChanged(v) => {
                    // Публикацию в MPRIS выполняет PlayerService (он работает и в фоне)
                    self.volume = v;
                }
                PlayerEvent::AuthStateChanged {
                    authenticated,
                    display_name,
                    has_plus,
                    error,
                } => {
                    self.is_authenticated = authenticated;
                    self.is_authenticating = false;
                    if authenticated {
                        // Сетевой сбой не должен стирать уже подтверждённые имя и Плюс.
                        if display_name.is_some() || error.is_none() {
                            self.has_plus = has_plus;
                        }
                    } else {
                        self.has_plus = false;
                    }
                    if let Some(name) = display_name {
                        self.account_name = Some(name);
                    }

                    if authenticated {
                        self.auth_token_input.clear();
                        self.auth_error = error.clone();
                        if let Some(err) = &self.auth_error {
                            self.status_text = format!("Аккаунт: {err}");
                        } else {
                            self.status_text = format!(
                                "Вход выполнен: {}",
                                self.account_name.as_deref().unwrap_or("Пользователь")
                            );
                        }
                    } else {
                        self.reset_account_scoped_state();
                        self.auth_error = error;
                        if let Some(err) = &self.auth_error {
                            self.status_text = err.clone();
                        }
                        // Если приложение стартовало свёрнутым с недействительным токеном,
                        // показываем окно с экраном входа.
                        #[cfg(target_os = "linux")]
                        {
                            crate::core::window_control::show(Some(ctx));
                        }
                        #[cfg(not(target_os = "linux"))]
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        }
                    }
                }
                PlayerEvent::UserPlaylistsLoaded {
                    playlists,
                    liked_playlists,
                } => {
                    self.user_playlists = playlists;
                    self.liked_playlists = liked_playlists;
                    self.is_loading_playlists = false;
                    self.playlists_loaded = true;
                }
                PlayerEvent::LikedAlbumsLoaded(albums) => {
                    self.liked_albums = albums;
                    self.liked_album_ids =
                        self.liked_albums.iter().map(|a| a.id_string()).collect();
                    self.is_loading_albums = false;
                    self.albums_loaded = true;
                }
                PlayerEvent::LikedAlbumIdsLoaded(ids) => {
                    self.liked_album_ids = ids.into_iter().collect();
                }
                PlayerEvent::AlbumLikeChanged {
                    album,
                    is_liked,
                    reverted,
                } => {
                    let album_id = album.id_string();
                    if is_liked {
                        self.liked_album_ids.insert(album_id.clone());
                        // Только если вкладка «Мои альбомы» уже загружена: иначе не
                        // трогать список (перезагрузка вкладки подтянет актуальный набор).
                        // Проверка дубликата обязательна: иначе счётчик «(N альбомов)»
                        // и сетка получат лишние элементы.
                        if self.albums_loaded
                            && !self.liked_albums.iter().any(|a| a.id_string() == album_id)
                        {
                            // Новые сохранённые альбомы сервер отдаёт первыми.
                            self.liked_albums.insert(0, album);
                        }
                        if !reverted {
                            self.status_text = "Альбом сохранён".to_string();
                        }
                    } else {
                        self.liked_album_ids.remove(&album_id);
                        if self.albums_loaded {
                            self.liked_albums.retain(|a| a.id_string() != album_id);
                        }
                        if !reverted {
                            self.status_text = "Альбом удалён из сохранённых".to_string();
                        }
                    }
                }
                PlayerEvent::PlaylistDetailsLoaded { playlist, tracks } => {
                    self.selected_playlist = Some((playlist, tracks));
                    self.is_loading_playlist_details = false;
                }
                PlayerEvent::AlbumDetailsLoaded { album, tracks } => {
                    self.selected_album = Some((album, tracks));
                    self.is_loading_details = false;
                }
                PlayerEvent::ArtistDetailsLoaded(info) => {
                    self.selected_artist = Some(info);
                    self.is_loading_details = false;
                }
                PlayerEvent::SearchResultsLoaded(res) => {
                    self.search_results = Some(res);
                    self.is_searching = false;
                }
                PlayerEvent::ChartLoaded(playlist) => {
                    self.chart_playlist = Some(playlist);
                    self.is_loading_chart = false;
                    self.chart_loaded = true;
                }
                PlayerEvent::PersonalPlaylistsLoaded(playlists) => {
                    self.personal_playlists = playlists;
                    self.is_loading_personal = false;
                    self.personal_loaded = true;
                }
                PlayerEvent::GeneratedPlaylistTracksLoaded {
                    playlist,
                    tracks,
                    play_now: _,
                } => {
                    self.selected_personal_playlist = Some((playlist, tracks));
                    self.is_loading_personal_tracks = false;
                }
                PlayerEvent::QueueStateUpdated {
                    queue,
                    history,
                    previous_tracks,
                } => {
                    self.queue_tracks = queue;
                    self.history_tracks = history;
                    self.playlist_previous_tracks = previous_tracks;
                }
                PlayerEvent::PlaylistCreated(playlist) => {
                    self.status_text = format!("Плейлист «{}» создан", playlist.title);
                    if let Some(track) = self.pending_add_to_playlist_track.take() {
                        if let Some(track_id) = track.id_u64() {
                            let album_id = track.albums.first().and_then(|a| a.id_u64());
                            let _ = self.player_cmd_tx.send(PlayerCommand::AddTrackToPlaylist {
                                kind: playlist.kind_id(),
                                track_id,
                                album_id,
                            });
                        }
                    }
                }
                PlayerEvent::TrackAddedToPlaylist { kind, track_id } => {
                    self.status_text = "Трек добавлен в плейлист".to_string();
                    if let Some((pl, _tracks)) = &mut self.selected_playlist {
                        if pl.kind_id() == kind {
                            let owner_uid = pl.uid;
                            let _ = self
                                .player_cmd_tx
                                .send(PlayerCommand::LoadPlaylistDetails { kind, owner_uid });
                        }
                    }
                    // Обновляем список треков в локальном кэше плейлистов
                    if let Some(pl) = self.user_playlists.iter_mut().find(|p| p.kind_id() == kind) {
                        if !pl.contains_track(track_id) {
                            pl.tracks.insert(
                                0,
                                crate::core::api::PlaylistItem {
                                    id: serde_json::Value::Number(serde_json::Number::from(
                                        track_id,
                                    )),
                                    track: None,
                                    timestamp: None,
                                    recent: None,
                                    original_index: None,
                                    chart: None,
                                },
                            );
                            pl.track_count = pl.tracks.len() as u32;
                        }
                    }
                }
                PlayerEvent::TrackRemovedFromPlaylist { kind, track_id } => {
                    self.status_text = "Трек удален из плейлиста".to_string();
                    if let Some((pl, tracks)) = &mut self.selected_playlist {
                        if pl.kind_id() == kind {
                            tracks.retain(|t| t.id_u64() != Some(track_id));
                            pl.track_count = tracks.len() as u32;
                        }
                    }
                    // Обновляем список треков в локальном кэше плейлистов
                    if let Some(pl) = self.user_playlists.iter_mut().find(|p| p.kind_id() == kind) {
                        pl.tracks
                            .retain(|item| item.track_id_u64() != Some(track_id));
                        pl.track_count = pl.tracks.len() as u32;
                    }
                }
                PlayerEvent::LikedArtistsLoaded(artists) => {
                    self.liked_artists = artists;
                    self.is_loading_artists = false;
                    self.artists_loaded = true;
                }
                PlayerEvent::ShuffleChanged(is_shuffle) => {
                    self.is_shuffle = is_shuffle;
                }
                PlayerEvent::RepeatModeChanged(repeat_mode) => {
                    self.repeat_mode = repeat_mode;
                }
                PlayerEvent::StatusChanged(status) => {
                    if status.contains("Last.fm") {
                        self.lastfm_auth_pending = false;
                        self.lastfm_auth_token = None;
                        self.lastfm_auth_url = None;
                        self.app_config = crate::core::config::load_config();
                    }
                    self.status_text = status;
                }
                PlayerEvent::LastFmStatusChanged(st) => {
                    self.lastfm_state = st;
                }
                PlayerEvent::LastFmAuthStarted { token, auth_url } => {
                    self.lastfm_auth_pending = true;
                    self.lastfm_auth_token = Some(token);
                    self.lastfm_auth_url = Some(auth_url);
                    self.status_text = "Last.fm: подтвердите авторизацию в браузере...".to_string();
                }
                PlayerEvent::TrackDownloaded {
                    track,
                    file_path: _,
                } => {
                    self.status_text =
                        format!("✓ Скачан: {} — {}", track.artist_names(), track.title);
                }
                PlayerEvent::Error(err) => {
                    if err.contains("Last.fm") {
                        self.lastfm_auth_pending = false;
                    }
                    self.status_text = format!("Ошибка: {err}");
                    self.is_loading_details = false;
                    self.is_searching = false;
                    self.is_loading_chart = false;
                    self.is_loading_personal = false;
                    self.is_loading_personal_tracks = false;
                    self.is_loading_artists = false;
                    self.is_loading_albums = false;
                    self.is_loading_playlists = false;
                    self.is_loading_collection = false;
                }
            }
        }

        // Без авторизации показываем онбординг вместо основного интерфейса.
        if !self.is_authenticated {
            if self.window_mode != WindowMode::Full {
                self.switch_to_full(ctx);
            }
            self.render_auth_screen(ctx);
            // Экран входа не должен зависеть от ввода пользователя: события сервиса
            // (например, ошибка проверки) должны обрабатываться и в простое.
            ctx.request_repaint_after(Duration::from_secs(1));
            return;
        }

        // Горячая клавиша F11 — мгновенное переключение Полный плеер <-> HUD
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            if self.window_mode == WindowMode::Full {
                self.switch_to_hud(ctx);
            } else {
                self.switch_to_full(ctx);
            }
        }

        // Запускаем фоновый поток с низкоуровневым хуком клавиатуры (WH_KEYBOARD_LL) и Win32 message loop
        if !self.hotkey_watcher_started {
            self.hotkey_watcher_started = true;
            #[cfg(target_os = "windows")]
            {
                let _ = GLOBAL_EGUI_CTX.set(ctx.clone());
                std::thread::spawn(move || {
                    unsafe {
                        // WH_KEYBOARD_LL = 13
                        let _hook = SetWindowsHookExW(13, ll_keyboard_proc, 0, 0);
                        let mut msg = std::mem::zeroed::<WinMsg>();
                        while GetMessageW(
                            (&mut msg as *mut WinMsg) as *mut std::ffi::c_void,
                            0,
                            0,
                            0,
                        ) > 0
                        {
                            // Message pump для работы WH_KEYBOARD_LL
                        }
                    }
                });
            }

            #[cfg(target_os = "windows")]
            {
                // Фоновый поток GetAsyncKeyState (fallback для надежности на Windows)
                let egui_ctx = ctx.clone();
                let pending = self.pending_alt_nav.clone();
                std::thread::spawn(move || {
                    let mut prev_left = false;
                    let mut prev_right = false;
                    loop {
                        std::thread::sleep(Duration::from_millis(15));
                        let fg = is_current_process_foreground();
                        // VK_MENU (0x12), VK_LMENU (0xA4), VK_RMENU (0xA5)
                        let alt =
                            is_win_vk_down(0x12) || is_win_vk_down(0xA4) || is_win_vk_down(0xA5);
                        // VK_LEFT (0x25), VK_NUMPAD4 (0x64), либо аппаратная клавиша VK_BROWSER_BACK (0xA6)
                        let left = (alt && (is_win_vk_down(0x25) || is_win_vk_down(0x64)))
                            || is_win_vk_down(0xA6);
                        // VK_RIGHT (0x27), VK_NUMPAD6 (0x66), либо аппаратная клавиша VK_BROWSER_FORWARD (0xA7)
                        let right = (alt && (is_win_vk_down(0x27) || is_win_vk_down(0x66)))
                            || is_win_vk_down(0xA7);
                        if fg {
                            if left && !prev_left {
                                pending.store(1, std::sync::atomic::Ordering::SeqCst);
                                egui_ctx.request_repaint();
                            } else if right && !prev_right {
                                pending.store(2, std::sync::atomic::Ordering::SeqCst);
                                egui_ctx.request_repaint();
                            }
                        }
                        prev_left = left;
                        prev_right = right;
                    }
                });
            }
        }

        // Глобальные горячие клавиши и боковые кнопки мыши (Назад/Вперёд, Space, Ctrl+F, перемотка)
        let wants_kb = ctx.wants_keyboard_input();
        let os_alt_down =
            is_win_vk_down_any(0x12) || is_win_vk_down_any(0xA4) || is_win_vk_down_any(0xA5);
        let any_alt = ctx.input(|i| {
            i.modifiers.alt
                || i.events.iter().any(|ev| {
                    matches!(
                        ev,
                        egui::Event::Key {
                            pressed: true,
                            modifiers,
                            ..
                        } if modifiers.alt
                    )
                })
        }) || os_alt_down;

        let pending_nav = self
            .pending_alt_nav
            .swap(0, std::sync::atomic::Ordering::SeqCst);
        #[cfg(target_os = "windows")]
        let hook_nav = GLOBAL_NAV_SIGNAL.swap(0, std::sync::atomic::Ordering::SeqCst);
        #[cfg(not(target_os = "windows"))]
        let hook_nav = 0;

        let ctrl_f = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F));

        // Точное определение нажатия стрелок из событий egui (исключая баги эмуляции Alt+стрелок в egui)
        let mut key_event_left = false;
        let mut key_event_right = false;
        let mut key_event_up = false;
        let mut key_event_down = false;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::Key {
                    key, pressed: true, ..
                } = ev
                {
                    if *key == egui::Key::ArrowLeft {
                        key_event_left = true;
                    } else if *key == egui::Key::ArrowRight {
                        key_event_right = true;
                    } else if *key == egui::Key::ArrowUp {
                        key_event_up = true;
                    } else if *key == egui::Key::ArrowDown {
                        key_event_down = true;
                    }
                }
            }
        });
        let egui_left = key_event_left || ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
        let egui_right =
            (key_event_right || ctx.input(|i| i.key_pressed(egui::Key::ArrowRight))) && !egui_left;
        let egui_up = key_event_up || ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
        let egui_down =
            (key_event_down || ctx.input(|i| i.key_pressed(egui::Key::ArrowDown))) && !egui_up;

        // Edge-trigger: Alt+стрелки (⬅/➡ — треки, ⬆/⬇ — вкладки меню)
        let backspace_back = !wants_kb && ctx.input(|i| i.key_pressed(egui::Key::Backspace));
        let alt_left = hook_nav == 1 || pending_nav == 1 || (any_alt && egui_left);
        let alt_right = (hook_nav == 2 || pending_nav == 2 || (any_alt && egui_right)) && !alt_left;
        let alt_up = hook_nav == 3 || (any_alt && egui_up);
        let alt_down = hook_nav == 4 || (any_alt && egui_down);

        let mouse_back = ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1));
        let mouse_fwd = ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra2));

        if ctrl_f {
            self.switch_tab(Tab::Search);
            self.request_search_focus = true;
        }

        let ctrl_q = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Q));
        if ctrl_q {
            self.is_queue_open = !self.is_queue_open;
        }
        if self.is_queue_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.is_queue_open = false;
        }

        // 1. Переключение треков: Alt + ⬅ (Предыдущий трек) и Alt + ➡ (Следующий трек)
        if alt_left && self.last_alt_nav_time.elapsed() > Duration::from_millis(250) {
            self.last_alt_nav_time = Instant::now();
            let _ = self.player_cmd_tx.send(PlayerCommand::PreviousTrack);
        }
        if alt_right && self.last_alt_nav_time.elapsed() > Duration::from_millis(250) {
            self.last_alt_nav_time = Instant::now();
            let _ = self.player_cmd_tx.send(PlayerCommand::NextTrack);
        }

        // 2. Переключение вкладок меню: Alt + ⬆ (предыдущая вкладка) и Alt + ⬇ (следующая вкладка)
        if (alt_up || alt_down) && self.last_alt_nav_time.elapsed() > Duration::from_millis(220) {
            self.last_alt_nav_time = Instant::now();
            let tabs = [
                Tab::MyWave,
                Tab::Chart,
                Tab::Search,
                Tab::Playlists,
                Tab::Settings,
            ];
            let current_pos = tabs.iter().position(|t| *t == self.active_tab).unwrap_or(0);
            let next_tab = if alt_down {
                tabs[(current_pos + 1) % tabs.len()]
            } else {
                tabs[(current_pos + tabs.len() - 1) % tabs.len()]
            };
            self.switch_tab(next_tab);
            if next_tab == Tab::Chart {
                if !self.chart_loaded && !self.is_loading_chart {
                    self.is_loading_chart = true;
                    let _ = self.player_cmd_tx.send(PlayerCommand::LoadChart {
                        region: Some(self.chart_region.clone()),
                    });
                }
                if !self.personal_loaded && !self.is_loading_personal {
                    self.is_loading_personal = true;
                    let _ = self
                        .player_cmd_tx
                        .send(PlayerCommand::LoadPersonalPlaylists);
                }
            } else if next_tab == Tab::Playlists
                && !self.collection_loaded
                && !self.is_loading_collection
            {
                self.is_loading_collection = true;
                let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedTracks);
            }
        }

        // 3. Навигация по истории экранов: боковые кнопки мыши (Mouse Back / Forward) или Backspace
        if mouse_back || (backspace_back && !any_alt) {
            self.navigate_back();
        }
        if mouse_fwd {
            self.navigate_forward();
        }

        // 4. Управление воспроизведением: Space (пауза), ⬅ / ➡ без Alt (перемотка ±5с), ⬆ / ⬇ без Alt (громкость ±5%)
        if !wants_kb && !any_alt && self.last_alt_nav_time.elapsed() > Duration::from_millis(200) {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                let _ = self.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
            }
            if egui_left {
                let new_sec = (self.position.as_secs_f32() - 5.0).max(0.0);
                let new_pos = Duration::from_secs_f32(new_sec);
                self.position = new_pos;
                let _ = self.player_cmd_tx.send(PlayerCommand::Seek(new_pos));
            }
            if egui_right {
                let total_sec = self.duration.as_secs_f32().max(1.0);
                let new_sec = (self.position.as_secs_f32() + 5.0).min(total_sec);
                let new_pos = Duration::from_secs_f32(new_sec);
                self.position = new_pos;
                let _ = self.player_cmd_tx.send(PlayerCommand::Seek(new_pos));
            }
            if egui_up {
                let new_vol = ((self.volume + 0.05) * 100.0).round() / 100.0;
                let new_vol = new_vol.clamp(0.0, 1.0);
                self.volume = new_vol;
                let _ = self.player_cmd_tx.send(PlayerCommand::SetVolume(new_vol));
                self.hud_volume_toast = Some(Instant::now());
            }
            if egui_down {
                let new_vol = ((self.volume - 0.05) * 100.0).round() / 100.0;
                let new_vol = new_vol.clamp(0.0, 1.0);
                self.volume = new_vol;
                let _ = self.player_cmd_tx.send(PlayerCommand::SetVolume(new_vol));
                self.hud_volume_toast = Some(Instant::now());
            }
        }

        // Запрашиваем перерисовку: каждые 100мс во время воспроизведения для плавного таймлайна,
        // либо раз в 1 сек в фоне/паузе для своевременного ответа на ping композитора Wayland
        if self.is_playing {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }

        if self.window_mode == WindowMode::Hud {
            self.render_hud_mode(ctx);
            return;
        }

        // 1. Левая навигационная панель (Sidebar)
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .default_width(220.0)
            .frame(egui::Frame::side_top_panel(&ctx.style()).fill(Color32::from_rgb(18, 19, 24)))
            .show(ctx, |ui| {
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new("Яндекс Музыка")
                            .font(FontId::proportional(17.5))
                            .color(Color32::from_rgb(255, 204, 0))
                            .strong(),
                    );
                });

                ui.add_space(14.0);

                // Быстрое поле поиска в сайдбаре
                let mut do_search = false;
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    let edit = egui::TextEdit::singleline(&mut self.search_query)
                        .hint_text("🔍 Поиск (Ctrl+F)...")
                        .desired_width(156.0);
                    let resp = ui.add(edit);
                    if (resp.lost_focus() || resp.has_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        do_search = true;
                    }
                    let go_btn = egui::Button::new("➡")
                        .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 35))
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(26.0, 24.0));
                    if ui.add(go_btn).on_hover_text("Найти").clicked() {
                        do_search = true;
                    }
                });
                if do_search {
                    self.trigger_search();
                }

                ui.add_space(14.0);

                let nav_item = |ui: &mut egui::Ui, name: &str, tab: Tab, current: Tab| -> bool {
                    let is_active = tab == current;
                    let text_color = if is_active {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(150, 155, 170)
                    };
                    let bg_color = if is_active {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 20)
                    } else {
                        Color32::TRANSPARENT
                    };

                    let btn = egui::Button::new(
                        egui::RichText::new(name)
                            .font(FontId::proportional(15.0))
                            .color(text_color),
                    )
                    .fill(bg_color)
                    .rounding(Rounding::same(8.0))
                    .min_size(Vec2::new(190.0, 36.0));

                    ui.add(btn).clicked()
                };

                ui.vertical(|ui| {
                    ui.add_space(4.0);
                    if nav_item(ui, "🌊  Моя Волна", Tab::MyWave, self.active_tab) {
                        self.switch_tab(Tab::MyWave);
                    }
                    ui.add_space(6.0);
                    if nav_item(ui, "🔥  Главное и Чарты", Tab::Chart, self.active_tab)
                    {
                        self.switch_tab(Tab::Chart);
                        if !self.chart_loaded && !self.is_loading_chart {
                            self.is_loading_chart = true;
                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadChart {
                                region: Some(self.chart_region.clone()),
                            });
                        }
                        if !self.personal_loaded && !self.is_loading_personal {
                            self.is_loading_personal = true;
                            let _ = self
                                .player_cmd_tx
                                .send(PlayerCommand::LoadPersonalPlaylists);
                        }
                    }
                    ui.add_space(6.0);
                    if nav_item(ui, "🔍  Поиск", Tab::Search, self.active_tab) {
                        self.switch_tab(Tab::Search);
                    }
                    ui.add_space(6.0);
                    if nav_item(ui, "🎵  Коллекция", Tab::Playlists, self.active_tab) {
                        self.switch_tab(Tab::Playlists);
                        if !self.collection_loaded && !self.is_loading_collection {
                            self.is_loading_collection = true;
                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedTracks);
                        }
                    }
                    ui.add_space(6.0);
                    if nav_item(ui, "⚙️  Настройки", Tab::Settings, self.active_tab) {
                        self.switch_tab(Tab::Settings);
                    }
                });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    ui.add_space(14.0);
                    ui.label(
                        egui::RichText::new("YaMusic Native v0.1")
                            .font(FontId::proportional(11.0))
                            .color(Color32::from_rgb(90, 95, 110)),
                    );
                });
            });

        // 2. Нижняя панель плеера (Player Bar)
        egui::TopBottomPanel::bottom("player_bar")
            .resizable(false)
            .exact_height(86.0)
            .frame(egui::Frame::side_top_panel(&ctx.style()).fill(Color32::from_rgb(22, 23, 29)))
            .show(ctx, |ui| {
                let full_rect = ui.max_rect();
                let total_w = full_rect.width();

                let mut open_player_album = None;
                let mut open_player_artist = None;

                let cur_album_id = self.current_track.as_ref().and_then(|t| t.albums.first()).and_then(|a| a.id_u64());

                // 1. Правая зона (кнопки HUD, Трей, Очередь, громкость): компактная адаптивная ширина ~255px
                let right_w = 260.0_f32.min((total_w * 0.30).max(220.0));
                let right_rect = Rect::from_min_max(
                    egui::pos2(full_rect.max.x - right_w - 10.0, full_rect.min.y),
                    egui::pos2(full_rect.max.x - 10.0, full_rect.max.y),
                );

                // 2. Левая зона (обложка, название, артист, лайк): ~240px строго у левого края
                let left_max_w = 240.0_f32.min((total_w - right_w - 180.0).max(140.0));
                let left_rect = Rect::from_min_max(
                    egui::pos2(full_rect.min.x + 12.0, full_rect.min.y),
                    egui::pos2(full_rect.min.x + 12.0 + left_max_w, full_rect.max.y),
                );

                // 3. Центральная зона: пространство между левым и правым блоком, никогда не налезает на них
                let center_avail_left = left_rect.max.x + 10.0;
                let center_avail_right = right_rect.min.x - 10.0;
                let center_avail_w = (center_avail_right - center_avail_left).max(140.0);

                let desired_center_w = 360.0_f32.min(center_avail_w);
                let center_x = (full_rect.center().x - desired_center_w / 2.0)
                    .clamp(center_avail_left, (center_avail_right - desired_center_w).max(center_avail_left));

                let center_rect = Rect::from_min_max(
                    egui::pos2(center_x, full_rect.min.y),
                    egui::pos2(center_x + desired_center_w, full_rect.max.y),
                );

                // --- РЕНДЕР ЛЕВОЙ ЗОНЫ ---
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(left_rect), |ui| {
                    ui.horizontal_centered(|ui| {
                        // Обложка текущего трека (48x48)
                        let cover_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(48.0, 48.0));
                        let mut rendered_cover = false;
                        if let Some(cover_url) = &self.current_cover_url {
                            if let Some(tex) = self.image_cache.get_or_load(cover_url) {
                                ui.painter().image(
                                    tex.id(),
                                    cover_rect,
                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                                rendered_cover = true;
                            }
                        }
                        if !rendered_cover {
                            ui.painter().rect_filled(cover_rect, Rounding::same(8.0), Color32::from_rgb(38, 41, 52));
                            ui.painter().text(
                                cover_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "🎵",
                                FontId::proportional(20.0),
                                Color32::from_rgb(255, 204, 0),
                            );
                        }
                        let (_, cover_resp) = ui.allocate_exact_size(Vec2::new(48.0, 48.0), egui::Sense::click());
                        let cover_resp = cover_resp.on_hover_text("Открыть альбом (или ПКМ)");
                        if cur_album_id.is_some() && cover_resp.clicked() {
                            open_player_album = cur_album_id;
                        }
                        if let Some(track) = &self.current_track {
                            let tr = track.clone();
                            let is_liked = self.liked_track_ids.contains(&tr.id_string());
                            cover_resp.context_menu(|ui| {
                                let (lc, oa, ar, _) = self.render_track_context_menu(ui, &tr, is_liked, None, None);
                                if lc {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(tr.clone()));
                                }
                                if oa.is_some() {
                                    open_player_album = oa;
                                }
                                if ar.is_some() {
                                    open_player_artist = ar;
                                }
                            });
                        }

                        ui.add_space(8.0);

                        let info_w = (left_rect.width() - 56.0).max(60.0);
                        ui.vertical(|ui| {
                            ui.set_width(info_w);
                            ui.horizontal(|ui| {
                                let title_btn = egui::Button::new(
                                    egui::RichText::new(&self.current_title)
                                        .font(FontId::proportional(14.0))
                                        .color(Color32::WHITE)
                                        .strong(),
                                )
                                .fill(Color32::TRANSPARENT)
                                .frame(false)
                                .truncate();

                                let title_resp = ui.add(title_btn);
                                let title_resp = title_resp.on_hover_text("Перейти к альбому (или ПКМ)");
                                if cur_album_id.is_some() && title_resp.clicked() {
                                    open_player_album = cur_album_id;
                                }
                                if let Some(track) = &self.current_track {
                                    let tr = track.clone();
                                    let is_liked = self.liked_track_ids.contains(&tr.id_string());
                                    title_resp.context_menu(|ui| {
                                        let (lc, oa, ar, _) = self.render_track_context_menu(ui, &tr, is_liked, None, None);
                                        if lc {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(tr.clone()));
                                        }
                                        if oa.is_some() {
                                            open_player_album = oa;
                                        }
                                        if ar.is_some() {
                                            open_player_artist = ar;
                                        }
                                    });
                                }

                                if self.is_current_track_explicit() {
                                    Self::render_explicit_badge(ui, false);
                                }

                                if let Some(track) = &self.current_track {
                                    let is_liked = self.liked_track_ids.contains(&track.id_string());
                                    let (h_clicked, _) = Self::render_like_button(ui, is_liked, 14.0);
                                    if h_clicked {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(track.clone()));
                                    }

                                    let is_dl = crate::core::config::is_track_downloaded(track);
                                    if is_dl {
                                        let (dl_clicked, _) = Self::render_downloaded_badge(ui, 15.0);
                                        if dl_clicked {
                                            let file_path = crate::core::config::get_downloads_dir().join(crate::core::config::get_track_filename(track));
                                            crate::core::config::open_in_explorer(&file_path);
                                        }
                                    } else {
                                        let dl_btn = egui::Button::new(
                                            egui::RichText::new("💾")
                                                .font(FontId::proportional(13.0))
                                                .color(Color32::from_rgb(160, 165, 180)),
                                        )
                                        .fill(Color32::TRANSPARENT)
                                        .frame(false);
                                        let dl_resp = ui.add(dl_btn);
                                        if dl_resp.on_hover_text("Скачать трек в папку загрузок").clicked() {
                                            self.status_text = format!("Скачивание: {}...", track.title);
                                            let _ = self.player_cmd_tx.send(PlayerCommand::DownloadTrack(track.clone()));
                                        }
                                    }

                                    if self.app_config.lastfm_show_bar_icon && self.app_config.lastfm_enabled {
                                        let (fm_icon, fm_color, fm_bg, fm_tt) = match &self.lastfm_state {
                                            crate::core::scrobbler::LastFmTrackState::Disabled => {
                                                ("fm", Color32::from_rgb(110, 115, 125), Color32::TRANSPARENT, "Last.fm: Отключено".to_string())
                                            }
                                            crate::core::scrobbler::LastFmTrackState::Idle => {
                                                ("fm", Color32::from_rgb(160, 165, 180), Color32::from_rgba_unmultiplied(255, 255, 255, 12), "Last.fm: Ожидание порога скробблинга (50% длительности)".to_string())
                                            }
                                            crate::core::scrobbler::LastFmTrackState::NowPlaying => {
                                                ("fm", Color32::WHITE, Color32::from_rgb(213, 16, 7), "Last.fm: Сейчас играет (Now Playing отправлен)".to_string())
                                            }
                                            crate::core::scrobbler::LastFmTrackState::Scrobbled => {
                                                ("✓fm", Color32::from_rgb(120, 240, 120), Color32::from_rgba_unmultiplied(100, 220, 100, 30), "Last.fm: Трек успешно заскробблен!".to_string())
                                            }
                                            crate::core::scrobbler::LastFmTrackState::Error(err) => {
                                                ("!fm", Color32::from_rgb(255, 100, 100), Color32::from_rgba_unmultiplied(255, 80, 80, 30), format!("Last.fm: {err}"))
                                            }
                                        };

                                        let fm_btn = egui::Button::new(
                                            egui::RichText::new(fm_icon)
                                                .font(FontId::monospace(10.5))
                                                .color(fm_color)
                                                .strong(),
                                        )
                                        .fill(fm_bg)
                                        .rounding(Rounding::same(4.0))
                                        .min_size(Vec2::new(22.0, 16.0));

                                        let resp = ui.add(fm_btn).on_hover_text(fm_tt);
                                        if resp.clicked() {
                                            if let Some(user) = &self.app_config.lastfm_username {
                                                let user_url = format!("https://www.last.fm/user/{}", user);
                                                #[cfg(target_os = "windows")]
                                                {
                                                    let _ = std::process::Command::new("rundll32")
                                                        .args(["url.dll,FileProtocolHandler", &user_url])
                                                        .spawn();
                                                }
                                            } else {
                                                self.switch_tab(Tab::Settings);
                                            }
                                        }
                                    }
                                }
                            });

                            ui.horizontal(|ui| {
                                let (clicked_art_id, _, _, _) = Self::render_artist_links(
                                    ui,
                                    self.current_track.as_ref(),
                                    &self.current_artist,
                                    Vec2::new((info_w - 40.0).max(50.0), 18.0),
                                    11.5,
                                    false,
                                );
                                if clicked_art_id.is_some() {
                                    open_player_artist = clicked_art_id;
                                }
                                let mode_badge = match self.playback_mode {
                                    PlaybackMode::Wave => {
                                        let badge_text = if self.current_station.is_my_wave() {
                                            "• 🌊 Волна".to_string()
                                        } else {
                                            format!("• {} {}", self.current_station.icon(), self.current_station.display_title())
                                        };
                                        egui::RichText::new(badge_text)
                                            .font(FontId::proportional(10.5))
                                            .color(Color32::from_rgb(255, 204, 0))
                                    }
                                    PlaybackMode::Collection => {
                                        egui::RichText::new("• 🎵 Коллекция")
                                            .font(FontId::proportional(10.5))
                                            .color(Color32::from_rgb(130, 180, 255))
                                    }
                                };
                                ui.label(mode_badge);
                            });
                        });
                    });
                });

                // --- РЕНДЕР ЦЕНТРАЛЬНОЙ ЗОНЫ ---
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(center_rect), |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(8.0);
                        // Верх: кнопки управления
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);

                            // 1. Shuffle Button 🔀
                            let shuffle_color = if self.is_shuffle {
                                Color32::from_rgb(255, 204, 0)
                            } else {
                                Color32::from_rgb(140, 145, 160)
                            };
                            let shuffle_bg = if self.is_shuffle {
                                Color32::from_rgba_unmultiplied(255, 204, 0, 30)
                            } else {
                                Color32::TRANSPARENT
                            };
                            let shuffle_btn = egui::Button::new(
                                egui::RichText::new("🔀")
                                    .font(FontId::proportional(14.0))
                                    .color(shuffle_color),
                            )
                            .fill(shuffle_bg)
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(28.0, 28.0));

                            let shuffle_tt = if self.is_shuffle {
                                "Случайный порядок включен"
                            } else {
                                "Случайный порядок выключен"
                            };
                            if ui.add(shuffle_btn).on_hover_text(shuffle_tt).clicked() {
                                let _ = self.player_cmd_tx.send(PlayerCommand::ToggleShuffle);
                            }

                            // 2. Prev Button ⏮
                            let prev = egui::Button::new("⏮").min_size(Vec2::new(30.0, 30.0));
                            if ui.add(prev).on_hover_text("Предыдущий трек / В начало").clicked() {
                                let _ = self.player_cmd_tx.send(PlayerCommand::PreviousTrack);
                            }

                            // 3. Play / Pause Button ▶ / ⏸
                            let play_icon = if self.is_playing { "⏸" } else { "▶" };
                            let play_btn = egui::Button::new(
                                egui::RichText::new(play_icon)
                                    .color(Color32::BLACK)
                                    .font(FontId::proportional(15.0)),
                            )
                            .fill(Color32::from_rgb(255, 204, 0))
                            .rounding(Rounding::same(18.0))
                            .min_size(Vec2::new(34.0, 34.0));

                            if ui.add(play_btn).clicked() {
                                let _ = self.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
                            }

                            // 4. Next Button ⏭
                            let next = egui::Button::new("⏭").min_size(Vec2::new(30.0, 30.0));
                            if ui.add(next).on_hover_text("Следующий трек").clicked() {
                                let _ = self.player_cmd_tx.send(PlayerCommand::NextTrack);
                            }

                            // 5. Repeat Button 🔁 / 🔂
                            let (repeat_icon, repeat_color, repeat_bg, repeat_tt) = match self.repeat_mode {
                                RepeatMode::Off => ("🔁", Color32::from_rgb(140, 145, 160), Color32::TRANSPARENT, "Повтор выключен"),
                                RepeatMode::All => ("🔁", Color32::from_rgb(255, 204, 0), Color32::from_rgba_unmultiplied(255, 204, 0, 30), "Повторять весь плейлист"),
                                RepeatMode::One => ("🔂", Color32::from_rgb(255, 204, 0), Color32::from_rgba_unmultiplied(255, 204, 0, 40), "Повторять текущий трек"),
                            };
                            let repeat_btn = egui::Button::new(
                                egui::RichText::new(repeat_icon)
                                    .font(FontId::proportional(14.0))
                                    .color(repeat_color),
                            )
                            .fill(repeat_bg)
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(28.0, 28.0));

                            if ui.add(repeat_btn).on_hover_text(repeat_tt).clicked() {
                                let _ = self.player_cmd_tx.send(PlayerCommand::CycleRepeatMode);
                            }
                        });

                        ui.add_space(3.0);

                        // Низ: таймлайн с перемоткой
                        let slider_w = (desired_center_w - 85.0).clamp(100.0, 300.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);

                            let cur_sec = if self.is_seeking {
                                self.seek_target_sec as u64
                            } else {
                                self.position.as_secs()
                            };
                            ui.label(
                                egui::RichText::new(format!("{:02}:{:02}", cur_sec / 60, cur_sec % 60))
                                    .font(FontId::monospace(11.0))
                                    .color(Color32::from_rgb(150, 155, 170)),
                            );

                            let total_sec = self.duration.as_secs_f32().max(1.0);
                            let mut slider_val = if self.is_seeking {
                                self.seek_target_sec
                            } else {
                                self.position.as_secs_f32().clamp(0.0, total_sec)
                            };

                            let slider = egui::Slider::new(&mut slider_val, 0.0..=total_sec)
                                .show_value(false)
                                .trailing_fill(true);

                            let resp = ui.add_sized(Vec2::new(slider_w, 14.0), slider);
                            if resp.drag_started() {
                                self.is_seeking = true;
                            }
                            if self.is_seeking {
                                self.seek_target_sec = slider_val;
                            }
                            if resp.drag_stopped() || (resp.clicked() && !resp.dragged()) {
                                self.is_seeking = false;
                                let new_pos = Duration::from_secs_f32(slider_val);
                                self.position = new_pos;
                                let _ = self.player_cmd_tx.send(PlayerCommand::Seek(new_pos));
                            }

                            let dur_sec = self.duration.as_secs();
                            ui.label(
                                egui::RichText::new(format!("{:02}:{:02}", dur_sec / 60, dur_sec % 60))
                                    .font(FontId::monospace(11.0))
                                    .color(Color32::from_rgb(110, 115, 130)),
                            );
                        });
                    });
                });

                // --- РЕНДЕР ПРАВОЙ ЗОНЫ ---
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(right_rect), |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let hud_btn = egui::Button::new(
                                egui::RichText::new("🗗 HUD")
                                    .font(FontId::proportional(11.5))
                                    .color(Color32::from_rgb(255, 204, 0))
                                    .strong(),
                            )
                            .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 30))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(52.0, 24.0));

                            if ui.add(hud_btn).on_hover_text("Компактный мини-плеер Always-On-Top (F11)").clicked() {
                                self.switch_to_hud(ctx);
                            }

                            ui.add_space(4.0);

                            if can_hide_to_tray() {
                                let tray_btn = egui::Button::new(
                                    egui::RichText::new("📥 В трей")
                                        .font(FontId::proportional(11.0))
                                        .color(Color32::from_rgb(170, 175, 190)),
                                )
                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 14))
                                .rounding(Rounding::same(6.0))
                                .min_size(Vec2::new(56.0, 24.0));

                                if ui.add(tray_btn).on_hover_text("Свернуть окно в системный трей").clicked() {
                                    #[cfg(target_os = "windows")]
                                    if let Some(tray) = &self.tray {
                                        tray.hide_window();
                                    }
                                    #[cfg(target_os = "linux")]
                                    {
                                        let _ = crate::core::window_control::hide(Some(ctx));
                                    }
                                }
                            }

                            ui.add_space(4.0);

                            let queue_label = if self.queue_tracks.is_empty() {
                                "≡ Очередь".to_string()
                            } else {
                                format!("≡ {}", self.queue_tracks.len())
                            };
                            let is_q_active = self.is_queue_open;
                            let queue_btn = egui::Button::new(
                                egui::RichText::new(&queue_label)
                                    .font(FontId::proportional(11.0))
                                    .color(if is_q_active {
                                        Color32::from_rgb(255, 204, 0)
                                    } else {
                                        Color32::from_rgb(170, 175, 190)
                                    })
                                    .strong(),
                            )
                            .fill(if is_q_active {
                                Color32::from_rgba_unmultiplied(255, 204, 0, 30)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 14)
                            })
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(58.0, 24.0));

                            if ui.add(queue_btn).on_hover_text("Очередь воспроизведения и история (Ctrl+Q)").clicked() {
                                self.is_queue_open = !self.is_queue_open;
                            }

                            ui.add_space(6.0);

                            let mut vol = self.volume;
                            let slider = egui::Slider::new(&mut vol, 0.0..=1.0)
                                .show_value(false)
                                .trailing_fill(true);
                            let resp = ui.add_sized(Vec2::new(52.0, 14.0), slider);
                            if resp.changed() {
                                self.volume = vol;
                                let _ = self.player_cmd_tx.send(PlayerCommand::SetVolume(vol));
                            }

                            let vol_pct = (self.volume * 100.0).round() as u32;
                            let vol_icon = if self.volume == 0.0 {
                                "🔇"
                            } else if self.volume < 0.35 {
                                "🔈"
                            } else if self.volume < 0.70 {
                                "🔉"
                            } else {
                                "🔊"
                            };
                            let mute_btn = egui::Button::new(
                                egui::RichText::new(vol_icon)
                                    .font(FontId::proportional(13.5))
                                    .color(if self.volume == 0.0 {
                                        Color32::from_rgb(230, 80, 80)
                                    } else {
                                        Color32::from_rgb(180, 185, 200)
                                    }),
                            )
                            .fill(Color32::TRANSPARENT)
                            .frame(false);
                            if ui.add(mute_btn).on_hover_text(format!("Громкость: {vol_pct}%\n(клик: без звука)")).clicked() {
                                if self.volume > 0.0 {
                                    self.saved_unmute_volume = self.volume;
                                    self.volume = 0.0;
                                } else {
                                    self.volume = if self.saved_unmute_volume > 0.05 {
                                        self.saved_unmute_volume
                                    } else {
                                        0.7
                                    };
                                }
                                let _ = self.player_cmd_tx.send(PlayerCommand::SetVolume(self.volume));
                            }
                        });
                    });
                });

                if let Some(alb_id) = open_player_album {
                    self.open_album(alb_id);
                }
                if let Some(art_id) = open_player_artist {
                    self.open_artist(art_id);
                }
            });

        // 2.5. Правая панель очереди воспроизведения и истории
        if self.is_queue_open {
            self.render_queue_panel(ctx);
        }

        // 3. Центральная область контента
        let central_panel_resp = egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(14, 15, 19)))
            .show(ctx, |ui| {
                ui.add_space(24.0);
                match self.active_tab {
                    Tab::MyWave => {
                        let scroll_out = egui::ScrollArea::vertical()
                            .id_salt("my_wave_scroll")
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new(self.current_station.display_title())
                                            .font(FontId::proportional(32.0))
                                            .color(Color32::WHITE)
                                            .strong(),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(self.current_station.subtitle())
                                            .font(FontId::proportional(14.0))
                                            .color(Color32::from_rgb(130, 135, 150)),
                                    );

                                    ui.add_space(26.0);

                                    // Визуальный интерактивный диск «Моей Волны»
                                    let (rect, disc_resp) =
                                        ui.allocate_exact_size(Vec2::new(190.0, 190.0), egui::Sense::click());
                                    if disc_resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }

                                    let is_wave_active = self.playback_mode == PlaybackMode::Wave;

                                    // Аура свечения
                                    let glow_alpha = if disc_resp.hovered() { 36 } else { 18 };
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        95.0,
                                        Color32::from_rgba_unmultiplied(255, 204, 0, glow_alpha),
                                    );
                                    ui.painter().circle_stroke(
                                        rect.center(),
                                        93.0,
                                        Stroke::new(
                                            if disc_resp.hovered() { 3.0 } else { 2.0 },
                                            Color32::from_rgb(255, 204, 0),
                                        ),
                                    );

                                    let mut rendered_wave_art = false;
                                    if is_wave_active {
                                        if let Some(cover_url) = &self.current_cover_url {
                                            if let Some(tex) = self.image_cache.get_or_load(cover_url) {
                                                let inner_rect =
                                                    Rect::from_center_size(rect.center(), Vec2::new(135.0, 135.0));
                                                ui.painter().image(
                                                    tex.id(),
                                                    inner_rect,
                                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                    Color32::WHITE,
                                                );
                                                rendered_wave_art = true;
                                            }
                                        }
                                    }

                                    if !rendered_wave_art {
                                        let icon = if !is_wave_active {
                                            if disc_resp.hovered() { "▶" } else { self.current_station.icon() }
                                        } else if self.is_playing {
                                            self.current_station.icon()
                                        } else {
                                            "▶"
                                        };
                                        ui.painter().text(
                                            rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            icon,
                                            FontId::proportional(52.0),
                                            Color32::from_rgb(255, 204, 0),
                                        );
                                    }

                                    ui.add_space(26.0);

                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 0.0);

                                        let btn_text = if !is_wave_active {
                                            if self.current_station.is_my_wave() {
                                                "Включить Мою Волну"
                                            } else {
                                                "Включить эту станцию"
                                            }
                                        } else if self.is_playing {
                                            "Остановить поток"
                                        } else {
                                            "Продолжить поток"
                                        };

                                        let start_wave_btn = egui::Button::new(
                                            egui::RichText::new(btn_text)
                                                .font(FontId::proportional(15.0))
                                                .color(Color32::BLACK)
                                                .strong(),
                                        )
                                        .fill(Color32::from_rgb(255, 204, 0))
                                        .rounding(Rounding::same(22.0))
                                        .min_size(Vec2::new(190.0, 44.0));

                                        let clicked_btn = ui.add(start_wave_btn).clicked();
                                        let clicked_disc = disc_resp.clicked();

                                        if clicked_btn || clicked_disc {
                                            if !is_wave_active {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(
                                                    self.current_station.clone(),
                                                ));
                                            } else {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
                                            }
                                        }

                                        if !self.current_station.is_my_wave() {
                                            let my_wave_btn = egui::Button::new(
                                                egui::RichText::new("🌊  Вернуться к Моей Волне")
                                                    .font(FontId::proportional(14.0))
                                                    .color(Color32::WHITE)
                                                    .strong(),
                                            )
                                            .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 22))
                                            .rounding(Rounding::same(22.0))
                                            .min_size(Vec2::new(220.0, 44.0));

                                            if ui.add(my_wave_btn).clicked() {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::PlayWave);
                                            }
                                        }
                                    });
                                });

                                ui.add_space(34.0);
                                ui.separator();
                                ui.add_space(18.0);

                                // Каталог станций: Жанры, Настроения, Исполнители
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
                                    ui.label(
                                        egui::RichText::new("Тематические станции и радио")
                                            .font(FontId::proportional(18.0))
                                            .color(Color32::WHITE)
                                            .strong(),
                                    );

                                    ui.add_space(20.0);

                                    let mut render_wave_tab = |ui: &mut egui::Ui, name: &str, tab: WaveSubTab| {
                                        let is_active = self.wave_subtab == tab;
                                        let text_color = if is_active {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(140, 145, 160)
                                        };
                                        let bg_color = if is_active {
                                            Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                        } else {
                                            Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                        };

                                        let btn = egui::Button::new(
                                            egui::RichText::new(name)
                                                .font(FontId::proportional(13.5))
                                                .color(text_color)
                                                .strong(),
                                        )
                                        .fill(bg_color)
                                        .rounding(Rounding::same(8.0))
                                        .min_size(Vec2::new(125.0, 30.0));

                                        if ui.add(btn).clicked() {
                                            self.wave_subtab = tab;
                                        }
                                    };

                                    render_wave_tab(ui, "🎸  Жанры", WaveSubTab::Genres);
                                    ui.add_space(8.0);
                                    render_wave_tab(ui, "⚡  Настроения", WaveSubTab::Moods);
                                    ui.add_space(8.0);
                                    render_wave_tab(ui, "♪  По исполнителям", WaveSubTab::Artists);
                                });

                                ui.add_space(16.0);

                                match self.wave_subtab {
                                    WaveSubTab::Genres => {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                                            for station in WaveStation::popular_genres() {
                                                let is_current = self.current_station == station;
                                                let chip_label = match &station {
                                                    WaveStation::Genre { icon, name, .. } => format!("{icon}  {name}"),
                                                    _ => station.display_title(),
                                                };

                                                let btn = egui::Button::new(
                                                    egui::RichText::new(chip_label)
                                                        .font(FontId::proportional(14.0))
                                                        .color(if is_current { Color32::BLACK } else { Color32::WHITE })
                                                        .strong(),
                                                )
                                                .fill(if is_current {
                                                    Color32::from_rgb(255, 204, 0)
                                                } else {
                                                    Color32::from_rgb(26, 28, 36)
                                                })
                                                .rounding(Rounding::same(12.0))
                                                .min_size(Vec2::new(135.0, 42.0));

                                                if ui.add(btn).clicked() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(station));
                                                }
                                            }
                                        });
                                    }
                                    WaveSubTab::Moods => {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                                            for station in WaveStation::popular_moods() {
                                                let is_current = self.current_station == station;
                                                let chip_label = match &station {
                                                    WaveStation::Mood { icon, name, .. } => format!("{icon}  {name}"),
                                                    _ => station.display_title(),
                                                };

                                                let btn = egui::Button::new(
                                                    egui::RichText::new(chip_label)
                                                        .font(FontId::proportional(14.0))
                                                        .color(if is_current { Color32::BLACK } else { Color32::WHITE })
                                                        .strong(),
                                                )
                                                .fill(if is_current {
                                                    Color32::from_rgb(255, 204, 0)
                                                } else {
                                                    Color32::from_rgb(26, 28, 36)
                                                })
                                                .rounding(Rounding::same(12.0))
                                                .min_size(Vec2::new(135.0, 42.0));

                                                if ui.add(btn).clicked() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(station));
                                                }
                                            }
                                        });
                                    }
                                    WaveSubTab::Artists => {
                                        let mut seen_ids = HashSet::new();
                                        let mut artists_list = Vec::new();
                                        for track in &self.liked_tracks {
                                            for art in &track.artists {
                                                if let Some(id) = art.id_u64() {
                                                    if seen_ids.insert(id) {
                                                        artists_list.push((id, art.name.clone()));
                                                    }
                                                }
                                            }
                                        }

                                        if artists_list.is_empty() {
                                            ui.add_space(8.0);
                                            ui.label(
                                                egui::RichText::new(
                                                    "Здесь появятся ваши любимые артисты, когда загрузится коллекция треков.\nТакже вы можете открыть любого исполнителя через поиск и запустить «📻 Волна по артисту».",
                                                )
                                                .font(FontId::proportional(13.5))
                                                .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        } else {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                                                for (art_id, art_name) in artists_list.into_iter().take(40) {
                                                    let station = WaveStation::Artist {
                                                        id: art_id,
                                                        name: art_name.clone(),
                                                    };
                                                    let is_current = self.current_station == station;

                                                    let btn = egui::Button::new(
                                                        egui::RichText::new(format!("♪  {art_name}"))
                                                            .font(FontId::proportional(13.5))
                                                            .color(if is_current { Color32::BLACK } else { Color32::WHITE })
                                                            .strong(),
                                                    )
                                                    .fill(if is_current {
                                                        Color32::from_rgb(255, 204, 0)
                                                    } else {
                                                        Color32::from_rgb(26, 28, 36)
                                                    })
                                                    .rounding(Rounding::same(12.0))
                                                    .min_size(Vec2::new(125.0, 38.0));

                                                    if ui.add(btn).clicked() {
                                                        let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(station));
                                                    }
                                                }
                                            });
                                        }
                                    }
                                }

                                ui.add_space(32.0);
                            });
                        self.content_scroll_id = Some(scroll_out.id);
                    }
                    Tab::Chart => {
                        let mut play_chart_idx = None;
                        let mut toggle_like_track = None;
                        let mut open_chart_album = None;
                        let mut open_chart_artist = None;
                        let mut play_personal_playlist = None;
                        let mut open_personal_playlist = None;

                        ui.vertical(|ui| {
                            ui.add_space(4.0);

                            // Заголовок и переключатель подвкладок: [🏆 Топ-100 Чарта] и [✨ Умные подборки дня]
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Главное и Чарты")
                                        .font(FontId::proportional(24.0))
                                        .color(Color32::WHITE)
                                        .strong(),
                                );

                                ui.add_space(24.0);

                                let mut render_subtab = |ui: &mut egui::Ui, title: &str, subtab: ChartSubTab| {
                                    let is_active = self.chart_subtab == subtab;
                                    let text_color = if is_active {
                                        Color32::WHITE
                                    } else {
                                        Color32::from_rgb(140, 145, 160)
                                    };
                                    let bg_color = if is_active {
                                        Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    };

                                    let btn = egui::Button::new(
                                        egui::RichText::new(title)
                                            .font(FontId::proportional(13.5))
                                            .color(text_color)
                                            .strong(),
                                    )
                                    .fill(bg_color)
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(140.0, 30.0));

                                    if ui.add(btn).clicked() {
                                        self.chart_subtab = subtab;
                                        if subtab == ChartSubTab::Chart && !self.chart_loaded && !self.is_loading_chart {
                                            self.is_loading_chart = true;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadChart {
                                                region: Some(self.chart_region.clone()),
                                            });
                                        } else if subtab == ChartSubTab::PersonalPlaylists && !self.personal_loaded && !self.is_loading_personal {
                                            self.is_loading_personal = true;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadPersonalPlaylists);
                                        }
                                    }
                                };

                                render_subtab(ui, "🏆  Топ-100 Чарта", ChartSubTab::Chart);
                                ui.add_space(8.0);
                                render_subtab(ui, "✨  Подборки дня", ChartSubTab::PersonalPlaylists);
                            });

                            ui.add_space(14.0);

                            match self.chart_subtab {
                                ChartSubTab::Chart => {
                                    // Блок управления чартом: регионы [🇷🇺 Россия] / [🌐 Весь мир] + кнопка «Слушать чарт» + «Обновить»
                                    ui.horizontal(|ui| {
                                        let mut switch_region = None;

                                        let is_ru = self.chart_region == "russia" || self.chart_region.is_empty();
                                        let ru_btn = egui::Button::new(
                                            egui::RichText::new("🇷🇺 Россия")
                                                .font(FontId::proportional(13.0))
                                                .color(if is_ru { Color32::BLACK } else { Color32::WHITE })
                                                .strong(),
                                        )
                                        .fill(if is_ru { Color32::from_rgb(255, 204, 0) } else { Color32::from_rgb(28, 30, 38) })
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(95.0, 28.0));

                                        if ui.add(ru_btn).clicked() && !is_ru {
                                            switch_region = Some("russia".to_string());
                                        }

                                        ui.add_space(6.0);

                                        let is_world = self.chart_region == "world";
                                        let world_btn = egui::Button::new(
                                            egui::RichText::new("🌐 Весь мир")
                                                .font(FontId::proportional(13.0))
                                                .color(if is_world { Color32::BLACK } else { Color32::WHITE })
                                                .strong(),
                                        )
                                        .fill(if is_world { Color32::from_rgb(255, 204, 0) } else { Color32::from_rgb(28, 30, 38) })
                                        .rounding(Rounding::same(6.0))
                                        .min_size(Vec2::new(105.0, 28.0));

                                        if ui.add(world_btn).clicked() && !is_world {
                                            switch_region = Some("world".to_string());
                                        }

                                        if let Some(r) = switch_region {
                                            self.chart_region = r.clone();
                                            self.is_loading_chart = true;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadChart {
                                                region: Some(r),
                                            });
                                        }

                                        ui.add_space(14.0);

                                        if let Some(chart) = &self.chart_playlist {
                                            let play_all_btn = egui::Button::new(
                                                egui::RichText::new("▶  Слушать чарт")
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::BLACK)
                                                    .strong(),
                                            )
                                            .fill(Color32::from_rgb(255, 204, 0))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(125.0, 28.0));

                                            if ui.add(play_all_btn).clicked() && !chart.tracks.is_empty() {
                                                play_chart_idx = Some(0);
                                            }

                                            ui.add_space(8.0);
                                            ui.label(
                                                egui::RichText::new(format!("({} треков)", chart.tracks.len()))
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        }

                                        // Кнопка обновления
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let refresh_btn = egui::Button::new(
                                                egui::RichText::new("🔄 Обновить")
                                                    .font(FontId::proportional(12.0))
                                                    .color(Color32::from_rgb(180, 185, 200)),
                                            )
                                            .fill(Color32::from_rgb(28, 30, 38))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(85.0, 26.0));

                                            if ui.add(refresh_btn).clicked() {
                                                self.is_loading_chart = true;
                                                let _ = self.player_cmd_tx.send(PlayerCommand::LoadChart {
                                                    region: Some(self.chart_region.clone()),
                                                });
                                            }
                                        });
                                    });

                                    ui.add_space(10.0);

                                    if self.is_loading_chart && self.chart_playlist.is_none() {
                                        ui.add_space(40.0);
                                        ui.horizontal(|ui| {
                                            ui.add_space(20.0);
                                            ui.spinner();
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new("Загрузка Топ-100 чарта Яндекс Музыки...")
                                                    .font(FontId::proportional(15.0))
                                                    .color(Color32::from_rgb(255, 204, 0)),
                                            );
                                        });
                                    } else if let Some(playlist) = self.chart_playlist.clone() {
                                        let tracks = playlist.into_tracks();
                                        if tracks.is_empty() {
                                            ui.add_space(20.0);
                                            ui.label(
                                                egui::RichText::new("Треки чарта пока недоступны.")
                                                    .color(Color32::from_rgb(150, 155, 170)),
                                            );
                                        } else {
                                            // Шапка таблицы
                                            ui.horizontal(|ui| {
                                                ui.add_space(8.0);
                                                ui.add_sized(
                                                    Vec2::new(45.0, 20.0),
                                                    egui::Label::new(
                                                        egui::RichText::new("№")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(110, 115, 130))
                                                            .strong(),
                                                    ),
                                                );
                                                ui.add_space(38.0); // под мини-обложку
                                                ui.add_sized(
                                                    Vec2::new(240.0, 20.0),
                                                    egui::Label::new(
                                                        egui::RichText::new("ТРЕК")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(110, 115, 130))
                                                            .strong(),
                                                    ),
                                                );
                                                ui.add_sized(
                                                    Vec2::new(190.0, 20.0),
                                                    egui::Label::new(
                                                        egui::RichText::new("ИСПОЛНИТЕЛЬ")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(110, 115, 130))
                                                            .strong(),
                                                    ),
                                                );
                                                ui.add_sized(
                                                    Vec2::new(105.0, 20.0),
                                                    egui::Label::new(
                                                        egui::RichText::new("СЛУШАТЕЛИ")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(110, 115, 130))
                                                            .strong(),
                                                    ),
                                                );
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    ui.add_space(14.0);
                                                    ui.label(
                                                        egui::RichText::new("ВРЕМЯ")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(110, 115, 130))
                                                            .strong(),
                                                    );
                                                });
                                            });
                                            ui.separator();

                                            let row_height = 42.0;
                                            let scroll_out = egui::ScrollArea::vertical()
                                                .id_salt("chart_tracks_scroll")
                                                .auto_shrink([false, false])
                                                .show_rows(ui, row_height, tracks.len(), |ui, row_range| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                                                    for i in row_range {
                                                        let track = &tracks[i];
                                                        let (p_click, l_click, alb, art) = self.render_chart_track_row(
                                                            ui, i, track, 240.0, 190.0,
                                                        );
                                                        if p_click {
                                                            play_chart_idx = Some(i);
                                                        }
                                                        if l_click {
                                                            toggle_like_track = Some(track.clone());
                                                        }
                                                        if alb.is_some() {
                                                            open_chart_album = alb;
                                                        }
                                                        if art.is_some() {
                                                            open_chart_artist = art;
                                                        }
                                                    }
                                                });
                                            self.content_scroll_id = Some(scroll_out.id);

                                            if let Some(idx) = play_chart_idx {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                    tracks: tracks.clone(),
                                                    start_index: idx,
                                                });
                                            }
                                        }
                                    }
                                }
                                ChartSubTab::PersonalPlaylists => {
                                    if let Some((pl, tracks)) = self.selected_personal_playlist.clone() {
                                        // Детальный просмотр выбранной подборки дня
                                        ui.horizontal(|ui| {
                                            let back_btn = egui::Button::new(
                                                egui::RichText::new("← Ко всем подборкам")
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::from_rgb(255, 204, 0)),
                                            )
                                            .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 20))
                                            .rounding(Rounding::same(6.0));

                                            if ui.add(back_btn).clicked() {
                                                self.selected_personal_playlist = None;
                                            }

                                            ui.add_space(12.0);
                                            ui.label(
                                                egui::RichText::new(format!("{} {}", pl.kind_type().icon(), pl.data.title))
                                                    .font(FontId::proportional(22.0))
                                                    .color(Color32::WHITE)
                                                    .strong(),
                                            );

                                            ui.add_space(14.0);
                                            let play_all_btn = egui::Button::new(
                                                egui::RichText::new("▶  Слушать")
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::BLACK)
                                                    .strong(),
                                            )
                                            .fill(Color32::from_rgb(255, 204, 0))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(95.0, 28.0));

                                            if ui.add(play_all_btn).clicked() && !tracks.is_empty() {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                    tracks: tracks.clone(),
                                                    start_index: 0,
                                                });
                                            }

                                            ui.add_space(8.0);
                                            ui.label(
                                                egui::RichText::new(format!("({} треков)", tracks.len()))
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        });

                                        if let Some(desc) = &pl.data.description {
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(desc)
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::from_rgb(160, 165, 180)),
                                            );
                                        }

                                        ui.add_space(10.0);

                                        let mut pl_play_idx = None;
                                        let row_height = 42.0;
                                        let scroll_out = egui::ScrollArea::vertical()
                                            .id_salt("personal_playlist_tracks_scroll")
                                            .auto_shrink([false, false])
                                            .show_rows(ui, row_height, tracks.len(), |ui, row_range| {
                                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                                                for i in row_range {
                                                    let track = &tracks[i];
                                                    let (p_click, l_click, alb, art) = self.render_track_row(
                                                        ui, i, track, true, true, 240.0, 190.0, None,
                                                    );
                                                    if p_click {
                                                        pl_play_idx = Some(i);
                                                    }
                                                    if l_click {
                                                        toggle_like_track = Some(track.clone());
                                                    }
                                                    if alb.is_some() {
                                                        open_chart_album = alb;
                                                    }
                                                    if art.is_some() {
                                                        open_chart_artist = art;
                                                    }
                                                }
                                            });
                                        self.content_scroll_id = Some(scroll_out.id);

                                        if let Some(idx) = pl_play_idx {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                tracks: tracks.clone(),
                                                start_index: idx,
                                            });
                                        }
                                    } else {
                                        // Карточки персональных умных подборок
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Персональные подборки дня от алгоритмов")
                                                    .font(FontId::proportional(18.0))
                                                    .color(Color32::WHITE)
                                                    .strong(),
                                            );

                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                let refresh_btn = egui::Button::new(
                                                    egui::RichText::new("🔄 Обновить")
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::from_rgb(180, 185, 200)),
                                                )
                                                .fill(Color32::from_rgb(28, 30, 38))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(85.0, 26.0));

                                                if ui.add(refresh_btn).clicked() {
                                                    self.is_loading_personal = true;
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::LoadPersonalPlaylists);
                                                }

                                                ui.add_space(8.0);

                                                let next_btn = egui::Button::new(
                                                    egui::RichText::new("▶")
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_rgb(32, 35, 45))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(30.0, 26.0));

                                                if ui.add(next_btn).on_hover_text("Листать вправо (или колесиком мыши)").clicked() {
                                                    self.pending_carousel_scroll = Some(self.personal_scroll_offset + 290.0);
                                                }

                                                let prev_btn = egui::Button::new(
                                                    egui::RichText::new("◀")
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(Color32::from_rgb(32, 35, 45))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(30.0, 26.0));

                                                if ui.add(prev_btn).on_hover_text("Листать влево (или колесиком мыши)").clicked() {
                                                    self.pending_carousel_scroll = Some((self.personal_scroll_offset - 290.0).max(0.0));
                                                }
                                            });
                                        });

                                        ui.add_space(14.0);

                                        if self.is_loading_personal && self.personal_playlists.is_empty() {
                                            ui.add_space(30.0);
                                            ui.horizontal(|ui| {
                                                ui.add_space(20.0);
                                                ui.spinner();
                                                ui.add_space(10.0);
                                                ui.label(
                                                    egui::RichText::new("Загрузка ваших персональных плейлистов дня...")
                                                        .font(FontId::proportional(15.0))
                                                        .color(Color32::from_rgb(255, 204, 0)),
                                                );
                                            });
                                        } else if self.personal_playlists.is_empty() {
                                            ui.add_space(20.0);
                                            ui.label(
                                                egui::RichText::new("Персональные подборки пока формируются Яндекс Музыкой.")
                                                    .color(Color32::from_rgb(150, 155, 170)),
                                            );
                                        } else {
                                            let mut scroll_area = egui::ScrollArea::horizontal()
                                                .id_salt("personal_playlists_carousel")
                                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                                .auto_shrink([false, false]);

                                            if let Some(target_x) = self.pending_carousel_scroll.take() {
                                                scroll_area = scroll_area.horizontal_scroll_offset(target_x);
                                            }

                                            let scroll_out = scroll_area.show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing = Vec2::new(16.0, 0.0);

                                                        for pl in &self.personal_playlists {
                                                            let ptype = pl.kind_type();
                                                            let title = pl.data.title.clone();
                                                            let desc = pl.preview_description
                                                                .clone()
                                                                .or_else(|| pl.data.description.clone())
                                                                .unwrap_or_else(|| ptype.default_description().to_string());
                                                            let track_count = pl.data.track_count;

                                                            let card_w = 270.0;
                                                            let card_h = 165.0;

                                                            let frame = egui::Frame::none()
                                                                .fill(Color32::from_rgb(24, 26, 34))
                                                                .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 15)))
                                                                .rounding(Rounding::same(12.0))
                                                                .inner_margin(egui::Margin::same(14.0));

                                                            frame.show(ui, |ui| {
                                                                ui.set_width(card_w);
                                                                ui.set_height(card_h);

                                                                ui.vertical(|ui| {
                                                                    // Иконка + Заголовок
                                                                    ui.horizontal(|ui| {
                                                                        ui.label(
                                                                            egui::RichText::new(ptype.icon())
                                                                                .font(FontId::proportional(26.0)),
                                                                        );
                                                                        ui.add_space(6.0);
                                                                        ui.vertical(|ui| {
                                                                            ui.label(
                                                                                egui::RichText::new(&title)
                                                                                    .font(FontId::proportional(16.0))
                                                                                    .color(Color32::WHITE)
                                                                                    .strong(),
                                                                            );
                                                                            ui.label(
                                                                                egui::RichText::new(format!("{track_count} треков"))
                                                                                    .font(FontId::proportional(11.5))
                                                                                    .color(Color32::from_rgb(255, 204, 0)),
                                                                            );
                                                                        });
                                                                    });

                                                                    ui.add_space(8.0);

                                                                    // Описание
                                                                    ui.label(
                                                                        egui::RichText::new(&desc)
                                                                            .font(FontId::proportional(12.0))
                                                                            .color(Color32::from_rgb(160, 165, 180)),
                                                                    );

                                                                    ui.add_space(10.0);
                                                                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                                                                        ui.horizontal(|ui| {
                                                                            let play_btn = egui::Button::new(
                                                                                egui::RichText::new("▶  Слушать")
                                                                                    .font(FontId::proportional(12.5))
                                                                                    .color(Color32::BLACK)
                                                                                    .strong(),
                                                                            )
                                                                            .fill(Color32::from_rgb(255, 204, 0))
                                                                            .rounding(Rounding::same(6.0))
                                                                            .min_size(Vec2::new(95.0, 26.0));

                                                                            if ui.add(play_btn).clicked() {
                                                                                play_personal_playlist = Some(pl.clone());
                                                                            }

                                                                            ui.add_space(8.0);

                                                                            let open_btn = egui::Button::new(
                                                                                egui::RichText::new("Треки →")
                                                                                    .font(FontId::proportional(12.0))
                                                                                    .color(Color32::from_rgb(180, 185, 200)),
                                                                            )
                                                                            .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 15))
                                                                            .rounding(Rounding::same(6.0))
                                                                            .min_size(Vec2::new(75.0, 26.0));

                                                                            if ui.add(open_btn).clicked() {
                                                                                open_personal_playlist = Some(pl.clone());
                                                                            }
                                                                        });
                                                                    });
                                                                });
                                                            });
                                                        }
                                                    });
                                                });

                                            let cur_x = scroll_out.state.offset.x;
                                            let max_x = (scroll_out.content_size.x - scroll_out.inner_rect.width()).max(0.0);

                                            if ui.rect_contains_pointer(scroll_out.inner_rect) {
                                                let scroll_delta = ui.input(|i| i.raw_scroll_delta);
                                                if scroll_delta.y.abs() > 0.1 {
                                                    // Прокрутка колесиком мыши (delta.y) переводится в горизонтальный скролл
                                                    let new_x = (cur_x - scroll_delta.y * 2.0).clamp(0.0, max_x);
                                                    self.pending_carousel_scroll = Some(new_x);
                                                    ui.ctx().request_repaint();
                                                } else if scroll_delta.x.abs() > 0.1 {
                                                    let new_x = (cur_x - scroll_delta.x * 2.0).clamp(0.0, max_x);
                                                    self.pending_carousel_scroll = Some(new_x);
                                                    ui.ctx().request_repaint();
                                                }
                                            }
                                            self.personal_scroll_offset = cur_x;
                                        }
                                    }
                                }
                            }
                        });

                        if let Some(t) = toggle_like_track {
                            let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                        }
                        if let Some(alb_id) = open_chart_album {
                            self.open_album(alb_id);
                        }
                        if let Some(art_id) = open_chart_artist {
                            self.open_artist(art_id);
                        }
                        if let Some(pl) = play_personal_playlist {
                            self.is_loading_personal_tracks = true;
                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadGeneratedPlaylistTracks {
                                playlist: pl,
                                play_now: true,
                            });
                        }
                        if let Some(pl) = open_personal_playlist {
                            self.is_loading_personal_tracks = true;
                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadGeneratedPlaylistTracks {
                                playlist: pl,
                                play_now: false,
                            });
                        }
                    }
                    Tab::Search => {
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("Поиск в Яндекс Музыке")
                                    .font(FontId::proportional(24.0))
                                    .color(Color32::WHITE)
                                    .strong(),
                            );
                            ui.add_space(10.0);

                            let mut do_search = false;
                            ui.horizontal(|ui| {
                                let edit = egui::TextEdit::singleline(&mut self.search_query)
                                    .font(FontId::proportional(15.0))
                                    .hint_text("Введите название трека, исполнителя или альбома...")
                                    .desired_width(480.0);
                                let resp = ui.add(edit);
                                if self.request_search_focus {
                                    resp.request_focus();
                                    self.request_search_focus = false;
                                }
                                if (resp.lost_focus() || resp.has_focus())
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    do_search = true;
                                }

                                let search_btn = egui::Button::new(
                                    egui::RichText::new("🔍 Найти")
                                        .font(FontId::proportional(14.5))
                                        .color(Color32::BLACK)
                                        .strong(),
                                )
                                .fill(Color32::from_rgb(255, 204, 0))
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(100.0, 30.0));

                                if ui.add(search_btn).clicked() {
                                    do_search = true;
                                }
                            });
                            if do_search {
                                self.trigger_search();
                            }

                            ui.add_space(14.0);

                            if self.is_searching {
                                ui.add_space(24.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(12.0);
                                    ui.spinner();
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new("Ищем по каталогу Яндекс Музыки...")
                                            .font(FontId::proportional(15.0))
                                            .color(Color32::from_rgb(255, 204, 0)),
                                    );
                                });
                            } else if let Some(res) = self.search_results.clone() {
                                let mut open_alb_id = None;
                                let mut open_art_id = None;
                                let mut play_track_idx = None;
                                let mut toggle_like_track = None;
                                let mut toggle_album_like = None;

                                let scroll_out = egui::ScrollArea::vertical()
                                    .id_salt("search_scroll")
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        // 1. Исполнители (если найдены)
                                        if let Some(artists_block) = &res.artists {
                                            if !artists_block.results.is_empty() {
                                                ui.label(
                                                    egui::RichText::new("Исполнители")
                                                        .font(FontId::proportional(18.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(8.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                                                    for (idx, art) in artists_block.results.iter().take(6).enumerate() {
                                                        ui.push_id(("search_art", idx, art.id_u64()), |ui| {
                                                            let card_frame = egui::Frame::none()
                                                                .fill(Color32::from_rgb(22, 24, 31))
                                                                .rounding(Rounding::same(10.0))
                                                                .inner_margin(egui::Margin::symmetric(12.0, 10.0));

                                                            let card_resp = card_frame.show(ui, |ui| {
                                                                ui.horizontal(|ui| {
                                                                    let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(48.0, 48.0));
                                                                    let mut has_cov = false;
                                                                    if let Some(url) = art.cover_url(100) {
                                                                        if let Some(tex) = self.image_cache.get_or_load(&url) {
                                                                            ui.painter().image(
                                                                                tex.id(),
                                                                                cov_rect,
                                                                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                                                Color32::WHITE,
                                                                            );
                                                                            has_cov = true;
                                                                        }
                                                                    }
                                                                    if !has_cov {
                                                                        ui.painter().rect_filled(cov_rect, Rounding::same(24.0), Color32::from_rgb(35, 38, 50));
                                                                        ui.painter().text(
                                                                            cov_rect.center(),
                                                                            egui::Align2::CENTER_CENTER,
                                                                            "🎤",
                                                                            FontId::proportional(20.0),
                                                                            Color32::from_rgb(255, 204, 0),
                                                                        );
                                                                    }
                                                                    ui.allocate_exact_size(Vec2::new(48.0, 48.0), egui::Sense::hover());
                                                                    ui.add_space(10.0);

                                                                    ui.vertical(|ui| {
                                                                        ui.set_width(140.0);
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                egui::RichText::new(&art.name)
                                                                                    .font(FontId::proportional(14.0))
                                                                                    .color(Color32::WHITE)
                                                                                    .strong(),
                                                                            )
                                                                            .truncate(),
                                                                        );
                                                                        let genre = art.genres.first().map(|s| s.as_str()).unwrap_or("Исполнитель");
                                                                        ui.label(
                                                                            egui::RichText::new(genre)
                                                                                .font(FontId::proportional(11.5))
                                                                                .color(Color32::from_rgb(140, 145, 160)),
                                                                        );
                                                                    });
                                                                });
                                                            });

                                                            let click_resp = card_resp.response.interact(egui::Sense::click());
                                                            if click_resp.hovered() {
                                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                            }
                                                            if click_resp.clicked() {
                                                                if let Some(id) = art.id_u64() {
                                                                    open_art_id = Some(id);
                                                                }
                                                            }
                                                        });
                                                    }
                                                });
                                                ui.add_space(18.0);
                                            }
                                        }

                                        // 2. Треки (если найдены)
                                        if let Some(tracks_block) = &res.tracks {
                                            if !tracks_block.results.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(format!("Треки ({})", tracks_block.results.len()))
                                                        .font(FontId::proportional(18.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(8.0);

                                                for (i, track) in tracks_block.results.iter().enumerate() {
                                                    let (play_clicked, like_clicked, clicked_alb, clicked_art) =
                                                        self.render_track_row(ui, i, track, true, true, 205.0, 165.0, None);
                                                    if like_clicked {
                                                        toggle_like_track = Some(track.clone());
                                                    }
                                                    if let Some(alb_id) = clicked_alb {
                                                        open_alb_id = Some(alb_id);
                                                    }
                                                    if let Some(art_id) = clicked_art {
                                                        open_art_id = Some(art_id);
                                                    }
                                                    if play_clicked {
                                                        play_track_idx = Some(i);
                                                    }
                                                }
                                                ui.add_space(18.0);
                                            }
                                        }

                                        // 3. Альбомы (если найдены)
                                        if let Some(albums_block) = &res.albums {
                                            if !albums_block.results.is_empty() {
                                                ui.label(
                                                    egui::RichText::new("Альбомы")
                                                        .font(FontId::proportional(18.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(8.0);

                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(14.0, 14.0);
                                                    for (idx, alb) in albums_block.results.iter().take(10).enumerate() {
                                                        ui.push_id(("search_alb", idx, alb.id_u64()), |ui| {
                                                            let card_w = 150.0;
                                                            let card_h = 200.0;
                                                            let is_liked = self.liked_album_ids.contains(&alb.id_string());
                                                            let card_resp = Self::begin_album_card_click(
                                                                ui,
                                                                Vec2::new(card_w + 20.0, card_h + 20.0),
                                                                "album_card_click",
                                                            );
                                                            let card_frame = egui::Frame::none()
                                                                .fill(Color32::from_rgb(22, 24, 31))
                                                                .rounding(Rounding::same(10.0))
                                                                .inner_margin(egui::Margin::same(10.0));

                                                            let mut heart_clicked = false;
                                                            let _card_frame = card_frame.show(ui, |ui| {
                                                                ui.set_width(card_w);
                                                                ui.set_min_height(card_h);
                                                                ui.vertical(|ui| {
                                                                    let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(130.0, 130.0));
                                                                    let mut has_cov = false;
                                                                    if let Some(url) = alb.cover_url(200) {
                                                                        if let Some(tex) = self.image_cache.get_or_load(&url) {
                                                                            ui.painter().image(
                                                                                tex.id(),
                                                                                cov_rect,
                                                                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                                                Color32::WHITE,
                                                                            );
                                                                            has_cov = true;
                                                                        }
                                                                    }
                                                                    if !has_cov {
                                                                        ui.painter().rect_filled(cov_rect, Rounding::same(8.0), Color32::from_rgb(35, 38, 50));
                                                                        ui.painter().text(
                                                                            cov_rect.center(),
                                                                            egui::Align2::CENTER_CENTER,
                                                                            "💿",
                                                                            FontId::proportional(32.0),
                                                                            Color32::from_rgb(255, 204, 0),
                                                                        );
                                                                    }
                                                                    heart_clicked = Self::render_album_heart(
                                                                        ui,
                                                                        cov_rect,
                                                                        is_liked,
                                                                        self.is_authenticated,
                                                                    );

                                                                    ui.add_space(6.0);
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(alb.title_or_default())
                                                                                .font(FontId::proportional(13.0))
                                                                                .color(Color32::WHITE)
                                                                                .strong(),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(alb.artist_names())
                                                                                .font(FontId::proportional(11.5))
                                                                                .color(Color32::from_rgb(140, 145, 160)),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                });
                                                            });

                                                            if card_resp.hovered() && !heart_clicked {
                                                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                                            }
                                                            if card_resp.clicked() && !heart_clicked {
                                                                if let Some(id) = alb.id_u64() {
                                                                    open_alb_id = Some(id);
                                                                }
                                                            }
                                                            if heart_clicked {
                                                                toggle_album_like = Some(alb.clone());
                                                            }
                                                        });
                                                    }
                                                });
                                                ui.add_space(16.0);
                                            }
                                        }
                                    });

                                if let Some(t) = toggle_like_track {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                                }
                                if let Some(alb) = toggle_album_like {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleAlbumLike(alb));
                                }
                                if let Some(alb_id) = open_alb_id {
                                    self.open_album(alb_id);
                                }
                                if let Some(art_id) = open_art_id {
                                    self.open_artist(art_id);
                                }
                                if let Some(idx) = play_track_idx {
                                    if let Some(tracks_block) = &res.tracks {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                            tracks: tracks_block.results.clone(),
                                            start_index: idx,
                                        });
                                    }
                                }
                                self.content_scroll_id = Some(scroll_out.id);
                            } else {
                                ui.add_space(16.0);
                                ui.label(
                                    egui::RichText::new("Введите запрос выше или в боковой панели, чтобы найти любимые треки, артистов и альбомы.")
                                        .color(Color32::from_rgb(140, 145, 160)),
                                );
                            }
                        });
                    }
                    Tab::Playlists => {
                        ui.vertical(|ui| {
                            ui.add_space(4.0);

                            // Переключатель подвкладок: "♥ Мне нравится" / "📁 Плейлисты"
                            ui.horizontal(|ui| {
                                let liked_btn = egui::Button::new(
                                    egui::RichText::new("♥ Мне нравится")
                                        .font(FontId::proportional(15.0))
                                        .color(if self.collection_subtab == CollectionSubTab::Liked {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(140, 145, 160)
                                        })
                                        .strong(),
                                )
                                .fill(if self.collection_subtab == CollectionSubTab::Liked {
                                    Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                })
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(140.0, 32.0));

                                if ui.add(liked_btn).clicked() {
                                    if self.collection_subtab != CollectionSubTab::Liked || self.selected_playlist.is_some() {
                                        self.push_nav_history();
                                    }
                                    self.collection_subtab = CollectionSubTab::Liked;
                                    self.selected_playlist = None;
                                    if !self.collection_loaded && !self.is_loading_collection {
                                        self.is_loading_collection = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedTracks);
                                    }
                                }

                                ui.add_space(8.0);

                                let pl_btn = egui::Button::new(
                                    egui::RichText::new("📁 Мои плейлисты")
                                        .font(FontId::proportional(15.0))
                                        .color(if self.collection_subtab == CollectionSubTab::Playlists {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(140, 145, 160)
                                        })
                                        .strong(),
                                )
                                .fill(if self.collection_subtab == CollectionSubTab::Playlists {
                                    Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                })
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(140.0, 32.0));

                                if ui.add(pl_btn).clicked() {
                                    if self.collection_subtab != CollectionSubTab::Playlists || self.selected_playlist.is_some() {
                                        self.push_nav_history();
                                    }
                                    self.collection_subtab = CollectionSubTab::Playlists;
                                    self.selected_playlist = None;
                                    if !self.playlists_loaded && !self.is_loading_playlists {
                                        self.is_loading_playlists = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
                                    }
                                }

                                ui.add_space(8.0);

                                let albums_btn = egui::Button::new(
                                    egui::RichText::new("💿 Альбомы")
                                        .font(FontId::proportional(15.0))
                                        .color(if self.collection_subtab == CollectionSubTab::Albums {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(140, 145, 160)
                                        })
                                        .strong(),
                                )
                                .fill(if self.collection_subtab == CollectionSubTab::Albums {
                                    Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                })
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(140.0, 32.0));

                                if ui.add(albums_btn).clicked() {
                                    if self.collection_subtab != CollectionSubTab::Albums || self.selected_playlist.is_some() {
                                        self.push_nav_history();
                                    }
                                    self.collection_subtab = CollectionSubTab::Albums;
                                    self.selected_playlist = None;
                                    if !self.albums_loaded && !self.is_loading_albums {
                                        self.is_loading_albums = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedAlbums);
                                    }
                                }

                                ui.add_space(8.0);

                                let artists_btn = egui::Button::new(
                                    egui::RichText::new("🎤 Исполнители")
                                        .font(FontId::proportional(15.0))
                                        .color(if self.collection_subtab == CollectionSubTab::Artists {
                                            Color32::WHITE
                                        } else {
                                            Color32::from_rgb(140, 145, 160)
                                        })
                                        .strong(),
                                )
                                .fill(if self.collection_subtab == CollectionSubTab::Artists {
                                    Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                } else {
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                })
                                .rounding(Rounding::same(8.0))
                                .min_size(Vec2::new(140.0, 32.0));

                                if ui.add(artists_btn).clicked() {
                                    if self.collection_subtab != CollectionSubTab::Artists || self.selected_playlist.is_some() {
                                        self.push_nav_history();
                                    }
                                    self.collection_subtab = CollectionSubTab::Artists;
                                    self.selected_playlist = None;
                                    if !self.artists_loaded && !self.is_loading_artists {
                                        self.is_loading_artists = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedArtists);
                                    }
                                }
                            });

                            ui.add_space(10.0);

                            match self.collection_subtab {
                                CollectionSubTab::Liked => {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Мне нравится")
                                                .font(FontId::proportional(22.0))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        );
                                        ui.add_space(8.0);
                                        if !self.liked_tracks.is_empty() {
                                            ui.label(
                                                egui::RichText::new(format!("({} треков)", self.liked_tracks.len()))
                                                    .font(FontId::proportional(14.0))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        }
                                    });

                                    ui.add_space(8.0);

                                    if self.is_loading_collection && self.liked_tracks.is_empty() {
                                        ui.add_space(30.0);
                                        ui.horizontal(|ui| {
                                            ui.add_space(20.0);
                                            ui.spinner();
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new("Загрузка ваших любимых треков из профиля...")
                                                    .font(FontId::proportional(15.0))
                                                    .color(Color32::from_rgb(255, 204, 0)),
                                            );
                                        });
                                    } else if self.liked_tracks.is_empty() {
                                        ui.add_space(20.0);
                                        ui.label(
                                            egui::RichText::new("В коллекции пока нет треков или они еще не синхронизированы.")
                                                .color(Color32::from_rgb(150, 155, 170)),
                                        );
                                        ui.add_space(10.0);
                                        let sync_btn = egui::Button::new(
                                            egui::RichText::new("🔄 Синхронизировать любимые треки")
                                                .font(FontId::proportional(13.0))
                                                .color(Color32::from_rgb(255, 204, 0)),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 25))
                                        .rounding(Rounding::same(6.0));
                                        if ui.add(sync_btn).clicked() {
                                            self.is_loading_collection = true;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedTracks);
                                        }
                                    } else {
                                        // Шапка таблицы треков "Мне нравится"
                                        ui.horizontal(|ui| {
                                            ui.add_space(8.0);
                                            ui.set_min_height(26.0);
                                            ui.add_sized(
                                                Vec2::new(32.0, 20.0),
                                                egui::Label::new(
                                                    egui::RichText::new("#")
                                                        .color(Color32::from_rgb(100, 105, 120))
                                                        .font(FontId::proportional(12.0)),
                                                ),
                                            );
                                            ui.add_sized(
                                                Vec2::new(36.0, 20.0),
                                                egui::Label::new(""),
                                            );
                                            ui.add_sized(
                                                Vec2::new(250.0, 20.0),
                                                egui::Label::new(
                                                    egui::RichText::new("НАЗВАНИЕ")
                                                        .color(Color32::from_rgb(100, 105, 120))
                                                        .font(FontId::proportional(12.0)),
                                                ),
                                            );
                                            ui.add_sized(
                                                Vec2::new(220.0, 20.0),
                                                egui::Label::new(
                                                    egui::RichText::new("ИСПОЛНИТЕЛЬ")
                                                        .color(Color32::from_rgb(100, 105, 120))
                                                        .font(FontId::proportional(12.0)),
                                                ),
                                            );
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.add_space(16.0);
                                                ui.label(
                                                    egui::RichText::new("ВРЕМЯ")
                                                        .color(Color32::from_rgb(100, 105, 120))
                                                        .font(FontId::proportional(12.0)),
                                                );
                                            });
                                        });

                                        ui.separator();

                                        let mut play_index = None;
                                        let mut toggle_like_track = None;
                                        let mut open_row_album = None;
                                        let mut open_row_artist = None;
                                        let row_height = 42.0;
                                        let tracks_snapshot = self.liked_tracks.clone();
                                        let total_rows = tracks_snapshot.len();

                                        let scroll_out = egui::ScrollArea::vertical()
                                            .id_salt("liked_tracks_scroll")
                                            .auto_shrink([false, false])
                                            .show_rows(ui, row_height, total_rows, |ui, row_range| {
                                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                                                for i in row_range {
                                                    let track = &tracks_snapshot[i];
                                                    let (p_click, l_click, alb, art) = self.render_track_row(
                                                        ui, i, track, true, false, 240.0, 220.0, None,
                                                    );
                                                    if p_click {
                                                        play_index = Some(i);
                                                    }
                                                    if l_click {
                                                        toggle_like_track = Some(track.clone());
                                                    }
                                                    if alb.is_some() {
                                                        open_row_album = alb;
                                                    }
                                                    if art.is_some() {
                                                        open_row_artist = art;
                                                    }
                                                }
                                            });
                                        self.content_scroll_id = Some(scroll_out.id);

                                        if let Some(t) = toggle_like_track {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                                        }
                                        if let Some(alb_id) = open_row_album {
                                            self.open_album(alb_id);
                                        }
                                        if let Some(art_id) = open_row_artist {
                                            self.open_artist(art_id);
                                        }

                                        if let Some(idx) = play_index {
                                            let _ = self.player_cmd_tx.send(
                                                PlayerCommand::PlayTrackList {
                                                    tracks: self.liked_tracks.clone(),
                                                    start_index: idx,
                                                },
                                            );
                                        }
                                    }
                                }
                                CollectionSubTab::Playlists => {
                                    let mut close_playlist = false;
                                    let mut pl_open_album = None;
                                    let mut pl_open_artist = None;
                                    if let Some((pl, tracks)) = self.selected_playlist.clone() {
                                        // Режим просмотра треков выбранного плейлиста
                                        ui.horizontal(|ui| {
                                            if ui.button(egui::RichText::new("⬅ Назад к плейлистам").font(FontId::proportional(14.0))).clicked() {
                                                close_playlist = true;
                                            }
                                        });

                                        ui.add_space(10.0);

                                        // Шапка плейлиста: обложка, название, автор, кол-во треков
                                        ui.horizontal(|ui| {
                                            let pl_cover_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(100.0, 100.0));
                                            let mut pl_cover_rendered = false;
                                            if let Some(c_url) = pl.cover_url(200) {
                                                if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                    ui.painter().image(
                                                        tex.id(),
                                                        pl_cover_rect,
                                                        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                        Color32::WHITE,
                                                    );
                                                    pl_cover_rendered = true;
                                                }
                                            }
                                            if !pl_cover_rendered {
                                                ui.painter().rect_filled(pl_cover_rect, Rounding::same(8.0), Color32::from_rgb(35, 38, 50));
                                                ui.painter().text(
                                                    pl_cover_rect.center(),
                                                    egui::Align2::CENTER_CENTER,
                                                    "🎵",
                                                    FontId::proportional(32.0),
                                                    Color32::from_rgb(255, 204, 0),
                                                );
                                            }
                                            ui.allocate_exact_size(Vec2::new(100.0, 100.0), egui::Sense::hover());

                                            ui.add_space(16.0);
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    egui::RichText::new(&pl.title)
                                                        .font(FontId::proportional(22.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(4.0);
                                                let author_str = pl.owner.as_ref()
                                                    .and_then(|o| o.name.as_deref().or(o.display_name.as_deref()))
                                                    .unwrap_or("Вы");
                                                ui.label(
                                                    egui::RichText::new(format!("Автор: {}  •  {} треков", author_str, tracks.len()))
                                                        .font(FontId::proportional(14.0))
                                                        .color(Color32::from_rgb(150, 155, 170)),
                                                );

                                                ui.add_space(10.0);
                                                let play_all_btn = egui::Button::new(
                                                    egui::RichText::new("▶  Слушать плейлист")
                                                        .font(FontId::proportional(14.0))
                                                        .color(Color32::BLACK)
                                                        .strong(),
                                                )
                                                .fill(Color32::from_rgb(255, 204, 0))
                                                .rounding(Rounding::same(16.0))
                                                .min_size(Vec2::new(170.0, 34.0));

                                                if ui.add(play_all_btn).clicked() && !tracks.is_empty() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                        tracks: tracks.clone(),
                                                        start_index: 0,
                                                    });
                                                }
                                            });
                                        });

                                        ui.add_space(16.0);

                                        if tracks.is_empty() {
                                            ui.label(
                                                egui::RichText::new("В этом плейлисте нет треков.")
                                                    .color(Color32::from_rgb(150, 155, 170)),
                                            );
                                        } else {
                                            // Таблица треков плейлиста
                                            ui.horizontal(|ui| {
                                                ui.add_space(8.0);
                                                ui.set_min_height(24.0);
                                                ui.add_sized(Vec2::new(32.0, 20.0), egui::Label::new(egui::RichText::new("#").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                                ui.add_sized(Vec2::new(36.0, 20.0), egui::Label::new(""));
                                                ui.add_sized(Vec2::new(250.0, 20.0), egui::Label::new(egui::RichText::new("НАЗВАНИЕ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                                ui.add_sized(Vec2::new(220.0, 20.0), egui::Label::new(egui::RichText::new("ИСПОЛНИТЕЛЬ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    ui.add_space(16.0);
                                                    ui.label(egui::RichText::new("ВРЕМЯ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0)));
                                                });
                                            });
                                            ui.separator();

                                            let mut pl_play_idx = None;
                                            let mut pl_toggle_like = None;
                                            let row_height = 42.0;

                                            let scroll_out = egui::ScrollArea::vertical()
                                                .id_salt("playlist_details_scroll")
                                                .auto_shrink([false, false])
                                                .show_rows(ui, row_height, tracks.len(), |ui, row_range| {
                                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                                                    for i in row_range {
                                                        let track = &tracks[i];
                                                        // «Удалить из этого плейлиста» — только для собственных:
                                                        // у сохранённого чужого плейлиста прав на правку нет.
                                                        let is_own_playlist = self.user_playlists.iter()
                                                            .any(|p| p.kind_id() == pl.kind_id() && p.uid == pl.uid);
                                                        let cur_pl_kind = if is_own_playlist { Some(pl.kind_id()) } else { None };
                                                        let (p_click, l_click, alb, art) = self.render_track_row(
                                                            ui, i, track, true, false, 240.0, 220.0, cur_pl_kind,
                                                        );
                                                        if p_click {
                                                            pl_play_idx = Some(i);
                                                        }
                                                        if l_click {
                                                            pl_toggle_like = Some(track.clone());
                                                        }
                                                        if alb.is_some() {
                                                            pl_open_album = alb;
                                                        }
                                                        if art.is_some() {
                                                            pl_open_artist = art;
                                                        }
                                                    }
                                                });
                                            self.content_scroll_id = Some(scroll_out.id);

                                            if let Some(t) = pl_toggle_like {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                                            }

                                            if let Some(idx) = pl_play_idx {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                    tracks: tracks.clone(),
                                                    start_index: idx,
                                                });
                                            }
                                        }
                                    }

                                    if let Some(alb_id) = pl_open_album {
                                        self.open_album(alb_id);
                                    }
                                    if let Some(art_id) = pl_open_artist {
                                        self.open_artist(art_id);
                                    }

                                    if close_playlist {
                                        if !self.nav_back_stack.is_empty() {
                                            self.navigate_back();
                                        } else {
                                            self.selected_playlist = None;
                                        }
                                    }

                                    if self.selected_playlist.is_none() {
                                        // Экран со списком плейлистов пользователя
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Мои плейлисты")
                                                    .font(FontId::proportional(22.0))
                                                    .color(Color32::WHITE)
                                                    .strong(),
                                            );
                                            ui.add_space(8.0);
                                            if !self.user_playlists.is_empty() {
                                                ui.label(
                                                    egui::RichText::new(format!("({} плейлистов)", self.user_playlists.len()))
                                                        .font(FontId::proportional(14.0))
                                                        .color(Color32::from_rgb(140, 145, 160)),
                                                );
                                            }

                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                ui.add_space(10.0);
                                                let create_btn = egui::Button::new(
                                                    egui::RichText::new("➕  Создать плейлист")
                                                        .font(FontId::proportional(13.0))
                                                        .color(Color32::BLACK)
                                                        .strong(),
                                                )
                                                .fill(Color32::from_rgb(255, 204, 0))
                                                .rounding(Rounding::same(8.0))
                                                .min_size(Vec2::new(140.0, 30.0));

                                                if ui.add(create_btn).clicked() {
                                                    self.create_playlist_dialog_open = true;
                                                    self.request_create_playlist_focus = true;
                                                    self.new_playlist_title.clear();
                                                    self.pending_add_to_playlist_track = None;
                                                }
                                            });
                                        });

                                        ui.add_space(10.0);

                                        if self.is_loading_playlists && self.user_playlists.is_empty() {
                                            ui.add_space(30.0);
                                            ui.horizontal(|ui| {
                                                ui.add_space(20.0);
                                                ui.spinner();
                                                ui.add_space(10.0);
                                                ui.label(
                                                    egui::RichText::new("Загрузка ваших плейлистов из Яндекс Музыки...")
                                                        .font(FontId::proportional(15.0))
                                                        .color(Color32::from_rgb(255, 204, 0)),
                                                );
                                            });
                                        } else if self.user_playlists.is_empty() && self.liked_playlists.is_empty() {
                                            ui.add_space(20.0);
                                            ui.label(
                                                egui::RichText::new("Плейлисты не найдены.")
                                                    .color(Color32::from_rgb(150, 155, 170)),
                                            );
                                        } else {
                                            let mut open_playlist = None;

                                            let scroll_out = egui::ScrollArea::vertical()
                                                .id_salt("user_playlists_scroll")
                                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    if let Some(opened) = Self::render_playlist_cards(ui, &mut self.image_cache, &self.user_playlists) {
                                                        open_playlist = Some(opened);
                                                    }

                                                    if !self.liked_playlists.is_empty() {
                                                        ui.add_space(8.0);
                                                        ui.horizontal(|ui| {
                                                            ui.label(
                                                                egui::RichText::new("Понравившиеся плейлисты")
                                                                    .font(FontId::proportional(18.0))
                                                                    .color(Color32::WHITE)
                                                                    .strong(),
                                                            );
                                                            ui.add_space(8.0);
                                                            ui.label(
                                                                egui::RichText::new(format!("({} плейлистов)", self.liked_playlists.len()))
                                                                    .font(FontId::proportional(14.0))
                                                                    .color(Color32::from_rgb(140, 145, 160)),
                                                            );
                                                        });
                                                        ui.add_space(12.0);
                                                        if let Some(opened) = Self::render_playlist_cards(ui, &mut self.image_cache, &self.liked_playlists) {
                                                            open_playlist = Some(opened);
                                                        }
                                                    }

                                                    ui.add_space(40.0);
                                                });
                                            self.content_scroll_id = Some(scroll_out.id);

                                            if let Some((kind, owner_uid)) = open_playlist {
                                                self.push_nav_history();
                                                self.is_loading_playlist_details = true;
                                                let _ = self.player_cmd_tx.send(PlayerCommand::LoadPlaylistDetails { kind, owner_uid });
                                            }
                                        }
                                    }
                                }
                                CollectionSubTab::Albums => {
                                    if !self.albums_loaded && !self.is_loading_albums {
                                        self.is_loading_albums = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedAlbums);
                                    }

                                    // Экран со списком сохраненных альбомов пользователя
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Мои альбомы")
                                                .font(FontId::proportional(22.0))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        );
                                        ui.add_space(8.0);
                                        if !self.liked_albums.is_empty() {
                                            ui.label(
                                                egui::RichText::new(format!("({} альбомов)", self.liked_albums.len()))
                                                    .font(FontId::proportional(14.0))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        }

                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let refresh_btn = egui::Button::new(
                                                egui::RichText::new("🔄 Обновить")
                                                    .font(FontId::proportional(12.5))
                                                    .color(Color32::from_rgb(180, 185, 200)),
                                            )
                                            .fill(Color32::from_rgb(28, 30, 38))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(95.0, 26.0));

                                            if ui.add(refresh_btn).clicked() {
                                                self.is_loading_albums = true;
                                                let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedAlbums);
                                            }
                                        });
                                    });

                                    ui.add_space(10.0);

                                    if self.is_loading_albums && self.liked_albums.is_empty() {
                                        ui.add_space(30.0);
                                        ui.horizontal(|ui| {
                                            ui.add_space(20.0);
                                            ui.spinner();
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new("Загрузка ваших сохраненных альбомов из Яндекс Музыки...")
                                                    .font(FontId::proportional(15.0))
                                                    .color(Color32::from_rgb(255, 204, 0)),
                                            );
                                        });
                                    } else if self.liked_albums.is_empty() {
                                        ui.add_space(20.0);
                                        ui.label(
                                            egui::RichText::new("Сохраненные альбомы не найдены.")
                                                .color(Color32::from_rgb(150, 155, 170)),
                                        );
                                    } else {
                                        let mut open_alb_id = None;
                                        let mut toggle_album_like = None;

                                        let scroll_out = egui::ScrollArea::vertical()
                                            .id_salt("liked_albums_scroll")
                                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                let avail_w = ui.available_width();
                                                let card_w = 170.0;
                                                let spacing = 16.0;
                                                let cols = ((avail_w + spacing) / (card_w + spacing)).floor().max(1.0) as usize;

                                                for chunk in self.liked_albums.chunks(cols) {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing = Vec2::new(spacing, 0.0);

                                                        for (idx, alb) in chunk.iter().enumerate() {
                                                            ui.push_id(("liked_alb", idx, alb.id_u64()), |ui| {
                                                                let card_h = 245.0;
                                                                let is_liked = self.liked_album_ids.contains(&alb.id_string());
                                                                let mut heart_clicked = false;
                                                                let card_resp = Self::begin_album_card_click(
                                                                    ui,
                                                                    Vec2::new(card_w + 20.0, card_h + 20.0),
                                                                    "album_card_click",
                                                                );

                                                                let frame = egui::Frame::none()
                                                                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 7))
                                                                    .rounding(Rounding::same(8.0))
                                                                    .inner_margin(egui::Margin::same(10.0));

                                                                let _frame = frame.show(ui, |ui| {
                                                                    ui.set_width(card_w);
                                                                    ui.set_height(card_h);
                                                                    ui.vertical(|ui| {
                                                                        // Обложка альбома (150x150)
                                                                        let cover_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(150.0, 150.0));
                                                                        let mut rendered_cover = false;
                                                                        if let Some(c_url) = alb.cover_url(200) {
                                                                            if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                                                ui.painter().image(
                                                                                    tex.id(),
                                                                                    cover_rect,
                                                                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                                                    Color32::WHITE,
                                                                                );
                                                                                rendered_cover = true;
                                                                            }
                                                                        }
                                                                        if !rendered_cover {
                                                                            ui.painter().rect_filled(cover_rect, Rounding::same(6.0), Color32::from_rgb(32, 35, 45));
                                                                            ui.painter().text(
                                                                                cover_rect.center(),
                                                                                egui::Align2::CENTER_CENTER,
                                                                                "💿",
                                                                                FontId::proportional(40.0),
                                                                                Color32::from_rgb(255, 204, 0),
                                                                            );
                                                                        }
                                                                        heart_clicked = Self::render_album_heart(
                                                                            ui,
                                                                            cover_rect,
                                                                            is_liked,
                                                                            self.is_authenticated,
                                                                        );

                                                                        ui.add_space(8.0);
                                                                        ui.add(
                                                                            egui::Label::new(
                                                                                egui::RichText::new(alb.title_or_default())
                                                                                    .font(FontId::proportional(14.0))
                                                                                    .color(Color32::WHITE)
                                                                                    .strong(),
                                                                            )
                                                                            .truncate(),
                                                                        );

                                                                        let artist_text = alb.artist_names();
                                                                        if !artist_text.is_empty() {
                                                                            ui.add(
                                                                                egui::Label::new(
                                                                                    egui::RichText::new(&artist_text)
                                                                                        .font(FontId::proportional(12.0))
                                                                                        .color(Color32::from_rgb(170, 175, 190)),
                                                                                )
                                                                                .truncate(),
                                                                            );
                                                                        }

                                                                        let meta_text = match (alb.year, alb.track_count) {
                                                                            (Some(y), count) if count > 0 => format!("{y}  •  {count} треков"),
                                                                            (Some(y), _) => format!("{y}"),
                                                                            (None, count) if count > 0 => format!("{count} треков"),
                                                                            _ => String::new(),
                                                                        };
                                                                        if !meta_text.is_empty() {
                                                                            ui.label(
                                                                                egui::RichText::new(meta_text)
                                                                                    .font(FontId::proportional(11.0))
                                                                                    .color(Color32::from_rgb(130, 135, 150)),
                                                                            );
                                                                        }
                                                            });
                                                            });

                                                                if card_resp.clicked() && !heart_clicked {
                                                                    if let Some(id) = alb.id_u64() {
                                                                        open_alb_id = Some(id);
                                                                    }
                                                                }
                                                                if heart_clicked {
                                                                    toggle_album_like = Some(alb.clone());
                                                                }
                                                            });
                                                        }
                                                    });
                                                    ui.add_space(spacing);
                                                }

                                                ui.add_space(40.0);
                                            });
                                        self.content_scroll_id = Some(scroll_out.id);

                                        if let Some(alb) = toggle_album_like {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::ToggleAlbumLike(alb));
                                        }
                                        if let Some(id) = open_alb_id {
                                            self.open_album(id);
                                        }
                                    }
                                }
                                CollectionSubTab::Artists => {
                                    if !self.artists_loaded && !self.is_loading_artists {
                                        self.is_loading_artists = true;
                                        let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedArtists);
                                    }

                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Мои исполнители")
                                                .font(FontId::proportional(22.0))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        );
                                        ui.add_space(8.0);
                                        if !self.liked_artists.is_empty() {
                                            ui.label(
                                                egui::RichText::new(format!("({} исполнителей)", self.liked_artists.len()))
                                                    .font(FontId::proportional(14.0))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                        }

                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let refresh_btn = egui::Button::new(
                                                egui::RichText::new("🔄 Обновить")
                                                    .font(FontId::proportional(12.5))
                                                    .color(Color32::from_rgb(180, 185, 200)),
                                            )
                                            .fill(Color32::from_rgb(28, 30, 38))
                                            .rounding(Rounding::same(6.0))
                                            .min_size(Vec2::new(95.0, 26.0));

                                            if ui.add(refresh_btn).clicked() {
                                                self.is_loading_artists = true;
                                                let _ = self.player_cmd_tx.send(PlayerCommand::LoadLikedArtists);
                                            }
                                        });
                                    });

                                    ui.add_space(10.0);

                                    if self.is_loading_artists && self.liked_artists.is_empty() {
                                        ui.add_space(30.0);
                                        ui.horizontal(|ui| {
                                            ui.add_space(20.0);
                                            ui.spinner();
                                            ui.add_space(10.0);
                                            ui.label(
                                                egui::RichText::new("Загрузка ваших любимых исполнителей из Яндекс Музыки...")
                                                    .font(FontId::proportional(15.0))
                                                    .color(Color32::from_rgb(255, 204, 0)),
                                            );
                                        });
                                    } else if self.liked_artists.is_empty() {
                                        ui.add_space(20.0);
                                        ui.label(
                                            egui::RichText::new("Вы пока не добавили ни одного исполнителя в любимые.")
                                                .color(Color32::from_rgb(150, 155, 170)),
                                        );
                                    } else {
                                        let mut open_art_id = None;
                                        let mut start_radio_station = None;

                                        let scroll_out = egui::ScrollArea::vertical()
                                            .id_salt("liked_artists_scroll")
                                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                let avail_w = ui.available_width();
                                                let card_w = 170.0;
                                                let spacing = 16.0;
                                                let cols = ((avail_w + spacing) / (card_w + spacing)).floor().max(1.0) as usize;

                                                for chunk in self.liked_artists.chunks(cols) {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing = Vec2::new(spacing, 0.0);

                                                        for art in chunk {
                                                            let card_h = 220.0;

                                                            let frame = egui::Frame::none()
                                                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 7))
                                                                .rounding(Rounding::same(10.0))
                                                                .inner_margin(egui::Margin::same(10.0));

                                                            let card_resp = frame.show(ui, |ui| {
                                                                ui.set_width(card_w);
                                                                ui.set_height(card_h);
                                                                ui.vertical(|ui| {
                                                                    // Круглая аватарка артиста (150x150, rounding 75)
                                                                    let avatar_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(150.0, 150.0));
                                                                    let mut rendered_avatar = false;
                                                                    if let Some(c_url) = art.cover_url(200) {
                                                                        if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                                            ui.painter().image(
                                                                                tex.id(),
                                                                                avatar_rect,
                                                                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                                                Color32::WHITE,
                                                                            );
                                                                            rendered_avatar = true;
                                                                        }
                                                                    }
                                                                    if !rendered_avatar {
                                                                        ui.painter().circle_filled(
                                                                            avatar_rect.center(),
                                                                            70.0,
                                                                            Color32::from_rgb(32, 35, 45),
                                                                        );
                                                                        ui.painter().text(
                                                                            avatar_rect.center(),
                                                                            egui::Align2::CENTER_CENTER,
                                                                            "🎤",
                                                                            FontId::proportional(40.0),
                                                                            Color32::from_rgb(255, 204, 0),
                                                                        );
                                                                    }
                                                                    ui.allocate_exact_size(Vec2::new(150.0, 150.0), egui::Sense::hover());

                                                                    ui.add_space(8.0);
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(&art.name)
                                                                                .font(FontId::proportional(14.0))
                                                                                .color(Color32::WHITE)
                                                                                .strong(),
                                                                        )
                                                                        .truncate(),
                                                                    );

                                                                    let genre_text = if !art.genres.is_empty() {
                                                                        art.genres.join(", ")
                                                                    } else {
                                                                        "Исполнитель".to_string()
                                                                    };
                                                                    ui.add(
                                                                        egui::Label::new(
                                                                            egui::RichText::new(genre_text)
                                                                                .font(FontId::proportional(12.0))
                                                                                .color(Color32::from_rgb(140, 145, 160)),
                                                                        )
                                                                        .truncate(),
                                                                    );
                                                                });
                                                            });

                                                            if let Some(id) = art.id_u64() {
                                                                card_resp.response.context_menu(|ui| {
                                                                    if ui.button("🎤  Дискография").clicked() {
                                                                        open_art_id = Some(id);
                                                                        ui.close_menu();
                                                                    }
                                                                    if ui.button("📻  Волна по артисту").clicked() {
                                                                        start_radio_station = Some(WaveStation::Artist {
                                                                            id,
                                                                            name: art.name.clone(),
                                                                        });
                                                                        ui.close_menu();
                                                                    }
                                                                });

                                                                if card_resp.response.interact(egui::Sense::click()).clicked() {
                                                                    open_art_id = Some(id);
                                                                }
                                                            }
                                                        }
                                                    });
                                                    ui.add_space(spacing);
                                                }

                                                ui.add_space(40.0);
                                            });
                                        self.content_scroll_id = Some(scroll_out.id);

                                        if let Some(id) = open_art_id {
                                            self.open_artist(id);
                                        }
                                        if let Some(st) = start_radio_station {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(st));
                                        }
                                    }
                                }
                            }
                        });
                    }
                    Tab::Album => {
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            if ui.button(egui::RichText::new("⬅ Назад").font(FontId::proportional(14.0))).clicked() {
                                if !self.nav_back_stack.is_empty() {
                                    self.navigate_back();
                                } else {
                                    self.active_tab = Tab::MyWave;
                                }
                            }
                            ui.add_space(10.0);

                            if self.is_loading_details && self.selected_album.is_none() {
                                ui.add_space(30.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(20.0);
                                    ui.spinner();
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new("Загрузка альбома...")
                                            .font(FontId::proportional(15.0))
                                            .color(Color32::from_rgb(255, 204, 0)),
                                    );
                                });
                            } else if let Some((album, tracks)) = self.selected_album.clone() {
                                let mut go_to_artist = None;
                                let mut toggle_album_like = false;

                                ui.horizontal(|ui| {
                                    let alb_cover_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(120.0, 120.0));
                                    let mut alb_cover_rendered = false;
                                    if let Some(c_url) = album.cover_url(200) {
                                        if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                            ui.painter().image(
                                                tex.id(),
                                                alb_cover_rect,
                                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                Color32::WHITE,
                                            );
                                            alb_cover_rendered = true;
                                        }
                                    }
                                    if !alb_cover_rendered {
                                        ui.painter().rect_filled(alb_cover_rect, Rounding::same(8.0), Color32::from_rgb(35, 38, 50));
                                        ui.painter().text(
                                            alb_cover_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "💿",
                                            FontId::proportional(36.0),
                                            Color32::from_rgb(255, 204, 0),
                                        );
                                    }
                                    ui.allocate_exact_size(Vec2::new(120.0, 120.0), egui::Sense::hover());

                                    ui.add_space(18.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new("АЛЬБОМ")
                                                .font(FontId::proportional(11.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.label(
                                            egui::RichText::new(album.title_or_default())
                                                .font(FontId::proportional(24.0))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        );
                                        ui.add_space(4.0);

                                        // Кликабельные исполнители альбома (включая decomposed / feat.)
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                egui::RichText::new("Исполнитель:")
                                                    .font(FontId::proportional(13.5))
                                                    .color(Color32::from_rgb(140, 145, 160)),
                                            );
                                            for (idx, (art_name, art_id)) in album.resolved_artists().into_iter().enumerate() {
                                                ui.push_id(("alb_hdr_art", idx), |ui| {
                                                    let btn = egui::Button::new(
                                                        egui::RichText::new(&art_name)
                                                            .font(FontId::proportional(14.0))
                                                            .color(Color32::WHITE)
                                                            .strong(),
                                                    )
                                                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 14))
                                                    .rounding(Rounding::same(6.0));
                                                    if ui.add(btn).on_hover_text(format!("Открыть дискографию: {}", art_name)).clicked() {
                                                        if let Some(id) = art_id {
                                                            go_to_artist = Some(id);
                                                        }
                                                    }
                                                });
                                            }
                                        });

                                        ui.add_space(4.0);
                                        let year_str = album.year.map(|y| y.to_string()).unwrap_or_else(|| "—".to_string());
                                        let genre_str = album.genre.as_deref().unwrap_or("Музыка");
                                        ui.label(
                                            egui::RichText::new(format!("{}  •  {}  •  {} треков", year_str, genre_str, tracks.len()))
                                                .font(FontId::proportional(13.0))
                                                .color(Color32::from_rgb(140, 145, 160)),
                                        );

                                        ui.add_space(8.0);
                                        let play_alb_btn = egui::Button::new(
                                            egui::RichText::new("▶  Слушать альбом")
                                                .font(FontId::proportional(14.0))
                                                .color(Color32::BLACK)
                                                .strong(),
                                        )
                                        .fill(Color32::from_rgb(255, 204, 0))
                                        .rounding(Rounding::same(16.0))
                                        .min_size(Vec2::new(170.0, 34.0));

                                        if ui.add(play_alb_btn).clicked() && !tracks.is_empty() {
                                            let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                tracks: tracks.clone(),
                                                start_index: 0,
                                            });
                                        }

                                        // Сохранение альбома в «Мои альбомы» (скрыта без входа)
                                        if self.is_authenticated {
                                            let is_liked = self.liked_album_ids.contains(&album.id_string());
                                            let save_btn = egui::Button::new(
                                                egui::RichText::new(if is_liked {
                                                    "♥ В альбомах"
                                                } else {
                                                    "♥ Сохранить"
                                                })
                                                .font(FontId::proportional(14.0))
                                                .color(if is_liked {
                                                    Color32::from_rgb(255, 65, 95)
                                                } else {
                                                    Color32::from_rgb(140, 145, 160)
                                                }),
                                            )
                                            .fill(if is_liked {
                                                Color32::from_rgba_unmultiplied(255, 65, 95, 20)
                                            } else {
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 14)
                                            })
                                            .rounding(Rounding::same(16.0))
                                            .min_size(Vec2::new(170.0, 34.0));

                                            if ui.add(save_btn)
                                                .on_hover_text(if is_liked {
                                                    "Удалить альбом из сохранённых"
                                                } else {
                                                    "Сохранить альбом в «Мои альбомы»"
                                                })
                                                .clicked()
                                            {
                                                toggle_album_like = true;
                                            }
                                        }
                                    });
                                });

                                if let Some(art_id) = go_to_artist {
                                    self.open_artist(art_id);
                                }
                                if toggle_album_like {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleAlbumLike(album.clone()));
                                }

                                ui.add_space(16.0);

                                if tracks.is_empty() {
                                    ui.label(
                                        egui::RichText::new("В этом альбоме нет доступных треков.")
                                            .color(Color32::from_rgb(150, 155, 170)),
                                    );
                                } else {
                                    ui.horizontal(|ui| {
                                        ui.add_space(8.0);
                                        ui.set_min_height(24.0);
                                        ui.add_sized(Vec2::new(32.0, 20.0), egui::Label::new(egui::RichText::new("#").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.add_sized(Vec2::new(280.0, 20.0), egui::Label::new(egui::RichText::new("НАЗВАНИЕ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.add_sized(Vec2::new(200.0, 20.0), egui::Label::new(egui::RichText::new("ИСПОЛНИТЕЛЬ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.add_space(16.0);
                                            ui.label(egui::RichText::new("ВРЕМЯ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0)));
                                        });
                                    });
                                    ui.separator();

                                    let mut alb_play_idx = None;
                                    let mut alb_toggle_like = None;
                                    let mut alb_open_artist = None;
                                    let row_height = 40.0;

                                    let scroll_out = egui::ScrollArea::vertical()
                                        .id_salt("album_details_scroll")
                                        .auto_shrink([false, false])
                                        .show_rows(ui, row_height, tracks.len(), |ui, row_range| {
                                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                                            for i in row_range {
                                                let track = &tracks[i];
                                                let (play_clicked, like_clicked, _, clicked_art) =
                                                    self.render_track_row(ui, i, track, false, false, 280.0, 200.0, None);
                                                if like_clicked {
                                                    alb_toggle_like = Some(track.clone());
                                                }
                                                if let Some(art_id) = clicked_art {
                                                    alb_open_artist = Some(art_id);
                                                }
                                                if play_clicked {
                                                    alb_play_idx = Some(i);
                                                }
                                            }
                                        });
                                    self.content_scroll_id = Some(scroll_out.id);

                                    if let Some(t) = alb_toggle_like {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                                    }
                                    if let Some(art_id) = alb_open_artist {
                                        self.open_artist(art_id);
                                    }
                                    if let Some(idx) = alb_play_idx {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                            tracks: tracks.clone(),
                                            start_index: idx,
                                        });
                                    }
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("Альбом не выбран.")
                                        .color(Color32::from_rgb(150, 155, 170)),
                                );
                            }
                        });
                    }
                    Tab::Artist => {
                        ui.vertical(|ui| {
                            ui.add_space(4.0);
                            if ui.button(egui::RichText::new("⬅ Назад").font(FontId::proportional(14.0))).clicked() {
                                if !self.nav_back_stack.is_empty() {
                                    self.navigate_back();
                                } else {
                                    self.active_tab = Tab::MyWave;
                                }
                            }
                            ui.add_space(10.0);

                            if self.is_loading_details && self.selected_artist.is_none() {
                                ui.add_space(30.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(20.0);
                                    ui.spinner();
                                    ui.add_space(10.0);
                                    ui.label(
                                        egui::RichText::new("Загрузка дискографии исполнителя...")
                                            .font(FontId::proportional(15.0))
                                            .color(Color32::from_rgb(255, 204, 0)),
                                    );
                                });
                            } else if let Some(info) = self.selected_artist.clone() {
                                let artist_name = info.artist.as_ref().map(|a| a.name.as_str()).unwrap_or("Исполнитель");
                                let genres_str = info.artist.as_ref()
                                    .map(|a| a.genres.join(", "))
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "Артист Яндекс Музыки".to_string());

                                // Шапка исполнителя
                                ui.horizontal(|ui| {
                                    let art_cover_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(110.0, 110.0));
                                    let mut art_cover_rendered = false;
                                    if let Some(c_url) = info.artist.as_ref().and_then(|a| a.cover_url(200)) {
                                        if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                            ui.painter().image(
                                                tex.id(),
                                                art_cover_rect,
                                                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                                Color32::WHITE,
                                            );
                                            art_cover_rendered = true;
                                        }
                                    }
                                    if !art_cover_rendered {
                                        ui.painter().rect_filled(art_cover_rect, Rounding::same(55.0), Color32::from_rgb(35, 38, 50));
                                        ui.painter().text(
                                            art_cover_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "🎤",
                                            FontId::proportional(36.0),
                                            Color32::from_rgb(255, 204, 0),
                                        );
                                    }
                                    ui.allocate_exact_size(Vec2::new(110.0, 110.0), egui::Sense::hover());

                                    ui.add_space(18.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new("ИСПОЛНИТЕЛЬ")
                                                .font(FontId::proportional(11.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.label(
                                            egui::RichText::new(artist_name)
                                                .font(FontId::proportional(26.0))
                                                .color(Color32::WHITE)
                                                .strong(),
                                        );
                                        ui.add_space(4.0);
                                        let total_tracks_count = info.artist.as_ref()
                                            .and_then(|a| a.counts.as_ref())
                                            .map(|c| c.tracks as usize)
                                            .unwrap_or(info.all_tracks.len())
                                            .max(info.all_tracks.len());
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{}  •  {} треков  •  {} альбомов",
                                                genres_str,
                                                total_tracks_count,
                                                info.albums.len()
                                            ))
                                            .font(FontId::proportional(13.5))
                                            .color(Color32::from_rgb(140, 145, 160)),
                                        );

                                        ui.add_space(10.0);
                                        let tracks_to_play = if !info.all_tracks.is_empty() {
                                            &info.all_tracks
                                        } else {
                                            &info.popular_tracks
                                        };
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);

                                            if !tracks_to_play.is_empty() {
                                                let play_pop_btn = egui::Button::new(
                                                    egui::RichText::new("▶  Слушать исполнителя")
                                                        .font(FontId::proportional(14.0))
                                                        .color(Color32::BLACK)
                                                        .strong(),
                                                )
                                                .fill(Color32::from_rgb(255, 204, 0))
                                                .rounding(Rounding::same(16.0))
                                                .min_size(Vec2::new(190.0, 34.0));

                                                if ui.add(play_pop_btn).clicked() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                                        tracks: tracks_to_play.clone(),
                                                        start_index: 0,
                                                    });
                                                }
                                            }

                                            if let Some(art_id) = info.artist.as_ref().and_then(|a| a.id_u64()) {
                                                let is_current_artist_wave = matches!(
                                                    &self.current_station,
                                                    WaveStation::Artist { id, .. } if *id == art_id
                                                ) && self.playback_mode == PlaybackMode::Wave;

                                                let wave_btn = egui::Button::new(
                                                    egui::RichText::new(if is_current_artist_wave { "📻  В волне артиста" } else { "📻  Волна по артисту" })
                                                        .font(FontId::proportional(14.0))
                                                        .color(if is_current_artist_wave { Color32::BLACK } else { Color32::WHITE })
                                                        .strong(),
                                                )
                                                .fill(if is_current_artist_wave {
                                                    Color32::from_rgb(255, 204, 0)
                                                } else {
                                                    Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                                                })
                                                .rounding(Rounding::same(16.0))
                                                .min_size(Vec2::new(180.0, 34.0));

                                                if ui.add(wave_btn).clicked() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::PlayWaveStation(
                                                        WaveStation::Artist {
                                                            id: art_id,
                                                            name: artist_name.to_string(),
                                                        },
                                                    ));
                                                }
                                            }
                                        });
                                    });
                                });

                                ui.add_space(12.0);

                                // Переключатель подвкладок исполнителя: "🔥 Обзор и альбомы" / "🎵 Все треки"
                                ui.horizontal(|ui| {
                                    let overview_btn = egui::Button::new(
                                        egui::RichText::new("🔥 Обзор и альбомы")
                                            .font(FontId::proportional(14.5))
                                            .color(if !self.artist_show_all_tracks {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(140, 145, 160)
                                            })
                                            .strong(),
                                    )
                                    .fill(if !self.artist_show_all_tracks {
                                        Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    })
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(155.0, 30.0));

                                    if ui.add(overview_btn).clicked() {
                                        if self.artist_show_all_tracks {
                                            self.push_nav_history();
                                            self.artist_show_all_tracks = false;
                                        }
                                    }

                                    ui.add_space(8.0);

                                    let all_tracks_btn = egui::Button::new(
                                        egui::RichText::new(format!("🎵 Все треки ({})", info.all_tracks.len()))
                                            .font(FontId::proportional(14.5))
                                            .color(if self.artist_show_all_tracks {
                                                Color32::WHITE
                                            } else {
                                                Color32::from_rgb(140, 145, 160)
                                            })
                                            .strong(),
                                    )
                                    .fill(if self.artist_show_all_tracks {
                                        Color32::from_rgba_unmultiplied(255, 204, 0, 40)
                                    } else {
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
                                    })
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(155.0, 30.0));

                                    if ui.add(all_tracks_btn).clicked() {
                                        if !self.artist_show_all_tracks {
                                            self.push_nav_history();
                                            self.artist_show_all_tracks = true;
                                        }
                                    }
                                });

                                ui.add_space(10.0);

                                let mut open_alb_id = None;
                                let mut open_co_artist_id = None;
                                let mut pop_play_idx = None;
                                let mut pop_toggle_like = None;
                                let mut toggle_album_like = None;

                                if self.artist_show_all_tracks {
                                    // Полный виртуализированный список всех треков исполнителя
                                    ui.horizontal(|ui| {
                                        ui.add_space(8.0);
                                        ui.set_min_height(24.0);
                                        ui.add_sized(Vec2::new(32.0, 20.0), egui::Label::new(egui::RichText::new("#").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.add_sized(Vec2::new(36.0, 20.0), egui::Label::new(""));
                                        ui.add_sized(Vec2::new(205.0, 20.0), egui::Label::new(egui::RichText::new("НАЗВАНИЕ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.add_sized(Vec2::new(165.0, 20.0), egui::Label::new(egui::RichText::new("ИСПОЛНИТЕЛЬ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.add_sized(Vec2::new(145.0, 20.0), egui::Label::new(egui::RichText::new("АЛЬБОМ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0))));
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.add_space(16.0);
                                            ui.label(egui::RichText::new("ВРЕМЯ").color(Color32::from_rgb(100, 105, 120)).font(FontId::proportional(12.0)));
                                        });
                                    });
                                    ui.separator();

                                    let row_height = 42.0;
                                    let scroll_out = egui::ScrollArea::vertical()
                                        .id_salt("artist_all_tracks_scroll")
                                        .auto_shrink([false, false])
                                        .show_rows(ui, row_height, info.all_tracks.len(), |ui, row_range| {
                                            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                                            for i in row_range {
                                                let track = &info.all_tracks[i];
                                                let (play_clicked, like_clicked, clicked_alb, clicked_art) =
                                                    self.render_track_row(ui, i, track, true, true, 205.0, 165.0, None);
                                                if like_clicked {
                                                    pop_toggle_like = Some(track.clone());
                                                }
                                                if let Some(alb_id) = clicked_alb {
                                                    open_alb_id = Some(alb_id);
                                                }
                                                if let Some(art_id) = clicked_art {
                                                    open_co_artist_id = Some(art_id);
                                                }
                                                if play_clicked {
                                                    pop_play_idx = Some(i);
                                                }
                                            }
                                        });
                                    self.content_scroll_id = Some(scroll_out.id);

                                    if let Some(idx) = pop_play_idx {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                            tracks: info.all_tracks.clone(),
                                            start_index: idx,
                                        });
                                    }
                                } else {
                                    let scroll_out = egui::ScrollArea::vertical()
                                        .id_salt("artist_details_scroll")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            // 1. Популярные треки
                                            if !info.popular_tracks.is_empty() {
                                                ui.horizontal(|ui| {
                                                    ui.label(
                                                        egui::RichText::new("Популярные треки")
                                                            .font(FontId::proportional(18.0))
                                                            .color(Color32::WHITE)
                                                            .strong(),
                                                    );
                                                    ui.add_space(12.0);
                                                    if info.all_tracks.len() > 10 {
                                                        let show_all_btn = egui::Button::new(
                                                            egui::RichText::new(format!("Показать все ({}) ➡", info.all_tracks.len()))
                                                                .font(FontId::proportional(13.0))
                                                                .color(Color32::from_rgb(255, 204, 0)),
                                                        )
                                                        .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 24))
                                                        .rounding(Rounding::same(6.0));
                                                        if ui.add(show_all_btn).clicked() {
                                                            if !self.artist_show_all_tracks {
                                                                self.push_nav_history();
                                                                self.artist_show_all_tracks = true;
                                                            }
                                                        }
                                                    }
                                                });
                                                ui.add_space(8.0);

                                                for (i, track) in info.popular_tracks.iter().take(10).enumerate() {
                                                    let (play_clicked, like_clicked, clicked_alb, clicked_art) =
                                                        self.render_track_row(ui, i, track, true, true, 205.0, 165.0, None);
                                                    if like_clicked {
                                                        pop_toggle_like = Some(track.clone());
                                                    }
                                                    if let Some(alb_id) = clicked_alb {
                                                        open_alb_id = Some(alb_id);
                                                    }
                                                    if let Some(art_id) = clicked_art {
                                                        open_co_artist_id = Some(art_id);
                                                    }
                                                    if play_clicked {
                                                        pop_play_idx = Some(i);
                                                    }
                                                }

                                                ui.add_space(20.0);
                                            }

                                            // Дискография = albums + alsoAlbums. Собирается один раз: используется и блоком
                                            // «Новые релизы» (дедуп), и сеткой ниже.
                                            let discography: Vec<&Album> = info
                                                .albums
                                                .iter()
                                                .chain(info.also_albums.iter())
                                                .collect();

                                            // 2. Новые релизы (brief-info.lastReleases) — релизы, которые API уже отдаёт,
                                            //    но которые ещё не попали в albums/alsoAlbums.
                                            let new_releases = compute_new_releases(&discography, &info.last_releases);
                                            if !new_releases.is_empty() {
                                                ui.label(
                                                    egui::RichText::new("Новые релизы")
                                                        .font(FontId::proportional(18.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(10.0);

                                                let (oa, tl) = self.render_album_grid(ui, &new_releases, "artist_new_rel");
                                                if oa.is_some() {
                                                    open_alb_id = oa;
                                                }
                                                if tl.is_some() {
                                                    toggle_album_like = tl;
                                                }

                                                ui.add_space(20.0);
                                            }

                                            // 3. Альбомы (Дискография)
                                            // Guard прежний: сетка показывается при непустом `albums`,
                                            // `alsoAlbums` (сборники) — дополнение к ней.
                                            if !info.albums.is_empty() {
                                                ui.label(
                                                    egui::RichText::new("Альбомы и синглы")
                                                        .font(FontId::proportional(18.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                );
                                                ui.add_space(10.0);

                                                let (oa, tl) = self.render_album_grid(ui, &discography, "artist_alb");
                                                if oa.is_some() {
                                                    open_alb_id = oa;
                                                }
                                                if tl.is_some() {
                                                    toggle_album_like = tl;
                                                }
                                            }
                                        });
                                    self.content_scroll_id = Some(scroll_out.id);

                                    if let Some(idx) = pop_play_idx {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::PlayTrackList {
                                            tracks: info.popular_tracks.clone(),
                                            start_index: idx,
                                        });
                                    }
                                }

                                if let Some(t) = pop_toggle_like {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(t));
                                }
                                if let Some(alb) = toggle_album_like {
                                    let _ = self.player_cmd_tx.send(PlayerCommand::ToggleAlbumLike(alb));
                                }
                                if let Some(alb_id) = open_alb_id {
                                    self.open_album(alb_id);
                                }
                                if let Some(art_id) = open_co_artist_id {
                                    self.open_artist(art_id);
                                }
                            } else {
                                ui.label(
                                    egui::RichText::new("Исполнитель не выбран.")
                                        .color(Color32::from_rgb(150, 155, 170)),
                                );
                            }
                        });
                    }
                    Tab::Settings => {
                        let scroll_out = egui::ScrollArea::vertical()
                            .id_salt("settings_scroll")
                            .auto_shrink([false; 2])
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.add_space(20.0);
                                    ui.label(
                                        egui::RichText::new("Настройки и интеграция")
                                            .font(FontId::proportional(22.0))
                                            .color(Color32::WHITE)
                                            .strong(),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(format!("Статус движка: {}", self.status_text))
                                            .color(Color32::from_rgb(140, 145, 160))
                                            .font(FontId::proportional(13.0)),
                                    );

                                    ui.add_space(20.0);

                                    // Блок: Аккаунт Яндекс Музыки
                                    let account_name = self
                                        .account_name
                                        .clone()
                                        .unwrap_or_else(|| "Пользователь".to_string());
                                    let has_plus = self.has_plus;
                                    let auth_error = self.auth_error.clone();
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("👤 Аккаунт Яндекс Музыки")
                                                .font(FontId::proportional(15.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.add_space(8.0);

                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Пользователь:")
                                                    .font(FontId::proportional(12.5))
                                                    .color(Color32::from_rgb(170, 175, 190)),
                                            );
                                            ui.label(
                                                egui::RichText::new(&account_name)
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::WHITE)
                                                    .strong(),
                                            );

                                            ui.add_space(10.0);

                                            let (badge, color) = if has_plus {
                                                ("Плюс активен", Color32::from_rgb(100, 220, 100))
                                            } else {
                                                ("Без Плюса", Color32::from_rgb(180, 180, 190))
                                            };
                                            ui.label(
                                                egui::RichText::new(badge)
                                                    .font(FontId::proportional(11.0))
                                                    .color(color),
                                            );
                                        });

                                        if let Some(err) = &auth_error {
                                            ui.add_space(4.0);
                                            ui.label(
                                                egui::RichText::new(format!("⚠ {err}"))
                                                    .font(FontId::proportional(11.5))
                                                    .color(Color32::from_rgb(255, 120, 100)),
                                            );
                                        }

                                        ui.add_space(8.0);

                                        let relogin_btn = egui::Button::new(
                                            egui::RichText::new("🔑  Войти заново")
                                                .font(FontId::proportional(11.5))
                                                .color(Color32::from_rgb(255, 204, 0)),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 18))
                                        .rounding(Rounding::same(6.0));

                                        if ui
                                            .add(relogin_btn)
                                            .on_hover_text(
                                                "Выйти из текущего аккаунта и вернуться к экрану входа",
                                            )
                                            .clicked()
                                        {
                                            self.is_authenticated = false;
                                            self.reset_account_scoped_state();
                                            self.auth_error = None;
                                            self.auth_token_input.clear();
                                            let _ = self
                                                .player_cmd_tx
                                                .send(PlayerCommand::InvalidateAuth);
                                        }

                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(
                                                "Токен хранится локально и не отображается в интерфейсе.\n\
                                                 Смена аккаунта: «Войти заново» или --set-token + перезапуск.",
                                            )
                                            .font(FontId::proportional(11.5))
                                            .color(Color32::from_rgb(140, 145, 160)),
                                        );
                                    });

                                    ui.add_space(16.0);

                                    // Блок: системная интеграция (свой набор на каждой ОС)
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new(if cfg!(target_os = "windows") {
                                                "🪟 Интеграция с Windows"
                                            } else {
                                                "🐧 Системная интеграция"
                                            })
                                            .font(FontId::proportional(15.0))
                                            .color(Color32::from_rgb(255, 204, 0))
                                            .strong(),
                                        );
                                        ui.add_space(8.0);

                                        let mut is_auto = crate::core::autostart::is_autostart_enabled();
                                        let autostart_label = if cfg!(target_os = "windows") {
                                            "Автозапуск со стартом Windows (в системном трее)"
                                        } else {
                                            "Запускать при входе в систему"
                                        };
                                        if ui.checkbox(&mut is_auto, autostart_label).changed() {
                                            if let Err(err) = crate::core::autostart::set_autostart_enabled(is_auto) {
                                                self.status_text = format!("Автозапуск: {err}");
                                            }
                                        }
                                        ui.label(
                                            egui::RichText::new(if cfg!(target_os = "windows") {
                                                "При включении плеер стартует с Windows свернутым в трей с ключом --tray"
                                            } else {
                                                "При включении плеер стартует при входе: по умолчанию в трей, с опцией ниже — с окном"
                                            })
                                            .font(FontId::proportional(11.0))
                                            .color(Color32::from_rgb(130, 135, 150)),
                                        );

                                        #[cfg(target_os = "linux")]
                                        if is_auto {
                                            let mut show_window =
                                                !crate::core::autostart::uses_tray();
                                            if ui
                                                .checkbox(
                                                    &mut show_window,
                                                    "Показывать окно при автозапуске",
                                                )
                                                .changed()
                                            {
                                                if let Err(err) =
                                                    crate::core::autostart::set_show_window(show_window)
                                                {
                                                    self.status_text =
                                                        format!("Автозапуск: {err}");
                                                }
                                            }
                                            ui.label(
                                                egui::RichText::new(
                                                    "Изменение применится к следующему входу: uwsm пересоберёт \
                                                     user-юнит (app-yamusic\\x2ddesktop@autostart.service) при логине.",
                                                )
                                                .font(FontId::proportional(11.0))
                                                .color(Color32::from_rgb(130, 135, 150)),
                                            );
                                        }

                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new(if cfg!(target_os = "windows") {
                                                "• Системный трей: сворачивание на [X] при активном воспроизведении\n• Всплывающие уведомления: показ названия трека при смене в фоне\n• Windows SMTC: управление через мультимедийные клавиши и Bluetooth"
                                            } else {
                                                "• Трей: сворачивание на [X] при активном воспроизведении\n• Медиаклавиши и MPRIS: playerctl, Bluetooth, панель рабочего стола\n• Уведомления о смене трека: когда окно не в фокусе (notifications_mode)"
                                            })
                                            .font(FontId::proportional(12.0))
                                            .color(Color32::from_rgb(170, 175, 190)),
                                        );
                                    });

                                    ui.add_space(16.0);

                                    // Блок: Скробблинг Last.fm
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("📻 Скробблинг Last.fm")
                                                    .font(FontId::proportional(15.0))
                                                    .color(Color32::from_rgb(213, 16, 7))
                                                    .strong(),
                                            );
                                            if self.app_config.lastfm_session_key.is_some() {
                                                let st_badge = match &self.lastfm_state {
                                                    crate::core::scrobbler::LastFmTrackState::Idle => {
                                                        egui::RichText::new("● Готов").color(Color32::from_rgb(140, 200, 140)).font(FontId::proportional(11.0))
                                                    }
                                                    crate::core::scrobbler::LastFmTrackState::NowPlaying => {
                                                        egui::RichText::new("▶ Играет (Now Playing)").color(Color32::from_rgb(213, 16, 7)).font(FontId::proportional(11.0)).strong()
                                                    }
                                                    crate::core::scrobbler::LastFmTrackState::Scrobbled => {
                                                        egui::RichText::new("✓ Заскробблен").color(Color32::from_rgb(100, 220, 100)).font(FontId::proportional(11.0)).strong()
                                                    }
                                                    crate::core::scrobbler::LastFmTrackState::Error(e) => {
                                                        egui::RichText::new(format!("⚠ {}", e)).color(Color32::from_rgb(255, 120, 100)).font(FontId::proportional(11.0))
                                                    }
                                                    crate::core::scrobbler::LastFmTrackState::Disabled => {
                                                        egui::RichText::new("○ Отключен").color(Color32::from_rgb(140, 145, 160)).font(FontId::proportional(11.0))
                                                    }
                                                };
                                                ui.label(st_badge);
                                            }
                                        });
                                        ui.add_space(8.0);

                                        let mut enabled = self.app_config.lastfm_enabled;
                                        if ui.checkbox(&mut enabled, "Включить автоматический скробблинг треков в Last.fm").changed() {
                                            crate::core::config::update_config(|cfg| cfg.lastfm_enabled = enabled);
                                            self.app_config.lastfm_enabled = enabled;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::SetLastFmEnabled(enabled));
                                        }

                                        let mut show_icon = self.app_config.lastfm_show_bar_icon;
                                        if ui.checkbox(&mut show_icon, "Показывать значок Last.fm в нижней панели плеера").changed() {
                                            crate::core::config::update_config(|cfg| cfg.lastfm_show_bar_icon = show_icon);
                                            self.app_config.lastfm_show_bar_icon = show_icon;
                                        }

                                        ui.add_space(8.0);

                                        let maybe_username = self.app_config.lastfm_username.clone();
                                        if let Some(username) = &maybe_username {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new("Подключенный аккаунт:")
                                                        .font(FontId::proportional(12.5))
                                                        .color(Color32::from_rgb(170, 175, 190)),
                                                );
                                                let profile_url = format!("https://www.last.fm/user/{}", username);
                                                let link = egui::Hyperlink::from_label_and_url(
                                                    egui::RichText::new(format!("@{}", username))
                                                        .font(FontId::proportional(13.0))
                                                        .color(Color32::from_rgb(255, 204, 0))
                                                        .strong(),
                                                    &profile_url,
                                                );
                                                ui.add(link).on_hover_text("Открыть профиль на Last.fm");

                                                ui.add_space(12.0);

                                                let logout_btn = egui::Button::new(
                                                    egui::RichText::new("🚪 Выйти")
                                                        .font(FontId::proportional(11.5))
                                                        .color(Color32::from_rgb(255, 120, 120)),
                                                )
                                                .fill(Color32::from_rgba_unmultiplied(255, 60, 60, 25))
                                                .rounding(Rounding::same(5.0));

                                                if ui.add(logout_btn).on_hover_text("Отвязать сессию Last.fm").clicked() {
                                                    self.app_config.lastfm_session_key = None;
                                                    self.app_config.lastfm_username = None;
                                                    self.app_config.lastfm_enabled = false;
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::LogoutLastFm);
                                                }
                                            });

                                            ui.add_space(6.0);

                                            let pending = crate::core::config::load_pending_scrobbles();
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(format!("Офлайн-буфер: {} треков в очереди", pending.len()))
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::from_rgb(150, 155, 170)),
                                                );

                                                if !pending.is_empty() {
                                                    ui.add_space(8.0);
                                                    if ui.button("🔄 Отправить сейчас").on_hover_text("Попробовать отправить накопленные треки на Last.fm").clicked() {
                                                        let _ = self.player_cmd_tx.send(PlayerCommand::FlushLastFmQueue);
                                                    }
                                                    if ui.button("🗑️ Очистить").on_hover_text("Очистить сохраненную очередь").clicked() {
                                                        crate::core::config::clear_pending_scrobbles();
                                                    }
                                                }
                                            });
                                        } else {
                                            ui.horizontal(|ui| {
                                                let connect_btn = egui::Button::new(
                                                    egui::RichText::new("🔗 Подключить Last.fm")
                                                        .font(FontId::proportional(13.0))
                                                        .color(Color32::WHITE)
                                                        .strong(),
                                                )
                                                .fill(Color32::from_rgb(213, 16, 7))
                                                .rounding(Rounding::same(6.0))
                                                .min_size(Vec2::new(170.0, 30.0));

                                                if ui.add(connect_btn).on_hover_text("Открыть браузер для подтверждения доступа к аккаунту Last.fm").clicked() {
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::StartLastFmAuth);
                                                }

                                                if self.lastfm_auth_pending {
                                                    ui.add_space(8.0);
                                                    ui.spinner();
                                                    ui.label(
                                                        egui::RichText::new("Ожидание в браузере...")
                                                            .font(FontId::proportional(12.0))
                                                            .color(Color32::from_rgb(255, 204, 0)),
                                                    );

                                                    if let Some(token) = &self.lastfm_auth_token {
                                                        let t_clone = token.clone();
                                                        if ui.button("✓ Проверить вручную").on_hover_text("Если вы уже нажали 'Yes, allow access' в браузере").clicked() {
                                                            let _ = self.player_cmd_tx.send(PlayerCommand::VerifyLastFmToken(t_clone));
                                                        }
                                                    }

                                                    if ui.button("Отмена").clicked() {
                                                        self.lastfm_auth_pending = false;
                                                        self.lastfm_auth_token = None;
                                                        self.lastfm_auth_url = None;
                                                    }
                                                }
                                            });
                                        }

                                        ui.add_space(8.0);
                                        ui.label(
                                            egui::RichText::new("• Стандарт Last.fm: Now Playing отправляется через 3.5 сек; скроббл засчитывается при 50% трека (или 240 сек)\n• Офлайн-кэш: при обрыве сети треки сохраняются локально (до 500) и автоматически досылаются при следующем воспроизведении\n• Учёт реального времени: перемотка вперед (seek) не накручивает время прослушивания")
                                                .font(FontId::proportional(11.5))
                                                .color(Color32::from_rgb(140, 145, 160)),
                                        );
                                    });

                                    ui.add_space(16.0);

                                    // Блок 1: Глобальные аппаратные клавиши (работают из любых окон, игр и трея)
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("⌨️ Глобальные горячие клавиши (из любых окон, приложений и игр)")
                                                .font(FontId::proportional(15.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.add_space(8.0);

                                        let global_shortcuts = [
                                            ("Ctrl + Shift + Space", "Воспроизведение / Пауза"),
                                            ("Ctrl + Shift + ➡", "Следующий трек (0 мс предзагрузка)"),
                                            ("Ctrl + Shift + ⬅", "Предыдущий трек"),
                                            ("Ctrl + Shift + L", "❤️ Поставить / снять отметку «Мне нравится»"),
                                            ("Ctrl + Shift + H", "Развернуть / скрыть плеер из трея"),
                                            ("Ctrl + Shift + ⬆ / ⬇", "Быстрая регулировка громкости (шаг ±5%)"),
                                            ("Медиаклавиши / Bluetooth", "Аппаратное управление Play/Pause, Next, Prev"),
                                        ];

                                        for (keys, desc) in global_shortcuts {
                                            ui.horizontal(|ui| {
                                                ui.add_sized([195.0, 19.0], egui::Label::new(
                                                    egui::RichText::new(keys)
                                                        .font(FontId::monospace(12.0))
                                                        .color(Color32::from_rgb(255, 225, 120))
                                                        .strong(),
                                                ));
                                                ui.label(
                                                    egui::RichText::new(desc)
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::from_rgb(205, 210, 225)),
                                                );
                                            });
                                        }
                                    });

                                    ui.add_space(14.0);

                                    // Блок 2: Управление внутри приложения и навигация со стрелками / Alt
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("🎛️ Клавиши управления внутри плеера и в HUD-режиме")
                                                .font(FontId::proportional(15.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.add_space(8.0);

                                        let app_shortcuts = [
                                            ("Alt + ➡", "Следующий трек"),
                                            ("Alt + ⬅", "Предыдущий трек"),
                                            ("Alt + ⬇ / ⬆", "Быстрое переключение вкладок меню (Моя Волна ↔ Поиск ↔ Коллекция ↔ Настройки)"),
                                            ("Alt + ⬅ / ➡", "Навигация Назад / Вперёд по истории экранов (также Backspace и Mouse 4/5)"),
                                            ("Space", "Воспроизведение / Пауза"),
                                            ("⬆ / ⬇", "Регулировка громкости (шаг ±5% с сохранением)"),
                                            ("⬅ / ➡", "Перемотка трека на ±5 секунд"),
                                            ("Ctrl + F", "Быстрый переход в поиск с фокусом в строку"),
                                            ("Ctrl + Q / Esc", "Открыть или закрыть очередь воспроизведения и историю"),
                                            ("ПКМ по треку / ➕", "Контекстное меню: «Играть следующим», «В очередь», «Мне нравится»"),
                                            ("F11 / 🗗 HUD", "Переключение: Полный плеер ⟷ Плавающий AOD мини-плеер"),
                                            ("Скролл колесиком над HUD", "Плавная регулировка громкости мини-плеера со светящейся полосой"),
                                            ("Клик колесиком (MMB)", "Режим автоскролла списков треков, альбомов и очередей (как в браузере)"),
                                        ];

                                        for (keys, desc) in app_shortcuts {
                                            ui.horizontal(|ui| {
                                                ui.add_sized([195.0, 19.0], egui::Label::new(
                                                    egui::RichText::new(keys)
                                                        .font(FontId::monospace(12.0))
                                                        .color(Color32::from_rgb(180, 215, 255))
                                                        .strong(),
                                                ));
                                                ui.label(
                                                    egui::RichText::new(desc)
                                                        .font(FontId::proportional(12.0))
                                                        .color(Color32::from_rgb(205, 210, 225)),
                                                );
                                            });
                                        }
                                    });

                                    ui.add_space(14.0);

                                    // Блок 3: Локальные загрузки треков
                                    ui.group(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.label(
                                            egui::RichText::new("💾 Локальные загрузки треков (офлайн MP3)")
                                                .font(FontId::proportional(15.0))
                                                .color(Color32::from_rgb(255, 204, 0))
                                                .strong(),
                                        );
                                        ui.add_space(8.0);

                                        let dl_dir = crate::core::config::get_downloads_dir();
                                        let (dl_count, dl_bytes) = crate::core::config::get_downloads_stats();
                                        let dl_mb = (dl_bytes as f64) / (1024.0 * 1024.0);

                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new("Папка сохранения:")
                                                    .font(FontId::proportional(12.0))
                                                    .color(Color32::from_rgb(170, 175, 190)),
                                            );
                                            ui.monospace(
                                                egui::RichText::new(dl_dir.display().to_string())
                                                    .font(FontId::monospace(11.5))
                                                    .color(Color32::from_rgb(200, 220, 255)),
                                            );
                                        });

                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(format!("Сохранено: {} треков ({:.1} МБ)", dl_count, dl_mb))
                                                    .font(FontId::proportional(12.5))
                                                    .color(Color32::WHITE),
                                            );

                                            ui.add_space(12.0);
                                            if ui.button("📂  Открыть папку загрузок").clicked() {
                                                crate::core::config::open_in_explorer(&dl_dir);
                                            }
                                        });

                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new("• Треки сохраняются в формате MP3 с исходным битрейтом стриминга Яндекса\n• Кнопка быстрой загрузки 💾 доступна в нижнем плеере и в контекстном меню (ПКМ) любого трека\n• Если трек уже играет или закэширован в оперативной памяти, он сохраняется мгновенно без повторного скачивания")
                                                .font(FontId::proportional(11.5))
                                                .color(Color32::from_rgb(140, 145, 160)),
                                        );
                                    });

                                    ui.add_space(30.0);
                                });
                            });
                        self.content_scroll_id = Some(scroll_out.id);
                    }
                }
            });

        // 5. Обработка и визуализация режима Auto-Scroll (скролл колесиком мыши)
        self.handle_autoscroll(ctx, central_panel_resp.response.rect);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Два разных диагноза одного приёма, не путать:
        // 1) std::process::exit зависает на очистке stdio (глобальную блокировку
        //    держит другой поток) — см. PlayerCommand::Quit;
        // 2) на Wayland teardown EGL гонится с потоком smithay-clipboard и даёт SEGV.
        // Оба лечатся одним: не разворачивать atexit/Drop.
        // Следствия: instance.sock остаётся (безвредно, перезаписывается при старте),
        // иконка SNI снимается не мгновенно, буферы stdio не сбрасываются.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::_exit(0)
        };
        #[cfg(not(target_os = "linux"))]
        std::process::exit(0);
    }
}

impl DesktopApp {
    /// Полноэкранный онбординг для первого запуска без OAuth-токена.
    fn render_auth_screen(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(14, 15, 19)))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() * 0.10).clamp(16.0, 80.0));

                    let card = egui::Frame::none()
                        .fill(Color32::from_rgb(24, 25, 32))
                        .rounding(Rounding::same(18.0))
                        .stroke(Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                        ))
                        .inner_margin(egui::Margin::same(28.0));

                    card.show(ui, |ui| {
                        ui.set_width(520.0);

                        ui.vertical_centered(|ui| {
                            ui.label(
                                egui::RichText::new("🎵")
                                    .font(FontId::proportional(30.0))
                                    .color(Color32::from_rgb(255, 204, 0)),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                egui::RichText::new("Яндекс Музыка")
                                    .font(FontId::proportional(24.0))
                                    .color(Color32::from_rgb(255, 204, 0))
                                    .strong(),
                            );
                            ui.label(
                                egui::RichText::new("Вход в аккаунт")
                                    .font(FontId::proportional(16.0))
                                    .color(Color32::WHITE),
                            );
                        });

                        ui.add_space(16.0);

                        ui.label(
                            egui::RichText::new(
                                "Для воспроизведения нужен доступ к вашему аккаунту. Это одноразовая \
                                 авторизация: приложение не хранит пароль и не получает доступ к нему.",
                            )
                            .font(FontId::proportional(13.0))
                            .color(Color32::from_rgb(175, 180, 195)),
                        );

                        ui.add_space(12.0);

                        let open_btn = egui::Button::new(
                            egui::RichText::new("🌐  Открыть страницу входа")
                                .font(FontId::proportional(14.0))
                                .color(Color32::from_rgb(20, 20, 24))
                                .strong(),
                        )
                        .fill(Color32::from_rgb(255, 204, 0))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(240.0, 38.0));

                        ui.vertical_centered(|ui| {
                            if ui.add(open_btn).clicked() {
                                ctx.open_url(egui::OpenUrl::new_tab(&self.auth_url));
                            }

                            ui.add_space(6.0);

                            let copy_btn = egui::Button::new(
                                egui::RichText::new("📋  Скопировать ссылку")
                                    .font(FontId::proportional(12.5))
                                    .color(Color32::from_rgb(210, 215, 230)),
                            )
                            .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 12))
                            .rounding(Rounding::same(7.0))
                            .min_size(Vec2::new(200.0, 30.0));

                            if ui.add(copy_btn).clicked() {
                                ctx.copy_text(self.auth_url.clone());
                                self.auth_link_copied_at = Some(Instant::now());
                            }

                            if let Some(t) = self.auth_link_copied_at {
                                if t.elapsed() < Duration::from_secs(2) {
                                    ui.label(
                                        egui::RichText::new("Ссылка скопирована в буфер обмена")
                                            .font(FontId::proportional(11.0))
                                            .color(Color32::from_rgb(100, 220, 100)),
                                    );
                                    ctx.request_repaint_after(Duration::from_millis(250));
                                } else {
                                    self.auth_link_copied_at = None;
                                }
                            }
                        });

                        ui.add_space(10.0);

                        ui.label(
                            egui::RichText::new(
                                "1. Разрешите доступ в браузере.\n\
                                 2. После возврата скопируйте значение параметра access_token из адресной строки.\n\
                                 3. Вставьте токен ниже и нажмите «Войти».",
                            )
                            .font(FontId::proportional(12.5))
                            .color(Color32::from_rgb(150, 155, 170)),
                        );

                        ui.add_space(12.0);

                        let token_resp = ui.add(
                            egui::TextEdit::singleline(&mut self.auth_token_input)
                                .password(true)
                                .hint_text("Вставьте access_token (y0__...)")
                                .font(FontId::monospace(13.0))
                                .desired_width(f32::INFINITY),
                        );

                        ui.add_space(10.0);

                        let can_submit = !self.is_authenticating
                            && !self.auth_token_input.trim().is_empty();
                        let enter_pressed = (token_resp.lost_focus() || token_resp.has_focus())
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));

                        let login_btn = egui::Button::new(
                            egui::RichText::new(if self.is_authenticating {
                                "Проверяем токен..."
                            } else {
                                "Войти"
                            })
                            .font(FontId::proportional(14.0))
                            .color(Color32::WHITE)
                            .strong(),
                        )
                        .fill(Color32::from_rgb(213, 16, 7))
                        .rounding(Rounding::same(8.0))
                        .min_size(Vec2::new(160.0, 36.0));

                        ui.vertical_centered(|ui| {
                            if ui.add_enabled(can_submit, login_btn).clicked()
                                || (enter_pressed && can_submit)
                            {
                                self.auth_error = None;
                                self.is_authenticating = true;
                                if self
                                    .player_cmd_tx
                                    .send(PlayerCommand::SetAuthToken(
                                        self.auth_token_input.clone(),
                                    ))
                                    .is_err()
                                {
                                    self.is_authenticating = false;
                                    self.auth_error = Some(
                                        "Сервис авторизации недоступен. Перезапустите приложение."
                                            .to_string(),
                                    );
                                }
                            }
                        });

                        if self.is_authenticating {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(
                                    egui::RichText::new("Проверяем токен через API Яндекса...")
                                        .font(FontId::proportional(12.5))
                                        .color(Color32::from_rgb(255, 204, 0)),
                                );
                            });
                        }

                        if let Some(err) = self.auth_error.clone() {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(format!("⚠ {err}"))
                                    .font(FontId::proportional(12.5))
                                    .color(Color32::from_rgb(255, 120, 100)),
                            );
                        }

                        ui.add_space(14.0);
                        ui.label(
                            egui::RichText::new(
                                "Токен хранится локально и используется только для запросов к API \
                                 Яндекс Музыки. В логи и интерфейс он не выводится.",
                            )
                            .font(FontId::proportional(11.0))
                            .color(Color32::from_rgb(110, 115, 130)),
                        );
                    });
                });
            });
    }

    fn render_hud_mode(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "windows")]
        if let Some(hwnd) = self.app_hwnd {
            win_overlay::ensure_hud_visible_and_topmost(hwnd);
        }

        // Один WARN на переход: покадровый при 10 Гц испортил бы журнал.
        // Первые ~800 мс доступный rect ещё от предыдущего кадра — не врём.
        if !self.hud_geometry_warned && self.hud_entered_at.elapsed() > Duration::from_millis(800) {
            let width = ctx.available_rect().width();
            if width > 600.0 {
                self.hud_geometry_warned = true;
                eprintln!("[WARN] HUD: окно не уменьшено (ширина {width:.0})");
            }
        }

        // 1. Расчет плавной анимации раскрытия капсулы (Debounce 700 мс при уходе мыши)
        let now = Instant::now();
        let target_progress = if self.hud_is_hovered {
            self.hud_last_hover_time = now;
            1.0
        } else if now.duration_since(self.hud_last_hover_time) < Duration::from_millis(700) {
            1.0
        } else {
            0.0
        };

        let dt = ctx.input(|i| i.stable_dt).min(0.08);
        let speed = 7.2;
        self.hud_anim_progress +=
            (target_progress - self.hud_anim_progress) * (1.0 - (-speed * dt).exp());
        if (self.hud_anim_progress - target_progress).abs() < 0.003 {
            self.hud_anim_progress = target_progress;
        }

        if (self.hud_anim_progress - target_progress).abs() > 0.001 || self.hud_is_hovered {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // 2. Геометрия симметричной плавающей капсулы (pill)
        let screen_rect = ctx.available_rect();
        let center = screen_rect.center();

        let collapsed_w = 52.0;
        let expanded_w = 360.0;
        let card_w = egui::lerp(collapsed_w..=expanded_w, self.hud_anim_progress);
        let card_h = 52.0;
        let card_rounding = Rounding::same(card_h / 2.0);

        let card_rect = Rect::from_center_size(
            Pos2::new(center.x, center.y - 4.0),
            Vec2::new(card_w, card_h),
        );

        // Отслеживание наведения мыши и перетаскивания (Drag)
        let mouse_pos = ctx.input(|i| i.pointer.hover_pos());
        self.hud_is_hovered = mouse_pos.map_or(false, |pos| card_rect.expand(6.0).contains(pos));

        // Регулировка громкости колесиком мыши при наведении на капсулу HUD (строго дискретные события без smooth-затухания)
        let wheel_notches = ctx.input(|i| {
            let mut notches = 0.0_f32;
            for ev in &i.events {
                if let egui::Event::MouseWheel { delta, unit, .. } = ev {
                    match unit {
                        egui::MouseWheelUnit::Line => {
                            notches += delta.y;
                        }
                        egui::MouseWheelUnit::Point => {
                            notches += delta.y / 35.0;
                        }
                        egui::MouseWheelUnit::Page => {
                            notches += delta.y * 3.0;
                        }
                    }
                }
            }
            if notches == 0.0 && i.raw_scroll_delta.y.abs() > 0.1 {
                notches = if i.raw_scroll_delta.y.abs() >= 20.0 {
                    (i.raw_scroll_delta.y / 50.0).round().clamp(-3.0, 3.0)
                } else {
                    i.raw_scroll_delta.y.signum()
                };
            }
            notches
        });

        if self.hud_is_hovered && wheel_notches.abs() > 0.01 {
            let delta = (wheel_notches * 0.05).clamp(-0.25, 0.25);
            let raw_vol = (self.volume + delta).clamp(0.0, 1.0);
            let new_vol = (raw_vol * 100.0).round() / 100.0;
            if (new_vol - self.volume).abs() > 0.001 {
                self.volume = new_vol;
                let _ = self.player_cmd_tx.send(PlayerCommand::SetVolume(new_vol));
                self.hud_volume_toast = Some(Instant::now());
                ctx.request_repaint();
            }
        }

        if self.hud_is_hovered
            && ctx.input(|i| i.pointer.primary_down() && i.pointer.delta().length() > 0.5)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }

        // Анимация затухания индикатора громкости (1.4 сек: 0.9 сек стабильно, 0.5 сек фейд)
        let (show_vol_toast, vol_toast_alpha) = if let Some(t) = self.hud_volume_toast {
            let el = t.elapsed().as_secs_f32();
            if el < 1.4 {
                ctx.request_repaint();
                let a = if el < 0.9 {
                    1.0
                } else {
                    ((1.4 - el) / 0.5).clamp(0.0, 1.0)
                };
                (true, a)
            } else {
                self.hud_volume_toast = None;
                (false, 0.0)
            }
        } else {
            (false, 0.0)
        };

        let mut switch_back = false;

        // 3. Отрисовка Аутентичного Стекла (.craft-glass)
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                // Мягкая нейтральная глубинная тень
                ui.painter().rect_filled(
                    card_rect.translate(Vec2::new(0.0, 3.0)).expand(1.0),
                    card_rounding,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 18),
                );
                ui.painter().rect_filled(
                    card_rect.translate(Vec2::new(0.0, 6.0)).expand(2.5),
                    card_rounding,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 12),
                );

                // Полупрозрачное молочное стекло (~45-55% альфа)
                let glass_alpha = (108.0 + 28.0 * self.hud_anim_progress) as u8;
                let glass_bg = Color32::from_rgba_unmultiplied(252, 253, 255, glass_alpha);
                let glass_border = Color32::from_rgba_unmultiplied(0, 0, 0, 24);

                ui.painter().rect(
                    card_rect,
                    card_rounding,
                    glass_bg,
                    Stroke::new(1.0, glass_border),
                );

                // Отрисовка содержимого с клиппингом по границам капсулы
                ui.set_clip_rect(card_rect);

                if self.hud_anim_progress < 0.25 {
                    // === СОСТОЯНИЕ ПОКОЯ: ИКОНКА ЯНДЕКС МУЗЫКИ / ИНДИКАТОР ГРОМКОСТИ ===
                    let icon_fade = (1.0 - self.hud_anim_progress / 0.25).clamp(0.0, 1.0);
                    let icon_alpha_u8 = (icon_fade * 255.0) as u8;

                    if show_vol_toast && vol_toast_alpha > 0.05 {
                        let vol_pct = (self.volume * 100.0).round() as u32;
                        let vol_icon = if self.volume == 0.0 {
                            "🔇"
                        } else if self.volume < 0.35 {
                            "🔈"
                        } else if self.volume < 0.70 {
                            "🔉"
                        } else {
                            "🔊"
                        };
                        let center = card_rect.center();
                        ui.painter().text(
                            Pos2::new(center.x, center.y - 7.5),
                            egui::Align2::CENTER_CENTER,
                            vol_icon,
                            FontId::proportional(16.0),
                            Color32::from_white_alpha((vol_toast_alpha * 240.0) as u8),
                        );
                        ui.painter().text(
                            Pos2::new(center.x, center.y + 9.5),
                            egui::Align2::CENTER_CENTER,
                            format!("{vol_pct}%"),
                            FontId::proportional(12.0),
                            Color32::from_rgba_unmultiplied(
                                255,
                                204,
                                0,
                                (vol_toast_alpha * 255.0) as u8,
                            ),
                        );
                    } else {
                        let icon_size = Vec2::new(38.0, 38.0);
                        let icon_rect = Rect::from_center_size(card_rect.center(), icon_size);

                        if let Some(tex) = &self.yandex_icon_texture {
                            ui.painter().image(
                                tex.id(),
                                icon_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::from_white_alpha(icon_alpha_u8),
                            );
                        } else {
                            ui.painter().text(
                                card_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "☀️",
                                FontId::proportional(26.0),
                                Color32::from_rgb(255, 204, 0),
                            );
                        }
                    }

                    // Индикатор статуса воспроизведения (пилюля под иконкой)
                    let pill_center = Pos2::new(card_rect.center().x, card_rect.max.y + 5.5);
                    let pill_w = if show_vol_toast && vol_toast_alpha > 0.05 {
                        (22.0 * self.volume).max(4.0)
                    } else {
                        14.0
                    };
                    let pill_rect = Rect::from_center_size(pill_center, Vec2::new(pill_w, 3.5));
                    let pill_color = if show_vol_toast && vol_toast_alpha > 0.05 {
                        Color32::from_rgba_unmultiplied(
                            255,
                            204,
                            0,
                            (vol_toast_alpha * 255.0) as u8,
                        )
                    } else if self.is_playing {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::from_rgba_unmultiplied(90, 95, 110, icon_alpha_u8.min(160))
                    };
                    ui.painter()
                        .rect_filled(pill_rect, Rounding::same(2.0), pill_color);
                } else {
                    // === РАЗВЕРНУТОЕ СОСТОЯНИЕ: СТЕКЛЯННАЯ КАРТОЧКА ===
                    let text_alpha = ((self.hud_anim_progress - 0.25) / 0.50).clamp(0.0, 1.0);
                    let text_alpha_u8 = (text_alpha * 255.0) as u8;

                    let btns_alpha = ((self.hud_anim_progress - 0.72) / 0.28).clamp(0.0, 1.0);
                    let btns_alpha_u8 = (btns_alpha * 255.0) as u8;

                    let inner_rect = Rect::from_min_max(
                        Pos2::new(card_rect.min.x + 14.0, card_rect.min.y + 6.0),
                        Pos2::new(card_rect.max.x - 10.0, card_rect.max.y - 6.0),
                    );

                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 0.0);

                            // Обложка трека (40x40 px)
                            let cover_size = Vec2::new(40.0, 40.0);
                            let (cover_rect, _) =
                                ui.allocate_exact_size(cover_size, Sense::hover());

                            let mut rendered_thumb = false;
                            if let Some(cover_url) = &self.current_cover_url {
                                if let Some(tex) = self.image_cache.get_or_load(cover_url) {
                                    ui.painter().rect_filled(
                                        cover_rect,
                                        Rounding::same(9.0),
                                        Color32::from_rgb(220, 224, 235),
                                    );
                                    ui.painter().image(
                                        tex.id(),
                                        cover_rect,
                                        Rect::from_min_max(
                                            Pos2::new(0.0, 0.0),
                                            Pos2::new(1.0, 1.0),
                                        ),
                                        Color32::from_white_alpha(text_alpha_u8),
                                    );
                                    rendered_thumb = true;
                                }
                            }
                            if !rendered_thumb {
                                if let Some(tex) = &self.yandex_icon_texture {
                                    ui.painter().image(
                                        tex.id(),
                                        cover_rect,
                                        Rect::from_min_max(
                                            Pos2::new(0.0, 0.0),
                                            Pos2::new(1.0, 1.0),
                                        ),
                                        Color32::from_white_alpha(text_alpha_u8),
                                    );
                                } else {
                                    ui.painter().rect_filled(
                                        cover_rect,
                                        Rounding::same(9.0),
                                        Color32::from_rgb(255, 204, 0),
                                    );
                                }
                            }

                            // Текст трека и артиста
                            ui.vertical(|ui| {
                                ui.set_width(140.0);
                                ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);

                                let is_exp = self
                                    .current_track
                                    .as_ref()
                                    .map(|t| t.is_explicit())
                                    .unwrap_or(false);
                                let title = if is_exp && self.current_title.chars().count() > 14 {
                                    format!(
                                        "{}...",
                                        self.current_title.chars().take(13).collect::<String>()
                                    )
                                } else if self.current_title.chars().count() > 18 {
                                    format!(
                                        "{}...",
                                        self.current_title.chars().take(17).collect::<String>()
                                    )
                                } else {
                                    self.current_title.clone()
                                };
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(
                                        egui::RichText::new(title)
                                            .color(Color32::from_rgba_unmultiplied(
                                                18,
                                                20,
                                                26,
                                                text_alpha_u8,
                                            ))
                                            .font(FontId::proportional(13.5))
                                            .strong(),
                                    );
                                    if is_exp {
                                        Self::render_explicit_badge(ui, true);
                                    }
                                });

                                let artist = if self.current_artist.chars().count() > 22 {
                                    format!(
                                        "{}...",
                                        self.current_artist.chars().take(21).collect::<String>()
                                    )
                                } else {
                                    self.current_artist.clone()
                                };
                                ui.label(
                                    egui::RichText::new(artist)
                                        .color(Color32::from_rgba_unmultiplied(
                                            95,
                                            100,
                                            115,
                                            text_alpha_u8,
                                        ))
                                        .font(FontId::proportional(11.5)),
                                );
                            });

                            // Кнопки управления (при btns_alpha > 0.05)
                            if btns_alpha > 0.05 {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);

                                    // Prev
                                    let prev_btn = egui::Button::new(
                                        egui::RichText::new("⏮").size(13.0).color(
                                            Color32::from_rgba_unmultiplied(
                                                25,
                                                28,
                                                35,
                                                btns_alpha_u8,
                                            ),
                                        ),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(
                                        0,
                                        0,
                                        0,
                                        (14.0 * btns_alpha) as u8,
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(26.0, 26.0));
                                    if ui.add(prev_btn).clicked() {
                                        let _ =
                                            self.player_cmd_tx.send(PlayerCommand::PreviousTrack);
                                    }

                                    // Play/Pause
                                    let play_icon = if self.is_playing { "⏸" } else { "▶" };
                                    let yellow =
                                        Color32::from_rgba_unmultiplied(255, 204, 0, btns_alpha_u8);
                                    let play_btn = egui::Button::new(
                                        egui::RichText::new(play_icon)
                                            .size(14.0)
                                            .color(Color32::from_black_alpha(btns_alpha_u8))
                                            .strong(),
                                    )
                                    .fill(yellow)
                                    .rounding(Rounding::same(14.0))
                                    .min_size(Vec2::new(28.0, 28.0));
                                    if ui.add(play_btn).clicked() {
                                        let _ =
                                            self.player_cmd_tx.send(PlayerCommand::TogglePlayPause);
                                    }

                                    // Next
                                    let next_btn = egui::Button::new(
                                        egui::RichText::new("⏭").size(13.0).color(
                                            Color32::from_rgba_unmultiplied(
                                                25,
                                                28,
                                                35,
                                                btns_alpha_u8,
                                            ),
                                        ),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(
                                        0,
                                        0,
                                        0,
                                        (14.0 * btns_alpha) as u8,
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(26.0, 26.0));
                                    if ui.add(next_btn).clicked() {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::NextTrack);
                                    }

                                    // Кнопка разворота в полное окно (🗖)
                                    let expand_btn = egui::Button::new(
                                        egui::RichText::new("🗖").size(12.0).color(
                                            Color32::from_rgba_unmultiplied(
                                                35,
                                                40,
                                                50,
                                                btns_alpha_u8,
                                            ),
                                        ),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(
                                        0,
                                        0,
                                        0,
                                        (14.0 * btns_alpha) as u8,
                                    ))
                                    .rounding(Rounding::same(8.0))
                                    .min_size(Vec2::new(26.0, 26.0));
                                    if ui
                                        .add(expand_btn)
                                        .on_hover_text("Развернуть полный плеер (F11)")
                                        .clicked()
                                    {
                                        switch_back = true;
                                    }
                                });
                            }
                        });
                    });
                }

                // 4. Тонкая светящаяся полоса уровня громкости при регулировке (Volume Bar)
                if show_vol_toast && vol_toast_alpha > 0.02 {
                    let bar_margin = 22.0;
                    let bar_w = (card_rect.width() - bar_margin * 2.0).max(10.0);
                    let bar_y = card_rect.max.y - 4.5;
                    let bar_h = 2.5;
                    let bar_bg_rect = Rect::from_min_size(
                        Pos2::new(card_rect.min.x + bar_margin, bar_y),
                        Vec2::new(bar_w, bar_h),
                    );

                    ui.painter().rect_filled(
                        bar_bg_rect,
                        Rounding::same(1.25),
                        Color32::from_rgba_unmultiplied(0, 0, 0, (40.0 * vol_toast_alpha) as u8),
                    );

                    let fill_w = (bar_w * self.volume).clamp(0.0, bar_w);
                    if fill_w > 0.5 {
                        let bar_fill_rect =
                            Rect::from_min_size(bar_bg_rect.min, Vec2::new(fill_w, bar_h));
                        ui.painter().rect_filled(
                            bar_fill_rect,
                            Rounding::same(1.25),
                            Color32::from_rgba_unmultiplied(
                                255,
                                204,
                                0,
                                (235.0 * vol_toast_alpha) as u8,
                            ),
                        );
                    }
                }
            });

        if switch_back {
            self.switch_to_full(ctx);
        }
    }

    /// Выдвижная боковая панель Очереди воспроизведения и Истории прослушивания
    fn render_queue_panel(&mut self, ctx: &egui::Context) {
        let mut close_queue = false;
        let mut play_prev_idx = None;
        let mut play_queue_idx = None;
        let mut play_history_idx = None;
        let mut remove_queue_idx = None;
        let mut enqueue_from_history = None;
        let mut clear_q = false;
        let mut clear_h = false;

        egui::SidePanel::right("queue_panel")
            .resizable(false)
            .exact_width(340.0)
            .frame(egui::Frame::side_top_panel(&ctx.style()).fill(Color32::from_rgb(18, 19, 24)))
            .show(ctx, |ui| {
                ui.add_space(14.0);

                // Верхний блок: Заголовок + табы (Очередь / История) + кнопка Закрыть (✕)
                ui.horizontal(|ui| {
                    ui.add_space(8.0);

                    // Вкладка «Очередь»
                    let is_queue = self.queue_subtab == QueueSubTab::Queue;
                    let q_title = format!("≡ Очередь ({})", self.queue_tracks.len());
                    let q_btn = egui::Button::new(
                        egui::RichText::new(q_title)
                            .font(FontId::proportional(13.0))
                            .color(if is_queue {
                                Color32::from_rgb(255, 204, 0)
                            } else {
                                Color32::from_rgb(170, 175, 190)
                            })
                            .strong(),
                    )
                    .fill(if is_queue {
                        Color32::from_rgba_unmultiplied(255, 204, 0, 30)
                    } else {
                        Color32::TRANSPARENT
                    })
                    .rounding(Rounding::same(6.0));
                    if ui.add(q_btn).clicked() {
                        self.queue_subtab = QueueSubTab::Queue;
                    }

                    ui.add_space(4.0);

                    // Вкладка «Прошедшие»
                    let is_hist = self.queue_subtab == QueueSubTab::History;
                    let h_title = format!("⏮ Прошедшие ({})", self.history_tracks.len());
                    let h_btn = egui::Button::new(
                        egui::RichText::new(h_title)
                            .font(FontId::proportional(13.0))
                            .color(if is_hist {
                                Color32::from_rgb(255, 204, 0)
                            } else {
                                Color32::from_rgb(170, 175, 190)
                            })
                            .strong(),
                    )
                    .fill(if is_hist {
                        Color32::from_rgba_unmultiplied(255, 204, 0, 30)
                    } else {
                        Color32::TRANSPARENT
                    })
                    .rounding(Rounding::same(6.0));
                    if ui.add(h_btn).clicked() {
                        self.queue_subtab = QueueSubTab::History;
                    }

                    // Кнопка закрытия панели (✕) справа
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let close_btn = egui::Button::new(
                            egui::RichText::new("✕")
                                .font(FontId::proportional(13.0))
                                .color(Color32::from_rgb(160, 165, 180)),
                        )
                        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 12))
                        .rounding(Rounding::same(6.0))
                        .min_size(Vec2::new(26.0, 24.0));

                        if ui.add(close_btn).on_hover_text("Закрыть панель очереди (Esc / Ctrl+Q)").clicked() {
                            close_queue = true;
                        }
                    });
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                match self.queue_subtab {
                    QueueSubTab::Queue => {
                        // 0. Если воспроизводится плейлист/коллекция — показываем треки ВЫШЕ текущего
                        if !self.playlist_previous_tracks.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(8.0);
                                ui.label(
                                    egui::RichText::new(format!("⏮ ПРЕДЫДУЩИЕ В СПИСКЕ ({})", self.playlist_previous_tracks.len()))
                                        .font(FontId::proportional(11.0))
                                        .color(Color32::from_rgb(120, 125, 140))
                                        .strong(),
                                );
                            });

                            ui.add_space(4.0);

                            // Показываем последние до 5 треков выше текущего
                            let prev_len = self.playlist_previous_tracks.len();
                            let show_count = prev_len.min(5);
                            let start_idx = prev_len - show_count;

                            for idx in start_idx..prev_len {
                                let tr = self.playlist_previous_tracks[idx].clone();
                                let track_id_s = tr.id_string();
                                let is_liked = self.liked_track_ids.contains(&track_id_s);

                                ui.push_id(("prev_pl_row", idx, &track_id_s), |ui| {
                                    let row_frame = egui::Frame::none()
                                        .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 4))
                                        .rounding(Rounding::same(6.0))
                                        .inner_margin(egui::Margin::symmetric(6.0, 4.0));
                                    let mut prev_row_btn_clicked = false;
                                    let mut menu_res = TrackMenuResult::default();

                                    // Зона клика строки — до содержимого: иначе фон перехватывает
                                    // клик у кнопки «▶» (см. `begin_album_card_click`).
                                    let row_rect = Rect::from_min_size(
                                        ui.cursor().min,
                                        Vec2::new(ui.available_width(), 42.0),
                                    );
                                    let row_click = ui.interact(
                                        row_rect,
                                        ui.id().with("row_click"),
                                        Sense::click(),
                                    );
                                    self.attach_track_menu(
                                        &row_click,
                                        &tr,
                                        is_liked,
                                        None,
                                        None,
                                        &mut menu_res,
                                    );

                                    let _row_resp = row_frame.show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            // Номер в плейлисте
                                            ui.add_sized(
                                                Vec2::new(20.0, 22.0),
                                                egui::Label::new(
                                                    egui::RichText::new(format!("{}", idx + 1))
                                                        .font(FontId::proportional(10.5))
                                                        .color(Color32::from_rgb(100, 105, 120)),
                                                ),
                                            );

                                            // Обложка (22x22)
                                            let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(22.0, 22.0));
                                            let mut has_cover = false;
                                            if let Some(c_url) = tr.cover_url(100) {
                                                if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                    ui.painter().image(
                                                        tex.id(),
                                                        cov_rect,
                                                        Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                                        Color32::from_rgba_unmultiplied(180, 180, 180, 180),
                                                    );
                                                    has_cover = true;
                                                }
                                            }
                                            if !has_cover {
                                                ui.painter().rect_filled(cov_rect, Rounding::same(4.0), Color32::from_rgb(28, 30, 38));
                                            }
                                            ui.allocate_exact_size(Vec2::new(22.0, 22.0), egui::Sense::hover());

                                            ui.add_space(4.0);

                                            // Название и артист
                                            ui.vertical(|ui| {
                                                ui.set_width(175.0);
                                                ui.horizontal(|ui| {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&tr.title)
                                                                .font(FontId::proportional(12.0))
                                                                .color(Color32::from_rgb(180, 185, 200)),
                                                        )
                                                        .truncate(),
                                                    );
                                                    if tr.is_explicit() {
                                                        Self::render_explicit_badge(ui, false);
                                                    }
                                                });
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(tr.artist_names())
                                                            .font(FontId::proportional(10.5))
                                                            .color(Color32::from_rgb(115, 120, 135)),
                                                    )
                                                    .truncate(),
                                                );
                                            });

                                            // Кнопка включить трек
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                let play_btn = egui::Button::new(
                                                    egui::RichText::new("▶")
                                                        .font(FontId::proportional(11.0))
                                                        .color(Color32::from_rgb(255, 204, 0)),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .frame(false);
                                                let play_resp = ui.add(play_btn).on_hover_text("Перейти к этому треку");
                                                if play_resp.clicked_by(egui::PointerButton::Primary) {
                                                    play_prev_idx = Some(idx);
                                                    prev_row_btn_clicked = true;
                                                }
                                                self.attach_track_menu(&play_resp, &tr, is_liked, None, None, &mut menu_res);
                                            });
                                        });
                                    });

                                    // Клик ЛКМ по строке предыдущего трека также запускает его
                                    if !prev_row_btn_clicked
                                        && row_click.clicked_by(egui::PointerButton::Primary)
                                    {
                                        play_prev_idx = Some(idx);
                                    }

                                    if menu_res.like {
                                        let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(tr.clone()));
                                    }
                                    if menu_res.album.is_some() {
                                        self.selected_album = None;
                                        self.collection_subtab = CollectionSubTab::Albums;
                                        if let Some(alb_id) = menu_res.album {
                                            self.is_loading_details = true;
                                            let _ = self.player_cmd_tx.send(PlayerCommand::LoadAlbumDetails { album_id: alb_id });
                                        }
                                    }
                                    if let Some(art_id) = menu_res.artist {
                                        self.open_artist(art_id);
                                    }
                                });
                            }

                            ui.add_space(8.0);
                        }

                        // 1. Блок «Сейчас играет»
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("СЕЙЧАС ИГРАЕТ")
                                    .font(FontId::proportional(11.0))
                                    .color(Color32::from_rgb(120, 125, 140))
                                    .strong(),
                            );
                        });

                        ui.add_space(4.0);

                        egui::Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(255, 204, 0, 16))
                            .rounding(Rounding::same(8.0))
                            .inner_margin(egui::Margin::same(8.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    // Обложка текущего трека
                                    let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(36.0, 36.0));
                                    let mut has_cover = false;
                                    if let Some(c_url) = &self.current_cover_url {
                                        if let Some(tex) = self.image_cache.get_or_load(c_url) {
                                            ui.painter().image(
                                                tex.id(),
                                                cov_rect,
                                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                                Color32::WHITE,
                                            );
                                            has_cover = true;
                                        }
                                    }
                                    if !has_cover {
                                        ui.painter().rect_filled(cov_rect, Rounding::same(6.0), Color32::from_rgb(32, 35, 45));
                                        ui.painter().text(
                                            cov_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "🎵",
                                            FontId::proportional(16.0),
                                            Color32::from_rgb(255, 204, 0),
                                        );
                                    }
                                    ui.allocate_exact_size(Vec2::new(36.0, 36.0), egui::Sense::hover());

                                    ui.add_space(6.0);

                                    ui.vertical(|ui| {
                                        ui.set_width(220.0);
                                        let title = if self.current_title.is_empty() {
                                            "Нет воспроизведения"
                                        } else {
                                            &self.current_title
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                egui::RichText::new(title)
                                                    .font(FontId::proportional(13.0))
                                                    .color(Color32::from_rgb(255, 204, 0))
                                                    .strong(),
                                            );
                                            if self.current_track.as_ref().map(|t| t.is_explicit()).unwrap_or(false) {
                                                Self::render_explicit_badge(ui, false);
                                            }
                                        });
                                        let art = if self.current_artist.is_empty() {
                                            "—"
                                        } else {
                                            &self.current_artist
                                        };
                                        ui.label(
                                            egui::RichText::new(art)
                                                .font(FontId::proportional(11.5))
                                                .color(Color32::from_rgb(160, 165, 180)),
                                        );
                                    });
                                });
                            });

                        ui.add_space(14.0);

                        // 2. Список следующих треков в очереди
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("СЛЕДУЮЩИЕ В ОЧЕРЕДИ")
                                    .font(FontId::proportional(11.0))
                                    .color(Color32::from_rgb(120, 125, 140))
                                    .strong(),
                            );

                            if !self.queue_tracks.is_empty() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_space(8.0);
                                    let clear_btn = egui::Button::new(
                                        egui::RichText::new("🗑 Очистить")
                                            .font(FontId::proportional(11.0))
                                            .color(Color32::from_rgb(200, 100, 100)),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(220, 80, 80, 20))
                                    .rounding(Rounding::same(4.0));
                                    if ui.add(clear_btn).on_hover_text("Очистить всю очередь").clicked() {
                                        clear_q = true;
                                    }
                                });
                            }
                        });

                        ui.add_space(6.0);

                        if self.queue_tracks.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("В очереди пока нет треков")
                                        .font(FontId::proportional(13.5))
                                        .color(Color32::from_rgb(140, 145, 160)),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Добавляйте треки кнопкой ➕\nили через ПКМ «Играть следующим»")
                                        .font(FontId::proportional(11.5))
                                        .color(Color32::from_rgb(100, 105, 120)),
                                );
                            });
                        } else {
                            let total_queue = self.queue_tracks.len();
                            let row_height = 42.0;

                            let scroll_out = egui::ScrollArea::vertical()
                                .id_salt("queue_tracks_scroll")
                                .auto_shrink([false, false])
                                .show_rows(ui, row_height, total_queue, |ui, row_range| {
                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 3.0);
                                    for idx in row_range {
                                        let tr = self.queue_tracks[idx].clone();
                                        let track_id_s = tr.id_string();
                                        let is_liked = self.liked_track_ids.contains(&track_id_s);
                                        let mut btn_clicked = false;
                                        ui.push_id(("q_row", idx, &track_id_s), |ui| {
                                            let row_frame = egui::Frame::none()
                                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 6))
                                                .rounding(Rounding::same(6.0))
                                                .inner_margin(egui::Margin::symmetric(6.0, 5.0));
                                            let mut menu_res = TrackMenuResult::default();

                                            // Зона клика строки — до содержимого: иначе фон перехватывает
                                            // клики у кнопок «✕» и «▶» (см. `begin_album_card_click`).
                                            let row_rect = Rect::from_min_size(
                                                ui.cursor().min,
                                                Vec2::new(ui.available_width(), row_height),
                                            );
                                            let row_click = ui.interact(
                                                row_rect,
                                                ui.id().with("row_click"),
                                                Sense::click(),
                                            );
                                            self.attach_track_menu(
                                                &row_click,
                                                &tr,
                                                is_liked,
                                                Some(idx),
                                                None,
                                                &mut menu_res,
                                            );

                                            let _row_resp = row_frame.show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        // Индекс
                                                        ui.add_sized(
                                                            Vec2::new(20.0, 26.0),
                                                            egui::Label::new(
                                                                egui::RichText::new(format!("{}", idx + 1))
                                                                    .font(FontId::proportional(11.0))
                                                                    .color(Color32::from_rgb(100, 105, 120)),
                                                            ),
                                                        );

                                                        // Обложка (26x26)
                                                        let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(26.0, 26.0));
                                                        let mut has_cover = false;
                                                        if let Some(c_url) = tr.cover_url(100) {
                                                            if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                                ui.painter().image(
                                                                    tex.id(),
                                                                    cov_rect,
                                                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                                                    Color32::WHITE,
                                                                );
                                                                has_cover = true;
                                                            }
                                                        }
                                                        if !has_cover {
                                                            ui.painter().rect_filled(cov_rect, Rounding::same(4.0), Color32::from_rgb(32, 35, 45));
                                                        }
                                                        ui.allocate_exact_size(Vec2::new(26.0, 26.0), egui::Sense::hover());

                                                        ui.add_space(4.0);

                                                        // Название и артист
                                                        ui.vertical(|ui| {
                                                            ui.set_width(170.0);
                                                            ui.horizontal(|ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(&tr.title)
                                                                            .font(FontId::proportional(12.5))
                                                                            .color(Color32::WHITE)
                                                                            .strong(),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                                if tr.is_explicit() {
                                                                    Self::render_explicit_badge(ui, false);
                                                                }
                                                            });
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(tr.artist_names())
                                                                        .font(FontId::proportional(11.0))
                                                                        .color(Color32::from_rgb(130, 135, 150)),
                                                                )
                                                                .truncate(),
                                                            );
                                                        });

                                                        // Кнопки действий: ▶ и ✕
                                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                            let del_btn = egui::Button::new(
                                                                egui::RichText::new("✕")
                                                                    .font(FontId::proportional(11.0))
                                                                    .color(Color32::from_rgb(140, 145, 160)),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false);
                                                            let del_resp = ui.add(del_btn).on_hover_text("Удалить из очереди");
                                                            if del_resp.clicked_by(egui::PointerButton::Primary) {
                                                                remove_queue_idx = Some(idx);
                                                                btn_clicked = true;
                                                            }
                                                            self.attach_track_menu(&del_resp, &tr, is_liked, Some(idx), None, &mut menu_res);

                                                            let play_btn = egui::Button::new(
                                                                egui::RichText::new("▶")
                                                                    .font(FontId::proportional(11.0))
                                                                    .color(Color32::from_rgb(255, 204, 0)),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false);
                                                            let play_resp = ui.add(play_btn).on_hover_text("Включить прямо сейчас");
                                                            if play_resp.clicked_by(egui::PointerButton::Primary) {
                                                                play_queue_idx = Some(idx);
                                                                btn_clicked = true;
                                                            }
                                                            self.attach_track_menu(&play_resp, &tr, is_liked, Some(idx), None, &mut menu_res);
                                                        });
                                                    });
                                                });

                                            // Клик по строке очереди (ЛКМ) включает трек
                                            if !btn_clicked
                                                && row_click.clicked_by(egui::PointerButton::Primary)
                                            {
                                                play_queue_idx = Some(idx);
                                            }

                                            if menu_res.like {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(tr.clone()));
                                            }
                                            if menu_res.album.is_some() {
                                                self.selected_album = None;
                                                self.collection_subtab = CollectionSubTab::Albums;
                                                if let Some(alb_id) = menu_res.album {
                                                    self.is_loading_details = true;
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::LoadAlbumDetails { album_id: alb_id });
                                                }
                                            }
                                            if let Some(art_id) = menu_res.artist {
                                                self.open_artist(art_id);
                                            }
                                            if menu_res.remove_queue.is_some() {
                                                remove_queue_idx = menu_res.remove_queue;
                                            }
                                        });
                                    }
                                });
                            self.queue_scroll_id = Some(scroll_out.id);
                        }
                    }
                    QueueSubTab::History => {
                        // Вкладка «История прослушивания»
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("НЕДАВНО ПРОСЛУШАННЫЕ")
                                    .font(FontId::proportional(11.0))
                                    .color(Color32::from_rgb(120, 125, 140))
                                    .strong(),
                            );

                            if !self.history_tracks.is_empty() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_space(8.0);
                                    let clear_btn = egui::Button::new(
                                        egui::RichText::new("🗑 Очистить")
                                            .font(FontId::proportional(11.0))
                                            .color(Color32::from_rgb(200, 100, 100)),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(220, 80, 80, 20))
                                    .rounding(Rounding::same(4.0));
                                    if ui.add(clear_btn).on_hover_text("Очистить историю").clicked() {
                                        clear_h = true;
                                    }
                                });
                            }
                        });

                        ui.add_space(6.0);

                        if self.history_tracks.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    egui::RichText::new("История прослушивания пуста")
                                        .font(FontId::proportional(13.5))
                                        .color(Color32::from_rgb(140, 145, 160)),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new("Здесь появятся завершенные треки")
                                        .font(FontId::proportional(11.5))
                                        .color(Color32::from_rgb(100, 105, 120)),
                                );
                            });
                        } else {
                            let total_hist = self.history_tracks.len();
                            let row_height = 42.0;

                            let scroll_out = egui::ScrollArea::vertical()
                                .id_salt("history_tracks_scroll")
                                .auto_shrink([false, false])
                                .show_rows(ui, row_height, total_hist, |ui, row_range| {
                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 3.0);
                                    // Отображаем от самых свежих к старым
                                    for disp_idx in row_range {
                                        let real_idx = total_hist - 1 - disp_idx;
                                        let tr = self.history_tracks[real_idx].clone();
                                        let track_id_s = tr.id_string();
                                        let is_liked = self.liked_track_ids.contains(&track_id_s);
                                        let mut hist_btn_clicked = false;
                                        ui.push_id(("hist_row", real_idx, &track_id_s), |ui| {
                                            let row_frame = egui::Frame::none()
                                                .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 5))
                                                .rounding(Rounding::same(6.0))
                                                .inner_margin(egui::Margin::symmetric(6.0, 5.0));
                                            let mut menu_res = TrackMenuResult::default();

                                            // Зона клика строки — до содержимого: иначе фон перехватывает
                                            // клики у кнопок «➕» и «▶» (см. `begin_album_card_click`).
                                            let row_rect = Rect::from_min_size(
                                                ui.cursor().min,
                                                Vec2::new(ui.available_width(), row_height),
                                            );
                                            let row_click = ui.interact(
                                                row_rect,
                                                ui.id().with("row_click"),
                                                Sense::click(),
                                            );
                                            self.attach_track_menu(
                                                &row_click,
                                                &tr,
                                                is_liked,
                                                None,
                                                None,
                                                &mut menu_res,
                                            );

                                            let _row_resp = row_frame.show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        // Обложка (26x26)
                                                        let cov_rect = Rect::from_min_size(ui.cursor().min, Vec2::new(26.0, 26.0));
                                                        let mut has_cover = false;
                                                        if let Some(c_url) = tr.cover_url(100) {
                                                            if let Some(tex) = self.image_cache.get_or_load(&c_url) {
                                                                ui.painter().image(
                                                                    tex.id(),
                                                                    cov_rect,
                                                                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                                                    Color32::WHITE,
                                                                );
                                                                has_cover = true;
                                                            }
                                                        }
                                                        if !has_cover {
                                                            ui.painter().rect_filled(cov_rect, Rounding::same(4.0), Color32::from_rgb(32, 35, 45));
                                                        }
                                                        ui.allocate_exact_size(Vec2::new(26.0, 26.0), egui::Sense::hover());

                                                        ui.add_space(4.0);

                                                        // Название и артист
                                                        ui.vertical(|ui| {
                                                            ui.set_width(170.0);
                                                            ui.horizontal(|ui| {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        egui::RichText::new(&tr.title)
                                                                            .font(FontId::proportional(12.5))
                                                                            .color(Color32::WHITE)
                                                                            .strong(),
                                                                    )
                                                                    .truncate(),
                                                                );
                                                                if tr.is_explicit() {
                                                                    Self::render_explicit_badge(ui, false);
                                                                }
                                                            });
                                                            ui.add(
                                                                egui::Label::new(
                                                                    egui::RichText::new(tr.artist_names())
                                                                        .font(FontId::proportional(11.0))
                                                                        .color(Color32::from_rgb(130, 135, 150)),
                                                                )
                                                                .truncate(),
                                                            );
                                                        });

                                                        // Кнопки: ➕ (в очередь) и ▶ (включить)
                                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                            let q_add_btn = egui::Button::new(
                                                                egui::RichText::new("➕")
                                                                    .font(FontId::proportional(11.0))
                                                                    .color(Color32::from_rgb(160, 165, 180)),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false);
                                                            let q_add_resp = ui.add(q_add_btn).on_hover_text("Добавить в очередь");
                                                            if q_add_resp.clicked_by(egui::PointerButton::Primary) {
                                                                enqueue_from_history = Some(tr.clone());
                                                                hist_btn_clicked = true;
                                                            }
                                                            self.attach_track_menu(&q_add_resp, &tr, is_liked, None, None, &mut menu_res);

                                                            let play_btn = egui::Button::new(
                                                                egui::RichText::new("▶")
                                                                    .font(FontId::proportional(11.0))
                                                                    .color(Color32::from_rgb(255, 204, 0)),
                                                            )
                                                            .fill(Color32::TRANSPARENT)
                                                            .frame(false);
                                                            let play_resp = ui.add(play_btn).on_hover_text("Слушать снова");
                                                            if play_resp.clicked_by(egui::PointerButton::Primary) {
                                                                play_history_idx = Some(real_idx);
                                                                hist_btn_clicked = true;
                                                            }
                                                            self.attach_track_menu(&play_resp, &tr, is_liked, None, None, &mut menu_res);
                                                        });
                                                    });
                                                });

                                            // Клик по строке прошедшего трека (ЛКМ) включает его
                                            if !hist_btn_clicked
                                                && row_click.clicked_by(egui::PointerButton::Primary)
                                            {
                                                play_history_idx = Some(real_idx);
                                            }

                                            if menu_res.like {
                                                let _ = self.player_cmd_tx.send(PlayerCommand::ToggleLike(tr.clone()));
                                            }
                                            if menu_res.album.is_some() {
                                                self.selected_album = None;
                                                self.collection_subtab = CollectionSubTab::Albums;
                                                if let Some(alb_id) = menu_res.album {
                                                    self.is_loading_details = true;
                                                    let _ = self.player_cmd_tx.send(PlayerCommand::LoadAlbumDetails { album_id: alb_id });
                                                }
                                            }
                                            if let Some(art_id) = menu_res.artist {
                                                self.open_artist(art_id);
                                            }
                                        });
                                    }
                                });
                            self.queue_scroll_id = Some(scroll_out.id);
                        }
                    }
                }
            });

        if close_queue {
            self.is_queue_open = false;
        }
        if let Some(idx) = play_prev_idx {
            let _ = self
                .player_cmd_tx
                .send(PlayerCommand::PlayPlaylistPreviousIndex(idx));
        }
        if let Some(idx) = play_queue_idx {
            let _ = self.player_cmd_tx.send(PlayerCommand::PlayQueueIndex(idx));
        }
        if let Some(idx) = play_history_idx {
            let _ = self
                .player_cmd_tx
                .send(PlayerCommand::PlayHistoryIndex(idx));
        }
        if let Some(idx) = remove_queue_idx {
            let _ = self.player_cmd_tx.send(PlayerCommand::RemoveFromQueue(idx));
        }
        if let Some(track) = enqueue_from_history {
            let _ = self.player_cmd_tx.send(PlayerCommand::EnqueueLast(track));
        }
        if clear_q {
            let _ = self.player_cmd_tx.send(PlayerCommand::ClearQueue);
        }
        if clear_h {
            let _ = self.player_cmd_tx.send(PlayerCommand::ClearHistory);
        }

        // Диалоговое окно создания нового плейлиста
        if self.create_playlist_dialog_open {
            let mut close = false;
            let mut submit = false;

            egui::Window::new("✨ Создать плейлист")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .min_width(320.0)
                .show(ctx, |ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new("Введите название нового плейлиста:")
                            .color(Color32::from_rgb(200, 205, 220))
                            .font(FontId::proportional(14.0)),
                    );
                    ui.add_space(8.0);

                    let te = ui.add(
                        egui::TextEdit::singleline(&mut self.new_playlist_title)
                            .hint_text("Название плейлиста")
                            .desired_width(300.0)
                            .font(FontId::proportional(14.0)),
                    );

                    if self.request_create_playlist_focus {
                        te.request_focus();
                        self.request_create_playlist_focus = false;
                    }

                    if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        submit = true;
                    }

                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if ui.button("Отмена").clicked() {
                            close = true;
                        }

                        let title_empty = self.new_playlist_title.trim().is_empty();
                        ui.add_enabled_ui(!title_empty, |ui| {
                            let btn = egui::Button::new(
                                egui::RichText::new("Создать")
                                    .color(Color32::BLACK)
                                    .strong(),
                            )
                            .fill(Color32::from_rgb(255, 204, 0))
                            .rounding(Rounding::same(6.0))
                            .min_size(Vec2::new(90.0, 26.0));

                            if ui.add(btn).clicked() {
                                submit = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                });

            if submit && !self.new_playlist_title.trim().is_empty() {
                let title = self.new_playlist_title.trim().to_string();
                let _ = self
                    .player_cmd_tx
                    .send(PlayerCommand::CreatePlaylist { title });
                self.new_playlist_title.clear();
                self.create_playlist_dialog_open = false;
            } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.new_playlist_title.clear();
                self.create_playlist_dialog_open = false;
                self.pending_add_to_playlist_track = None;
            }
        }
    }
}

impl DesktopApp {
    /// Обработка клика средней кнопкой мыши (колесиком) для запуска автоскролла,
    /// вычисление смещения и рисование нативного компаса прокрутки со стрелками.
    fn handle_autoscroll(&mut self, ctx: &egui::Context, scrollable_rect: Rect) {
        let pointer = ctx.input(|i| i.pointer.clone());
        let mmb_pressed = pointer.button_pressed(egui::PointerButton::Middle);
        let mmb_down = pointer.button_down(egui::PointerButton::Middle);
        let mmb_released = pointer.button_released(egui::PointerButton::Middle);
        let any_other_pressed = pointer.button_pressed(egui::PointerButton::Primary)
            || pointer.button_pressed(egui::PointerButton::Secondary);

        // 1. Активация автоскролла по нажатию MMB (down) внутри прокручиваемой области
        let mut just_activated = false;
        if mmb_pressed {
            if let Some(pos) = pointer.latest_pos() {
                let is_in_scrollable = scrollable_rect.contains(pos)
                    || (self.is_queue_open
                        && pos.x >= ctx.screen_rect().width() - 340.0
                        && pos.y >= scrollable_rect.top()
                        && pos.y <= scrollable_rect.bottom());

                if self.autoscroll.is_some() {
                    self.autoscroll = None;
                } else if is_in_scrollable {
                    let target_id =
                        if self.is_queue_open && pos.x >= ctx.screen_rect().width() - 340.0 {
                            self.queue_scroll_id
                        } else {
                            self.content_scroll_id
                        };

                    self.autoscroll = Some(AutoScrollState {
                        anchor_pos: pos,
                        start_time: Instant::now(),
                        did_drag: false,
                        target_scroll_id: target_id,
                    });
                    just_activated = true;
                }
            }
        }

        // 2. Если автоскролл активен — обновляем скролл и рендерим индикатор-компас
        if let Some(mut state) = self.autoscroll {
            let mut deactivate = false;

            if !just_activated
                && (any_other_pressed || ctx.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                deactivate = true;
            }

            if let Some(curr_pos) = pointer.latest_pos() {
                let delta = curr_pos - state.anchor_pos;
                let dist = delta.length();

                if mmb_down && dist > 6.0 {
                    state.did_drag = true;
                }

                // Если пользователь зажал MMB, потянул (drag) и отпустил — выключаем автоскролл
                if state.did_drag && (mmb_released || !mmb_down) {
                    deactivate = true;
                }

                if !deactivate {
                    // Мертвая зона в 12 пикселей от центра якоря
                    let deadzone = 12.0;
                    if dist > deadzone {
                        let speed_factor = 28.0; // Коэффициент скорости прокрутки
                        let sign_y = delta.y.signum();
                        let excess_y = (delta.y.abs() - deadzone).max(0.0);
                        let scroll_vy = sign_y * (excess_y / speed_factor).powf(1.4) * 8.0;

                        // Применяем смещение к активной ScrollArea через State::load / store
                        let scroll_id = state.target_scroll_id.or(self.content_scroll_id);
                        if let Some(target_id) = scroll_id {
                            if let Some(mut scroll_state) =
                                egui::containers::scroll_area::State::load(ctx, target_id)
                            {
                                let new_y = (scroll_state.offset.y + scroll_vy).max(0.0);
                                scroll_state.offset.y = new_y;
                                scroll_state.store(ctx, target_id);
                            }
                        }

                        // Устанавливаем курсор соответствующего направления
                        let cursor_icon = if delta.y > 0.0 {
                            egui::CursorIcon::ResizeSouth
                        } else {
                            egui::CursorIcon::ResizeNorth
                        };
                        ctx.set_cursor_icon(cursor_icon);

                        // Постоянная перерисовка во время активного движения для плавности 60 FPS
                        ctx.request_repaint();
                    } else {
                        ctx.set_cursor_icon(egui::CursorIcon::AllScroll);
                    }

                    // Отрисовка фирменного индикатора-компаса Auto-Scroll на верхнем слое
                    let painter = ctx.layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        egui::Id::new("autoscroll_indicator_layer"),
                    ));

                    let center = state.anchor_pos;
                    let radius = 17.0;

                    // Полупрозрачный фоновый круг с мягкой тенью
                    painter.circle_filled(
                        center,
                        radius + 2.0,
                        Color32::from_rgba_unmultiplied(0, 0, 0, 80),
                    );
                    painter.circle_filled(
                        center,
                        radius,
                        Color32::from_rgba_unmultiplied(24, 26, 32, 230),
                    );
                    painter.circle_stroke(
                        center,
                        radius,
                        Stroke::new(1.8, Color32::from_rgb(255, 204, 0)),
                    );

                    // Центральная точка
                    painter.circle_filled(center, 3.2, Color32::from_rgb(255, 204, 0));

                    // Стрелка вверх ▲
                    let arrow_up_color = if delta.y < -deadzone {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::from_rgb(160, 165, 180)
                    };
                    painter.text(
                        center + Vec2::new(0.0, -8.5),
                        egui::Align2::CENTER_CENTER,
                        "▲",
                        FontId::proportional(10.0),
                        arrow_up_color,
                    );

                    // Стрелка вниз ▼
                    let arrow_down_color = if delta.y > deadzone {
                        Color32::from_rgb(255, 204, 0)
                    } else {
                        Color32::from_rgb(160, 165, 180)
                    };
                    painter.text(
                        center + Vec2::new(0.0, 8.5),
                        egui::Align2::CENTER_CENTER,
                        "▼",
                        FontId::proportional(10.0),
                        arrow_down_color,
                    );

                    self.autoscroll = Some(state);
                } else {
                    self.autoscroll = None;
                }
            } else if deactivate {
                self.autoscroll = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_autoscroll_click_to_scroll_and_hold_drag() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_etx, erx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = DesktopApp::new(tx, erx, 0.5, true, Default::default(), false);

        let ctx = egui::Context::default();
        let scroll_rect = Rect::from_min_size(Pos2::new(10.0, 10.0), Vec2::new(500.0, 500.0));
        let center = Pos2::new(200.0, 200.0);

        // 1. Нажатие MMB (DOWN) внутри scrollable_rect активирует autoscroll
        let input1 = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Middle,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input1, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.is_some(),
            "Autoscroll must be active on MMB press"
        );
        assert_eq!(app.autoscroll.as_ref().unwrap().anchor_pos, center);
        assert!(!app.autoscroll.as_ref().unwrap().did_drag);

        // 2. Отпускание MMB без перемещения (простой клик) НЕ должно деактивировать (click-to-scroll режим)
        let input2 = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Middle,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
            ..Default::default()
        };
        let _ = ctx.run(input2, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.is_some(),
            "Autoscroll must remain active in click-to-scroll mode"
        );

        // 3. Перемещение мыши вниз на 40px скроллит и оставляет режим активным
        let pos_down = Pos2::new(200.0, 240.0);
        let input3 = egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos_down)],
            ..Default::default()
        };
        let _ = ctx.run(input3, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.is_some(),
            "Autoscroll stays active during movement"
        );

        // 4. Клик левой кнопкой мыши (LMB) выключает режим click-to-scroll
        let input4 = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: pos_down,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::default(),
            }],
            ..Default::default()
        };
        let _ = ctx.run(input4, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.is_none(),
            "Autoscroll must deactivate on LMB click"
        );

        // 5. Тестируем Hold & Drag: зажал MMB, потянул вниз, отпустил
        let input5 = egui::RawInput {
            events: vec![
                egui::Event::PointerMoved(center),
                egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Middle,
                    pressed: true,
                    modifiers: egui::Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input5, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(app.autoscroll.is_some());

        // Двигаем мышь удерживая MMB
        let input6 = egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos_down)],
            ..Default::default()
        };
        let _ = ctx.run(input6, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.as_ref().unwrap().did_drag,
            "did_drag must be true after moving >6px with MMB down"
        );

        // Отпускаем MMB
        let input7 = egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: pos_down,
                button: egui::PointerButton::Middle,
                pressed: false,
                modifiers: egui::Modifiers::default(),
            }],
            ..Default::default()
        };
        let _ = ctx.run(input7, |ctx| {
            app.handle_autoscroll(ctx, scroll_rect);
        });
        assert!(
            app.autoscroll.is_none(),
            "Autoscroll must deactivate immediately on MMB release when dragged"
        );
    }

    /// Регрессия на порядок регистрации кликов в карточке альбома:
    /// фоновая зона карточки регистрируется ДО сердца, поэтому клик по сердцу
    /// должен достаться сердцу, а не открытию альбома.
    #[test]
    fn test_album_heart_click_wins_over_card_surface() {
        use std::cell::Cell;

        const CARD_W: f32 = 150.0;
        const CARD_H: f32 = 200.0;

        struct Pass {
            heart_rect: Cell<Rect>,
            card_rect: Cell<Rect>,
            heart_clicked: Cell<bool>,
            card_clicked: Cell<bool>,
        }

        impl Pass {
            fn new() -> Self {
                Self {
                    heart_rect: Cell::new(Rect::NOTHING),
                    card_rect: Cell::new(Rect::NOTHING),
                    heart_clicked: Cell::new(false),
                    card_clicked: Cell::new(false),
                }
            }

            fn run(&self, ctx: &egui::Context, pos: Pos2, button: Option<bool>) {
                let mut events = vec![egui::Event::PointerMoved(pos)];
                if let Some(pressed) = button {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    });
                }
                let input = egui::RawInput {
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let card = DesktopApp::begin_album_card_click(
                            ui,
                            Vec2::new(CARD_W + 20.0, CARD_H + 20.0),
                            "album_card_click",
                        );
                        self.card_rect.set(card.rect);
                        let cover_rect =
                            Rect::from_min_size(ui.cursor().min, Vec2::new(130.0, 130.0));
                        self.heart_rect.set(Rect::from_min_size(
                            cover_rect.min + Vec2::new(90.0, 8.0),
                            Vec2::new(32.0, 32.0),
                        ));
                        self.heart_clicked
                            .set(DesktopApp::render_album_heart(ui, cover_rect, false, true));
                        self.card_clicked.set(card.clicked());
                    });
                });
            }
        }

        let ctx = egui::Context::default();
        let probe = Pass::new();
        probe.run(&ctx, Pos2::new(-100.0, -100.0), None);
        let heart = probe.heart_rect.get();
        let card = probe.card_rect.get();
        assert!(
            card.contains_rect(heart),
            "сердце должно лежать внутри карточки"
        );

        // Клик по сердцу: забирает сердце, карточка не открывается.
        let heart_pass = Pass::new();
        heart_pass.run(&ctx, heart.center(), None);
        heart_pass.run(&ctx, heart.center(), Some(true));
        heart_pass.run(&ctx, heart.center(), Some(false));
        assert!(
            heart_pass.heart_clicked.get(),
            "клик по сердцу должен давать heart_clicked"
        );
        assert!(
            !heart_pass.card_clicked.get(),
            "карточка не должна перехватывать клик по сердцу"
        );

        // Клик по телу карточки: открывает карточку, сердце не срабатывает.
        let body_pos = Pos2::new(card.center().x, card.max.y - 20.0);
        let card_pass = Pass::new();
        card_pass.run(&ctx, body_pos, None);
        card_pass.run(&ctx, body_pos, Some(true));
        card_pass.run(&ctx, body_pos, Some(false));
        assert!(
            !card_pass.heart_clicked.get(),
            "клик мимо сердца не должен его активировать"
        );
        assert!(
            card_pass.card_clicked.get(),
            "клик по телу карточки должен её открывать"
        );
    }

    fn album(id: u64) -> Album {
        serde_json::from_value(serde_json::json!({ "id": id }))
            .expect("Album должен десериализоваться из одного id")
    }

    #[test]
    fn compute_new_releases_keeps_only_absent_and_dedupes() {
        // (а) есть в lastReleases, нет в дискографии -> попадает;
        // (б) есть в обоих -> отсекается;
        // (в) дубль внутри lastReleases -> один раз.
        let d1 = album(1);
        let d2 = album(2);
        let discography = vec![&d1, &d2];
        let last = vec![album(1), album(3), album(3), album(4)];

        let ids: Vec<String> = compute_new_releases(&discography, &last)
            .iter()
            .map(|a| a.id_string())
            .collect();
        assert_eq!(
            ids,
            vec!["3", "4"],
            "только отсутствующие в дискографии, без дублей"
        );
    }

    #[test]
    fn compute_new_releases_all_present_is_empty() {
        // Регресс: если всё из lastReleases уже в дискографии — блок пуст (BENZIN-кейс).
        let d1 = album(1);
        let d2 = album(2);
        let discography = vec![&d1, &d2];
        let last = vec![album(1), album(2)];
        assert!(compute_new_releases(&discography, &last).is_empty());
    }

    #[test]
    fn compute_new_releases_empty_last_is_empty() {
        let d1 = album(1);
        let discography = vec![&d1];
        let last: Vec<Album> = Vec::new();
        assert!(compute_new_releases(&discography, &last).is_empty());
    }

    #[test]
    fn compute_new_releases_keeps_last_order() {
        let discography: Vec<&Album> = Vec::new();
        let last = vec![album(7), album(5), album(6)];
        let ids: Vec<String> = compute_new_releases(&discography, &last)
            .iter()
            .map(|a| a.id_string())
            .collect();
        assert_eq!(ids, vec!["7", "5", "6"], "порядок lastReleases сохраняется");
    }

    /// Регрессия на порядок регистрации кликов в строке трека: зона клика строки
    /// регистрируется ДО содержимого, поэтому клик по имени исполнителя должен
    /// открывать артиста (а не включать трек), клик по сердцу — ставить лайк,
    /// а клик по пустому месту строки — включать трек.
    #[test]
    fn test_track_row_artist_link_wins_over_row_click() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_etx, erx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = DesktopApp::new(tx, erx, 0.5, true, Default::default(), false);

        let track: Track = serde_json::from_value(serde_json::json!({
            "id": 111_u64,
            "title": "Test Title",
            "durationMs": 180_000_u64,
            "artists": [{ "id": 42_u64, "name": "Test Artist" }],
            "albums": [{ "id": 7_u64, "title": "Test Album" }]
        }))
        .expect("Track должен десериализоваться");

        let ctx = egui::Context::default();

        // Один клик ЛКМ в точку (x, y): перемещение → нажатие → отпускание.
        // Результаты накапливаем по кадрам: клик регистрируется на кадре отпускания.
        let click_at =
            |app: &mut DesktopApp, x: f32, y: f32| -> (bool, bool, Option<u64>, Option<u64>) {
                let pos = Pos2::new(x, y);
                let mut acc = (false, false, None, None);
                for step in 0..4 {
                    let events = match step {
                        0 => vec![egui::Event::PointerMoved(pos)],
                        1 => vec![egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: true,
                            modifiers: egui::Modifiers::default(),
                        }],
                        2 => vec![egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            modifiers: egui::Modifiers::default(),
                        }],
                        _ => vec![],
                    };
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 300.0))),
                        focused: true,
                        events,
                        ..Default::default()
                    };
                    let out = std::cell::RefCell::new((false, false, None, None));
                    let _ = ctx.run(input, |egui_ctx| {
                        egui::CentralPanel::default().show(egui_ctx, |ui| {
                            *out.borrow_mut() = app
                                .render_track_row(ui, 0, &track, false, false, 240.0, 220.0, None);
                        });
                    });
                    let r = *out.borrow();
                    acc.0 |= r.0;
                    acc.1 |= r.1;
                    if r.2.is_some() {
                        acc.2 = r.2;
                    }
                    if r.3.is_some() {
                        acc.3 = r.3;
                    }
                }
                acc
            };

        let mut artist_hits = 0_u32;
        let mut like_hits = 0_u32;
        let mut play_hits = 0_u32;
        let mut y = 8.0_f32;
        while y <= 36.0 {
            let mut x = 4.0_f32;
            while x <= 880.0 {
                let (play, like, _album, artist) = click_at(&mut app, x, y);
                if artist == Some(42) && !play {
                    artist_hits += 1;
                }
                if like {
                    like_hits += 1;
                }
                if play && !like && artist.is_none() {
                    play_hits += 1;
                }
                x += 4.0;
            }
            y += 6.0;
        }

        assert!(
            artist_hits > 0,
            "клик по имени исполнителя должен открывать артиста, а не включать трек"
        );
        assert!(
            like_hits > 0,
            "клик по сердцу в строке трека должен ставить лайк"
        );
        assert!(
            play_hits > 0,
            "клик по пустому месту строки должен включать трек"
        );
    }

    /// Пункт «Перейти к исполнителю» в контекстном меню трека должен возвращать id артиста.
    #[test]
    fn test_track_context_menu_opens_artist() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_etx, erx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = DesktopApp::new(tx, erx, 0.5, true, Default::default(), false);

        let track: Track = serde_json::from_value(serde_json::json!({
            "id": 111_u64,
            "title": "Test Title",
            "durationMs": 180_000_u64,
            "artists": [{ "id": 42_u64, "name": "Test Artist" }],
            "albums": [{ "id": 7_u64, "title": "Test Album" }]
        }))
        .expect("Track должен десериализоваться");

        let ctx = egui::Context::default();

        let click_at = |app: &mut DesktopApp, x: f32, y: f32| -> Option<u64> {
            let pos = Pos2::new(x, y);
            let mut artist = None;
            for step in 0..4 {
                let events = match step {
                    0 => vec![egui::Event::PointerMoved(pos)],
                    1 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    }],
                    2 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::default(),
                    }],
                    _ => vec![],
                };
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 700.0))),
                    focused: true,
                    events,
                    ..Default::default()
                };
                let out = std::cell::RefCell::new(None);
                let _ = ctx.run(input, |egui_ctx| {
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        let (_like, _album, artist_id, _remove) =
                            app.render_track_context_menu(ui, &track, false, None, None);
                        if artist_id.is_some() {
                            *out.borrow_mut() = artist_id;
                        }
                    });
                });
                let r = *out.borrow();
                if r.is_some() {
                    artist = r;
                }
            }
            artist
        };

        let mut found = None;
        let mut y = 4.0_f32;
        while y <= 600.0 && found.is_none() {
            let mut x = 4.0_f32;
            while x <= 460.0 {
                if let Some(artist_id) = click_at(&mut app, x, y) {
                    found = Some(artist_id);
                    break;
                }
                x += 4.0;
            }
            y += 4.0;
        }

        assert_eq!(
            found,
            Some(42),
            "в контекстном меню трека должен быть рабочий пункт «Перейти к исполнителю»"
        );
    }

    /// Правый клик по строке трека не должен запускать трек (все действия — только по ЛКМ)
    /// и должен открывать контекстное меню.
    #[test]
    fn test_track_row_secondary_click_opens_menu_without_play() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_etx, erx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = DesktopApp::new(tx, erx, 0.5, true, Default::default(), false);

        let track: Track = serde_json::from_value(serde_json::json!({
            "id": 111_u64,
            "title": "Test Title",
            "durationMs": 180_000_u64,
            "artists": [{ "id": 42_u64, "name": "Test Artist" }],
            "albums": [{ "id": 7_u64, "title": "Test Album" }]
        }))
        .expect("Track должен десериализоваться");

        let ctx = egui::Context::default();

        // Правый клик в точку (x, y). Возвращает (запустился ли трек, открылось ли меню).
        let right_click_at = |app: &mut DesktopApp, x: f32, y: f32| -> (bool, bool) {
            let pos = Pos2::new(x, y);
            let mut play = false;
            for step in 0..4 {
                let events = match step {
                    0 => vec![egui::Event::PointerMoved(pos)],
                    1 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    }],
                    2 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed: false,
                        modifiers: egui::Modifiers::default(),
                    }],
                    _ => vec![],
                };
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 300.0))),
                    focused: true,
                    events,
                    ..Default::default()
                };
                let out = std::cell::RefCell::new((false, false, None, None));
                let _ = ctx.run(input, |egui_ctx| {
                    egui::CentralPanel::default().show(egui_ctx, |ui| {
                        *out.borrow_mut() =
                            app.render_track_row(ui, 0, &track, false, false, 240.0, 220.0, None);
                    });
                });
                play |= out.borrow().0;
            }
            (play, ctx.is_context_menu_open())
        };

        let mut plays = 0_u32;
        let mut menu_opens = 0_u32;
        for y in [12.0_f32, 19.0, 26.0] {
            let mut x = 4.0_f32;
            while x <= 880.0 {
                let (play, menu_open) = right_click_at(&mut app, x, y);
                if play {
                    plays += 1;
                }
                if menu_open {
                    menu_opens += 1;
                }
                x += 8.0;
            }
        }

        assert_eq!(plays, 0, "правый клик по строке не должен включать трек");
        assert!(
            menu_opens > 0,
            "правый клик по строке должен открывать контекстное меню"
        );
    }

    /// Регрессия для панели очереди: клик по «✕» удаляет трек из очереди, а не запускает его,
    /// клик по строке — включает. Обе кнопки были нерабочими из-за порядка регистрации кликов.
    #[test]
    fn test_queue_row_buttons_work() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_etx, erx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = DesktopApp::new(tx, erx, 0.5, true, Default::default(), false);
        while rx.try_recv().is_ok() {}

        let track: Track = serde_json::from_value(serde_json::json!({
            "id": 111_u64,
            "title": "Test Title",
            "durationMs": 180_000_u64,
            "artists": [{ "id": 42_u64, "name": "Test Artist" }],
            "albums": [{ "id": 7_u64, "title": "Test Album" }]
        }))
        .expect("Track должен десериализоваться");
        app.queue_tracks = vec![track];
        app.queue_subtab = QueueSubTab::Queue;
        app.is_queue_open = true;

        let ctx = egui::Context::default();

        let click_at = |app: &mut DesktopApp,
                        rx: &mut tokio::sync::mpsc::UnboundedReceiver<PlayerCommand>,
                        x: f32,
                        y: f32|
         -> (bool, bool) {
            let pos = Pos2::new(x, y);
            for step in 0..4 {
                let events = match step {
                    0 => vec![egui::Event::PointerMoved(pos)],
                    1 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::default(),
                    }],
                    2 => vec![egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::default(),
                    }],
                    _ => vec![],
                };
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    focused: true,
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |egui_ctx| app.render_queue_panel(egui_ctx));
            }
            let mut removed = false;
            let mut played = false;
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    PlayerCommand::RemoveFromQueue(_) => removed = true,
                    PlayerCommand::PlayQueueIndex(_) => played = true,
                    _ => {}
                }
            }
            (removed, played)
        };

        let mut removed_hits = 0_u32;
        let mut played_hits = 0_u32;
        let mut both_hits = 0_u32;
        let mut y = 80.0_f32;
        while y <= 520.0 {
            let mut x = 620.0_f32;
            while x <= 796.0 {
                let (removed, played) = click_at(&mut app, &mut rx, x, y);
                if removed {
                    removed_hits += 1;
                }
                if played {
                    played_hits += 1;
                }
                if removed && played {
                    both_hits += 1;
                }
                x += 4.0;
            }
            y += 8.0;
        }

        assert!(
            removed_hits > 0,
            "клик по «✕» в очереди должен удалять трек (RemoveFromQueue)"
        );
        assert!(
            played_hits > 0,
            "клик по строке очереди должен включать трек (PlayQueueIndex)"
        );
        assert_eq!(
            both_hits, 0,
            "клик по «✕» не должен одновременно запускать трек"
        );
    }
}
