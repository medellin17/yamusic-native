---
confidence: high
status: active
valid_from: 2026-10-11
last_verified: 2026-11-22
---

# YaMusic HUD — Индекс документации и архитектуры

Легковесный, нативный кроссплатформенный плеер и медиа-контроллер для Яндекс Музыки на Rust (Windows & Linux).

## 🧭 Навигация по документации

| Документ | Назначение | Когда читать |
|---|---|---|
| [README.md](README.md) | Общее описание, стек, преимущества, установка, горячие клавиши | Первый запуск, установка, вопросы «что это» |
| [AGENTS.md](AGENTS.md) | Локальные правила, команды, структура, инварианты для агентов | Перед любой правкой кода |
| [SYSTEM_INVARIANTS.md](SYSTEM_INVARIANTS.md) | Табу и проверяемые правила: MPRIS, трей, auth, аудио | Перед изменением аудио, трея, MPRIS, авторизации |
| [PLAN.md](PLAN.md) | План скробблинга Last.fm: API, офлайн-кэш, PlayerService, UI | Работа с Last.fm |
| [DESIGN.md](DESIGN.md) | UI/UX: анимация раскрытия, Glassmorphism | Работа с визуалом |
| [YANDEX_API_SPEC.md](YANDEX_API_SPEC.md) | API Яндекс Музыки: Client ID, Secret Keys, подпись стрима | Работа с API и аудиопотоком |
| [API_USE_CASES.md](API_USE_CASES.md) | Идеи применения API вне плеера: боты, сервисы | Поиск новых сценариев |
| [MULTIUSER_STREAMING_ARCH.md](MULTIUSER_STREAMING_ARCH.md) | Серверная раздача аудио, мульти-аккаунт | Обсуждение серверного стриминга |
| [ROADMAP.md](ROADMAP.md) | Что делать дальше: офлайн, Волна 2.0, тексты, CI | Планирование следующего шага |
| [BACKLOG.md](BACKLOG.md) | Текущее состояние и планы (проекция из ROADMAP.md) | «Что сейчас в работе», старт задачи |
| [knowledge/INDEX.md](knowledge/INDEX.md) | Разобранные уроки и грабли | Странное поведение, «почему так» |
| [knowledge/bugs.md](knowledge/bugs.md) | Разобранные баги: симптом → причина → фикс | Странное поведение, регрессии, «почему так» |
| [knowledge/patterns.md](knowledge/patterns.md) | Грабли и обходы (диагностика памяти и т.п.) | Повторяющаяся проблема, поиск обхода |

## 💻 Команды CLI

- `cargo run -p yamusic-desktop` — запуск полноценного нативного клиента на Rust (Windows & Linux).
- `cargo run -p yamusic-desktop -- --auth-url` — получить OAuth-ссылку для входа.
- `cargo run -p yamusic-desktop -- --set-token <token>` — сохранить токен без GUI.
- `cargo run -p yamusic-desktop -- --wave-smoke` — smoke-тест API клиента и Моей Волны.
- `cargo run -p yamusic-desktop -- --diagnose` — platform, autostart; на Linux дополнительно backend окна, can_hide, строка `Exec` из `.desktop` и `uses_tray`.
- `cargo run -p yamusic-desktop -- --set-autostart on|off` — включить/выключить автозапуск без GUI.
- `cargo run -p yamusic-desktop -- --set-autostart-show-window on|off` — автозапуск с окном или в трее (Linux, только при включённом автозапуске).
- `cargo run -p yamusic-desktop -- --play-smoke` — полный сквозной smoke-тест автономного аудиодвижка (загрузка потока, WASAPI/PipeWire, автопереключение треков).
- `cargo run -p yamusic-hud` — запуск Always-On-Display стеклянного виджета-оверлея (Windows).
- `cargo run -p yamusic-hud -- --cli` — CLI smoke-тест WinRT SMTC (Windows: сессия и трек внешнего плеера).
- `cargo run -p yamusic-hud -- --token` — проверка извлечения OAuth-токена из LevelDB (Windows).


## 🧩 Карта архитектуры и модулей (Cargo Workspace)

```
yamusic-hud/
├── Cargo.toml                # Корневой Workspace (members: hud, desktop, release LTO profile)
├── YANDEX_API_SPEC.md        # Спецификация REA (Client ID, Secret Keys, стрим)
├── packaging/                # desktop-файл, иконки, install.sh (Linux, без sudo)
│
├── hud/                      # 🪟 Always-On-Display плавающий стеклянный HUD
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs           # Точка входа HUD виджета
│       ├── smtc/             # WinRT SMTC медиа-драйвер Windows
│       ├── auth/             # Экстрактор локальной сессии из LevelDB
│       └── ui/               # .craft-glass GUI (Pill, Card, регулятор громкости)
│
└── desktop/                  # 🎵 Полноценный нативный десктопный клиент на Rust
    ├── Cargo.toml            # eframe, rodio, reqwest (rustls), symphonia
    └── src/
        ├── main.rs           # Точка входа десктопного приложения
        ├── core/             # Headless ядро:
        │   ├── auth/         # Локальная аутентификация
        │   ├── scrobbler/    # Last.fm Web Auth 2.0 (локальный callback-сервер), Now Playing, скробблинг, офлайн-буфер
        │   ├── api/          # Web API клиент, download-info, Rotor Моя Волна, тематические станции
        │   ├── audio/        # Rodio worker (WASAPI/PipeWire), воспроизведение, pre-buffering
        │   ├── smtc/         # Windows SMTC / Linux MPRIS (D-Bus): SharedSmtc, publish_volume/track/playback/position, медиаклавиши и Bluetooth
        │   ├── tray/         # Трей: Windows Win32 / Linux SNI (ksni); меню, tooltip, Quit
        │   ├── instance.rs   # Single-instance: flock + unix-сокет (Linux)
        │   ├── window_control.rs # Показ/скрытие окна на Wayland (Hyprland IPC, любой special:*, HUD-транзакция)
        │   ├── notifications.rs  # Уведомления о смене трека (org.freedesktop.Notifications)
        │   ├── alloc.rs      # Память на Linux: mallopt(M_ARENA_MAX), периодический malloc_trim
        │   └── autostart.rs  # Автозапуск: реестр Windows / XDG autostart на Linux
        └── ui/               # Нативный GUI (Хаб станций Моей Волны, Коллекция, Настройки, Хоткеи, Win32 Overlay)
```

## 🎯 Ключевые сценарии работы

1. **Единый нативный клиент со встроенным мини-плеером (`yamusic-desktop`):**
   * Полноценная замена официального Electron-клиента: ~60 МБ RAM на Windows (private working set) и ~150–300 МБ RSS на Linux (в RSS входят драйвер GPU и арены glibc, см. [SYSTEM_INVARIANTS.md](SYSTEM_INVARIANTS.md) §31), 0.1% CPU вместо 600 МБ RAM и 1.5% CPU официального Electron-клиента.
   * Бесконечный поток «Моя Волна» и тематические радиостанции (по жанрам, настроениям и артистам), коллекция (1 400+ треков «Мне нравится», пользовательские плейлисты профиля с мозаичными обложками и сохранённые чужие плейлисты («Понравившиеся», отдельный раздел под своими; грузятся по uid владельца), создание плейлистов и мгновенное добавление/удаление треков в 1 клик с очисткой дубликатов), сохранение альбомов в «Мои альбомы» (кнопка на странице альбома и сердечки на карточках в поиске, дискографии артиста и «Моих альбомах»).
   * **Раздел «🔥 Главное и Чарты»:** Топ-100 треков чарта (Россия / Весь мир) с золотыми/серебряными бейджами, динамикой позиций и слушателями + персональные умные плейлисты дня («Плейлист дня», «Премьера», «Дежавю», «Тайник»).
   * **Двунаправленная очередь воспроизведения (`Ctrl+Q`) и история:** просмотр треков выше и ниже текущего в плейлисте, переключение по ЛКМ на любой трек, защита от гонок `playback_id`, контекстное меню ПКМ («Играть следующим», «В очередь»), изолированная вкладка прошедших треков (`🕒 Прошедшие`).
   * **Тихий старт:** восстановление последней сессии, позиции и плейлиста без нежелательного авто-воспроизведения звука.
   * **Прогрессивная потоковая буферизация:** запуск воспроизведения за 300–450 мс по первым 256 КБ аудио через `ProgressiveStreamReader`, докачивание чанками в фоне, защита от ложного EOF и зависаний при перемотке.
   * **Мгновенная Коллекция:** дисковое кэширование списка любимых треков (`liked_tracks.json`) и сохранённых альбомов (`liked_album_ids.json`) с мгновенной отрисовкой за 2–5 мс и тихой сетевой актуализацией в фоне.
   * Автономный аудиодвижок на базе `rodio`/`symphonia` (WASAPI, 100% pure Rust, zero-latency pre-buffering).
   * **Бесшовный режим Always-On-Top оверлея (`WindowMode::Hud`):** по кнопке `🗗 HUD` или клавише `F11` трансформируется в плавающую стеклянную капсулу `.craft-glass` (Pill -> Card) прямо во время воспроизведения без перезапуска.
   * **Стабильность оверлея при Alt+Tab:** динамическое назначение стиля `WS_EX_TOOLWINDOW` и сторож `ensure_hud_visible_and_topmost` гарантируют, что HUD никогда не скроется и не минимизируется Windows DWM при переключении между другими окнами.
   * **Локальное скачивание треков (офлайн MP3):** сохранение в стабильную папку `<XDG_DATA>/yamusic-desktop/downloads` (`%APPDATA%\yamusic-desktop\downloads` на Windows) в 1 клик кнопкой `💾` в плеере или через ПКМ, zero-latency сохранение из оперативной памяти без повторного сетевого трафика, перенос старых MP3 из прежних cwd-зависимых папок (до 500 файлов / 4 ГиБ за запуск, копирование без перезаписи), переход к файлу в Проводнике Windows (`explorer /select`) и в файловом менеджере Linux/macOS (`xdg-open` → `gio open` → nautilus/dolphin/thunar, запуск в фоновом потоке) и блок статистики в Настройках.
   * **Бейджи ненормативной лексики `[E]` (Explicit):** визуальная маркировка треков с нецензурной лексикой во всех разделах, очереди, плеер-баре и AOD HUD на основе данных API Яндекс Музыки (`explicit`, `contentWarning`, `disclaimers`).
   * **Скробблинг в Last.fm (Web Auth 2.0 & Офлайн-буфер):** авторизация в 1 клик с локальным перехватом сессии (`127.0.0.1:40123/callback`), Now Playing через 3.5 с, Scrobble при 50% длительности или 240 с, физический таймер `Instant` (защита от перемоток вперед), сохранение до 500 офлайн-треков при сбоях сети с автодосылкой и переключаемый бейдж `fm` в нижнем плеере.
   * **Мгновенный холодный запуск:** релизный профиль с LTO и стрипом сократил вес бинарника до 9.8 МБ, а интеграция в исключения Defender устранила задержки при старте системы.
2. **Внешний медиа-контроллер (`yamusic-hud`):**
   * Автономный виджет-оверлей, управляющий внешней Яндекс Музыкой (или любым плеером Windows) через WinRT SMTC.
