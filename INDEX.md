---
confidence: high
status: active
valid_from: 2026-10-11
last_verified: 2026-10-15
---

# YaMusic HUD — Индекс документации и архитектуры

Легковесный, нативный Always-On-Display (AOD) HUD и медиа-контроллер для Яндекс Музыки на Rust.

## 🧭 Навигация по документации

| Документ | Назначение |
|---|---|
| [README.md](README.md) | Общее описание проекта, стек, ключевые преимущества и быстрый старт |
| [PLAN.md](PLAN.md) | Пошаговый план разработки по карточкам (SMTC Engine, GUI, Auth, Desktop) |
| [DESIGN.md](DESIGN.md) | Спецификация UI/UX, анимация раскрытия из центра и Glassmorphism дизайн |
| [YANDEX_API_SPEC.md](YANDEX_API_SPEC.md) | Спецификация API Яндекс Музыки (Client ID, Secret Keys, алгоритмы стрима из REA) |
| [SYSTEM_INVARIANTS.md](SYSTEM_INVARIANTS.md) | Архитектурные инварианты, протоколы авторизации и безопасность |
| [AGENTS.md](AGENTS.md) | Локальные правила, стек, команды и инварианты для AI-агентов |
| [.context/PLAN_REVIEW.md](.context/PLAN_REVIEW.md) | Отчёт стресс-тестирования плана по скиллу `plan-reviewer` |

## 💻 Команды CLI

- `cargo run -p yamusic-hud` — запуск Always-On-Display стеклянного виджета-оверлея.
- `cargo run -p yamusic-hud -- --cli` — CLI smoke-тест WinRT SMTC (сессия и трек внешнего плеера).
- `cargo run -p yamusic-hud -- --token` — проверка извлечения OAuth-токена из LevelDB.
- `cargo run -p yamusic-desktop` — запуск полноценного нативного клиента на Rust.
- `cargo run -p yamusic-desktop -- --wave-smoke` — smoke-тест API клиента и Моей Волны.
- `cargo run -p yamusic-desktop -- --play-smoke` — полный сквозной smoke-тест автономного аудиодвижка (загрузка потока, WASAPI, автопереключение треков).


## 🧩 Карта архитектуры и модулей (Cargo Workspace)

```
yamusic-hud/
├── Cargo.toml                # Корневой Workspace (members: hud, desktop)
├── YANDEX_API_SPEC.md        # Спецификация REA (Client ID, Secret Keys, стрим)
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
        │   ├── api/          # Web API клиент, download-info, Rotor Моя Волна, тематические станции
        │   ├── audio/        # Rodio worker (WASAPI), воспроизведение, pre-buffering
        │   ├── smtc/         # Windows SMTC провайдер, мультимедиа-клавиши и Bluetooth
        │   ├── tray/         # Системный трей Windows, глобальные хоткеи (RegisterHotKey), уведомления
        │   └── autostart.rs  # Автозапуск со стартом Windows через реестр HKCU
        └── ui/               # Нативный GUI (Хаб станций Моей Волны, Коллекция, Настройки, Хоткеи)
```

## 🎯 Ключевые сценарии работы

1. **Единый нативный клиент со встроенным мини-плеером (`yamusic-desktop`):**
   * Полноценная замена официального Electron-клиента: потребляет ~30 МБ RAM вместо 600 МБ.
   * Бесконечный поток «Моя Волна» и тематические радиостанции (по жанрам, настроениям и артистам), коллекция (1 400+ треков «Мне нравится», пользовательские плейлисты профиля с мозаичными обложками).
   * **Раздел «🔥 Главное и Чарты»:** Топ-100 треков чарта (Россия / Весь мир) с золотыми/серебряными бейджами, динамикой позиций и слушателями + персональные умные плейлисты дня («Плейлист дня», «Премьера», «Дежавю», «Тайник»).
   * **Очередь воспроизведения (`Ctrl+Q`) и история:** просмотр и управление очередью следующих треков с моментальным воспроизведением и очисткой, контекстное меню ПКМ на любом треке («Играть следующим», «В очередь»), история прослушивания (до 100 треков) с быстрым повтором.
   * Автономный аудиодвижок на базе `rodio`/`symphonia` (WASAPI, 100% pure Rust, zero-latency pre-buffering).
   * **Бесшовный режим Always-On-Top оверлея (`WindowMode::Hud`):** по кнопке `🗗 HUD` или клавише `F11` трансформируется в плавающую стеклянную капсулу `.craft-glass` (Pill -> Card) прямо во время воспроизведения без перезапуска.
2. **Внешний медиа-контроллер (`yamusic-hud`):**
   * Автономный виджет-оверлей, управляющий внешней Яндекс Музыкой (или любым плеером Windows) через WinRT SMTC.
