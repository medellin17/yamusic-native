# YaMusic — правила для агентов

## Стек
- Язык: Rust 2021 (Cargo Workspace: `hud`, `desktop`) — [`Cargo.toml`](Cargo.toml)
- Рантайм: Windows 10/11 x64 (WinRT + WASAPI)
- Ключевые зависимости: `eframe` (v0.29, egui), `rodio` (v0.20 + `symphonia`), `reqwest` (v0.12, `rustls-tls`), `tokio` (v1.40), `image` (v0.25), `windows` (v0.58)

## Команды
- Сборка всего воркспейса: `cargo build --workspace`
- Проверка типов / линт: `cargo check --workspace`
- Тесты: `cargo test --workspace`
- Запуск нативного десктопного плеера (со встроенным режимом HUD): `cargo run -p yamusic-desktop`
- Запуск автономного SMTC-виджета: `cargo run -p yamusic-hud`

## Структура
- `desktop/src/core/api/` — клиент API Яндекс Музыки (Моя Волна, «Мне нравится», пользовательские плейлисты, лайки, MD5-подпись аудиопотока)
- `desktop/src/core/audio/` — аудиодвижок `rodio` (WASAPI) и сервис `PlayerService` (упреждающий pre-buffering треков, режимы `Wave` / `Collection`, seek)
- `desktop/src/core/auth/` — парсинг OAuth-токена и начальной громкости `ymPlayerVolume` из LevelDB Яндекс Музыки
- `desktop/src/core/scrobbler/` — интеграция с Last.fm API (Web Auth 2.0, локальный callback-сервер на 127.0.0.1:40123, Now Playing, скробблинг, офлайн-буфер)
- `desktop/src/core/config.rs` — персистентная конфигурация (`%APPDATA%\yamusic-desktop\config.json`)
- `desktop/src/ui/` — гибридный GUI на `eframe`: полноценное окно плеера (`WindowMode::Full`) + бесшовный режим прозрачного Always-On-Top мини-плеера (`WindowMode::Hud`, кнопка `🗗 HUD` / `F11`), асинхронный `ImageCache`
- `hud/src/` — автономный WinRT SMTC оверлей для управления внешними системными плеерами
- `.context/` — отчёты ревью планов и верификации кода (`PLAN_REVIEW.md`)

## Правила проекта
- Никаких прав Администратора: приложения работают в обычном User Context.
- Никаких внешних C/OpenSSL зависимостей: сеть работает через `rustls-tls`, декодирование через pure-Rust `symphonia`.
- Потокобезопасность и 60 FPS: сетевой ввод-вывод, декодирование аудио и распаковка обложек изолированы от UI-потока `eframe`; списки треков рендерятся строго через виртуализацию `show_rows`.
- Никаких утечек токена: токен аккаунта используется исключительно локально и никогда не выводится в лог или UI без маскирования (`y0__w...gmpP`).

## Документация проекта: см. [INDEX.md](INDEX.md)
