# Спецификация внутренних механизмов Яндекс Музыки (Reverse Engineering Data)

Документ фиксирует результаты статического реверс-инжиниринга официального десктопного клиента Яндекс Музыки (v5.122.0, `app.asar`) с помощью REA и анализа локальных хранилищ.

---

## 1. Параметры авторизации и OAuth

- **Официальный Client ID для OAuth (Implicit Flow / Web/Desktop):** `23cabbbdc6cd418abb4b39c32c41195d`
- **Electron Client ID (Deep Link):** `97fe03033fa34407ac9bcf91d5afed5b` (Callback: `music-application://desktop/oauth`)
- **OAuth Host:** `https://oauth.yandex.ru`
- **Passport Host:** `https://passport.yandex.ru`
- **Origin приложения:** `music_desktop`

### Механизм авторизации в официальном клиенте:
1. Официальный Electron-клиент использует cookie-сессию Chromium из `%APPDATA%\YandexMusic\Network\Cookies` (`Session_id`, `yandex_login`, `yandexuid`).
2. В веб-части (Next.js) клиент выполняет OAuth авторизацию по протоколу Authorization Code / Implicit Flow с вышеуказанным `clientId`.
3. Токены `y0_...` в локальном хранилище имеют ограниченный срок жизни (TTL 30-90 дней) и привязаны к `oauthState`.

---

## 2. Секретные ключи плеера (Player Secret Keys)

В бандле `app.asar` зашиты платформенные секретные ключи:

| Платформа | Значение Secret Key |
|---|---|
| **Windows (`win32`)** | `kzqU4XhfCaY6B6JTHODeq5` |
| **macOS (`darwin`)** | `uz0zSpaYCLmgk6C7YLdo5F` |
| **Linux (`linux`)** | `uVNvVMAvdrvjtwN0VlhEt2` |
| **Web (`web`)** | `7tvSmFbyf5hJnIHhCimDDD` |

---

## 3. Генерация прямой ссылки на MP3/AAC аудиопоток

1. **Эндпоинт метаданных:** `GET https://api.music.yandex.net/tracks/{track_id}/download-info`
2. **Запрос к downloadInfoUrl:** возвращает XML с полями `<host>`, `<path>`, `<ts>`, `<s>`.
3. **Соль (Salt):** `XGRlBW9FXlekgbPrRHuSiA`
4. **Алгоритм подписи:**
   ```rust
   let path_sliced = path.strip_prefix('/').unwrap_or(path);
   let to_hash = format!("{}{}{}", SALT, path_sliced, s);
   let hash = md5_hex(to_hash);
   let final_url = format!("https://{}/get-mp3/{}/{}{}", host, hash, ts, path);
   ```

---

## 4. Контракты «Моей Волны» (Rotor API)

- **Базовый seed:** `user:onyourwave`
- **Инициализация сессии:** `POST /rotor/session/new`
   - Полезная нагрузка: `{ seeds: ["user:onyourwave"], includeTracksInResponse: true }`
- **Получение треков в сессии:** `POST /rotor/session/{radioSessionId}/tracks`
- **Обратная связь (Feedback):** `POST /rotor/session/{radioSessionId}/feedback/`
   - Типы событий: `trackStarted`, `trackFinished`, `skip`, `radioStarted`.

---

## 5. Архитектура воспроизведения аудио (Sonata / YASP Engine)

Результаты анализа JS-бандлов оригинального клиента (`app.asar`, чанки `1358.js`, `6680.js`, `layout.js`):

1. **Аудио-движок:**
   - Внутреннее имя аудиосистемы — **Sonata**.
   - Базовый класс плеера — **YASP** (`window.Ya.YaspAudioElement` / `yasp.js`).
2. **Потоковый старт (Chunked Streaming):**
   - Клиент **не скачивает** весь MP3/AAC файл (6–10 МБ) перед запуском.
   - Используется порог первичной буферизации `bufferGoal: 2` (ровно **2 секунды звука** или ~64–96 КБ данных MP3 320 kbps).
   - Воспроизведение стартует немедленно по событию готовности 2 секунд (`waitForPlayingOrYaspError`), а остальная часть потока догружается в фоне чанками через HTTP Range-запросы (`Range: bytes=...`).
3. **Упреждающая предзагрузка очереди (Pre-buffering):**
   - Метод: `preloadSrc({ entity, bufferGoal: 2, positionSec })`.
   - Конфигурация: `this.config.entitiesToPreloadSourceCount`.
   - Пока проигрывается текущий трек, клиент заранее в фоновом режиме загружает и буферизирует следующий трек, обеспечивая нулевую задержку (**0 мс**) при переходе.

---

## 6. Коллекция и любимые треки (Playlists API)

- **Плейлист «Мне нравится» (Liked Tracks):**
  - Эндпоинт: `GET https://api.music.yandex.net:443/users/{uid}/playlists/3`
  - Заголовки: `Authorization: OAuth {token}`
  - Ответ: JSON со списком объектов `tracks`, где каждый элемент содержит метаданные трека (`id`, `title`, `artists`, `durationMs`, `coverUri`, `albums`).
- **Синхронизация библиотеки:**
  - Отметка лайка / дизлайка: `POST /users/{uid}/likes/tracks/add` и `remove`.

---

## 7. Пользовательские плейлисты (User Playlists API)

1. **Список плейлистов пользователя:**
   - Эндпоинт: `GET https://api.music.yandex.net/users/{uid}/playlists/list`
   - Ответ: Массив объектов `Playlist` (без треков для экономии трафика).
   - Поля: `uid`, `kind`, `title`, `description`, `trackCount`, `cover` (мозаика или одиночная обложка), `ogImage`, `owner`.

2. **Сохранённые (понравившиеся) плейлисты пользователя:**
   - Эндпоинт: `GET https://api.music.yandex.net/users/{uid}/likes/playlists`
   - Это чужие плейлисты, сохранённые пользователем себе; в `/playlists/list` их нет (там только собственные).
   - Ответ — обёртки `[{playlist, timestamp}]`, не голые `Playlist` (как `likes/albums`).
   - Инвариант: такой плейлист принадлежит другому uid и грузится только как `GET /users/{owner_uid}/playlists/{kind}`; запрос под uid текущего аккаунта возвращает 404 `playlist-not-found`.

3. **Получение плейлиста с треками:**
   - Эндпоинт: `GET https://api.music.yandex.net/users/{uid}/playlists/{kind}?rich-tracks=true`
   - Параметр `rich-tracks=true` обязателен: без него возвращаются только ID треков вместо полных объектов.
   - Ответ: Объект `Playlist` с полем `tracks: Vec<PlaylistItem>`, где каждый элемент содержит полный объект `track` (`Track`).

4. **Обложки плейлистов:**
   - Шаблон размера: `%%` заменяется на `{size}x{size}` (например, `200x200`).
   - Форматы: одиночная обложка (`cover.uri`), мозаика из 4 треков (`cover.itemsUri`), либо соц-обложка (`ogImage`).

5. **Создание плейлиста:**
   - Эндпоинт: `POST https://api.music.yandex.net/users/{uid}/playlists/create`
   - Форма: `title={название}&visibility=public`
   - Ответ: Созданный объект `Playlist` (`revision: 1`, уникальный `kind`).

6. **Удаление плейлиста:**
   - Эндпоинт: `POST https://api.music.yandex.net/users/{uid}/playlists/{kind}/delete`
   - Форма: пустая (требуется OAuth авторизация).

7. **Модификация состава плейлиста (Change Diff API):**
   - Эндпоинт: `POST https://api.music.yandex.net/users/{uid}/playlists/{kind}/change`
   - Форма: `revision={rev}&diff={json_operations}`
   - **Добавление трека:**
     ```json
     [
       {
         "op": "insert",
         "at": 0,
         "tracks": [{ "id": 147742115, "albumId": 40455540 }]
       }
     ]
     ```
     *Инвариант:* поле альбома сериализуется строго как `"albumId"` (camelCase). Позиция `at: 0` вставляет трек на первое место вверху списка (в начало), как в официальном клиенте.
   - **Удаление трека (включая пакетное удаление всех дубликатов):**
     ```json
     [
       { "op": "delete", "from": 84, "to": 85 },
       { "op": "delete", "from": 79, "to": 80 }
     ]
     ```
     *Инвариант:* при удалении нескольких позиций (дубликатов) diff-операции должны следовать строго в порядке убывания индексов (`from` от большего к меньшему). Это гарантирует, что удаление элемента с большим индексом не смещает позиции предшествующих элементов, и все копии трека удаляются с сервера за 1 сетевой запрос.

---

## 8. Альбомы и дискография исполнителей (Albums & Artists API)

1. **Получение альбома с треками:**
   - Эндпоинт: `GET https://api.music.yandex.net/albums/{album_id}/with-tracks`
   - Ответ: Объект `Album`, содержащий поля `id`, `title`, `year`, `genre`, `coverUri`, `trackCount`, `artists: Vec<Artist>` и двумерный массив дисков/томов `volumes: Vec<Vec<Track>>`.
   - Особенность: вложенные в `volumes` треки не содержат собственных полей `coverUri` и `albums` — они обогащаются метаданными родительского альбома при распаковке (`Album::into_tracks`).

2. **Профиль и дискография исполнителя:**
   - Эндпоинт: `GET https://api.music.yandex.net/artists/{artist_id}/brief-info`
   - Ответ: Объект `ArtistBriefInfo` с профилем артиста (`artist`), топ-треками (`popularTracks: Vec<Track>`), дискографией альбомов и синглов (`albums: Vec<Album>`), сборниками (`alsoAlbums`), последними релизами (`lastReleases: Vec<Album>`) и похожими исполнителями (`similarArtists`).
   - Особенность: `albums` обновляется с задержкой после публикации; только что вышедший релиз может уже присутствовать в `lastReleases`, но ещё отсутствовать в `albums`/`alsoAlbums`. `lastReleases` заполняется спорадически (у части артистов пустой).

3. **Полный каталог треков исполнителя:**
   - Эндпоинт: `GET https://api.music.yandex.net/artists/{artist_id}/tracks?page=0&page-size=150`
   - Ответ: Объект `ArtistTracksPage` с пагинатором `pager` и массивом всех треков артиста `tracks: Vec<Track>`. Запрашивается параллельно (`tokio::join!`) с `brief-info` при открытии карточки исполнителя.
