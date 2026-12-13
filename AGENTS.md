# YaMusic — правила для агентов

## Стек
- Язык: Rust 2021 (Cargo Workspace: `hud`, `desktop`) — [`Cargo.toml`](Cargo.toml)
- Рантайм: Кроссплатформенный (Windows 10/11 x64 + Linux x86_64 Wayland/X11)
  - Windows: WinRT SMTC + WASAPI
  - Linux: Wayland/X11 (`eframe/glow`) + PipeWire/ALSA (`rodio`) + MPRIS D-Bus (`souvlaki` + `use_zbus`)
- Ключевые зависимости: `eframe` (v0.29, egui), `rodio` (v0.20 + `symphonia`), `reqwest` (v0.12, `rustls-tls`), `tokio` (v1.40), `image` (v0.25), `souvlaki` (v0.8.3)

## Команды
- Сборка всего воркспейса: `cargo build --workspace` (на Linux по умолчанию собирает `desktop` через `default-members`)
- Проверка типов / линт: `cargo check --workspace`
- Тесты: `cargo test --workspace`
- Запуск нативного десктопного плеера: `cargo run -p yamusic-desktop`
- Запуск автономного SMTC-виджета (Windows-only): `cargo run -p yamusic-hud`

## Структура
- `desktop/src/core/api/` — клиент API Яндекс Музыки (Моя Волна, «Мне нравится», пользовательские плейлисты, лайки, MD5-подпись аудиопотока)
- `desktop/src/core/audio/` — аудиодвижок `rodio` (WASAPI на Windows / PipeWire на Linux) и сервис `PlayerService` (упреждающий pre-buffering треков, режимы `Wave` / `Collection`, seek)
- `desktop/src/core/auth/` — извлечение токена из LevelDB и хранилище токена (%APPDATA% на Windows, `~/.config/` на Linux)
- `desktop/src/core/smtc/` — аппаратные медиаконтролы (Windows SMTC / Linux MPRIS через D-Bus)
- `desktop/src/core/scrobbler/` — интеграция с Last.fm API (Web Auth 2.0, локальный callback-сервер на 127.0.0.1:40123, Now Playing, скробблинг, офлайн-буфер)
- `desktop/src/core/config.rs` — персистентная конфигурация (`config.json`)
- `desktop/src/core/alloc.rs` — память на Linux: `mallopt(M_ARENA_MAX)` и периодический `malloc_trim(0)` в фоновом потоке (инварианты — `SYSTEM_INVARIANTS.md` §31)
- `desktop/src/ui/` — гибридный GUI на `eframe`: полноценное окно плеера (`WindowMode::Full`) + бесшовный режим прозрачного Always-On-Top мини-плеера (`WindowMode::Hud`, кнопка `🗗 HUD` / `F11`), асинхронный `ImageCache`
- `hud/src/` — автономный WinRT SMTC оверлей под Windows для управления внешними плеерами
- `.context/` — локальные отчёты ревью и верификации (gitignored; в репозиторий не входят)

## Правила проекта
- Никаких прав Администратора: приложения работают в обычном User Context.
- Никаких внешних C/OpenSSL зависимостей: сеть работает через `rustls-tls`, декодирование через pure-Rust `symphonia`.
- Потокобезопасность и 60 FPS: сетевой ввод-вывод, декодирование аудио и распаковка обложек изолированы от UI-потока `eframe`; списки треков рендерятся строго через виртуализацию `show_rows`.
- Клики в списках: фон строки/карточки регистрируется **до** содержимого (`ui.interact(...)` / `begin_album_card_click`), действия дочерних кнопок проверяются только по ЛКМ (`clicked_by(PointerButton::Primary)`), меню ПКМ вешается и на фон, и на дочерние кнопки (`attach_track_menu`). В egui клик достаётся последнему зарегистрированному виджету — обратный порядок (`resp.response.interact(Sense::click())` после контента) делает кнопки строки нерабочими (исполнитель, сердце, альбом запускают трек, «✕» в очереди не удаляет). Инварианты и разбор — `SYSTEM_INVARIANTS.md` §32, `knowledge/bugs.md`.
- Никаких утечек токена: токен аккаунта используется исключительно локально и никогда не выводится в лог или UI без маскирования (`y0__w...gmpP`).
- Вход в приложении: токен валидируется через `/account/status` до сохранения; после выхода ставится маркер `logged_out`, блокирующий авто-импорт из LevelDB. Фоновые auth-задачи сверяют `auth_epoch`, чтобы поздний ответ старого аккаунта не перезаписал новый.
- Кроссплатформенность: пути к конфигам через `get_app_dir()` (XDG на Linux, APPDATA на Windows); Windows-онли API изолируются через `#[cfg(windows)]`.
- Папка загрузок — `<XDG_DATA|APPDATA>/yamusic-desktop/downloads` (`config::get_downloads_dir()`, кэш `OnceLock` + самовосстановление каталога), не от cwd/бинарника. Старые MP3 импортируются в отдельном потоке копированием с точностью до бюджета: 500 файлов / 4 ГиБ за запуск, маркер `.migrated_v1`, исходники не удаляются.
- Свойства MPRIS на Linux (`Volume`, `Metadata`, `PlaybackStatus`, `Position`) публикует только `PlayerService` (`publish_*`), никогда UI: `update()` не идёт при скрытом окне, а эхо `AudioEvent::VolumeChanged` откатывает громкость. Windows-медиаконтроллер COM `!Send` остаётся в UI.
- Windows-медиаконтроллер COM `!Send`: он живёт только в UI (поле `Option<SmtcService>`), на Linux — общий хэндл `SharedSmtc = Arc<Mutex<Option<SmtcService>>>`. Объём-API `souvlaki` есть только на Linux, поэтому вызовы под `#[cfg(target_os = "linux")]`.
- Linux-трей (SNI, `ksni`) и его состояние живут в `PlayerService` (`SharedTray`), не в UI: `update()` не вызывается, когда окно в `special:yamusic`. `Handle::update` — с таймаутом 200 мс, чтобы не блокировать командный цикл.
- Single-instance (`core/instance.rs`): `flock` в `$XDG_RUNTIME_DIR` + unix-сокет; первый экземпляр слушает `show`, второй показывает окно и выходит. `--play-smoke` берёт лок в режиме «занято → ошибка».
- Окно на Wayland двигает только композитор: `core/window_control.rs` (Hyprland IPC, селектор `address:` своего окна по PID). `ViewportCommand::Visible/Focus` на Wayland — no-op. HUD на Hyprland — транзакция `enter_hud`/`exit_hud` (`float`/`set_prop`/`resize`/`center`/`alter_zorder`) с проверкой `clients -j`; из `ViewportCommand` там только `MinInnerSize` (снижение xdg `min_size` до 380×74 и возврат 880×500), вход в HUD отложен на кадр.
- `window_mode` синхронизируется с композитором: `exit_hud` ставит `HUD_MODE_RESET`, `update()` дренирует токен в `WindowMode::Full` (hide/show из трея идут вне UI-потока). `enter_hud`/`exit_hud`/`show()` сериализованы мьютексом.
- Уведомления — `org.freedesktop.Notifications` через zbus, из `PlayerService`, режим `notifications_mode` (`off`/`when_focused_out`/`always`); отправка в отдельной задаче с таймаутом.
- Выход из трея и закрытие окна — `libc::_exit(0)` на Linux: `std::process::exit` зависает на очистке stdio, а teardown EGL на Wayland гонится с потоком `smithay-clipboard` и даёт SEGV. `_exit` не запускает `Drop`, поэтому `instance.sock` остаётся (безвредно).

## Память кодинга

- Состояние работы: [BACKLOG.md](BACKLOG.md) — краткая проекция; источник «что дальше» — существующий план проекта (`ROADMAP.md`/`SPEC.md`/`tasks/`), при расхождении приоритет у него.
- Разобранные уроки и грабли: [knowledge/INDEX.md](knowledge/INDEX.md).
- Кросс-проектные уроки — в хабе `vibecoding-memory` (рядом с корнем воркспейса `vibecoding/`; на другой машине путь может отличаться).
- Хаба нет или путь не разрешается — пропустить молча, работать по проектным файлам.

## Документация проекта: см. [INDEX.md](INDEX.md)
