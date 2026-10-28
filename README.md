# YaMusic — Suite нативного аудио на Rust для Windows

Легковесный стек инструментов для Яндекс Музыки на чистом **Rust** без Electron и Chromium:
1. **`yamusic-hud`** — ультракомпактный Always-On-Display (AOD) стеклянный виджет-оверлей поверх всех окон (`.craft-glass`).
2. **`yamusic-desktop`** — полноценный нативный десктопный клиент с автономным аудиодвижком (`rodio 0.20` + WASAPI), API-клиентом «Моей Волны» и GUI на `eframe/egui`.

---

## 🎯 Проблема и решение

Официальный клиент Яндекс Музыки (`Яндекс Музыка.exe`, v5.122+) построен на **Electron + Chromium**:
* Потребляет 400–700 МБ оперативной памяти.
* Не имеет компактного Always-On-Top оверлея.
* Нагружает систему фоновыми процессами веб-рендеринга.

**Наш стек решает обе задачи:**
- **AOD HUD (`hud/`):** плавающий прозрачный виджет (~12 МБ RAM, 0% CPU), управляющий музыкой через системный WinRT SMTC.
- **Desktop Client (`desktop/`):** автономный плеер на pure-Rust без единого веб-процесса (~30 МБ RAM), играющий бесконечную «Мою Волну» через нативный WASAPI.

---

## 🏗️ Архитектура воркспейса (Cargo Workspace)

```
yamusic-hud/
├── Cargo.toml                # Корневой Workspace (members = ["hud", "desktop"])
├── INDEX.md                  # Карта документации и навигация
├── PLAN.md                   # Детальный план реализации по карточкам
├── SYSTEM_INVARIANTS.md      # Архитектурные правила, потоки и безопасность
├── YANDEX_API_SPEC.md        # Спецификация API Яндекс Музыки (REA данные)
│
├── hud/                      # 🪟 Always-On-Display плавающий стеклянный HUD
│   ├── Cargo.toml
│   └── src/
│       ├── main.rs           # Точка входа HUD
│       ├── smtc/             # WinRT SMTC медиа-драйвер Windows
│       ├── auth/             # Экстрактор сессии из LevelDB
│       └── ui/               # .craft-glass GUI (Pill, анимация раскрытия, drag-and-drop)
│
└── desktop/                  # 🎵 Полноценный нативный десктопный клиент
    ├── Cargo.toml            # eframe, rodio, reqwest (rustls), symphonia
    └── src/
        ├── main.rs           # Точка входа десктопного приложения и CLI
        ├── core/             # Headless ядро:
        │   ├── auth/         # OAuth авторизация и персистентное хранилище токена
        │   ├── api/          # Yandex Music API, download-info, MD5 подпись, Моя Волна
        │   └── audio/        # rodio worker (WASAPI), PlayerService, фоновый фетчер
        └── ui/               # Нативный GUI (Sidebar, Player Bar, диск Моей Волны)
```

---

## 💻 Быстрый старт и CLI команды

### Плавающий AOD HUD (`yamusic-hud`):
```powershell
# Запуск прозрачного стеклянного HUD виджета поверх окон
cargo run -p yamusic-hud

# CLI smoke-тест WinRT SMTC (проверка связи с запущенной Яндекс Музыкой)
cargo run -p yamusic-hud -- --cli
```

### Нативный плеер (`yamusic-desktop`):
```powershell
# 1. Получить ссылку для авторизации в браузере (OAuth)
cargo run -p yamusic-desktop -- --auth-url

# 2. Сохранить полученный токен
cargo run -p yamusic-desktop -- --set-token <your_token>

# 3. Сквозной тест воспроизведения «Моей Волны» в фоне (без GUI)
cargo run -p yamusic-desktop -- --play-smoke

# 4. Запуск полноценного десктопного GUI плеера
cargo run -p yamusic-desktop
```

---

## 🚀 Текущий статус готовности (Roadmap)

- [x] **Карточка 1: WinRT SMTC Engine (`hud/src/smtc/`)** — захват внешней сессии, метаданные, обложка, команды.
- [x] **Карточка 2: Always-On-Display GUI (`hud/src/ui/`)** — стеклянный морфизм `.craft-glass`, анимация раскрытия из центра, свободный drag-and-drop.
- [x] **Карточка 3 & 4: Auth Extraction & OAuth (`desktop/src/core/auth/`)** — LevelDB сканер и официальный 1-летний OAuth Implicit Flow.
- [x] **Карточка 5: Yandex Music API Client (`desktop/src/core/api/`)** — валидация подписки Плюс, Rotor API «Моя Волна», MD5-подпись прямого MP3/AAC аудиопотока, загрузка любимых треков («Мне нравится») и пользовательских плейлистов профиля.
- [x] **Карточка 6: Headless Audio Core & PlayerService (`desktop/src/core/audio/`)** — воспроизведение через WASAPI, pure-Rust symphonia декодеры, автоматическая очередь, фоновый **Pre-buffering** следующего трека (0 мс задержки при переключении), мгновенный Skip через `AbortHandle`, Rotor Feedback.
- [x] **Нативный GUI Desktop (`desktop/src/ui/`)** — экран «Моя Волна», экран «Коллекция» (вкладки «Мне нравится» и «Мои плейлисты», виртуализация `show_rows`, интерактивные лайки), плеер-бар с таймлайном и регулировкой громкости, сохранение настроек (`config.json`).
- [x] **Бесшовный режим HUD-виджета в едином плеере** — переключение в плавающую Always-On-Top капсулу `.craft-glass` на лету по кнопке `🗗 HUD` / `F11` без перезапуска и прерывания музыки.
- [ ] **Карточка 7: Регулятор громкости в AOD HUD (`hud/src/ui/`)** — скролл колесиком над виджетом, мини-индикатор громкости.
- [ ] **Карточка 8: Системный трей и автозапуск (`tray/`)** — скрытие из панели задач, сворачивание в трей.
