<div align="center">

# 🎵 YaMusic Native

**Ультрабыстрый, легковесный нативный аудиоклиент и HUD-оверлей для Яндекс Музыки на чистом Rust (Windows & Linux)**

[![Rust](https://img.shields.io/badge/Rust-2021_Edition-dea584?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Platform-Windows_%7C_Linux-informational?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/medellin17/yamusic-native)
[![Audio](https://img.shields.io/badge/Audio-WASAPI_%7C_PipeWire_%7C_ALSA-4c1?style=for-the-badge)](https://github.com/medellin17/yamusic-native)
[![License](https://img.shields.io/badge/License-MIT-yellow?style=for-the-badge)](LICENSE)

<p align="center">
  <a href="#-почему-yamusic-native">Почему YaMusic</a> •
  <a href="#-ключевые-возможности">Возможности</a> •
  <a href="#-архитектура-аудиопотока">Архитектура</a> •
  <a href="#-быстрый-старт">Быстрый старт</a> •
  <a href="#-горячие-клавиши">Горячие клавиши</a> •
  <a href="#-дорожная-карта">Дорожная карта</a>
</p>

---

</div>

## ⚡ Почему YaMusic Native?

Официальный десктопный клиент Яндекс Музыки построен на связке **Electron + Chromium**, что влечет за собой гигантский оверхед по памяти и ресурсам процессора. 

**YaMusic Native** написан с нуля на языке **Rust** без единой строчки веб-движка: чистый графический рендеринг GPU (`eframe/glow`) и автономный аудиостек (`rodio` + `symphonia`).

| Параметр | Официальный клиент (Electron) | **YaMusic Native (Rust)** ⚡ |
|:---|:---:|:---:|
| **Оперативная память (RAM)** | 400 – 750 МБ | **~60 МБ на Windows** *(private working set)*; **~150–300 МБ RSS на Linux** — в RSS попадают драйвер GPU (~70 МБ) и арены glibc, см. `SYSTEM_INVARIANTS.md` §31 |
| **Фоновая нагрузка CPU** | 1.0 – 2.5% (процессы Chromium) | **0.1%** |
| **Холодный запуск** | 2.5 – 4.5 секунды | **< 250 мс** |
| **Поддержка Linux** | Отсутствует *(только браузер / веб-обёртки)* | **Нативная** *(Wayland, X11, MPRIS D-Bus)* |
| **Компактный AOD HUD** | ❌ Нет | **✅ Встроенный Glassmorphism оверлей поверх всех окон** |
| **Переключение треков** | Задержка буферизации | **0 мс** *(упреждающий Pre-buffering)* |
| **Смена аудиоустройств** | Заикания / требует перезапуска | **Hot Migration** *(бесшовный перенос за 500 мс)* |
| **Экспорт треков в MP3** | ❌ Только зашифрованный кэш | **✅ В 1 клик с ID3v2 тегами и HD-обложкой** |
| **Скробблинг в Last.fm** | ❌ Нужны расширения | **✅ Встроенный Web Auth 2.0 + офлайн-буфер на 500 треков** |

---

## ✨ Ключевые возможности

<div align="center">

| 🌊 **Моя Волна & Рекомендации** | ⚡ **Pure-Rust Audio Core** |
|:---|:---|
| • **Адаптивный радиопоток:** бесконечная «Моя Волна» через Rotor API<br>• **Тематические станции:** фильтрация по настроениям, жанрам и артистам<br>• **Главное и Чарты:** Топ-100 с динамикой мест и умные плейлисты дня | • **Быстрый старт:** стриминг за **300–450 мс** (`ProgressiveStreamReader`)<br>• **Zero-latency:** упреждающий pre-buffering следующего трека (**0 мс**)<br>• **Hot Migration:** мгновенный перенос звука при смене наушников/колонок<br>• **Прямой вывод:** WASAPI на Windows, PipeWire/PulseAudio/ALSA на Linux |
| 🪟 **Гибридный GUI & AOD HUD** | 🐧 **Глубокая интеграция с ОС** |
| • **Полноразмерный плеер:** дискографии, альбомы, очередь (`Ctrl+Q`), поиск<br>• **Always-On-Display HUD:** плавающая стеклянная капсула по кнопке `🗗` или `F11` (на Hyprland — безрамная, поверх при входе)<br>• **Интерактивный скролл:** регулировка громкости колёсиком мыши над HUD | • **Linux:** MPRIS D-Bus (`ru.yandex.desktop.music`) + `playerctl`, SNI-трей в баре, XDG-автозапуск (трей или окно), уведомления о смене трека<br>• **Windows:** WinRT SMTC, сворачивание в трей, Toast-уведомления<br>• **Аппаратное управление:** мультимедиа-клавиши и Bluetooth-гарнитуры |
| 📁 **Коллекция и Офлайн MP3** | 📻 **Скробблинг в Last.fm** |
| • **Мгновенный кэш:** 1 400+ любимых треков отображаются за 2–5 мс<br>• **Управление плейлистами:** создание и редактирование через ПКМ в 1 клик<br>• **Экспорт в MP3:** zero-latency сохранение из памяти с ID3v2 и HD-обложкой | • **Web Auth 2.0:** авторизация через встроенный callback-сервер<br>• **Now Playing & Scrobble:** отметка на 50% трека с защитой от перемоток<br>• **Офлайн-буфер:** надежная очередь до 500 треков при сбоях сети |

</div>

---

## 🏗️ Архитектура аудиопотока

Приложение спроектировано для максимальной отзывчивости: тяжелый сетевой ввод-вывод и декодирование аудио изолированы от графического потока `eframe` (60 FPS), а воспроизведение начинается без ожидания полной загрузки файла.

```mermaid
flowchart TD
    subgraph Cloud[" ☁️ Яндекс Музыка "]
        API["Web & Rotor API"]
        CDN["Аудио CDN (MP3 / AAC)"]
    end

    subgraph Core[" ⚡ Ядро плеера (Pure Rust) "]
        ApiClient["API Client<br/>(OAuth, Rotor, Чарты, Плейлисты)"]
        StreamReader["ProgressiveStreamReader<br/>(Воспроизведение за ~350 мс)"]
        Decoder["Symphonia / Rodio<br/>(Zero-latency Pre-buffering)"]
        PlayerService["PlayerService & State Machine"]
    end

    subgraph Output[" 🔊 Прямой аудиовывод "]
        WASAPI["WASAPI (Windows)"]
        PipeWire["PipeWire / PulseAudio / ALSA (Linux)"]
    end

    subgraph UI_Layer[" 🎨 Пользовательский интерфейс & Системные шины "]
        FullUI["Десктопное окно<br/>(eframe / egui)"]
        HudUI["Glass AOD HUD<br/>(Always-On-Top оверлей)"]
        MediaBus["WinRT SMTC (Windows) / MPRIS D-Bus (Linux)"]
        SystemKeys["Медиаклавиши / playerctl / Waybar"]
    end

    API --> ApiClient
    CDN -->|Первые 256 КБ| StreamReader
    StreamReader --> Decoder
    ApiClient --> PlayerService
    PlayerService --> Decoder
    Decoder --> WASAPI
    Decoder --> PipeWire
    PlayerService <--> FullUI
    PlayerService <--> HudUI
    PlayerService <--> MediaBus
    SystemKeys --> MediaBus
```

---

## 📦 Быстрый старт

### 1. Системные зависимости

<details open>
<summary><b>🐧 Linux (Arch Linux / Manjaro / Omarchy)</b></summary>

```bash
# Установка библиотек звука, D-Bus и медиа-контроллера playerctl
sudo pacman -S --needed alsa-lib dbus playerctl
```
</details>

<details>
<summary><b>🐧 Linux (Ubuntu / Debian / Fedora)</b></summary>

```bash
# Ubuntu / Debian
sudo apt update && sudo apt install -y libasound2-dev libdbus-1-dev playerctl

# Fedora / RHEL
sudo dnf install -y alsa-lib-devel dbus-devel playerctl
```
</details>

<details>
<summary><b>🪟 Windows (10 / 11)</b></summary>

* Установленный [Rust (stable)](https://www.rust-lang.org/) и компоненты **MSVC C++ Build Tools** (из состава Visual Studio Installer).
* Дополнительных системных библиотек не требуется (используются нативные WinRT и WASAPI).
</details>

---

### 2. Сборка и авторизация

```bash
# 1. Клонировать репозиторий
git clone https://github.com/medellin17/yamusic-native.git
cd yamusic-native

# 2. Получить ссылку для авторизации в Яндексе (OAuth)
cargo run -p yamusic-desktop -- --auth-url

# 3. Сохранить полученный токен
cargo run -p yamusic-desktop -- --set-token <ваш_токен>

# 4. Запустить нативный десктопный плеер (GUI)
cargo run -p yamusic-desktop --release
```

### Установка (Linux)

```bash
# Без sudo: бинарник в ~/.local/bin, ярлык и иконки в XDG-каталоги
./packaging/install.sh

# Удалить ярлык, иконки и автозапуск (бинарник остаётся)
./packaging/install.sh --uninstall
```

> [!TIP]
> **Вход прямо в приложении:** если токена нет или он истёк, откроется экран входа. Нажмите «Открыть страницу входа» (или «Скопировать ссылку» и откройте её в нужном браузере), разрешите доступ, затем скопируйте `access_token` из адресной строки и вставьте его в приложение. Шаги с `--auth-url` / `--set-token` ниже остаются для CLI и автоматизации.

> [!TIP]
> **Авто-импорт токена:** если на Windows уже установлен официальный клиент Яндекс Музыки, плеер может извлечь сохранённую сессию автоматически из LevelDB без необходимости ручного входа.

---

## ⌨️ Горячие клавиши

### 🎧 Глобальные хоткеи *(из любых окон и полноэкранных игр)*

| Комбинация | Механизм | Действие |
|---|:---:|---|
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>Space</kbd> | `Win32 Hook / Linux playerctl` | **Воспроизведение / Пауза** |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>→</kbd> | `Win32 Hook / Linux playerctl` | **Следующий трек** *(мгновенно, 0 мс)* |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>←</kbd> | `Win32 Hook / Linux playerctl` | **Предыдущий трек** |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>↑</kbd> / <kbd>↓</kbd> | `Win32 Hook / Linux playerctl` | **Регулировка громкости** *(±5%)* |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>L</kbd> | `Win32 Hook` | **❤️ Поставить / снять лайк** |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>H</kbd> | `Win32 Hook` | **Показать / скрыть плеер** из трея |
| <kbd>Media Play/Pause</kbd> / <kbd>Next</kbd> / <kbd>Prev</kbd> | `SMTC / MPRIS` | **Аппаратные клавиши** клавиатуры и Bluetooth-гарнитур |

### 🎵 Воспроизведение и навигация *(внутри приложения)*

| Комбинация / Действие | Область | Описание |
|---|:---:|---|
| <kbd>Space</kbd> | Везде | **Воспроизведение / Пауза** |
| <kbd>Alt</kbd> + <kbd>→</kbd> / <kbd>Alt</kbd> + <kbd>←</kbd> | Везде | **Следующий / предыдущий трек** |
| <kbd>←</kbd> / <kbd>→</kbd> | Везде | **Перемотка трека на ±5 секунд** |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Везде | Регулировка громкости *(±5%)* |
| <kbd>Alt</kbd> + <kbd>↑</kbd> / <kbd>Alt</kbd> + <kbd>↓</kbd> | Везде | **Циклическое переключение вкладок** *(Волна ↔ Чарты ↔ Поиск ↔ Коллекция)* |
| <kbd>ПКМ по треку</kbd> / <kbd>➕</kbd> | Списки треков | **Контекстное меню:** «Играть следующим», «В очередь», «Мне нравится», «📁 Плейлисты ▶», «💿 Перейти к альбому», «🎤 Перейти к исполнителю» *(у коллабораций — подменю со всеми артистами)*. Клик по имени исполнителя прямо в строке трека открывает его карточку |
| <kbd>Backspace</kbd> / <kbd>Mouse 4/5</kbd> | Везде | Назад / Вперёд по истории экранов |

### 🪟 Окна, HUD-оверлей и поиск

| Комбинация / Действие | Область | Описание |
|---|:---:|---|
| <kbd>F11</kbd> или кнопка `🗗 HUD` | Главное окно | **Трансформация в парящий Always-On-Top HUD и обратно** |
| <kbd>Колёсико мыши</kbd> | Над HUD оверлеем | **Плавная регулировка громкости** со светящимся индикатором уровня |
| <kbd>Ctrl</kbd> + <kbd>Q</kbd> / <kbd>Esc</kbd> | Везде | **Открыть / закрыть Очередь воспроизведения и Историю** |
| <kbd>Ctrl</kbd> + <kbd>F</kbd> | Везде | Быстрый переход во вкладку Поиска с фокусом в строку ввода |
| Кнопка `💾` в плеер-баре | Плеер-бар | **Сохранение играющего трека в MP3** *(в 1 клик прямо из памяти)* |

---

## 🚀 Дорожная карта

<details>
<summary><b>Развернуть историю реализации по карточкам (24 карточки)</b></summary>

- [x] **Карточка 1: WinRT SMTC Engine (`hud/src/smtc/`)** — захват внешней сессии, метаданные, обложка, команды.
- [x] **Карточка 2: Always-On-Display GUI (`hud/src/ui/`)** — стеклянный морфизм `.craft-glass`, анимация раскрытия из центра, свободный drag-and-drop.
- [x] **Карточка 3 & 4: Auth Extraction & OAuth (`desktop/src/core/auth/`)** — LevelDB сканер и официальный 1-летний OAuth Implicit Flow.
- [x] **Карточка 5: Yandex Music API Client (`desktop/src/core/api/`)** — валидация подписки Плюс, Rotor API «Моя Волна», MD5-подпись прямого MP3/AAC аудиопотока, загрузка любимых треков и плейлистов.
- [x] **Карточка 6: Headless Audio Core & PlayerService (`desktop/src/core/audio/`)** — воспроизведение через WASAPI/PipeWire, symphonia декодеры, автоматическая очередь, фоновый pre-buffering (0 мс задержки), мгновенный Skip.
- [x] **Карточка 7: Регулятор громкости в AOD HUD (`desktop/src/ui/`)** — скролл колесиком мыши над капсулой (±5% за щелчок), светящаяся полоса Volume Bar.
- [x] **Карточка 8: Системный трей Windows (`desktop/src/core/tray/`)** — сворачивание в трей при закрытии, контекстное меню, тултип текущего трека.
- [x] **Карточка 9: Системный SMTC-провайдер Windows и Bluetooth (`desktop/src/core/smtc/`)** — мультимедиа-клавиши и Bluetooth-гарнитуры, экран блокировки Windows.
- [x] **Карточка 10: Тематические станции Моей Волны (`desktop/src/core/api/`, `ui/`)** — станции по жанрам, настроениям и радио по артистам.
- [x] **Карточка 11: Глобальные аппаратные хоткеи Windows (`desktop/src/core/tray/`)** — управление из любых полноэкранных игр и приложений.
- [x] **Карточка 12: Всплывающие уведомления Windows (`Shell_NotifyIconW`)** — нативные Toast/Balloon уведомления при смене трека в фоне.
- [x] **Карточка 13: Автозапуск с Windows (`desktop/src/core/autostart.rs`)** — управление реестром `HKCU`, ключи `--tray` / `--minimized`.
- [x] **Карточка 14: Топ-100 чарт и умные плейлисты дня (`desktop/src/core/api/`, `ui/`)** — Топ-100 с позициями и динамикой, подборки дня.
- [x] **Карточка 15: Двунаправленная очередь воспроизведения и история (`desktop/src/core/audio/`, `ui/`)** — симметричная очередь, моментальный запуск кликом ЛКМ, история до 100 треков, горячие клавиши `Ctrl + Q` / `Esc`.
- [x] **Карточка 16: Прогрессивная потоковая буферизация (`ProgressiveStreamReader`)** — старт трека за ~300–450 мс по первым 256 КБ аудиопотока.
- [x] **Карточка 17: Дисковый кэш коллекции (`liked_tracks.json`)** — мгновенное отображение 1 400+ любимых треков за 2–5 мс.
- [x] **Карточка 18: Управление плейлистами и контекстное меню (`desktop/src/core/api/`, `ui/`)** — создание плейлистов, добавление/удаление в 1 клик, чистка дубликатов на сервере.
- [x] **Карточка 19: Автоматическое переключение аудиоустройств и Hot Migration (`desktop/src/core/audio/`)** — динамическое отслеживание устройства по умолчанию и бесшовный перенос играющего трека.
- [x] **Карточка 20: Локальное сохранение треков в MP3 (`desktop/src/core/config.rs`, `ui/`)** — сохранение треков в 1 клик (`💾` / ПКМ), zero-latency запись из памяти, внедрение ID3v2.3 тегов и HD-обложек.
- [x] **Карточка 21: Полноценный скробблинг в Last.fm (`desktop/src/core/scrobbler/`, `ui/`)** — Web Auth 2.0 с локальным callback-сервером, Now Playing, Scrobble при 50%, офлайн-буфер до 500 треков.
- [x] **Карточка 22: Маркировка Explicit-треков (`[E]`) (`desktop/src/core/api/models.rs`, `ui/`)** — десериализация меток ненормативной лексики и аккуратный бейдж `[E]`.
- [x] **Карточка 23: Нативная поддержка Linux (Wayland, X11, MPRIS/D-Bus, XDG)** — нативный рендеринг через Glow, привязка Wayland `app_id: "yamusic"`, keep-alive таймер для исключения ANR в Hyprland, MPRIS D-Bus (`souvlaki` + `zbus`), двустороннее управление громкостью (`SetVolume`), XDG каталоги и глобальные биндинги `playerctl`.
- [x] **Карточка 24: MPRIS-громкость в фоне (`core/smtc/`, `core/audio/player_service.rs`)** — контроллер переехал из UI в `PlayerService` (общий хэндл `SharedSmtc`), поэтому `playerctl volume 0.05+` работает при скрытом окне и в трее; создание MPRIS с ретраями и проверкой сокета D-Bus; запись `config.json` троттлится до 2 раз/с с сохранением чужих полей.

</details>

Следующий этап — [ROADMAP.md](ROADMAP.md): офлайн-режим, Волна 2.0, тексты, CI и release-артефакты.

---

## 📜 Лицензия и отказ от ответственности

Проект распространяется под лицензией **MIT**. Подробности в файле [LICENSE](LICENSE).

> [!NOTE]
> Это независимый open-source проект. Данное приложение не является официальным клиентом компании Яндекс. Все права на товарные знаки, API и медиаконтент принадлежат компании Яндекс. Для полноценного воспроизведения потоков требуется активная подписка Яндекс Плюс.
