use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender as StdSender;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;

use crate::core::api::{
    Album, Artist, ArtistBriefInfo, FeedbackEvent, GeneratedPlaylist, Playlist, PlaylistVisibility,
    SearchResult, Track, WaveStation, YandexApiClient,
};
use crate::core::audio::stream_reader::ProgressiveStreamBuffer;
use crate::core::audio::worker::{AudioCommand, AudioEvent};

#[derive(Debug, Clone)]
pub enum PlayerCommand {
    /// Включить «Мою Волну» (персональную)
    PlayWave,
    /// Включить радиостанцию Моей Волны (жанр, артист, настроение)
    PlayWaveStation(WaveStation),
    /// Переключить паузу / продолжить
    TogglePlayPause,
    /// Возобновить воспроизведение
    Play,
    /// Поставить на паузу
    Pause,
    /// Переключить на следующий трек
    NextTrack,
    /// Переключить на предыдущий трек
    PreviousTrack,
    /// Установить уровень громкости (0.0..=1.0)
    SetVolume(f32),
    /// Перемотать текущий трек на указанную позицию
    Seek(Duration),
    /// Относительная перемотка: аппаратные ⏪/⏩ и MPRIS `Seek`
    SeekBy { forward: bool, amount: Duration },
    /// Развернуть и сфокусировать окно (MPRIS `Raise`)
    RaiseWindow,
    /// Корректно завершить приложение (пункт «Выход» в трее)
    Quit,
    /// Установить OAuth-токен Яндекс Музыки (валидируется через /account/status)
    SetAuthToken(String),
    /// Сбросить текущую сессию без удаления сохранённого токена (для повторного входа)
    InvalidateAuth,
    /// Загрузить список любимых треков из коллекции
    LoadLikedTracks,
    /// Загрузить список пользовательских плейлистов профиля
    LoadUserPlaylists,
    /// Загрузить список сохраненных (лайкнутых) альбомов пользователя
    LoadLikedAlbums,
    /// Лёгко загрузить список id сохраненных альбомов (без метаданных)
    LoadLikedAlbumIds,
    /// Переключить сохранение альбома в «Мои альбомы»
    ToggleAlbumLike(Album),
    /// Загрузить треки конкретного плейлиста по kind.
    /// `owner_uid` — владелец плейлиста: для сохранённых чужих плейлистов это
    /// не текущий аккаунт, и запрос под uid аккаунта вернёт 404.
    /// None = плейлист текущего аккаунта.
    LoadPlaylistDetails { kind: u64, owner_uid: Option<u64> },
    /// Загрузить метаданные и треки альбома по album_id
    LoadAlbumDetails { album_id: u64 },
    /// Загрузить профиль, популярные треки и дискографию исполнителя по artist_id
    LoadArtistDetails { artist_id: u64 },
    /// Выполнить глобальный поиск по каталогу Яндекс Музыки
    SearchQuery { query: String },
    /// Загрузить чарт (Топ-100) по региону (None / Some("russia") / Some("world"))
    LoadChart { region: Option<String> },
    /// Загрузить персональные умные плейлисты дня
    LoadPersonalPlaylists,
    /// Загрузить треки персонального сгенерированного плейлиста
    LoadGeneratedPlaylistTracks {
        playlist: GeneratedPlaylist,
        play_now: bool,
    },
    /// Воспроизвести список треков начиная с индекса start_index
    PlayTrackList {
        tracks: Vec<Track>,
        start_index: usize,
    },
    /// Переключить отметку «Мне нравится» для трека
    ToggleLike(Track),
    /// Переключить отметку «Мне нравится» для текущего воспроизводимого трека
    ToggleLikeCurrentTrack,
    /// Скорректировать текущую громкость на дельту (например, +0.05 или -0.05)
    AdjustVolume(f32),
    /// Добавить трек воспроизводиться следующим (в начало очереди)
    EnqueueNext(Track),
    /// Добавить трек в конец очереди
    EnqueueLast(Track),
    /// Удалить трек из очереди по индексу
    RemoveFromQueue(usize),
    /// Очистить очередь воспроизведения
    ClearQueue,
    /// Воспроизвести трек из списка предыдущих треков текущего плейлиста
    PlayPlaylistPreviousIndex(usize),
    /// Воспроизвести конкретный трек из очереди по индексу
    PlayQueueIndex(usize),
    /// Воспроизвести трек из истории по индексу
    PlayHistoryIndex(usize),
    /// Очистить историю прослушивания
    ClearHistory,
    /// Запросить актуальное состояние очереди и истории
    GetQueueState,
    /// Создать новый пользовательский плейлист
    CreatePlaylist { title: String },
    /// Добавить трек в плейлист по kind
    AddTrackToPlaylist {
        kind: u64,
        track_id: u64,
        album_id: Option<u64>,
    },
    /// Удалить трек из плейлиста по kind и track_id
    RemoveTrackFromPlaylist { kind: u64, track_id: u64 },
    /// Загрузить список сохраненных (лайкнутых) исполнителей пользователя
    LoadLikedArtists,
    /// Переключить режим случайного воспроизведения (Shuffle)
    ToggleShuffle,
    /// Переключить режим повтора по кругу (Off -> All -> One -> Off)
    CycleRepeatMode,
    /// Установить конкретный режим повтора
    SetRepeatMode(RepeatMode),
    /// Восстановить сохраненный трек и плейлист при старте приложения (без автозапуска воспроизведения)
    RestoreSavedState {
        track: Track,
        position: Duration,
        playlist_tracks: Option<Vec<Track>>,
    },
    /// Скачать трек в локальную папку downloads/
    DownloadTrack(Track),
    /// Включить / выключить скробблинг Last.fm
    SetLastFmEnabled(bool),
    /// Обновить сессию Last.fm после авторизации
    SetLastFmSession {
        session_key: String,
        username: String,
    },
    /// Выйти из аккаунта Last.fm
    LogoutLastFm,
    /// Принудительно отправить ожидающие скробблы из офлайн-очереди
    FlushLastFmQueue,
    /// Запустить процесс веб-авторизации Last.fm в браузере
    StartLastFmAuth,
    /// Проверить результат авторизации Last.fm вручную по токену
    VerifyLastFmToken(String),
    /// Внутренняя команда: переопубликовать текущее состояние в MPRIS после
    /// поздней инициализации контроллера.
    #[doc(hidden)]
    RefreshMpris,
    /// Внутренняя команда: следующий трек успешно предзагружен в память
    #[doc(hidden)]
    InternalPreloaded { track_id: String, bytes: Vec<u8> },
    /// Внутренняя команда: синхронизация загруженных любимых треков в кэш сервиса.
    /// `epoch` защищает от применения результата после смены аккаунта.
    #[doc(hidden)]
    InternalLikedLoaded {
        tracks: Vec<Track>,
        epoch: u64,
        had_cache: bool,
    },
    /// Внутренняя команда: синхронизация загруженных id сохраненных альбомов
    /// в кэш сервиса. `epoch` защищает от применения результата после смены аккаунта.
    #[doc(hidden)]
    InternalLikedAlbumIdsLoaded { ids: Vec<String>, epoch: u64 },
    /// Внутренняя команда: откат оптимистичного состояния лайка альбома
    /// после ошибки API. `epoch` защищает от применения результата после смены аккаунта.
    #[doc(hidden)]
    InternalAlbumLikeRollback {
        album: Album,
        was_liked: bool,
        epoch: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(&self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Off => "🔁",
            Self::All => "🔁",
            Self::One => "🔂",
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Off => "Повтор выключен",
            Self::All => "Повторять весь плейлист",
            Self::One => "Повторять этот трек",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackMode {
    Wave,
    Collection,
}

#[derive(Debug, Clone)]
pub enum PlayerEvent {
    /// Началось воспроизведение нового трека
    TrackStarted { track: Track, duration: Duration },
    /// Список любимых треков коллекции загружен
    LikedTracksLoaded(Vec<Track>),
    /// Список плейлистов пользователя загружен:
    /// собственные плейлисты и сохранённые чужие (понравившиеся)
    UserPlaylistsLoaded {
        playlists: Vec<Playlist>,
        liked_playlists: Vec<Playlist>,
    },
    /// Список сохраненных альбомов пользователя загружен
    LikedAlbumsLoaded(Vec<Album>),
    /// Список id сохраненных альбомов пользователя загружен (лёгкий синхронизационный список)
    LikedAlbumIdsLoaded(Vec<String>),
    /// Список сохраненных исполнителей пользователя загружен
    LikedArtistsLoaded(Vec<Artist>),
    /// Новый плейлист успешно создан
    PlaylistCreated(Playlist),
    /// Трек успешно добавлен в пользовательский плейлист
    TrackAddedToPlaylist { kind: u64, track_id: u64 },
    /// Трек удален из плейлиста
    TrackRemovedFromPlaylist { kind: u64, track_id: u64 },
    /// Детали и треки конкретного плейлиста загружены
    PlaylistDetailsLoaded {
        playlist: Playlist,
        tracks: Vec<Track>,
    },
    /// Детали и треки альбома загружены
    AlbumDetailsLoaded { album: Album, tracks: Vec<Track> },
    /// Детали и дискография исполнителя загружены
    ArtistDetailsLoaded(ArtistBriefInfo),
    /// Результаты поиска загружены
    SearchResultsLoaded(SearchResult),
    /// Чарт загружен
    ChartLoaded(Playlist),
    /// Персональные умные плейлисты дня загружены
    PersonalPlaylistsLoaded(Vec<GeneratedPlaylist>),
    /// Треки сгенерированного плейлиста загружены
    GeneratedPlaylistTracksLoaded {
        playlist: GeneratedPlaylist,
        tracks: Vec<Track>,
        play_now: bool,
    },
    /// Изменен статус лайка трека
    LikeStatusChanged { track: Track, is_liked: bool },
    /// Изменен статус сохранения альбома («Мои альбомы»).
    /// `reverted = true` — событие отката после ошибки API: UI должен обновить
    /// состояние, но не показывать «успешный» тост.
    AlbumLikeChanged {
        album: Album,
        is_liked: bool,
        reverted: bool,
    },
    /// Изменилось состояние воспроизведения (играет / на паузе)
    PlaybackStateChanged { is_playing: bool },
    /// Изменился контекст / режим воспроизведения (Моя Волна или Коллекция)
    ModeChanged(PlaybackMode),
    /// Изменилась активная радиостанция Моей Волны (жанр, артист, настроение)
    StationChanged(WaveStation),
    /// Изменился режим Shuffle
    ShuffleChanged(bool),
    /// Изменился режим Repeat
    RepeatModeChanged(RepeatMode),
    /// Обновлена текущая позиция трека
    PositionUpdated(Duration),
    /// Изменен уровень громкости
    VolumeChanged(f32),
    /// Изменилось состояние авторизации Яндекс Музыки
    AuthStateChanged {
        authenticated: bool,
        display_name: Option<String>,
        has_plus: bool,
        error: Option<String>,
    },
    /// Текстовый статус для отображения в UI
    StatusChanged(String),
    /// Обновлено состояние очереди и истории воспроизведения
    QueueStateUpdated {
        queue: Vec<Track>,
        history: Vec<Track>,
        previous_tracks: Vec<Track>,
    },
    /// Трек успешно скачан в локальную папку
    TrackDownloaded {
        track: Track,
        file_path: std::path::PathBuf,
    },
    /// Статус скробблера Last.fm для текущего трека
    LastFmStatusChanged(LastFmTrackState),
    /// Процесс авторизации Last.fm запущен в браузере
    LastFmAuthStarted { token: String, auth_url: String },
    /// Ошибка при воспроизведении или загрузке
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastFmTrackState {
    Disabled,
    Idle,
    NowPlaying,
    Scrobbled,
    Error(String),
}

/// Случайно перемешивает срез треков по алгоритму Фишера-Йетса
fn shuffle_tracks(tracks: &mut [Track]) {
    use std::time::SystemTime;
    let mut rng = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(123456789);
    for i in (1..tracks.len()).rev() {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
        let j = (rng % (i as u64 + 1)) as usize;
        tracks.swap(i, j);
    }
}

/// Минимальный интервал между записями `volume` в `config.json`.
const VOLUME_SAVE_INTERVAL: Duration = Duration::from_millis(500);

/// Решает, можно ли записать громкость сейчас (чистая функция для тестов).
fn should_save_volume(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.duration_since(t) >= VOLUME_SAVE_INTERVAL)
}

/// Ограничивает абсолютную позицию длительностью трека (чистая функция для тестов).
fn clamp_position(position: Duration, duration: Duration) -> Duration {
    if duration.is_zero() {
        position
    } else {
        position.min(duration)
    }
}

/// Вычисляет цель относительной перемотки с клампом в `[0, duration]`.
fn seek_target(position: Duration, duration: Duration, delta_secs: f64) -> Duration {
    if duration.is_zero() {
        return Duration::ZERO;
    }
    let target = position.as_secs_f64() + delta_secs;
    Duration::from_secs_f64(target.clamp(0.0, duration.as_secs_f64()))
}

/// Нормализует вставленный пользователем OAuth-токен: убирает пробелы и пустые строки.
fn normalize_auth_token(raw: &str) -> Option<String> {
    let token = raw.trim();
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// Сервис воспроизведения музыки: оркестрирует очередь «Моей Волны»,
/// сетевую фоновую загрузку в Tokio и синхронный аудиопоток rodio.
pub struct PlayerService {
    api_client: Option<YandexApiClient>,
    audio_cmd_tx: StdSender<AudioCommand>,
    audio_event_rx: UnboundedReceiver<AudioEvent>,
    cmd_rx: UnboundedReceiver<PlayerCommand>,
    self_cmd_tx: UnboundedSender<PlayerCommand>,
    event_tx: UnboundedSender<PlayerEvent>,

    queue: VecDeque<Track>,
    history: Vec<Track>,
    current_track: Option<Track>,
    current_batch_id: String,
    playback_mode: PlaybackMode,
    current_station: WaveStation,
    is_playing: bool,
    volume: f32,
    last_track_id: Option<String>,
    active_download_abort: Option<AbortHandle>,
    active_stream_buffer: Option<ProgressiveStreamBuffer>,
    track_cache: VecDeque<(String, Vec<u8>)>,
    preload_abort: Option<AbortHandle>,
    played_seconds: f64,
    cached_liked_tracks: Option<Vec<Track>>,
    liked_track_ids: HashSet<String>,
    /// Источник истины: id сохраненных альбомов («Мои альбомы»).
    /// Статус лайка не выводится из объекта альбома — в API нет поля `liked`.
    liked_album_ids: HashSet<String>,
    is_shuffle: bool,
    repeat_mode: RepeatMode,
    current_playlist_tracks: Vec<Track>,
    playlist_previous_tracks: Vec<Track>,
    unshuffled_queue: VecDeque<Track>,
    last_config_save_time: Option<Instant>,
    pending_seek_on_start: Option<Duration>,
    current_playback_id: u64,
    current_duration: Duration,
    current_position: Duration,
    smtc: crate::core::smtc::SharedSmtc,
    wake_ui: crate::core::smtc::WakeUi,
    tray: crate::core::tray::SharedTray,
    last_volume_save: Option<Instant>,
    pending_volume_save: bool,
    /// Поколение авторизации: старые фоновые задачи не должны применять результаты
    /// после смены/сброса аккаунта.
    auth_epoch: std::sync::Arc<AtomicU64>,

    notifications_mode: crate::core::notifications::NotificationsMode,
    last_notified_track: Option<String>,
    notification_id: std::sync::Arc<AtomicU32>,

    lastfm_client: Option<crate::core::scrobbler::LastFmClient>,
    lastfm_session_key: Option<String>,
    lastfm_enabled: bool,
    scrobble_tracker: Option<ScrobbleTracker>,
}

#[derive(Debug)]
struct ScrobbleTracker {
    playback_id: u64,
    track: Track,
    started_at_unix: u64,
    last_resume_instant: Option<Instant>,
    accumulated_duration: Duration,
    now_playing_sent: bool,
    scrobble_sent: bool,
}

impl PlayerService {
    /// Создает и запускает асинхронный сервис в рантайме Tokio
    pub fn spawn(
        api_client: Option<YandexApiClient>,
        audio_cmd_tx: StdSender<AudioCommand>,
        audio_event_rx: UnboundedReceiver<AudioEvent>,
        initial_volume: f32,
        smtc: crate::core::smtc::SharedSmtc,
        wake_ui: crate::core::smtc::WakeUi,
        tray: crate::core::tray::SharedTray,
    ) -> (
        UnboundedSender<PlayerCommand>,
        UnboundedReceiver<PlayerEvent>,
    ) {
        let (cmd_tx, cmd_rx) = unbounded_channel();
        let (event_tx, event_rx) = unbounded_channel();

        let disk_cached_liked = crate::core::config::load_cached_liked_tracks();
        let initial_liked_ids = disk_cached_liked
            .as_ref()
            .map(|tracks| tracks.iter().map(|t| t.id_string()).collect())
            .unwrap_or_default();
        // Кэш id сохраненных альбомов: сердца корректны сразу после старта и офлайн.
        let initial_liked_album_ids =
            crate::core::config::load_cached_liked_album_ids().unwrap_or_default();

        let cfg = crate::core::config::load_config();
        let lastfm_client = crate::core::config::get_lastfm_credentials(&cfg)
            .map(|(k, s)| crate::core::scrobbler::LastFmClient::new(k, s));
        let lastfm_session_key = cfg.lastfm_session_key;
        let lastfm_enabled = cfg.lastfm_enabled;
        let auth_epoch = std::sync::Arc::new(AtomicU64::new(0));

        let mut service = Self {
            api_client,
            audio_cmd_tx,
            audio_event_rx,
            cmd_rx,
            self_cmd_tx: cmd_tx.clone(),
            event_tx,
            queue: VecDeque::new(),
            history: Vec::new(),
            current_track: None,
            current_batch_id: String::new(),
            playback_mode: PlaybackMode::Wave,
            current_station: WaveStation::MyWave,
            is_playing: false,
            volume: initial_volume.clamp(0.0, 1.0),
            last_track_id: None,
            active_download_abort: None,
            active_stream_buffer: None,
            track_cache: VecDeque::with_capacity(6),
            preload_abort: None,
            played_seconds: 0.0,
            cached_liked_tracks: disk_cached_liked,
            liked_track_ids: initial_liked_ids,
            liked_album_ids: initial_liked_album_ids.into_iter().collect(),
            is_shuffle: false,
            repeat_mode: RepeatMode::Off,
            current_playlist_tracks: Vec::new(),
            playlist_previous_tracks: Vec::new(),
            unshuffled_queue: VecDeque::new(),
            last_config_save_time: None,
            pending_seek_on_start: None,
            current_playback_id: 0,
            current_duration: Duration::ZERO,
            current_position: Duration::ZERO,
            smtc,
            wake_ui,
            tray,
            notifications_mode: cfg.notifications_mode,
            last_notified_track: None,
            notification_id: std::sync::Arc::new(AtomicU32::new(0)),
            last_volume_save: None,
            pending_volume_save: false,
            auth_epoch: auth_epoch.clone(),
            lastfm_client,
            lastfm_session_key,
            lastfm_enabled,
            scrobble_tracker: None,
        };

        // Проверяем сохранённый токен в фоне: UI должен узнать фактическое состояние
        // авторизации, не блокируя запуск окна и аудиодвижка.
        {
            let auth_api = service.api_client.clone();
            let auth_event_tx = service.event_tx.clone();
            let auth_cmd_tx = service.self_cmd_tx.clone();
            let auth_epoch = service.auth_epoch.clone();
            tokio::spawn(async move {
                let Some(api) = auth_api else {
                    println!("[WARN] OAuth токен не найден. Войдите в приложении или используйте --set-token.");
                    let _ = auth_event_tx.send(PlayerEvent::AuthStateChanged {
                        authenticated: false,
                        display_name: None,
                        has_plus: false,
                        error: None,
                    });
                    return;
                };

                let epoch = auth_epoch.load(Ordering::SeqCst);

                // Один ретрай только на сетевую задержку: 401 повторять бессмысленно.
                let mut status_res = api.get_account_status().await;
                if let Err(e) = &status_res {
                    if !e.is_auth_error() {
                        tokio::time::sleep(Duration::from_millis(600)).await;
                        status_res = api.get_account_status().await;
                    }
                }

                // Пока проверяли старый токен, пользователь мог сбросить сессию
                // или войти заново. Устаревший результат применять нельзя.
                if auth_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }

                match status_res {
                    Ok(status) => {
                        let display_name = status.account.display_name.clone();
                        let has_plus = status.plus.as_ref().map(|p| p.has_plus).unwrap_or(false);
                        println!(
                            "[OK] Пользователь: {} (Плюс: {})",
                            display_name.as_deref().unwrap_or("Пользователь"),
                            has_plus
                        );
                        let _ = auth_event_tx.send(PlayerEvent::AuthStateChanged {
                            authenticated: true,
                            display_name,
                            has_plus,
                            error: None,
                        });
                    }
                    Err(e) if e.is_auth_error() => {
                        println!("[WARN] OAuth токен недействителен (401 Unauthorized).");
                        // Убираем невалидный клиент, иначе неудачный повторный вход
                        // может ошибочно вернуть пользователя в основной UI.
                        let _ = auth_cmd_tx.send(PlayerCommand::InvalidateAuth);
                        let _ = auth_event_tx.send(PlayerEvent::AuthStateChanged {
                            authenticated: false,
                            display_name: None,
                            has_plus: false,
                            error: Some(
                                "Сессия истекла. Войдите в Яндекс Музыку заново.".to_string(),
                            ),
                        });
                    }
                    Err(e) => {
                        eprintln!("[WARN] Не удалось проверить OAuth токен: {e}");
                        let _ = auth_event_tx.send(PlayerEvent::AuthStateChanged {
                            authenticated: true,
                            display_name: None,
                            has_plus: false,
                            error: Some(
                                "Нет связи с Яндекс Музыкой. Проверьте интернет и войдите заново."
                                    .to_string(),
                            ),
                        });
                    }
                }
            });
        }

        if lastfm_enabled {
            let self_cmd = cmd_tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let _ = self_cmd.send(PlayerCommand::FlushLastFmQueue);
            });
        }

        // MPRIS создаётся здесь, а не в UI: сервис работает и в фоне (свёрнутое окно,
        // без кадров отрисовки). Повторные попытки — на случай позднего старта session bus.
        // В тестах контроллер не создаём, чтобы не занимать D-Bus имя приложения.
        #[cfg(all(target_os = "linux", not(test)))]
        {
            let shared = service.smtc.clone();
            let tx = cmd_tx.clone();
            let vol = initial_volume.clamp(0.0, 1.0);
            tokio::spawn(async move {
                for delay_ms in [0u64, 200, 500, 1000, 2000, 5000] {
                    if delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                    }
                    if !crate::core::smtc::session_bus_reachable() {
                        eprintln!("[WARN] MPRIS init attempt failed: session bus недоступен");
                        continue;
                    }
                    match crate::core::smtc::SmtcService::new(None, tx.clone()) {
                        Ok(mut smtc) => {
                            smtc.set_volume(vol);
                            *shared.lock().unwrap() = Some(smtc);
                            // Контроллер поднялся позже первого трека: досылаем состояние,
                            // иначе MPRIS останется с пустыми метаданными до следующего события.
                            let _ = tx.send(PlayerCommand::RefreshMpris);
                            println!("[OK] Linux MPRIS (D-Bus) медиаконтроллер подключен.");
                            return;
                        }
                        Err(e) => eprintln!("[WARN] MPRIS init attempt failed: {e}"),
                    }
                }
                eprintln!("[WARN] Linux MPRIS недоступен: попытки исчерпаны, громкость только внутри приложения");
            });
        }

        tokio::spawn(async move {
            service.run().await;
        });

        (cmd_tx, event_rx)
    }

    async fn run(&mut self) {
        if self.lastfm_enabled && self.lastfm_session_key.is_some() && self.lastfm_client.is_none()
        {
            let _ = self
                .event_tx
                .send(PlayerEvent::LastFmStatusChanged(LastFmTrackState::Error(
                    "Ключи API не найдены".to_string(),
                )));
        }

        let mut volume_tick = tokio::time::interval(VOLUME_SAVE_INTERVAL);
        volume_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let mut cmd_open = true;
        let mut audio_open = true;
        loop {
            // Проверяем до select!: со всеми выключенными ветками он паникует
            if !cmd_open && !audio_open {
                break;
            }
            tokio::select! {
                cmd = self.cmd_rx.recv(), if cmd_open => match cmd {
                    Some(cmd) => self.handle_command(cmd).await,
                    None => cmd_open = false,
                },
                ev = self.audio_event_rx.recv(), if audio_open => match ev {
                    Some(audio_event) => self.handle_audio_event(audio_event).await,
                    None => audio_open = false,
                },
                _ = volume_tick.tick(), if self.pending_volume_save => {
                    self.save_volume_throttled();
                }
            }
        }

        // Гарантируем сохранение последнего значения, отложенного троттлингом
        if self.pending_volume_save {
            crate::core::config::save_volume(self.volume);
        }
    }

    fn save_volume_throttled(&mut self) {
        let now = Instant::now();
        if should_save_volume(self.last_volume_save, now) {
            crate::core::config::save_volume(self.volume);
            self.last_volume_save = Some(now);
            self.pending_volume_save = false;
        } else {
            self.pending_volume_save = true;
        }
    }

    /// Публикует текущий статус и позицию в MPRIS (на Linux; на других ОС — no-op).
    fn publish_smtc_playback(&self) {
        crate::core::smtc::publish_playback(&self.smtc, self.is_playing, self.current_position);
        self.publish_tray();
    }

    /// Уведомление о реально заигравшем треке (не о восстановленной сессии).
    fn maybe_notify(&mut self) {
        #[cfg(target_os = "linux")]
        {
            let Some(track) = self.current_track.clone() else {
                return;
            };
            let track_id = track.id_string();
            let focused = crate::core::window_control::is_focused();
            if !crate::core::notifications::should_notify(
                self.notifications_mode,
                focused,
                &track_id,
                self.last_notified_track.as_deref(),
            ) {
                return;
            }

            self.last_notified_track = Some(track_id);
            crate::core::notifications::spawn_track(
                track.title.clone(),
                track.artist_names(),
                self.notification_id.clone(),
            );
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (&self.notifications_mode, &self.notification_id);
        }
    }

    /// Снимок «что играет» для трея. Работает независимо от кадров UI,
    /// обновление уходит в отдельную задачу с таймаутом внутри трея.
    fn publish_tray(&self) {
        #[cfg(target_os = "linux")]
        {
            let state = crate::core::tray::TrayState {
                title: self
                    .current_track
                    .as_ref()
                    .map(|t| t.title.clone())
                    .unwrap_or_default(),
                artist: self
                    .current_track
                    .as_ref()
                    .map(|t| t.artist_names())
                    .unwrap_or_default(),
                is_playing: self.is_playing,
            };
            let tray = self.tray.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let guard = tray.lock().await;
                    if let Some(service) = guard.as_ref() {
                        service.update_state(state).await;
                    }
                });
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = &self.tray;
        }
    }

    async fn handle_command(&mut self, cmd: PlayerCommand) {
        match cmd {
            PlayerCommand::PlayWave => {
                if self.playback_mode == PlaybackMode::Wave
                    && self.current_station.is_my_wave()
                    && self.current_track.is_some()
                {
                    if !self.is_playing {
                        let _ = self.audio_cmd_tx.send(AudioCommand::Resume);
                    }
                    return;
                }

                // Переключаем режим на персональную Мою Волну (из коллекции или другой станции)
                self.current_station = WaveStation::MyWave;
                self.playback_mode = PlaybackMode::Wave;
                let _ = self
                    .event_tx
                    .send(PlayerEvent::ModeChanged(PlaybackMode::Wave));
                let _ = self
                    .event_tx
                    .send(PlayerEvent::StationChanged(WaveStation::MyWave));

                if let Some(abort) = self.active_download_abort.take() {
                    abort.abort();
                }
                if let Some(abort) = self.preload_abort.take() {
                    abort.abort();
                }
                self.queue.clear();
                self.playlist_previous_tracks.clear();
                self.current_playlist_tracks.clear();
                self.last_track_id = None;

                self.fetch_wave_batch().await;
                self.play_next_in_queue().await;
            }
            PlayerCommand::PlayWaveStation(station) => {
                if self.playback_mode == PlaybackMode::Wave
                    && self.current_station == station
                    && self.current_track.is_some()
                {
                    if !self.is_playing {
                        let _ = self.audio_cmd_tx.send(AudioCommand::Resume);
                    }
                    return;
                }

                // Переключаем на выбранную радиостанцию (жанр, артист, настроение)
                self.current_station = station.clone();
                self.playback_mode = PlaybackMode::Wave;
                let _ = self
                    .event_tx
                    .send(PlayerEvent::ModeChanged(PlaybackMode::Wave));
                let _ = self.event_tx.send(PlayerEvent::StationChanged(station));

                if let Some(abort) = self.active_download_abort.take() {
                    abort.abort();
                }
                if let Some(abort) = self.preload_abort.take() {
                    abort.abort();
                }
                self.queue.clear();
                self.playlist_previous_tracks.clear();
                self.current_playlist_tracks.clear();
                self.last_track_id = None;

                self.fetch_wave_batch().await;
                self.play_next_in_queue().await;
            }
            PlayerCommand::TogglePlayPause => {
                if let Some(track) = self.current_track.clone() {
                    if !self.is_playing
                        && self.last_track_id.as_deref() == Some(&track.id_string())
                        && self.played_seconds == 0.0
                        && self.pending_seek_on_start.is_some()
                    {
                        self.play_track_directly(track).await;
                    } else if !self.is_playing
                        && self.last_track_id.as_deref() == Some(&track.id_string())
                        && self.played_seconds > 0.0
                        && self.pending_seek_on_start.is_some()
                    {
                        // Первый запуск сохраненного трека
                        self.play_track_directly(track).await;
                    } else {
                        let _ = self.audio_cmd_tx.send(AudioCommand::TogglePlayPause);
                    }
                } else {
                    self.playback_mode = PlaybackMode::Wave;
                    let _ = self
                        .event_tx
                        .send(PlayerEvent::ModeChanged(PlaybackMode::Wave));
                    self.fetch_wave_batch().await;
                    self.play_next_in_queue().await;
                }
            }
            PlayerCommand::Play => {
                if let Some(track) = self.current_track.clone() {
                    if !self.is_playing && self.pending_seek_on_start.is_some() {
                        self.play_track_directly(track).await;
                    } else {
                        let _ = self.audio_cmd_tx.send(AudioCommand::Resume);
                    }
                } else {
                    self.playback_mode = PlaybackMode::Wave;
                    let _ = self
                        .event_tx
                        .send(PlayerEvent::ModeChanged(PlaybackMode::Wave));
                    self.fetch_wave_batch().await;
                    self.play_next_in_queue().await;
                }
            }
            PlayerCommand::Pause => {
                let _ = self.audio_cmd_tx.send(AudioCommand::Pause);
            }
            PlayerCommand::NextTrack => {
                self.skip_track().await;
            }
            PlayerCommand::PreviousTrack => {
                self.restart_or_prev_track().await;
            }
            PlayerCommand::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                let _ = self.audio_cmd_tx.send(AudioCommand::SetVolume(self.volume));
                let _ = self.event_tx.send(PlayerEvent::VolumeChanged(self.volume));
                crate::core::smtc::publish_volume(&self.smtc, self.volume);
                self.save_volume_throttled();
            }
            PlayerCommand::AdjustVolume(delta) => {
                self.volume = (self.volume + delta).clamp(0.0, 1.0);
                let _ = self.audio_cmd_tx.send(AudioCommand::SetVolume(self.volume));
                let _ = self.event_tx.send(PlayerEvent::VolumeChanged(self.volume));
                crate::core::smtc::publish_volume(&self.smtc, self.volume);
                self.save_volume_throttled();
            }
            PlayerCommand::Seek(pos) => {
                if self.current_track.is_some() {
                    let target = clamp_position(pos, self.current_duration);
                    self.current_position = target;
                    self.publish_smtc_playback();
                    let _ = self.audio_cmd_tx.send(AudioCommand::Seek(target));
                } else {
                    let _ = self.audio_cmd_tx.send(AudioCommand::Seek(pos));
                }
            }
            PlayerCommand::SeekBy { forward, amount } => {
                if self.current_track.is_none() {
                    return;
                }
                let delta = amount.as_secs_f64() * if forward { 1.0 } else { -1.0 };
                let target = seek_target(self.current_position, self.current_duration, delta);
                self.current_position = target;
                let _ = self.audio_cmd_tx.send(AudioCommand::Seek(target));
                self.publish_smtc_playback();
            }
            PlayerCommand::RaiseWindow => {
                #[cfg(target_os = "linux")]
                crate::core::window_control::request_show(&self.wake_ui);
                #[cfg(not(target_os = "linux"))]
                crate::core::smtc::wake_ui(&self.wake_ui);
            }
            PlayerCommand::Quit => {
                // Безусловная запись: throttled-сохранение могло отложить
                // последнее значение, а завершение — не дать ему дойти.
                crate::core::config::save_volume(self.volume);
                // `process::exit` зависает на очистке stdio (глобальную
                // блокировку держит другой поток), а кадров UI у скрытого окна
                // нет. `_exit` завершает процесс сразу, минуя atexit.
                #[cfg(unix)]
                unsafe {
                    libc::_exit(0)
                };
                #[cfg(not(unix))]
                std::process::exit(0);
            }
            PlayerCommand::RefreshMpris => {
                crate::core::smtc::publish_volume(&self.smtc, self.volume);
                if let Some(track) = self.current_track.clone() {
                    crate::core::smtc::publish_track(&self.smtc, &track, self.current_duration);
                    self.publish_smtc_playback();
                }
            }
            PlayerCommand::InvalidateAuth => {
                self.auth_epoch.fetch_add(1, Ordering::SeqCst);
                self.api_client = None;
                self.cached_liked_tracks = None;
                self.liked_track_ids.clear();
                crate::core::config::clear_cached_liked_tracks();
                self.liked_album_ids.clear();
                crate::core::config::clear_cached_liked_album_ids();
                if let Err(e) = crate::core::auth::delete_token() {
                    eprintln!("[WARN] Не удалось удалить сохранённый токен: {e}");
                    let _ = self.event_tx.send(PlayerEvent::AuthStateChanged {
                        authenticated: false,
                        display_name: None,
                        has_plus: false,
                        error: Some(format!("Не удалось удалить сохранённый токен: {e}")),
                    });
                }
            }
            PlayerCommand::SetAuthToken(raw_token) => {
                self.auth_epoch.fetch_add(1, Ordering::SeqCst);
                let Some(token) = normalize_auth_token(&raw_token) else {
                    let _ = self.event_tx.send(PlayerEvent::AuthStateChanged {
                        authenticated: false,
                        display_name: None,
                        has_plus: false,
                        error: Some("Вставьте OAuth-токен Яндекс Музыки".to_string()),
                    });
                    return;
                };

                let client = YandexApiClient::new(token.clone());
                match client.get_account_status().await {
                    Ok(status) => {
                        let display_name = status.account.display_name.clone();
                        let has_plus = status.plus.as_ref().map(|p| p.has_plus).unwrap_or(false);

                        let save_warning = match crate::core::auth::save_token(&token) {
                            Ok(()) => None,
                            Err(e) => {
                                eprintln!("[WARN] Не удалось сохранить OAuth-токен: {e}");
                                Some(format!("Вход выполнен, но токен не сохранён: {e}"))
                            }
                        };

                        self.api_client = Some(client);
                        // Кэш лайков не привязан к uid: после явного входа сбрасываем его,
                        // чтобы не показать коллекцию предыдущего аккаунта.
                        self.cached_liked_tracks = None;
                        self.liked_track_ids.clear();
                        crate::core::config::clear_cached_liked_tracks();
                        self.liked_album_ids.clear();
                        crate::core::config::clear_cached_liked_album_ids();

                        println!(
                            "[OK] Вход выполнен: {} (Плюс: {})",
                            display_name.as_deref().unwrap_or("Пользователь"),
                            has_plus
                        );

                        let _ = self.event_tx.send(PlayerEvent::AuthStateChanged {
                            authenticated: true,
                            display_name: display_name.clone(),
                            has_plus,
                            error: save_warning.clone(),
                        });
                        let status_message = match &save_warning {
                            Some(warning) => warning.clone(),
                            None => format!(
                                "Вход выполнен: {}",
                                display_name.as_deref().unwrap_or("Пользователь")
                            ),
                        };
                        let _ = self
                            .event_tx
                            .send(PlayerEvent::StatusChanged(status_message));

                        // Подтягиваем библиотеку сразу после входа, не дожидаясь перезапуска.
                        let _ = self.self_cmd_tx.send(PlayerCommand::LoadLikedTracks);
                        let _ = self.self_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
                        let _ = self.self_cmd_tx.send(PlayerCommand::LoadLikedAlbumIds);
                    }
                    Err(e) => {
                        let message = if e.is_auth_error() {
                            "Токен недействителен или истёк. Получите новый и попробуйте снова."
                                .to_string()
                        } else {
                            "Нет связи с Яндекс Музыкой. Проверьте интернет и повторите."
                                .to_string()
                        };
                        eprintln!("[WARN] Проверка OAuth-токена не удалась: {message}");

                        let _ = self.event_tx.send(PlayerEvent::AuthStateChanged {
                            authenticated: self.api_client.is_some(),
                            display_name: None,
                            has_plus: false,
                            error: Some(message),
                        });
                    }
                }
            }
            PlayerCommand::LoadLikedTracks => {
                let has_cache = self.cached_liked_tracks.is_some() && self.api_client.is_some();
                if self.api_client.is_some() {
                    if let Some(tracks) = &self.cached_liked_tracks {
                        // МГНОВЕННАЯ ОТДАЧА ИЗ ДИСКОВОГО/RAM КЭША (0 мс)
                        let _ = self
                            .event_tx
                            .send(PlayerEvent::LikedTracksLoaded(tracks.clone()));
                    }
                }

                // Фоновая тихая синхронизация с сетью
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if !has_cache {
                            let _ = event_tx.send(PlayerEvent::StatusChanged(
                                "Загрузка любимых треков...".to_string(),
                            ));
                        }
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            if let Ok(tracks) = api_clone.get_liked_tracks(uid).await {
                                if auth_epoch.load(Ordering::SeqCst) != epoch {
                                    return;
                                }
                                let _ = self_cmd_tx.send(PlayerCommand::InternalLikedLoaded {
                                    tracks,
                                    epoch,
                                    had_cache: has_cache,
                                });
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadUserPlaylists => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка ваших плейлистов...".to_string(),
                        ));
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            match api_clone.get_user_playlists(uid).await {
                                Ok(playlists) => {
                                    // Сохранённые чужие плейлисты лежат на отдельном
                                    // эндпоинте и в /playlists/list не попадают.
                                    // Их отказ не должен ронять свои плейлисты.
                                    let liked_playlists = api_clone
                                        .get_liked_playlists(uid)
                                        .await
                                        .unwrap_or_default();

                                    // Обогащаем плейлисты треками параллельно для мгновенной проверки (in_pl).
                                    // Грузим каждый по uid его владельца: для чужих плейлистов
                                    // uid текущего аккаунта даёт 404 playlist-not-found.
                                    let mut combined: Vec<(bool, crate::core::api::Playlist)> =
                                        Vec::new();
                                    combined.extend(playlists.into_iter().map(|pl| (true, pl)));
                                    combined
                                        .extend(liked_playlists.into_iter().map(|pl| (false, pl)));

                                    let mut set = tokio::task::JoinSet::new();
                                    for (idx, (_own, pl)) in combined.iter().enumerate() {
                                        let api = api_clone.clone();
                                        let owner_uid = pl.uid.unwrap_or(uid);
                                        let kind = pl.kind_id();
                                        let pl_clone = pl.clone();
                                        set.spawn(async move {
                                            match api.get_playlist_by_kind(owner_uid, kind).await {
                                                Ok(full) => (idx, full),
                                                Err(_) => (idx, pl_clone),
                                            }
                                        });
                                    }
                                    let mut full_combined: Vec<(
                                        usize,
                                        crate::core::api::Playlist,
                                    )> = Vec::new();
                                    while let Some(res) = set.join_next().await {
                                        if let Ok(item) = res {
                                            full_combined.push(item);
                                        }
                                    }
                                    if auth_epoch.load(Ordering::SeqCst) != epoch {
                                        return;
                                    }
                                    full_combined.sort_by_key(|(idx, _)| *idx);

                                    let mut full_playlists: Vec<crate::core::api::Playlist> =
                                        Vec::new();
                                    let mut full_liked: Vec<crate::core::api::Playlist> =
                                        Vec::new();
                                    for (idx, pl) in full_combined {
                                        if idx < combined.len() && combined[idx].0 {
                                            full_playlists.push(pl);
                                        } else {
                                            full_liked.push(pl);
                                        }
                                    }
                                    let count = full_playlists.len() + full_liked.len();
                                    let _ = event_tx.send(PlayerEvent::UserPlaylistsLoaded {
                                        playlists: full_playlists,
                                        liked_playlists: full_liked,
                                    });
                                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                        "Загружено {} плейлистов",
                                        count
                                    )));
                                }
                                Err(e) => {
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Ошибка загрузки плейлистов: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadLikedAlbums => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка сохраненных альбомов...".to_string(),
                        ));
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            match api_clone.get_liked_albums(uid).await {
                                Ok(albums) => {
                                    if auth_epoch.load(Ordering::SeqCst) != epoch {
                                        return;
                                    }
                                    let count = albums.len();
                                    // Полная загрузка вкладки заменяет сервисный set,
                                    // иначе toggle мог бы слать `add` вместо `remove`
                                    // по устаревшему состоянию (находка A1 ревью).
                                    let ids = albums.iter().map(|a| a.id_string()).collect();
                                    let _ = event_tx.send(PlayerEvent::LikedAlbumsLoaded(albums));
                                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                        "Загружено {} сохраненных альбомов",
                                        count
                                    )));
                                    let _ = self_cmd_tx.send(
                                        PlayerCommand::InternalLikedAlbumIdsLoaded { ids, epoch },
                                    );
                                }
                                Err(e) => {
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Ошибка загрузки альбомов: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadLikedAlbumIds => {
                // МГНОВЕННАЯ ОТДАЧА ИЗ ДИСКОВОГО/RAM КЭША (0 мс)
                {
                    let ids: Vec<String> = self.liked_album_ids.iter().cloned().collect();
                    let _ = self.event_tx.send(PlayerEvent::LikedAlbumIdsLoaded(ids));
                }

                // Фоновая тихая синхронизация с сетью
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            if let Ok(ids) = api_clone.get_liked_album_ids(uid).await {
                                if auth_epoch.load(Ordering::SeqCst) != epoch {
                                    return;
                                }
                                let _ =
                                    self_cmd_tx.send(PlayerCommand::InternalLikedAlbumIdsLoaded {
                                        ids,
                                        epoch,
                                    });
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadPlaylistDetails { kind, owner_uid } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка треков плейлиста...".to_string(),
                        ));
                        if let Ok(status) = api_clone.get_account_status().await {
                            // Сохранённый чужой плейлист существует только под uid владельца.
                            let uid = owner_uid.unwrap_or(status.account.uid);
                            match api_clone.get_playlist_by_kind(uid, kind).await {
                                Ok(playlist) => {
                                    if auth_epoch.load(Ordering::SeqCst) != epoch {
                                        return;
                                    }
                                    let tracks = playlist.clone().into_tracks();
                                    let count = tracks.len();
                                    let _ = event_tx.send(PlayerEvent::PlaylistDetailsLoaded {
                                        playlist,
                                        tracks,
                                    });
                                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                        "Загружено {} треков плейлиста",
                                        count
                                    )));
                                }
                                Err(e) => {
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Ошибка загрузки треков плейлиста: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadAlbumDetails { album_id } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка альбома...".to_string(),
                        ));
                        match api_clone.get_album_with_tracks(album_id).await {
                            Ok(album) => {
                                let tracks = album.clone().into_tracks();
                                let count = tracks.len();
                                let _ = event_tx
                                    .send(PlayerEvent::AlbumDetailsLoaded { album, tracks });
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Загружен альбом ({} треков)",
                                    count
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка загрузки альбома: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadArtistDetails { artist_id } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка профиля исполнителя...".to_string(),
                        ));
                        match api_clone.get_artist_brief_info(artist_id).await {
                            Ok(info) => {
                                let name = info
                                    .artist
                                    .as_ref()
                                    .map(|a| a.name.clone())
                                    .unwrap_or_default();
                                let _ = event_tx.send(PlayerEvent::ArtistDetailsLoaded(info));
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Загружен исполнитель {name}"
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка загрузки исполнителя: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::SearchQuery { query } => {
                let trimmed = query.trim().to_string();
                if trimmed.is_empty() {
                    return;
                }
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let _ = event_tx
                            .send(PlayerEvent::StatusChanged(format!("Поиск «{trimmed}»...")));
                        match api_clone.search(&trimmed).await {
                            Ok(res) => {
                                let tracks_cnt =
                                    res.tracks.as_ref().map(|t| t.results.len()).unwrap_or(0);
                                let artists_cnt =
                                    res.artists.as_ref().map(|a| a.results.len()).unwrap_or(0);
                                let albums_cnt =
                                    res.albums.as_ref().map(|al| al.results.len()).unwrap_or(0);
                                let _ = event_tx.send(PlayerEvent::SearchResultsLoaded(res));
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Найдено: {tracks_cnt} треков, {artists_cnt} артистов, {albums_cnt} альбомов"
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx
                                    .send(PlayerEvent::Error(format!("Ошибка поиска: {e}")));
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadChart { region } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    tokio::spawn(async move {
                        let _ = event_tx
                            .send(PlayerEvent::StatusChanged("Загрузка чарта...".to_string()));
                        let region_ref = region.as_deref();
                        match api_clone.get_chart(region_ref).await {
                            Ok(playlist) => {
                                let count = playlist.tracks.len();
                                let _ = event_tx.send(PlayerEvent::ChartLoaded(playlist));
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Загружен чарт ({} треков)",
                                    count
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка загрузки чарта: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadPersonalPlaylists => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка подборок дня...".to_string(),
                        ));
                        match api_clone.get_personal_playlists().await {
                            Ok(playlists) => {
                                if auth_epoch.load(Ordering::SeqCst) != epoch {
                                    return;
                                }
                                let count = playlists.len();
                                let _ =
                                    event_tx.send(PlayerEvent::PersonalPlaylistsLoaded(playlists));
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Загружено {} подборок дня",
                                    count
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка загрузки подборок дня: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadGeneratedPlaylistTracks { playlist, play_now } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let title = playlist.data.title.clone();
                        let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                            "Загрузка подборки «{title}»..."
                        )));
                        match api_clone.get_generated_playlist_tracks(&playlist).await {
                            Ok(tracks) => {
                                if auth_epoch.load(Ordering::SeqCst) != epoch {
                                    return;
                                }
                                let count = tracks.len();
                                if play_now && !tracks.is_empty() {
                                    let _ = self_cmd_tx.send(PlayerCommand::PlayTrackList {
                                        tracks: tracks.clone(),
                                        start_index: 0,
                                    });
                                }
                                let _ = event_tx.send(PlayerEvent::GeneratedPlaylistTracksLoaded {
                                    playlist,
                                    tracks,
                                    play_now,
                                });
                                let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Загружена подборка «{title}» ({count} треков)"
                                )));
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка загрузки подборки «{title}»: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::PlayTrackList {
                tracks,
                start_index,
            } => {
                if start_index < tracks.len() {
                    self.playback_mode = PlaybackMode::Collection;
                    let _ = self
                        .event_tx
                        .send(PlayerEvent::ModeChanged(PlaybackMode::Collection));

                    if let Some(abort) = self.active_download_abort.take() {
                        abort.abort();
                    }
                    if let Some(abort) = self.preload_abort.take() {
                        abort.abort();
                    }
                    self.current_playlist_tracks = tracks.clone();
                    self.playlist_previous_tracks =
                        tracks.iter().take(start_index).cloned().collect();
                    self.queue.clear();
                    for track in tracks.iter().skip(start_index + 1) {
                        self.queue.push_back(track.clone());
                    }
                    self.unshuffled_queue = self.queue.clone();
                    if self.is_shuffle {
                        let mut q_vec: Vec<Track> = self.queue.drain(..).collect();
                        shuffle_tracks(&mut q_vec);
                        self.queue = q_vec.into();
                    }
                    let track = tracks[start_index].clone();
                    self.play_track_directly(track).await;
                }
            }
            PlayerCommand::ToggleLike(track) => {
                let track_id = track.id_string();
                let was_liked = self.liked_track_ids.contains(&track_id);
                let new_state = !was_liked;

                if new_state {
                    self.liked_track_ids.insert(track_id.clone());
                    if let Some(list) = &mut self.cached_liked_tracks {
                        if !list.iter().any(|t| t.id_string() == track_id) {
                            list.insert(0, track.clone());
                        }
                    }
                } else {
                    self.liked_track_ids.remove(&track_id);
                    if let Some(list) = &mut self.cached_liked_tracks {
                        list.retain(|t| t.id_string() != track_id);
                    }
                }

                let _ = self.event_tx.send(PlayerEvent::LikeStatusChanged {
                    track: track.clone(),
                    is_liked: new_state,
                });

                if let Some(api) = self.api_client.clone() {
                    let event_tx = self.event_tx.clone();
                    let t_id = track_id.clone();
                    tokio::spawn(async move {
                        if let Ok(status) = api.get_account_status().await {
                            let uid = status.account.uid;
                            let res = if new_state {
                                api.like_track(uid, &t_id).await
                            } else {
                                api.unlike_track(uid, &t_id).await
                            };
                            if let Err(e) = res {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Не удалось синхронизировать отметку «Мне нравится»: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::ToggleLikeCurrentTrack => {
                if let Some(track) = self.current_track.clone() {
                    let _ = self.self_cmd_tx.send(PlayerCommand::ToggleLike(track));
                }
            }
            PlayerCommand::ToggleAlbumLike(album) => {
                let album_id = album.id_string();
                let was_liked = self.liked_album_ids.contains(&album_id);
                let new_state = !was_liked;

                if new_state {
                    self.liked_album_ids.insert(album_id.clone());
                } else {
                    self.liked_album_ids.remove(&album_id);
                }
                // Кэш сразу: сердце корректно после рестарта и офлайн.
                let cached_ids: Vec<String> = self.liked_album_ids.iter().cloned().collect();
                crate::core::config::save_cached_liked_album_ids(&cached_ids);

                let _ = self.event_tx.send(PlayerEvent::AlbumLikeChanged {
                    album: album.clone(),
                    is_liked: new_state,
                    reverted: false,
                });

                if let Some(api) = self.api_client.clone() {
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let album_id = album_id.clone();
                    let album = album.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let api_res = match api.get_account_status().await {
                            Ok(status) => {
                                let uid = status.account.uid;
                                if new_state {
                                    api.like_album(uid, &album_id).await
                                } else {
                                    api.unlike_album(uid, &album_id).await
                                }
                            }
                            Err(e) => Err(e),
                        };
                        if let Err(e) = api_res {
                            // Оптимистичное состояние откатывается: ошибки синхронизации
                            // не должны расходиться с сервером.
                            let _ = self_cmd_tx.send(PlayerCommand::InternalAlbumLikeRollback {
                                album,
                                was_liked,
                                epoch,
                            });
                            let _ = event_tx.send(PlayerEvent::Error(format!(
                                "Не удалось синхронизировать сохраненный альбом: {e}"
                            )));
                        }
                    });
                }
            }
            PlayerCommand::EnqueueNext(track) => {
                let title = track.title.clone();
                self.queue.push_front(track);
                self.trigger_preload_next();
                self.broadcast_queue_state();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                    "«{title}» будет воспроизведен следующим"
                )));
            }
            PlayerCommand::EnqueueLast(track) => {
                let title = track.title.clone();
                self.queue.push_back(track);
                self.broadcast_queue_state();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                    "«{title}» добавлен в конец очереди"
                )));
            }
            PlayerCommand::RemoveFromQueue(idx) => {
                if idx < self.queue.len() {
                    let removed = self.queue.remove(idx);
                    if let Some(t) = removed {
                        let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                            "«{}» удален из очереди",
                            t.title
                        )));
                    }
                    if idx == 0 {
                        self.trigger_preload_next();
                    }
                    self.broadcast_queue_state();
                }
            }
            PlayerCommand::ClearQueue => {
                self.queue.clear();
                if let Some(abort) = self.preload_abort.take() {
                    abort.abort();
                }
                self.broadcast_queue_state();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(
                    "Очередь воспроизведения очищена".to_string(),
                ));
            }
            PlayerCommand::PlayPlaylistPreviousIndex(idx) => {
                if idx < self.playlist_previous_tracks.len() {
                    let track = self.playlist_previous_tracks[idx].clone();
                    // Сдвигаем текущий трек и последующие предыдущие в начало очереди
                    if let Some(cur) = self.current_track.take() {
                        self.history.push(cur.clone());
                        self.queue.push_front(cur);
                    }
                    for t in self.playlist_previous_tracks.drain((idx + 1)..).rev() {
                        self.queue.push_front(t);
                    }
                    self.playlist_previous_tracks.pop(); // удаляем воспроизводимый трек
                    self.play_track_directly(track).await;
                }
            }
            PlayerCommand::PlayQueueIndex(idx) => {
                if idx < self.queue.len() {
                    let track = self.queue.remove(idx).unwrap();
                    // Если трек выбран дальше по очереди, текущий и пропущенные треки уходят в previous_tracks
                    if self.playback_mode == PlaybackMode::Collection {
                        if let Some(cur) = self.current_track.clone() {
                            self.playlist_previous_tracks.push(cur);
                        }
                        for _ in 0..idx {
                            if let Some(skipped) = self.queue.pop_front() {
                                self.playlist_previous_tracks.push(skipped);
                            }
                        }
                    } else {
                        for _ in 0..idx {
                            self.queue.pop_front();
                        }
                    }
                    self.play_track_directly(track).await;
                }
            }
            PlayerCommand::PlayHistoryIndex(idx) => {
                if idx < self.history.len() {
                    let track = self.history.remove(idx);
                    self.play_track_directly(track).await;
                }
            }
            PlayerCommand::ClearHistory => {
                self.history.clear();
                self.broadcast_queue_state();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(
                    "История прослушивания очищена".to_string(),
                ));
            }
            PlayerCommand::GetQueueState => {
                self.broadcast_queue_state();
            }
            PlayerCommand::InternalPreloaded { track_id, bytes } => {
                self.cache_track_bytes(track_id, bytes);
                self.preload_abort = None;
                // Если в очереди есть следующий трек и он ещё не в кэше — предзагружаем его
                self.trigger_preload_next();
            }
            PlayerCommand::CreatePlaylist { title } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                            "Создание плейлиста «{title}»..."
                        )));
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            match api_clone
                                .create_playlist(uid, &title, PlaylistVisibility::Public)
                                .await
                            {
                                Ok(playlist) => {
                                    if auth_epoch.load(Ordering::SeqCst) != epoch {
                                        return;
                                    }
                                    let _ = event_tx.send(PlayerEvent::PlaylistCreated(playlist));
                                    let _ = self_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
                                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                        "Плейлист «{title}» создан!"
                                    )));
                                }
                                Err(e) => {
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Ошибка создания плейлиста: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::AddTrackToPlaylist {
                kind,
                track_id,
                album_id,
            } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            match api_clone.get_playlist_by_kind(uid, kind).await {
                                Ok(pl) => {
                                    let rev = pl.revision.unwrap_or(0);
                                    let at = 0;
                                    match api_clone
                                        .add_track_to_playlist(
                                            uid, kind, rev, at, track_id, album_id,
                                        )
                                        .await
                                    {
                                        Ok(updated_pl) => {
                                            if auth_epoch.load(Ordering::SeqCst) != epoch {
                                                return;
                                            }
                                            let title = updated_pl.title.clone();
                                            let _ =
                                                event_tx.send(PlayerEvent::TrackAddedToPlaylist {
                                                    kind,
                                                    track_id,
                                                });
                                            let _ =
                                                self_cmd_tx.send(PlayerCommand::LoadUserPlaylists);
                                            let _ = event_tx.send(PlayerEvent::StatusChanged(
                                                format!("Трек добавлен в «{title}»"),
                                            ));
                                        }
                                        Err(e) => {
                                            eprintln!("[PlayerService] Ошибка добавления трека в плейлист: {e:?}");
                                            let _ = event_tx.send(PlayerEvent::Error(format!(
                                                "Ошибка добавления трека в плейлист: {e}"
                                            )));
                                        }
                                    }
                                }
                                Err(e) => {
                                    eprintln!("[PlayerService] Ошибка получения плейлиста: {e:?}");
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Не удалось получить плейлист: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::RemoveTrackFromPlaylist { kind, track_id } => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd_tx = self.self_cmd_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Ok(status) = api_clone.get_account_status().await {
                            let uid = status.account.uid;
                            match api_clone.get_playlist_by_kind(uid, kind).await {
                                Ok(pl) => {
                                    let rev = pl.revision.unwrap_or(0);
                                    let positions = pl.track_positions_descending(track_id);
                                    if !positions.is_empty() {
                                        match api_clone
                                            .remove_track_positions_from_playlist(
                                                uid, kind, rev, &positions,
                                            )
                                            .await
                                        {
                                            Ok(updated_pl) => {
                                                if auth_epoch.load(Ordering::SeqCst) != epoch {
                                                    return;
                                                }
                                                let title = updated_pl.title.clone();
                                                let _ = event_tx.send(
                                                    PlayerEvent::TrackRemovedFromPlaylist {
                                                        kind,
                                                        track_id,
                                                    },
                                                );
                                                let _ = self_cmd_tx
                                                    .send(PlayerCommand::LoadUserPlaylists);
                                                let _ = event_tx.send(PlayerEvent::StatusChanged(
                                                    format!("Трек удален из «{title}»"),
                                                ));
                                            }
                                            Err(e) => {
                                                eprintln!("[PlayerService] Ошибка удаления трека из плейлиста: {e:?}");
                                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                                    "Ошибка удаления трека из плейлиста: {e}"
                                                )));
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    eprintln!("[PlayerService] Ошибка получения плейлиста: {e:?}");
                                    let _ = event_tx.send(PlayerEvent::Error(format!(
                                        "Не удалось получить плейлист: {e}"
                                    )));
                                }
                            }
                        }
                    });
                }
            }
            PlayerCommand::LoadLikedArtists => {
                if let Some(api) = &self.api_client {
                    let api_clone = api.clone();
                    let event_tx = self.event_tx.clone();
                    let auth_epoch = self.auth_epoch.clone();
                    let epoch = self.auth_epoch.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        let _ = event_tx.send(PlayerEvent::StatusChanged(
                            "Загрузка ваших любимых исполнителей...".to_string(),
                        ));
                        match api_clone.get_account_status().await {
                            Ok(status) => {
                                let uid = status.account.uid;
                                match api_clone.get_liked_artists(uid).await {
                                    Ok(artists) => {
                                        if auth_epoch.load(Ordering::SeqCst) != epoch {
                                            return;
                                        }
                                        let count = artists.len();
                                        let _ =
                                            event_tx.send(PlayerEvent::LikedArtistsLoaded(artists));
                                        let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                                            "Загружено {count} исполнителей"
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = event_tx.send(PlayerEvent::Error(format!(
                                            "Ошибка загрузки исполнителей: {e}"
                                        )));
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = event_tx
                                    .send(PlayerEvent::Error(format!("Ошибка профиля: {e}")));
                            }
                        }
                    });
                }
            }
            PlayerCommand::ToggleShuffle => {
                self.is_shuffle = !self.is_shuffle;
                if self.is_shuffle {
                    self.unshuffled_queue = self.queue.clone();
                    let mut queue_vec: Vec<Track> = self.queue.drain(..).collect();
                    shuffle_tracks(&mut queue_vec);
                    self.queue = queue_vec.into();
                } else if !self.unshuffled_queue.is_empty() {
                    let current_ids: HashSet<String> =
                        self.queue.iter().map(|t| t.id_string()).collect();
                    let mut restored = VecDeque::new();
                    for t in self.unshuffled_queue.drain(..) {
                        if current_ids.contains(&t.id_string()) {
                            restored.push_back(t);
                        }
                    }
                    self.queue = restored;
                }
                self.broadcast_queue_state();
                let _ = self
                    .event_tx
                    .send(PlayerEvent::ShuffleChanged(self.is_shuffle));
                let status = if self.is_shuffle {
                    "Случайный порядок включен"
                } else {
                    "Случайный порядок выключен"
                };
                let _ = self
                    .event_tx
                    .send(PlayerEvent::StatusChanged(status.to_string()));
            }
            PlayerCommand::CycleRepeatMode => {
                self.repeat_mode = self.repeat_mode.next();
                let _ = self
                    .event_tx
                    .send(PlayerEvent::RepeatModeChanged(self.repeat_mode));
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(
                    self.repeat_mode.title().to_string(),
                ));
            }
            PlayerCommand::SetRepeatMode(mode) => {
                self.repeat_mode = mode;
                let _ = self
                    .event_tx
                    .send(PlayerEvent::RepeatModeChanged(self.repeat_mode));
            }
            PlayerCommand::RestoreSavedState {
                track,
                position,
                playlist_tracks,
            } => {
                let dur = if track.duration_ms > 0 {
                    Duration::from_millis(track.duration_ms)
                } else {
                    Duration::from_secs(180)
                };
                self.current_track = Some(track.clone());
                self.last_track_id = Some(track.id_string());
                self.played_seconds = position.as_secs_f64();
                self.current_duration = dur;
                self.current_position = position;
                self.pending_seek_on_start = if position.as_secs_f64() > 2.0 {
                    Some(position)
                } else {
                    None
                };

                // Если был сохранён плейлист коллекции — наполняем очередь и предыдущие треки
                if let Some(tracks) = playlist_tracks {
                    if let Some(start_index) = tracks
                        .iter()
                        .position(|t| t.id_string() == track.id_string())
                    {
                        self.playback_mode = PlaybackMode::Collection;
                        let _ = self
                            .event_tx
                            .send(PlayerEvent::ModeChanged(PlaybackMode::Collection));
                        self.current_playlist_tracks = tracks.clone();
                        self.playlist_previous_tracks =
                            tracks.iter().take(start_index).cloned().collect();
                        self.queue.clear();
                        for t in tracks.iter().skip(start_index + 1) {
                            self.queue.push_back(t.clone());
                        }
                        self.unshuffled_queue = self.queue.clone();
                    }
                }

                crate::core::smtc::publish_track(&self.smtc, &track, dur);
                self.publish_tray();
                let _ = self.event_tx.send(PlayerEvent::TrackStarted {
                    track,
                    duration: dur,
                });
                let _ = self.event_tx.send(PlayerEvent::PositionUpdated(position));
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: false });
                self.publish_smtc_playback();

                // Если при старте очередь пуста и мы в режиме Волны — в фоне запрашиваем пачку треков Волны
                if self.queue.is_empty() && self.playback_mode == PlaybackMode::Wave {
                    self.fetch_wave_batch().await;
                } else {
                    self.broadcast_queue_state();
                }
            }
            PlayerCommand::InternalLikedLoaded {
                tracks,
                epoch,
                had_cache,
            } => {
                if self.auth_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                if let Some(cur) = &mut self.current_track {
                    let cur_id = cur.id_string();
                    if let Some(found) = tracks.iter().find(|t| t.id_string() == cur_id) {
                        cur.explicit = found.explicit;
                        cur.content_warning = found.content_warning.clone();
                        cur.disclaimers = found.disclaimers.clone();
                    }
                }
                let count = tracks.len();
                self.liked_track_ids = tracks.iter().map(|t| t.id_string()).collect();
                self.cached_liked_tracks = Some(tracks.clone());
                crate::core::config::save_cached_liked_tracks(&tracks);
                let _ = self.event_tx.send(PlayerEvent::LikedTracksLoaded(tracks));
                if !had_cache {
                    let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                        "Загружено {count} треков коллекции"
                    )));
                }
            }
            PlayerCommand::InternalLikedAlbumIdsLoaded { ids, epoch } => {
                if self.auth_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                self.liked_album_ids = ids.iter().cloned().collect();
                crate::core::config::save_cached_liked_album_ids(&ids);
                let _ = self.event_tx.send(PlayerEvent::LikedAlbumIdsLoaded(ids));
            }
            PlayerCommand::InternalAlbumLikeRollback {
                album,
                was_liked,
                epoch,
            } => {
                if self.auth_epoch.load(Ordering::SeqCst) != epoch {
                    return;
                }
                let album_id = album.id_string();
                // Откат до состояния до оптимистичного флипа: если альбом был
                // лайкнут (was_liked), возвращаем его в множество; если не был —
                // убираем. Это то, что было на сервере, если запрос упал.
                if was_liked {
                    self.liked_album_ids.insert(album_id);
                } else {
                    self.liked_album_ids.remove(&album_id);
                }
                let cached_ids: Vec<String> = self.liked_album_ids.iter().cloned().collect();
                crate::core::config::save_cached_liked_album_ids(&cached_ids);
                let _ = self.event_tx.send(PlayerEvent::AlbumLikeChanged {
                    album,
                    is_liked: was_liked,
                    reverted: true,
                });
            }
            PlayerCommand::DownloadTrack(track) => {
                let track_id = track.id_string();
                let event_tx = self.event_tx.clone();
                let dir = crate::core::config::get_downloads_dir();
                let filename = crate::core::config::get_track_filename(&track);
                let target_path = dir.join(&filename);

                // Если трек уже существует на диске
                if target_path.exists() {
                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                        "Трек уже скачан: {filename}"
                    )));
                    let _ = event_tx.send(PlayerEvent::TrackDownloaded {
                        track: track.clone(),
                        file_path: target_path,
                    });
                } else if let Some(cached_bytes) = self.get_cached_track_bytes(&track_id) {
                    // 1. Проверяем наличие в RAM-кэше плеера (мгновенное сохранение)
                    let t_clone = track.clone();
                    let f_path = target_path.clone();
                    let e_tx = event_tx.clone();
                    let api_opt = self.api_client.clone();
                    tokio::spawn(async move {
                        match tokio::fs::write(&f_path, cached_bytes).await {
                            Ok(_) => {
                                // Загружаем обложку и внедряем ID3v2 метаданные
                                let cover_bytes = if let (Some(cover_url), Some(api)) =
                                    (t_clone.cover_url(400), &api_opt)
                                {
                                    api.download_track_bytes(&cover_url).await.ok()
                                } else {
                                    None
                                };
                                crate::core::config::embed_id3_metadata(
                                    &f_path,
                                    &t_clone,
                                    cover_bytes.as_deref(),
                                );

                                let _ = e_tx.send(PlayerEvent::StatusChanged(format!(
                                    "Скачан: {} — {}",
                                    t_clone.artist_names(),
                                    t_clone.title
                                )));
                                let _ = e_tx.send(PlayerEvent::TrackDownloaded {
                                    track: t_clone,
                                    file_path: f_path,
                                });
                            }
                            Err(e) => {
                                let _ = e_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка сохранения файла: {e}"
                                )));
                            }
                        }
                    });
                } else if let Some(api) = self.api_client.clone() {
                    // 2. Если трека нет в кэше — качаем по сети в фоне
                    let t_clone = track.clone();
                    let f_path = target_path.clone();
                    let e_tx = event_tx.clone();
                    let api_clone = api.clone();
                    tokio::spawn(async move {
                        let _ = e_tx.send(PlayerEvent::StatusChanged(format!(
                            "Скачивание: {} — {}...",
                            t_clone.artist_names(),
                            t_clone.title
                        )));
                        match api_clone.get_stream_url(&track_id).await {
                            Ok(stream_url) => {
                                match api_clone.download_track_bytes(&stream_url).await {
                                    Ok(bytes) => {
                                        match tokio::fs::write(&f_path, bytes).await {
                                            Ok(_) => {
                                                // Загружаем обложку и внедряем ID3v2 метаданные
                                                let cover_bytes = if let Some(cover_url) =
                                                    t_clone.cover_url(400)
                                                {
                                                    api_clone
                                                        .download_track_bytes(&cover_url)
                                                        .await
                                                        .ok()
                                                } else {
                                                    None
                                                };
                                                crate::core::config::embed_id3_metadata(
                                                    &f_path,
                                                    &t_clone,
                                                    cover_bytes.as_deref(),
                                                );

                                                let _ =
                                                    e_tx.send(PlayerEvent::StatusChanged(format!(
                                                        "Скачан: {} — {}",
                                                        t_clone.artist_names(),
                                                        t_clone.title
                                                    )));
                                                let _ = e_tx.send(PlayerEvent::TrackDownloaded {
                                                    track: t_clone,
                                                    file_path: f_path,
                                                });
                                            }
                                            Err(e) => {
                                                let _ = e_tx.send(PlayerEvent::Error(format!(
                                                    "Ошибка сохранения файла: {e}"
                                                )));
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let _ = e_tx.send(PlayerEvent::Error(format!(
                                            "Ошибка скачивания аудио: {e}"
                                        )));
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = e_tx.send(PlayerEvent::Error(format!(
                                    "Не удалось получить ссылку на трек: {e}"
                                )));
                            }
                        }
                    });
                }
            }
            PlayerCommand::SetLastFmEnabled(enabled) => {
                self.lastfm_enabled = enabled;
                let mut cfg = crate::core::config::load_config();
                cfg.lastfm_enabled = enabled;
                crate::core::config::save_config(&cfg);
                if enabled {
                    self.flush_scrobbles_queue();
                }
                let _ = self
                    .event_tx
                    .send(PlayerEvent::LastFmStatusChanged(if enabled {
                        LastFmTrackState::Idle
                    } else {
                        LastFmTrackState::Disabled
                    }));
            }
            PlayerCommand::SetLastFmSession {
                session_key,
                username,
            } => {
                self.lastfm_session_key = Some(session_key.clone());
                let mut cfg = crate::core::config::load_config();
                cfg.lastfm_session_key = Some(session_key);
                cfg.lastfm_username = Some(username.clone());
                cfg.lastfm_enabled = true;

                if let Some((k, s)) = crate::core::config::get_lastfm_credentials(&cfg) {
                    if cfg.lastfm_api_key.is_none() || cfg.lastfm_api_secret.is_none() {
                        cfg.lastfm_api_key = Some(k.clone());
                        cfg.lastfm_api_secret = Some(s.clone());
                    }
                    if self.lastfm_client.is_none() {
                        self.lastfm_client = Some(crate::core::scrobbler::LastFmClient::new(k, s));
                    }
                }
                crate::core::config::save_config(&cfg);

                self.lastfm_enabled = true;
                self.flush_scrobbles_queue();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                    "Last.fm подключен: @{username}"
                )));
                let _ = self
                    .event_tx
                    .send(PlayerEvent::LastFmStatusChanged(LastFmTrackState::Idle));
            }
            PlayerCommand::LogoutLastFm => {
                self.lastfm_session_key = None;
                self.lastfm_enabled = false;
                let mut cfg = crate::core::config::load_config();
                cfg.lastfm_session_key = None;
                cfg.lastfm_username = None;
                cfg.lastfm_enabled = false;
                crate::core::config::save_config(&cfg);
                crate::core::config::clear_pending_scrobbles();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(
                    "Выход из Last.fm выполнен".to_string(),
                ));
                let _ = self
                    .event_tx
                    .send(PlayerEvent::LastFmStatusChanged(LastFmTrackState::Disabled));
            }
            PlayerCommand::FlushLastFmQueue => {
                self.flush_scrobbles_queue();
            }
            PlayerCommand::StartLastFmAuth => {
                let cfg = crate::core::config::load_config();
                if let Some((api_key, api_secret)) =
                    crate::core::config::get_lastfm_credentials(&cfg)
                {
                    let client = crate::core::scrobbler::LastFmClient::new(api_key, api_secret);
                    let event_tx = self.event_tx.clone();
                    let self_cmd = self.self_cmd_tx.clone();
                    tokio::spawn(async move {
                        match client.get_auth_token().await {
                            Ok(token) => {
                                let auth_url = client.build_auth_url(
                                    &token,
                                    Some("http://127.0.0.1:40123/callback"),
                                );
                                let _ = event_tx.send(PlayerEvent::LastFmAuthStarted {
                                    token: token.clone(),
                                    auth_url: auth_url.clone(),
                                });
                                #[cfg(target_os = "windows")]
                                {
                                    let _ = std::process::Command::new("rundll32")
                                        .args(["url.dll,FileProtocolHandler", &auth_url])
                                        .spawn();
                                }
                                let timeout = Duration::from_secs(120);
                                match crate::core::scrobbler::auth_server::wait_for_auth_callback(
                                    &token, timeout,
                                )
                                .await
                                {
                                    Ok(cb_token) => match client.get_session(&cb_token).await {
                                        Ok((session_key, username)) => {
                                            let _ =
                                                self_cmd.send(PlayerCommand::SetLastFmSession {
                                                    session_key,
                                                    username,
                                                });
                                        }
                                        Err(e) => {
                                            let _ = event_tx.send(PlayerEvent::Error(format!(
                                                "Ошибка получения сессии Last.fm: {e}"
                                            )));
                                        }
                                    },
                                    Err(e) => {
                                        eprintln!("Auth callback listener ended: {e}");
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка получения токена Last.fm: {e}"
                                )));
                            }
                        }
                    });
                } else {
                    let _ = self.event_tx.send(PlayerEvent::Error(
                        "Ключи Last.fm API не найдены в .env или config.json".to_string(),
                    ));
                }
            }
            PlayerCommand::VerifyLastFmToken(token) => {
                let cfg = crate::core::config::load_config();
                if let Some((api_key, api_secret)) =
                    crate::core::config::get_lastfm_credentials(&cfg)
                {
                    let client = crate::core::scrobbler::LastFmClient::new(api_key, api_secret);
                    let event_tx = self.event_tx.clone();
                    let self_cmd = self.self_cmd_tx.clone();
                    tokio::spawn(async move {
                        match client.get_session(&token).await {
                            Ok((session_key, username)) => {
                                let _ = self_cmd.send(PlayerCommand::SetLastFmSession {
                                    session_key,
                                    username,
                                });
                            }
                            Err(e) => {
                                let _ = event_tx.send(PlayerEvent::Error(format!(
                                    "Ошибка подтверждения сессии Last.fm: {e}"
                                )));
                            }
                        }
                    });
                }
            }
        }
    }

    fn broadcast_queue_state(&self) {
        let _ = self.event_tx.send(PlayerEvent::QueueStateUpdated {
            queue: self.queue.iter().cloned().collect(),
            history: self.history.clone(),
            previous_tracks: self.playlist_previous_tracks.clone(),
        });
    }

    fn reset_scrobble_tracker(&mut self, track: &Track) {
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        self.scrobble_tracker = Some(ScrobbleTracker {
            playback_id: self.current_playback_id,
            track: track.clone(),
            started_at_unix: now_unix,
            last_resume_instant: if self.is_playing {
                Some(Instant::now())
            } else {
                None
            },
            accumulated_duration: Duration::ZERO,
            now_playing_sent: false,
            scrobble_sent: false,
        });

        let _ = self
            .event_tx
            .send(PlayerEvent::LastFmStatusChanged(if self.lastfm_enabled {
                LastFmTrackState::Idle
            } else {
                LastFmTrackState::Disabled
            }));
    }

    fn update_scrobble_tracker_tick(&mut self) {
        if !self.lastfm_enabled || self.lastfm_session_key.is_none() {
            return;
        }

        if self.lastfm_client.is_none() {
            let cfg = crate::core::config::load_config();
            if let Some((k, s)) = crate::core::config::get_lastfm_credentials(&cfg) {
                self.lastfm_client = Some(crate::core::scrobbler::LastFmClient::new(k, s));
            } else {
                return;
            }
        }

        let Some(tracker) = self.scrobble_tracker.as_mut() else {
            return;
        };

        if self.is_playing {
            let now = Instant::now();
            if let Some(last_instant) = tracker.last_resume_instant {
                let delta = now.duration_since(last_instant);
                tracker.accumulated_duration += delta;
            }
            tracker.last_resume_instant = Some(now);
        }

        let _playback_id = tracker.playback_id;
        let track = tracker.track.clone();
        let total_duration_secs = (track.duration_ms / 1000) as f32;
        let accumulated_secs = tracker.accumulated_duration.as_secs_f32();

        // 1. Порог Now Playing (3.5 секунды)
        if !tracker.now_playing_sent && accumulated_secs >= 3.5 {
            tracker.now_playing_sent = true;
            if let (Some(client), Some(sk)) = (&self.lastfm_client, &self.lastfm_session_key) {
                let client = client.clone();
                let sk = sk.clone();
                let track_clone = track.clone();
                let event_tx = self.event_tx.clone();
                tokio::spawn(async move {
                    let artist = track_clone.artist_names();
                    let title = &track_clone.title;
                    let album = track_clone.albums.first().map(|a| a.title_or_default());
                    let dur = Some((track_clone.duration_ms / 1000) as u32);
                    match client
                        .update_now_playing(&sk, &artist, title, album.as_deref(), dur)
                        .await
                    {
                        Ok(_) => {
                            let _ = event_tx.send(PlayerEvent::LastFmStatusChanged(
                                LastFmTrackState::NowPlaying,
                            ));
                        }
                        Err(crate::core::scrobbler::ScrobbleError::AuthRevoked { .. }) => {
                            let _ = event_tx.send(PlayerEvent::LastFmStatusChanged(
                                LastFmTrackState::Error("Сессия Last.fm отозвана".to_string()),
                            ));
                        }
                        Err(e) => {
                            eprintln!("Last.fm now playing error: {e}");
                        }
                    }
                });
            }
        }

        // 2. Порог Scrobble (50% длительности или 240 сек, при min длительности >= 30 сек)
        if !tracker.scrobble_sent && total_duration_secs >= 30.0 {
            let scrobble_threshold = (total_duration_secs / 2.0).min(240.0);
            if accumulated_secs >= scrobble_threshold {
                tracker.scrobble_sent = true;
                let started_at = tracker.started_at_unix;
                if let (Some(client), Some(sk)) = (&self.lastfm_client, &self.lastfm_session_key) {
                    let client = client.clone();
                    let sk = sk.clone();
                    let track_clone = track.clone();
                    let event_tx = self.event_tx.clone();
                    let self_cmd = self.self_cmd_tx.clone();
                    let scrobble_item = crate::core::scrobbler::ScrobbleItem {
                        artist: track_clone.artist_names(),
                        track: track_clone.title.clone(),
                        album: track_clone
                            .albums
                            .first()
                            .map(|a| a.title_or_default().to_string()),
                        timestamp: started_at,
                        duration_secs: Some((track_clone.duration_ms / 1000) as u32),
                    };

                    tokio::spawn(async move {
                        match client.scrobble_batch(&sk, &[scrobble_item.clone()]).await {
                            Ok(_) => {
                                let _ = event_tx.send(PlayerEvent::LastFmStatusChanged(
                                    LastFmTrackState::Scrobbled,
                                ));
                                // После успешного скроббла текущего трека триггерим досылку офлайн-очереди
                                let _ = self_cmd.send(PlayerCommand::FlushLastFmQueue);
                            }
                            Err(crate::core::scrobbler::ScrobbleError::AuthRevoked { .. }) => {
                                let _ = event_tx.send(PlayerEvent::LastFmStatusChanged(
                                    LastFmTrackState::Error("Сессия Last.fm отозвана".to_string()),
                                ));
                            }
                            Err(e) => {
                                eprintln!("Last.fm scrobble failed (saving to queue): {e}");
                                crate::core::config::save_failed_scrobble(scrobble_item);
                            }
                        }
                    });
                }
            }
        }
    }

    fn flush_scrobbles_queue(&mut self) {
        if !self.lastfm_enabled || self.lastfm_client.is_none() || self.lastfm_session_key.is_none()
        {
            return;
        }
        let pending = crate::core::config::load_pending_scrobbles();
        if pending.is_empty() {
            return;
        }
        let client = self.lastfm_client.clone().unwrap();
        let sk = self.lastfm_session_key.clone().unwrap();
        tokio::spawn(async move {
            match client.scrobble_batch(&sk, &pending).await {
                Ok(count) => {
                    crate::core::config::remove_scrobbled_items(count);
                }
                Err(e) => {
                    eprintln!("Failed to flush offline scrobbles queue: {e}");
                }
            }
        });
    }

    fn save_current_config_state(&self) {
        let pl_tracks = if !self.current_playlist_tracks.is_empty() {
            Some(self.current_playlist_tracks.as_slice())
        } else {
            None
        };
        crate::core::config::save_last_track_state(
            self.current_track.as_ref(),
            self.played_seconds,
            pl_tracks,
        );
    }

    fn cache_track_bytes(&mut self, track_id: String, bytes: Vec<u8>) {
        if let Some(pos) = self.track_cache.iter().position(|(id, _)| id == &track_id) {
            self.track_cache.remove(pos);
        }
        if self.track_cache.len() >= 6 {
            self.track_cache.pop_front();
        }
        self.track_cache.push_back((track_id, bytes));
    }

    fn get_cached_track_bytes(&mut self, track_id: &str) -> Option<Vec<u8>> {
        if let Some(pos) = self.track_cache.iter().position(|(id, _)| id == track_id) {
            let entry = self.track_cache.remove(pos)?;
            let bytes = entry.1.clone();
            self.track_cache.push_back(entry);
            Some(bytes)
        } else {
            None
        }
    }

    async fn fetch_wave_batch(&mut self) {
        let Some(api) = &self.api_client else {
            let _ = self.event_tx.send(PlayerEvent::Error(
                "OAuth токен не настроен. Запустите: yamusic-desktop --auth-url".to_string(),
            ));
            return;
        };

        let station_id = self.current_station.station_id();
        let station_title = self.current_station.display_title();

        let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
            "Подбор треков «{station_title}»..."
        )));

        let wave_req = api.get_station_tracks(&station_id, self.last_track_id.as_deref());
        match tokio::time::timeout(Duration::from_secs(5), wave_req).await {
            Ok(Ok(wave)) => {
                self.current_batch_id = wave.batch_id;
                for item in wave.sequence {
                    if let Some(track) = item.track {
                        self.queue.push_back(track);
                    }
                }
                self.broadcast_queue_state();
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                    "В очереди «{station_title}»: {} треков",
                    self.queue.len()
                )));
            }
            Ok(Err(e)) => {
                let _ = self.event_tx.send(PlayerEvent::Error(format!(
                    "Ошибка получения рекомендаций: {e}"
                )));
            }
            Err(_) => {
                let _ = self.event_tx.send(PlayerEvent::Error(
                    "Таймаут подключения к Яндекс Музыке (сеть задержала ответ)".to_string(),
                ));
            }
        }
    }

    async fn play_next_in_queue(&mut self) {
        if self.queue.is_empty() {
            if self.playback_mode == PlaybackMode::Wave {
                self.fetch_wave_batch().await;
            } else if self.repeat_mode == RepeatMode::All
                && !self.current_playlist_tracks.is_empty()
            {
                let mut tracks = self.current_playlist_tracks.clone();
                if self.is_shuffle {
                    shuffle_tracks(&mut tracks);
                }
                self.queue = tracks.into();
                self.playlist_previous_tracks.clear();
                self.broadcast_queue_state();
            } else {
                self.is_playing = false;
                self.current_position = self.current_duration;
                self.publish_smtc_playback();
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: false });
                let _ = self.event_tx.send(PlayerEvent::StatusChanged(
                    "Конец очереди воспроизведения".to_string(),
                ));
                return;
            }
        }

        let Some(track) = self.queue.pop_front() else {
            let _ = self
                .event_tx
                .send(PlayerEvent::Error("Очередь треков пуста".to_string()));
            return;
        };

        if self.playback_mode == PlaybackMode::Collection {
            if let Some(cur) = self.current_track.clone() {
                self.playlist_previous_tracks.push(cur);
            }
        }

        self.play_track_directly(track).await;

        // Предварительная фоновая подгрузка при истощении очереди только в режиме Моей Волны
        if self.playback_mode == PlaybackMode::Wave && self.queue.len() <= 2 {
            self.fetch_wave_batch().await;
        }
    }

    async fn play_track_directly(&mut self, track: Track) {
        if let Some(buf) = self.active_stream_buffer.take() {
            buf.abort();
        }
        if let Some(abort) = self.active_download_abort.take() {
            abort.abort();
        }

        self.current_playback_id = self.current_playback_id.wrapping_add(1);
        let p_id = self.current_playback_id;

        let track_id = track.id_string();
        self.last_track_id = Some(track_id.clone());

        if let Some(prev) = self.current_track.replace(track.clone()) {
            if prev.id_string() != track_id {
                self.history.push(prev);
                if self.history.len() > 100 {
                    self.history.remove(0);
                }
            }
        }
        self.broadcast_queue_state();
        self.played_seconds = 0.0;
        self.pending_seek_on_start = None;
        self.reset_scrobble_tracker(&track);

        let dur = if track.duration_ms > 0 {
            Duration::from_millis(track.duration_ms)
        } else {
            Duration::from_secs(180)
        };
        self.current_duration = dur;
        self.current_position = Duration::ZERO;

        // 1. Мгновенно обновляем UI (0 мс отклик при клике)
        let _ = self.event_tx.send(PlayerEvent::TrackStarted {
            track: track.clone(),
            duration: dur,
        });
        crate::core::smtc::publish_track(&self.smtc, &track, dur);
        self.publish_tray();

        // 2. МГНОВЕННЫЙ СТАРТ ИЗ КЭША: если трек уже в RAM-кэше (предзагружен или из истории) — 0 мс!
        if let Some(bytes) = self.get_cached_track_bytes(&track_id) {
            let _ = self.audio_cmd_tx.send(AudioCommand::PlayBytes {
                data: bytes,
                title: track.title.clone(),
                artist: track.artist_names(),
                duration: Some(dur),
                playback_id: p_id,
            });

            let _ = self.event_tx.send(PlayerEvent::StatusChanged(format!(
                "Играет (0мс): {} — {}",
                track.title,
                track.artist_names()
            )));

            if let Some(api) = self.api_client.clone() {
                let batch_id = self.current_batch_id.clone();
                let station_id = self.current_station.station_id();
                let t_id = track_id.clone();
                tokio::spawn(async move {
                    let fb = FeedbackEvent::TrackStarted {
                        timestamp: current_iso_timestamp(),
                        track_id: &t_id,
                        batch_id: &batch_id,
                    };
                    let _ = api.send_station_feedback(&station_id, &fb).await;
                });
            }

            // Сразу запускаем предзагрузку СЛЕДУЮЩЕГО трека в очереди
            self.trigger_preload_next();
            return;
        }

        // 3. ПРОМАХ КЭША:
        // Мгновенно останавливаем старый звук, отменяем фоновую предзагрузку
        // и сбрасываем предыдущий активный стрим
        let _ = self.audio_cmd_tx.send(AudioCommand::StopImmediate);
        if let Some(buf) = self.active_stream_buffer.take() {
            buf.abort();
        }
        if let Some(abort) = self.preload_abort.take() {
            abort.abort();
        }

        let Some(api) = self.api_client.clone() else {
            return;
        };
        let audio_tx = self.audio_cmd_tx.clone();
        let event_tx = self.event_tx.clone();
        let self_cmd_tx = self.self_cmd_tx.clone();
        let batch_id = self.current_batch_id.clone();
        let station_id = self.current_station.station_id();
        let track_for_bg = track.clone();

        let stream_buffer = ProgressiveStreamBuffer::new();
        self.active_stream_buffer = Some(stream_buffer.clone());
        let buf_for_bg = stream_buffer.clone();

        let handle = tokio::spawn(async move {
            let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                "Буферизация: {} — {}",
                track_for_bg.title,
                track_for_bg.artist_names()
            )));

            match api.get_stream_url(&track_id).await {
                Ok(stream_url) => {
                    let bg_buf = buf_for_bg.clone();
                    let api_stream = api.clone();
                    let s_url = stream_url.clone();
                    let t_id = track_id.clone();
                    let s_cmd_tx = self_cmd_tx.clone();
                    let e_tx = event_tx.clone();

                    // Фоновый таск для непрерывной заливки чанков в поток
                    let download_task = tokio::spawn(async move {
                        if let Err(e) = api_stream
                            .stream_track_into_buffer(&s_url, bg_buf.clone())
                            .await
                        {
                            if !bg_buf.is_aborted() {
                                let _ =
                                    e_tx.send(PlayerEvent::Error(format!("Ошибка потока: {e}")));
                            }
                        } else if !bg_buf.is_aborted() {
                            // Трек полностью скачан в память: кэшируем и запускаем pre-buffering
                            if let Ok(lock) = bg_buf.state.lock() {
                                if lock.is_finished {
                                    let _ = s_cmd_tx.send(PlayerCommand::InternalPreloaded {
                                        track_id: t_id,
                                        bytes: lock.data.clone(),
                                    });
                                }
                            }
                        }
                    });

                    // Ждем набора стартового чанка (~256 КБ или окончания короткого трека), чтобы мгновенно начать играть!
                    let start_wait = std::time::Instant::now();
                    const MIN_START_BYTES: usize = 256 * 1024;
                    while !buf_for_bg.is_aborted() {
                        let cur_len = buf_for_bg.current_len();
                        let is_finished = buf_for_bg
                            .state
                            .lock()
                            .map(|s| s.is_finished)
                            .unwrap_or(false);
                        if cur_len >= MIN_START_BYTES || is_finished {
                            break;
                        }
                        if start_wait.elapsed() > Duration::from_secs(10) {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }

                    if buf_for_bg.is_aborted() {
                        download_task.abort();
                        return;
                    }

                    // МГНОВЕННЫЙ СТАРТ ВОСПРОИЗВЕДЕНИЯ через ProgressiveStreamReader
                    let reader = buf_for_bg.reader();
                    let _ = audio_tx.send(AudioCommand::PlayStream {
                        reader,
                        title: track_for_bg.title.clone(),
                        artist: track_for_bg.artist_names(),
                        duration: Some(dur),
                        playback_id: p_id,
                    });

                    let _ = event_tx.send(PlayerEvent::StatusChanged(format!(
                        "Играет: {} — {}",
                        track_for_bg.title,
                        track_for_bg.artist_names()
                    )));

                    let fb = FeedbackEvent::TrackStarted {
                        timestamp: current_iso_timestamp(),
                        track_id: &track_id,
                        batch_id: &batch_id,
                    };
                    let _ = api.send_station_feedback(&station_id, &fb).await;
                }
                Err(e) => {
                    let _ = event_tx.send(PlayerEvent::Error(format!(
                        "Ошибка получения ссылки на трек: {e}"
                    )));
                }
            }
        });

        self.active_download_abort = Some(handle.abort_handle());
    }

    /// Упреждающая фоновая предзагрузка следующего трека в очереди в оперативную память
    fn trigger_preload_next(&mut self) {
        let Some(next_track) = self.queue.front().cloned() else {
            return;
        };
        let next_track_id = next_track.id_string();

        if self.track_cache.iter().any(|(id, _)| id == &next_track_id) {
            return;
        }

        if let Some(abort) = self.preload_abort.take() {
            abort.abort();
        }

        let Some(api) = self.api_client.clone() else {
            return;
        };
        let cmd_tx = self.self_cmd_tx.clone();

        let handle = tokio::spawn(async move {
            if let Ok(stream_url) = api.get_stream_url(&next_track_id).await {
                if let Ok(bytes) = api.download_track_bytes(&stream_url).await {
                    let _ = cmd_tx.send(PlayerCommand::InternalPreloaded {
                        track_id: next_track_id,
                        bytes,
                    });
                }
            }
        });

        self.preload_abort = Some(handle.abort_handle());
    }

    async fn skip_track(&mut self) {
        if let Some(current) = &self.current_track {
            if let Some(api) = &self.api_client {
                let track_id = current.id_string();
                let batch_id = self.current_batch_id.clone();
                let station_id = self.current_station.station_id();
                let played = self.played_seconds;
                let api_clone = api.clone();
                tokio::spawn(async move {
                    let fb = FeedbackEvent::Skip {
                        timestamp: current_iso_timestamp(),
                        track_id: &track_id,
                        batch_id: &batch_id,
                        total_played_seconds: played,
                    };
                    let _ = api_clone.send_station_feedback(&station_id, &fb).await;
                });
            }
        }
        self.play_next_in_queue().await;
    }

    async fn restart_or_prev_track(&mut self) {
        if self.played_seconds > 4.0 {
            // Если трек играет дольше 4 секунд — мгновенно перематываем его в 0:00 без перезагрузки
            if self.is_playing {
                self.played_seconds = 0.0;
                let _ = self.audio_cmd_tx.send(AudioCommand::Seek(Duration::ZERO));
            } else if let Some(current) = self.current_track.clone() {
                self.play_track_directly(current).await;
            }
        } else if !self.playlist_previous_tracks.is_empty() {
            // 1. В режиме списка/плейлиста: воспроизводим трек выше по списку!
            let prev = self.playlist_previous_tracks.pop().unwrap();
            if let Some(cur) = self.current_track.take() {
                self.queue.push_front(cur);
            }
            self.play_track_directly(prev).await;
        } else if self.playback_mode == PlaybackMode::Collection {
            // В режиме коллекции: если предыдущих треков в плейлисте нет — просто рестарт текущего в 0:00
            if self.is_playing {
                self.played_seconds = 0.0;
                let _ = self.audio_cmd_tx.send(AudioCommand::Seek(Duration::ZERO));
            } else if let Some(current) = self.current_track.clone() {
                self.play_track_directly(current).await;
            }
        } else if let Some(prev) = self.history.pop() {
            // 2. В режиме радио/волны: возвращаем трек из истории воспроизведения
            if let Some(cur) = self.current_track.take() {
                self.queue.push_front(cur);
            }
            self.queue.push_front(prev);
            self.play_next_in_queue().await;
        } else if let Some(current) = self.current_track.clone() {
            // Если треков перед текущим нет — просто рестарт
            if self.is_playing {
                self.played_seconds = 0.0;
                let _ = self.audio_cmd_tx.send(AudioCommand::Seek(Duration::ZERO));
            } else {
                self.play_track_directly(current).await;
            }
        }
    }

    async fn handle_audio_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::PlaybackStarted { .. } => {
                self.is_playing = true;
                self.publish_smtc_playback();
                self.maybe_notify();
                if let Some(tr) = self.scrobble_tracker.as_mut() {
                    tr.last_resume_instant = Some(Instant::now());
                }
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: true });
                if let Some(seek_pos) = self.pending_seek_on_start.take() {
                    let _ = self.audio_cmd_tx.send(AudioCommand::Seek(seek_pos));
                }
                self.save_current_config_state();
            }
            AudioEvent::PlaybackPaused => {
                self.is_playing = false;
                self.publish_smtc_playback();
                if let Some(tr) = self.scrobble_tracker.as_mut() {
                    if let Some(last) = tr.last_resume_instant.take() {
                        tr.accumulated_duration += last.elapsed();
                    }
                }
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: false });
                self.save_current_config_state();
            }
            AudioEvent::PlaybackResumed => {
                self.is_playing = true;
                self.publish_smtc_playback();
                if let Some(tr) = self.scrobble_tracker.as_mut() {
                    tr.last_resume_instant = Some(Instant::now());
                }
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: true });
                self.save_current_config_state();
            }
            AudioEvent::PlaybackEnded { playback_id } => {
                // Защита от гонок и устаревших событий: если трек уже был переключен пользователем,
                // игнорируем событие завершения старого трека
                if playback_id != self.current_playback_id {
                    return;
                }

                self.is_playing = false;
                self.current_position = self.current_duration;
                self.publish_smtc_playback();
                let _ = self
                    .event_tx
                    .send(PlayerEvent::PlaybackStateChanged { is_playing: false });
                // Гарантированная финальная проверка скробблинга при естественном окончании трека
                self.update_scrobble_tracker_tick();

                if let Some(current) = &self.current_track {
                    if let Some(api) = &self.api_client {
                        let track_id = current.id_string();
                        let batch_id = self.current_batch_id.clone();
                        let station_id = self.current_station.station_id();
                        let played = self.played_seconds;
                        let api_clone = api.clone();
                        tokio::spawn(async move {
                            let fb = FeedbackEvent::TrackFinished {
                                timestamp: current_iso_timestamp(),
                                track_id: &track_id,
                                batch_id: &batch_id,
                                total_played_seconds: played,
                            };
                            let _ = api_clone.send_station_feedback(&station_id, &fb).await;
                        });
                    }
                }

                if self.repeat_mode == RepeatMode::One {
                    if let Some(current) = self.current_track.clone() {
                        self.play_track_directly(current).await;
                        return;
                    }
                }

                self.play_next_in_queue().await;
            }
            AudioEvent::PositionUpdated(pos) => {
                self.played_seconds = pos.as_secs_f64();
                self.current_position = pos;
                self.update_scrobble_tracker_tick();
                let _ = self.event_tx.send(PlayerEvent::PositionUpdated(pos));
                crate::core::smtc::publish_position(&self.smtc, self.is_playing, pos);

                let should_save = match self.last_config_save_time {
                    Some(last) => last.elapsed() >= Duration::from_secs(5),
                    None => true,
                };
                if should_save {
                    self.last_config_save_time = Some(Instant::now());
                    self.save_current_config_state();
                }
            }
            AudioEvent::VolumeChanged(v) => {
                self.volume = v;
                let _ = self.event_tx.send(PlayerEvent::VolumeChanged(v));
                // Публиковать в MPRIS здесь нельзя: воркер эхом отвечает на каждый
                // AudioCommand::SetVolume, и устаревшее эхо вернуло бы старое значение.
                // Единственный писатель — командный путь SetVolume/AdjustVolume.
            }
            AudioEvent::DeviceChanged(dev) => {
                let _ = self
                    .event_tx
                    .send(PlayerEvent::StatusChanged(format!("Аудиовывод: {dev}")));
            }
            AudioEvent::Error(err) => {
                let _ = self.event_tx.send(PlayerEvent::Error(err));
            }
        }
    }
}

fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u8;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

pub fn current_iso_timestamp() -> String {
    let now = std::time::SystemTime::now();
    let duration = now
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = duration.as_secs();
    let days = secs / 86400;
    let rem_secs = secs % 86400;
    let hours = rem_secs / 3600;
    let minutes = (rem_secs % 3600) / 60;
    let seconds = rem_secs % 60;
    let (year, month, day) = civil_from_days(days as i64);
    format!("{year:04}-{month:02}-{day:02}T{hours:02}:{minutes:02}:{seconds:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::api::models::Track;
    use std::path::PathBuf;

    fn make_test_track(id: u64, title: &str) -> Track {
        Track {
            id: id.into(),
            title: title.to_string(),
            duration_ms: 180000,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn test_queue_enqueue_and_remove() {
        let (audio_tx, _) = std::sync::mpsc::channel();
        let (_audio_ev_tx, audio_ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut event_rx) = PlayerService::spawn(
            None,
            audio_tx,
            audio_ev_rx,
            0.5,
            Default::default(),
            Default::default(),
            Default::default(),
        );

        let t1 = make_test_track(1, "Трек 1");
        let t2 = make_test_track(2, "Трек 2");
        let t3 = make_test_track(3, "Трек 3");

        // Добавляем трек в конец очереди
        let _ = cmd_tx.send(PlayerCommand::EnqueueLast(t1.clone()));
        // Добавляем трек следующим
        let _ = cmd_tx.send(PlayerCommand::EnqueueNext(t2.clone()));
        let _ = cmd_tx.send(PlayerCommand::EnqueueLast(t3.clone()));

        // Ждем событие QueueStateUpdated
        let mut final_queue = Vec::new();
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
        {
            if let PlayerEvent::QueueStateUpdated { queue, .. } = event {
                final_queue = queue;
                if final_queue.len() == 3 {
                    break;
                }
            }
        }
        assert_eq!(final_queue.len(), 3);
        assert_eq!(final_queue[0].title, "Трек 2"); // EnqueueNext поставил в начало
        assert_eq!(final_queue[1].title, "Трек 1");
        assert_eq!(final_queue[2].title, "Трек 3");

        // Удаляем средний трек (индекс 1)
        let _ = cmd_tx.send(PlayerCommand::RemoveFromQueue(1));
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
        {
            if let PlayerEvent::QueueStateUpdated { queue, .. } = event {
                if queue.len() == 2 {
                    assert_eq!(queue[0].title, "Трек 2");
                    assert_eq!(queue[1].title, "Трек 3");
                    break;
                }
            }
        }

        // Очищаем очередь
        let _ = cmd_tx.send(PlayerCommand::ClearQueue);
        while let Ok(Some(event)) =
            tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
        {
            if let PlayerEvent::QueueStateUpdated { queue, .. } = event {
                if queue.is_empty() {
                    break;
                }
            }
        }
    }

    #[test]
    fn test_normalize_auth_token() {
        assert_eq!(
            normalize_auth_token("  y0__test_token\n"),
            Some("y0__test_token".to_string())
        );
        assert_eq!(normalize_auth_token("   \n\t"), None);
        assert_eq!(normalize_auth_token(""), None);
    }

    #[test]
    fn test_should_save_volume_interval() {
        let now = Instant::now();
        assert!(should_save_volume(None, now));
        assert!(!should_save_volume(
            Some(now - Duration::from_millis(499)),
            now
        ));
        assert!(should_save_volume(
            Some(now - Duration::from_millis(500)),
            now
        ));
    }

    #[test]
    fn test_seek_target_clamps_to_track_bounds() {
        let duration = Duration::from_secs(100);
        assert_eq!(
            seek_target(Duration::from_secs(10), duration, 10.0),
            Duration::from_secs(20)
        );
        assert_eq!(
            seek_target(Duration::from_secs(5), duration, -10.0),
            Duration::ZERO
        );
        assert_eq!(
            seek_target(Duration::from_secs(95), duration, 10.0),
            duration
        );
        assert_eq!(
            seek_target(Duration::from_secs(10), Duration::ZERO, 10.0),
            Duration::ZERO
        );
    }

    #[test]
    fn test_clamp_position_keeps_position_without_duration() {
        let pos = Duration::from_secs(42);
        assert_eq!(clamp_position(pos, Duration::ZERO), pos);
        assert_eq!(
            clamp_position(pos, Duration::from_secs(30)),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn test_repeat_mode_cycling() {
        let mode = RepeatMode::Off;
        assert_eq!(mode.next(), RepeatMode::All);
        assert_eq!(mode.next().next(), RepeatMode::One);
        assert_eq!(mode.next().next().next(), RepeatMode::Off);
        assert_eq!(RepeatMode::Off.icon(), "🔁");
        assert_eq!(RepeatMode::All.icon(), "🔁");
        assert_eq!(RepeatMode::One.icon(), "🔂");
    }

    #[test]
    fn test_shuffle_tracks_permutation() {
        let mut tracks = Vec::new();
        for i in 0..20 {
            tracks.push(Track {
                id: serde_json::Value::from(i),
                title: format!("Трек {i}"),
                duration_ms: 180000,
                ..Default::default()
            });
        }
        let original_ids: Vec<String> = tracks.iter().map(|t| t.id_string()).collect();
        shuffle_tracks(&mut tracks);
        assert_eq!(tracks.len(), 20);
        let shuffled_ids: Vec<String> = tracks.iter().map(|t| t.id_string()).collect();
        // Все 20 треков должны остаться, но порядок должен измениться
        assert_eq!(
            shuffled_ids
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            20
        );
        assert_ne!(original_ids, shuffled_ids);
    }

    #[tokio::test]
    async fn test_playlist_bidirectional_navigation() {
        let (audio_tx, _audio_rx) = std::sync::mpsc::channel();
        let (_event_tx, audio_event_rx) = unbounded_channel();
        let (cmd_tx, mut event_rx) = PlayerService::spawn(
            None,
            audio_tx,
            audio_event_rx,
            0.5,
            Default::default(),
            Default::default(),
            Default::default(),
        );

        let tracks = vec![
            make_test_track(0, "Track 0"),
            make_test_track(1, "Track 1"),
            make_test_track(2, "Track 2"),
            make_test_track(3, "Track 3"),
            make_test_track(4, "Track 4"),
        ];

        // Запускаем воспроизведение со 2-го трека (индекс 1)
        let _ = cmd_tx.send(PlayerCommand::PlayTrackList {
            tracks: tracks.clone(),
            start_index: 1,
        });

        // Ждем старта Track 1 и состояния очереди
        loop {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
            {
                if let PlayerEvent::QueueStateUpdated {
                    queue,
                    previous_tracks,
                    ..
                } = ev
                {
                    if queue.len() == 3 && previous_tracks.len() == 1 {
                        assert_eq!(previous_tracks[0].title, "Track 0");
                        assert_eq!(queue[0].title, "Track 2");
                        assert_eq!(queue[1].title, "Track 3");
                        assert_eq!(queue[2].title, "Track 4");
                        break;
                    }
                }
            }
        }

        // Переходим вперед (NextTrack -> Track 2)
        let _ = cmd_tx.send(PlayerCommand::NextTrack);
        loop {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
            {
                if let PlayerEvent::QueueStateUpdated {
                    queue,
                    previous_tracks,
                    ..
                } = ev
                {
                    if queue.len() == 2 && previous_tracks.len() == 2 {
                        assert_eq!(previous_tracks[0].title, "Track 0");
                        assert_eq!(previous_tracks[1].title, "Track 1");
                        assert_eq!(queue[0].title, "Track 3");
                        assert_eq!(queue[1].title, "Track 4");
                        break;
                    }
                }
            }
        }

        // Переходим еще раз вперед (NextTrack -> Track 3)
        let _ = cmd_tx.send(PlayerCommand::NextTrack);
        loop {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
            {
                if let PlayerEvent::QueueStateUpdated {
                    queue,
                    previous_tracks,
                    ..
                } = ev
                {
                    if queue.len() == 1 && previous_tracks.len() == 3 {
                        assert_eq!(previous_tracks[0].title, "Track 0");
                        assert_eq!(previous_tracks[1].title, "Track 1");
                        assert_eq!(previous_tracks[2].title, "Track 2");
                        assert_eq!(queue[0].title, "Track 4");
                        break;
                    }
                }
            }
        }

        // Переходим назад (PreviousTrack -> Track 2)
        let _ = cmd_tx.send(PlayerCommand::PreviousTrack);
        loop {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
            {
                if let PlayerEvent::QueueStateUpdated {
                    queue,
                    previous_tracks,
                    ..
                } = ev
                {
                    if queue.len() == 2 && previous_tracks.len() == 2 {
                        assert_eq!(previous_tracks[0].title, "Track 0");
                        assert_eq!(previous_tracks[1].title, "Track 1");
                        assert_eq!(queue[0].title, "Track 3");
                        assert_eq!(queue[1].title, "Track 4");
                        break;
                    }
                }
            }
        }

        // Переходим еще раз назад (PreviousTrack -> Track 1)
        let _ = cmd_tx.send(PlayerCommand::PreviousTrack);
        loop {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), event_rx.recv()).await
            {
                if let PlayerEvent::QueueStateUpdated {
                    queue,
                    previous_tracks,
                    ..
                } = ev
                {
                    if queue.len() == 3 && previous_tracks.len() == 1 {
                        assert_eq!(previous_tracks[0].title, "Track 0");
                        assert_eq!(queue[0].title, "Track 2");
                        assert_eq!(queue[1].title, "Track 3");
                        assert_eq!(queue[2].title, "Track 4");
                        break;
                    }
                }
            }
        }
    }

    // ---- Сохранение альбомов («Мои альбомы») ------------------------------

    /// Временный каталог, удаляемый при выходе из scope (включая панику).
    struct TempDir(PathBuf);

    impl std::ops::Deref for TempDir {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Сериализует тесты, которые меняют `$XDG_CONFIG_HOME`: переменная
    /// процессная, и два теста не могут ставить её на разные каталоги одномоментно.
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Переключает `$XDG_CONFIG_HOME` на временный каталог на время теста и
    /// восстанавливает прежнее значение при освобождении: тесты не пишут в
    /// реальный каталог приложения (`liked_album_ids.json`, `config.json`, ...).
    /// Держит `ENV_LOCK` на всё время теста, чтобы не пересекался с другими.
    struct IsolatedAppDir {
        guard: std::sync::MutexGuard<'static, ()>,
        dir: TempDir,
        prev: Option<String>,
    }

    impl IsolatedAppDir {
        fn new(name: &str) -> Self {
            let guard = ENV_LOCK.lock().unwrap();
            let dir = TempDir(std::env::temp_dir().join(format!("{name}-{}", std::process::id())));
            let prev = std::env::var("XDG_CONFIG_HOME").ok();
            std::env::set_var("XDG_CONFIG_HOME", &dir.0);
            Self { guard, dir, prev }
        }
    }

    impl Drop for IsolatedAppDir {
        fn drop(&mut self) {
            match self.prev.clone() {
                Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            // каталог удалится через Drop для TempDir; `guard` освободит блокировку
        }
    }

    fn make_test_album(id: u64) -> Album {
        Album {
            id: serde_json::json!(id),
            title: Some(format!("Тестовый альбом {}", id)),
            album_type: None,
            version: None,
            year: None,
            release_date: None,
            cover_uri: None,
            og_image: None,
            genre: None,
            track_count: 0,
            likes_count: None,
            artists: Vec::new(),
            volumes: Vec::new(),
        }
    }

    /// Оптимистичный toggle без API: флип состояния + запись в диск-кэш,
    /// без сети. Повторный клик возвращает состояние обратно.
    #[tokio::test]
    async fn test_toggle_album_like_optimistic_without_api() {
        let _isolated = IsolatedAppDir::new("yamusic-album-opt");
        let album = make_test_album(12345);
        let album_id = album.id_string();

        let (audio_tx, _) = std::sync::mpsc::channel();
        let (_audio_ev_tx, audio_ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut event_rx) = PlayerService::spawn(
            None,
            audio_tx,
            audio_ev_rx,
            0.5,
            Default::default(),
            Default::default(),
            Default::default(),
        );

        // Сохранить альбом → оптимистичный flip в true + запись в кэш
        let _ = cmd_tx.send(PlayerCommand::ToggleAlbumLike(album.clone()));
        let mut saw_add = false;
        for _ in 0..100 {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(100), event_rx.recv()).await
            {
                if let PlayerEvent::AlbumLikeChanged { is_liked, .. } = ev {
                    if is_liked {
                        saw_add = true;
                        break;
                    }
                }
            }
        }
        assert!(saw_add, "ожидалось AlbumLikeChanged (is_liked: true)");
        let cached = crate::core::config::load_cached_liked_album_ids();
        assert_eq!(cached, Some(vec![album_id.clone()]));

        // Снять альбом → flip в false + очищение кэша
        let _ = cmd_tx.send(PlayerCommand::ToggleAlbumLike(album.clone()));
        let mut saw_remove = false;
        for _ in 0..100 {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(100), event_rx.recv()).await
            {
                if let PlayerEvent::AlbumLikeChanged { is_liked, .. } = ev {
                    if !is_liked {
                        saw_remove = true;
                        break;
                    }
                }
            }
        }
        assert!(saw_remove, "ожидалось AlbumLikeChanged (is_liked: false)");
        let cached = crate::core::config::load_cached_liked_album_ids();
        assert_eq!(cached, Some(Vec::new()));
    }

    /// Откат (`InternalAlbumLikeRollback`) возвращает состояние к значению до
    /// оптимистичного флипа и пишет результат в кэш. Команду отправляем вручную —
    /// она же ушла бы из фоновой задачи `ToggleAlbumLike` при ошибке API (в т.ч.
    /// сбое `get_account_status`). Сервис создаём без API-клиента: стартовая
    /// проверка токена при фейковом токене шлёт `InvalidateAuth` и поднимает
    /// `auth_epoch`, что отбрасывало бы откат — в реальном приложении этот гонки
    /// нет, т.к. клик по сердцу доступен только после успешной авторизации.
    #[tokio::test]
    async fn test_toggle_album_like_rollback_restores_state() {
        let _isolated = IsolatedAppDir::new("yamusic-album-rollback");
        let album = make_test_album(67890);

        let (audio_tx, _) = std::sync::mpsc::channel();
        let (_audio_ev_tx, audio_ev_rx) = tokio::sync::mpsc::unbounded_channel();
        let (cmd_tx, mut event_rx) = PlayerService::spawn(
            None,
            audio_tx,
            audio_ev_rx,
            0.5,
            Default::default(),
            Default::default(),
            Default::default(),
        );

        // Сохранить альбом (до клика не был лайкнут, was_liked=false) → в множество.
        let _ = cmd_tx.send(PlayerCommand::ToggleAlbumLike(album.clone()));
        let mut saw_add = false;
        for _ in 0..100 {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(100), event_rx.recv()).await
            {
                if let PlayerEvent::AlbumLikeChanged { is_liked, .. } = ev {
                    if is_liked {
                        saw_add = true;
                        break;
                    }
                }
            }
        }
        assert!(saw_add, "ожидалось AlbumLikeChanged (is_liked: true)");

        // Симулируем сбой API: сервис шлёт откат с was_liked=false и текущим epoch.
        let _ = cmd_tx.send(PlayerCommand::InternalAlbumLikeRollback {
            album: album.clone(),
            was_liked: false,
            epoch: 0,
        });

        let mut saw_rollback = false;
        for _ in 0..100 {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(100), event_rx.recv()).await
            {
                if let PlayerEvent::AlbumLikeChanged { is_liked, .. } = ev {
                    if !is_liked {
                        saw_rollback = true;
                        break;
                    }
                }
            }
        }
        assert!(
            saw_rollback,
            "ожидалось откат AlbumLikeChanged (is_liked: false)"
        );

        // Множество и кэш возвращены к пустому состоянию: альбом до клика не лайкался.
        let cached = crate::core::config::load_cached_liked_album_ids();
        assert_eq!(cached, Some(Vec::new()));
    }
}
