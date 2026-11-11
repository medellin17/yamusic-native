# План: Прогрессивная потоковая буферизация аудио (Progressive Audio Streaming)

## 1. Зачем? (Контекст / Проблема)
- **Проблема:** Сейчас при воспроизведении трека (промах кэша, смена плейлиста или первый трек) клиент скачивает файл MP3 целиком (3–12 МБ) в память `Vec<u8>` перед передачей в `rodio`.
- На соединениях со скоростью 0.7–1.0 МБ/с задержка до начала звучания составляет **3–10 секунд**.
- **Критичность:** Высокая для восприятия плеера пользователем.
- **Цель:** Начать воспроизведение через **200–400 мс** после клика, скачав минимальный чанк (~256 КБ), а оставшуюся часть докачивать в фоне без пауз и заиканий.

---

## 2. Что? (Ожидаемое поведение)
- **Сценарий 1 (Мгновенный старт):** Пользователь нажимает на трек в чарте или плейлисте.
  - Запрашивается прямой URL потока (`get_stream_url`).
  - Фоновый воркер Tokio начинает скачивать поток частями.
  - Как только в буфере накопилось 256 КБ (или весь файл, если трек очень короткий), создаётся поток `ProgressiveStreamReader` и передаётся в декодер `rodio::Decoder::new`.
  - Звук стартует за доли секунды.
- **Сценарий 2 (Плавное докачивание в фоне):**
  - Аудиодвижок читает байты из буфера быстрее или медленнее сетевой закачки.
  - Если декодер доходит до границы текущего буфера, `read()` ожидает новые байты через `Condvar` без блокировки UI-потока.
  - По завершении скачивания всего файла полный буфер `Vec<u8>` регистрируется в RAM-кэше плеера (как и раньше, для мгновенного отклика 0 мс при повторном запуске).
- **Сценарий 3 (Pre-buffering следующего трека):**
  - Как только текущий трек полностью докачался, запускается упреждающая предзагрузка следующего трека `trigger_preload_next()`, гарантируя 0 мс задержки на переходе.
- **Сценарий 4 (Перемотка / Seek):**
  - Если перемотка происходит в пределах уже скачанного диапазона, `Seek::seek` мгновенно перемещает оффсет чтения.
  - Если перемотка выходит за пределы скачанного (на ещё не загруженную часть трека), `ProgressiveStreamReader` ожидает или при необходимости перезапрашивает Range.
- **Границы задачи:**
  - Изменения касаются только стриминга аудио в модулях `desktop/src/core/audio/` и `desktop/src/core/api/client.rs`.
  - Не затрагивается внешний HUD и протокол WinRT SMTC.

---

## 3. Как? (Шаги реализации)

### Шаг 1. Реализация потокового ридера `ProgressiveStreamReader`
- Создать файл [`desktop/src/core/audio/stream_reader.rs`](file:///e:/vibecoding/Projects/yamusic-hud/desktop/src/core/audio/stream_reader.rs).
- Буфер хранит:
  - `Arc<Mutex<SharedStreamBuffer>>` с полями:
    - `data: Vec<u8>` (накапливаемые байты трека);
    - `total_size: Option<u64>` (общий размер из заголовка `Content-Length`);
    - `is_finished: bool` (завершена ли полная загрузка);
    - `error: Option<String>` (сетевая ошибка при скачивании);
  - `Arc<Condvar>` для пробуждения читающего потока `AudioWorker` при поступлении новых чанков или ошибке.
- Реализовать `std::io::Read` и `std::io::Seek` для `ProgressiveStreamReader`.

### Шаг 2. Добавление чанкового стриминга в `YandexApiClient`
- В [`desktop/src/core/api/client.rs`](file:///e:/vibecoding/Projects/yamusic-hud/desktop/src/core/api/client.rs):
  - Добавить метод `start_progressive_stream(stream_url, shared_buffer, condvar) -> AbortHandle`.
  - Метод делает HTTP GET запрос через `self.media_client`, считывает `Content-Length`, читает тело через `resp.bytes_stream()` и по мере поступления чанков добавляет их в буфер, оповещая `condvar.notify_all()`.

### Шаг 3. Интеграция в `AudioCommand` и `AudioWorker`
- В [`desktop/src/core/audio/worker.rs`](file:///e:/vibecoding/Projects/yamusic-hud/desktop/src/core/audio/worker.rs):
  - Добавить команду `AudioCommand::PlayStream { reader: ProgressiveStreamReader, ... }` (или сделать `DecoderSource` обобщённым/динамическим).
  - В цикле воркера инициализировать `Decoder::new(reader)` без ожидания полного скачивания.

### Шаг 4. Обновление `PlayerService`
- В [`desktop/src/core/audio/player_service.rs`](file:///e:/vibecoding/Projects/yamusic-hud/desktop/src/core/audio/player_service.rs):
  - В `play_track_directly`: если трека нет в кэше, стартует прогрессивный стриминг.
  - Ожидаем накопления initial threshold (256 КБ или `is_finished`), после чего немедленно шлём `PlayStream`.
  - В фоновом таске по окончании загрузки полного файла отправляем `InternalPreloaded` для сохранения в RAM-кэш и запускаем `trigger_preload_next()`.

### Шаг 5. Тестирование и верификация
- Написать модульные тесты для `ProgressiveStreamReader` (чтение с опережением, ожидание по Condvar, Seek назад и вперед).
- Прогнать интеграционный тест `cargo test --workspace`.
- Собрать релиз `cargo build --release -p yamusic-desktop` и проверить задержку старта.

---

## 4. Критерии готовности (Definition of Done)
1. Время от клика по треку до первого звука снижается с 3–10 секунд до **< 500 мс** при холодном старте.
2. Воспроизведение трека идёт непрерывно без выпадений звука (underruns).
3. Pre-buffering и RAM-кэш (0 мс) продолжают работать для последующих треков.
4. Все 28+ тестов воркспейса зелёные.
5. Инварианты зафиксированы в `SYSTEM_INVARIANTS.md`.

---

# План: Интеграция скроблинга в ListenBrainz (Open-Source Music Scrobbling)

## 1. Контекст и цели
- **Цель:** дать пользователю возможность автоматически сохранять всю историю прослушиваний в открытый сервис **ListenBrainz** (MetaBrainz Foundation) с поддержкой автоматического ретранслирования в **Last.fm**.
- **Преимущества ListenBrainz:**
  - 100% Open Source, некоммерческий, бесплатный навсегда;
  - Простой и чистый JSON REST API (без устаревших MD5-подписей и сессий Last.fm);
  - Встроенный в профиль ListenBrainz переключатель «Скробблить в Last.fm» закрывает сразу две платформы одним сетевым запросом.

---

## 2. Спецификация API ListenBrainz
- **Базовый URL:** `https://api.listenbrainz.org/1`
- **Авторизация:** заголовок `Authorization: Token <USER_TOKEN>` (токен генерируется бесплатно в профиле ListenBrainz).
- **Эндпоинт отправки:** `POST https://api.listenbrainz.org/1/submit-listens`
- **Типы событий:**
  1. `listen_type: "playing_now"` — отправляется в момент старта трека (отображение статуса «Слушает сейчас» в профиле).
  2. `listen_type: "single"` — отправляется при прослушивании > 50% длительности трека или после 4 минут (официальный стандарт скробблинга).
- **Формат полезной нагрузки (JSON):**
  ```json
  {
    "listen_type": "single",
    "payload": [
      {
        "listened_at": 1731000000,
        "track_metadata": {
          "artist_name": "Twenty One Pilots",
          "track_name": "Chlorine",
          "release_name": "Trench",
          "additional_info": {
            "media_player": "YaMusic Native",
            "submission_client": "yamusic-desktop",
            "duration_ms": 324000
          }
        }
      }
    ]
  }
  ```

---

## 3. Архитектура и шаги реализации в клиенте

### Шаг 1. Конфигурация (`desktop/src/core/config.rs`)
- Добавить в `AppConfig` поля:
  - `listenbrainz_enabled: bool` (по умолчанию `false`);
  - `listenbrainz_token: Option<String>` (персистентный User Token из `%APPDATA%\yamusic-desktop\config.json`).

### Шаг 2. Модуль клиента (`desktop/src/core/scrobbler/listenbrainz.rs`)
- Создать легковесный асинхронный клиент `ListenBrainzClient`:
  - `send_playing_now(track: &Track)`
  - `send_scrobble(track: &Track, listened_at_timestamp: u64)`
- Использовать уже существующий `reqwest` с таймаутом 5 секунд.
- Ошибки сети логировать тихо и не прерывать воспроизведение.

### Шаг 3. Интеграция в `PlayerService` (`desktop/src/core/audio/player_service.rs`)
- При старте трека (`TrackStarted`):
  - Сбрасывать счетчик прослушанного времени трека;
  - Если скроблинг включен, в фоне слать `playing_now`.
- При обновлении позиции (`PositionUpdated`):
  - Отслеживать момент достижения 50% длительности (или 240 секунд);
  - Однократно отправлять `single` скроббл для текущего трека (флаг `has_scrobbled_current: bool` для защиты от повторов).

### Шаг 4. Настройки в GUI (`desktop/src/ui/mod.rs`, раздел «Настройки»)
- Чекбокс `☑ Включить скроблинг в ListenBrainz`.
- Поле для ввода токена с маскированием и кнопка «Проверить подключение».
- Кликабельная ссылка `Получить токен на listenbrainz.org/profile/`.
- Подсказка: *«Для синхронизации с Last.fm включите привязку аккаунта в настройках профиля ListenBrainz»*.

