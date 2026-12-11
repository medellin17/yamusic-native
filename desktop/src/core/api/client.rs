use md5::{Digest, Md5};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, USER_AGENT};
use reqwest::Client;
use std::time::Duration;

use super::models::{
    AccountStatus, Album, AlbumWithTracks, ApiResponse, Artist, ArtistBriefInfo, ArtistTracksPage,
    DiffTrackItem, DownloadInfoItem, DownloadInfoXml, FeedbackEvent, GeneratedPlaylist,
    LandingChartResult, LandingPersonalPlaylistsResult, LikedAlbumIdItem, LikedArtistIdItem,
    LikedPlaylistItem, Playlist, PlaylistDiffOperation, PlaylistVisibility, SearchResult,
    StationTracksResult, Track,
};

pub const DEFAULT_SALT: &str = "XGRlBW9FXlekgbPrRHuSiA";
const BASE_URL: &str = "https://api.music.yandex.net";
const APP_USER_AGENT: &str = "YandexMusic/2024.08.1 (Windows NT 10.0; Win64; x64)";

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("Сетевая ошибка: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Ошибка парсинга XML: {0}")]
    Xml(#[from] quick_xml::DeError),
    #[error("Ошибка формата данных: {0}")]
    Format(String),
    #[error("Ошибка API: {0}")]
    Api(String),
}

impl ApiError {
    /// Проверяет, является ли ошибка признаком недействительного/протухшего токена (401/403)
    pub fn is_auth_error(&self) -> bool {
        match self {
            ApiError::Network(err) => {
                err.status() == Some(reqwest::StatusCode::UNAUTHORIZED)
                    || err.status() == Some(reqwest::StatusCode::FORBIDDEN)
            }
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct YandexApiClient {
    client: Client,
    media_client: Client,
    pub token: String,
}

impl YandexApiClient {
    pub fn new(token: String) -> Self {
        let mut headers = HeaderMap::new();
        let auth_val = format!("OAuth {}", token.trim());
        if let Ok(hv) = HeaderValue::from_str(&auth_val) {
            headers.insert(AUTHORIZATION, hv);
        }
        headers.insert(USER_AGENT, HeaderValue::from_static(APP_USER_AGENT));

        let client = Client::builder()
            .default_headers(headers)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .build()
            .expect("Failed to create reqwest client");

        let mut media_headers = HeaderMap::new();
        media_headers.insert(USER_AGENT, HeaderValue::from_static(APP_USER_AGENT));

        let media_client = Client::builder()
            .default_headers(media_headers)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .build()
            .expect("Failed to create media reqwest client");

        Self {
            client,
            media_client,
            token,
        }
    }

    /// Проверяет статус аккаунта и наличие подписки Яндекс Плюс
    pub async fn get_account_status(&self) -> Result<AccountStatus, ApiError> {
        let url = format!("{BASE_URL}/account/status");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<AccountStatus> = resp.json().await?;
        Ok(body.result)
    }

    /// Получает список всех плейлистов пользователя (без треков)
    /// GET /users/{uid}/playlists/list
    pub async fn get_user_playlists(&self, uid: u64) -> Result<Vec<Playlist>, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/playlists/list");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<Vec<Playlist>> = resp.json().await?;
        Ok(body.result)
    }

    /// Получает список сохранённых (понравившихся) плейлистов пользователя.
    /// Это чужие плейлисты, которые пользователь сохранил себе: в
    /// `/playlists/list` их нет (там только собственные), а каждый такой
    /// плейлист принадлежит другому uid — грузить его надо по uid владельца.
    /// GET /users/{uid}/likes/playlists
    pub async fn get_liked_playlists(&self, uid: u64) -> Result<Vec<Playlist>, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/playlists");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        // Ответ — обёртки {playlist, timestamp}, не голые плейлисты
        let body: ApiResponse<Vec<LikedPlaylistItem>> = resp.json().await?;
        Ok(body.result.into_iter().map(|it| it.playlist).collect())
    }

    /// Получает метаданные и треки конкретного плейлиста пользователя по его kind
    /// GET /users/{uid}/playlists/{kind}?rich-tracks=true
    pub async fn get_playlist_by_kind(&self, uid: u64, kind: u64) -> Result<Playlist, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/playlists/{kind}");
        let resp = self
            .client
            .get(&url)
            .query(&[("rich-tracks", "true")])
            .send()
            .await?
            .error_for_status()?;
        let body: ApiResponse<Playlist> = resp.json().await?;
        Ok(body.result)
    }

    /// Получает треки конкретного плейлиста
    pub async fn get_playlist_tracks(&self, uid: u64, kind: u64) -> Result<Vec<Track>, ApiError> {
        let playlist = self.get_playlist_by_kind(uid, kind).await?;
        Ok(playlist.into_tracks())
    }

    /// Получает список любимых треков пользователя (плейлист 3 "Мне нравится")
    pub async fn get_liked_tracks(&self, uid: u64) -> Result<Vec<Track>, ApiError> {
        self.get_playlist_tracks(uid, 3).await
    }

    /// Получает список id сохраненных (лайкнутых) альбомов пользователя
    /// без метаданных: лёгкий GET /users/{uid}/likes/albums,
    /// возвращает только `id` и `timestamp` (идемпотентно, ~10 мс).
    pub async fn get_liked_album_ids(&self, uid: u64) -> Result<Vec<String>, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/albums");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<Vec<LikedAlbumIdItem>> = resp.json().await?;
        Ok(body
            .result
            .iter()
            .filter_map(|it| it.get_id())
            .map(|id| id.to_string())
            .collect())
    }

    /// Получает список сохраненных (лайкнутых) альбомов пользователя.
    /// GET /users/{uid}/likes/albums -> POST /albums (пакетная загрузка метаданных)
    pub async fn get_liked_albums(&self, uid: u64) -> Result<Vec<Album>, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/albums");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<Vec<LikedAlbumIdItem>> = resp.json().await?;

        let items = body.result;
        if items.is_empty() {
            return Ok(Vec::new());
        }

        // Если элементы уже содержат полные данные альбома
        let already_full: Vec<Album> = items.iter().filter_map(|it| it.album.clone()).collect();
        if already_full.len() == items.len() {
            return Ok(already_full);
        }

        // Иначе запрашиваем метаданные альбомов пакетами (до 100 за запрос) через POST /albums
        let album_ids: Vec<String> = items
            .iter()
            .filter_map(|it| it.get_id())
            .map(|id| id.to_string())
            .collect();
        if album_ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut albums = Vec::new();
        for chunk in album_ids.chunks(100) {
            let ids_param = chunk.join(",");
            let post_url = format!("{BASE_URL}/albums");
            let resp = self
                .client
                .post(&post_url)
                .form(&[("album-ids", ids_param.as_str())])
                .send()
                .await?
                .error_for_status()?;
            let chunk_res: ApiResponse<Vec<Album>> = resp.json().await?;
            albums.extend(chunk_res.result);
        }

        Ok(albums)
    }

    /// Получает чарт (Топ-100 треков).
    /// chart_type: None или Some("russia") для чарта России, Some("world") для мирового чарта.
    /// GET /landing3/chart или GET /landing3/chart/{chart_type}
    pub async fn get_chart(&self, chart_type: Option<&str>) -> Result<Playlist, ApiError> {
        let url = match chart_type {
            Some(t) if !t.is_empty() => format!("{BASE_URL}/landing3/chart/{t}"),
            _ => format!("{BASE_URL}/landing3/chart"),
        };
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<LandingChartResult> = resp.json().await?;
        Ok(body.result.chart)
    }

    /// Получает список умных персональных плейлистов дня («Плейлист дня», «Премьера», «Дежавю», «Тайник»).
    /// Работает через быстрый эндпоинт GET /landing3?blocks=personalplaylists (~160 мс).
    pub async fn get_personal_playlists(&self) -> Result<Vec<GeneratedPlaylist>, ApiError> {
        let url = format!("{BASE_URL}/landing3?blocks=personalplaylists");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<LandingPersonalPlaylistsResult> = resp.json().await?;

        let playlists = body
            .result
            .blocks
            .into_iter()
            .flat_map(|b| b.entities)
            .map(|e| e.data)
            .collect();

        Ok(playlists)
    }

    /// Загружает полный список треков для сгенерированного умного плейлиста.
    /// Использует его индивидуальные uid и kind через GET /users/{uid}/playlists/{kind}?rich-tracks=true.
    pub async fn get_generated_playlist_tracks(
        &self,
        playlist: &GeneratedPlaylist,
    ) -> Result<Vec<Track>, ApiError> {
        let uid = playlist.data.uid.ok_or_else(|| {
            ApiError::Format("Отсутствует UID в сгенерированном плейлисте".to_string())
        })?;
        let kind = playlist.data.kind.ok_or_else(|| {
            ApiError::Format("Отсутствует kind в сгенерированном плейлисте".to_string())
        })?;
        self.get_playlist_tracks(uid, kind).await
    }

    /// Получает метаданные альбома с полным списком треков по всем дискам (`volumes`)
    /// GET /albums/{album_id}/with-tracks
    pub async fn get_album_with_tracks(&self, album_id: u64) -> Result<AlbumWithTracks, ApiError> {
        let url = format!("{BASE_URL}/albums/{album_id}/with-tracks");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<AlbumWithTracks> = resp.json().await?;
        Ok(body.result)
    }

    /// Получает полный список треков исполнителя с пагинацией
    /// GET /artists/{artist_id}/tracks?page={page}&page-size={page_size}
    pub async fn get_artist_tracks(
        &self,
        artist_id: u64,
        page: u32,
        page_size: u32,
    ) -> Result<Vec<Track>, ApiError> {
        let url = format!("{BASE_URL}/artists/{artist_id}/tracks");
        let resp = self
            .client
            .get(&url)
            .query(&[
                ("page", page.to_string()),
                ("page-size", page_size.to_string()),
            ])
            .send()
            .await?
            .error_for_status()?;
        let body: ApiResponse<ArtistTracksPage> = resp.json().await?;
        Ok(body.result.tracks)
    }

    /// Получает сводную информацию, дискографию и полный каталог треков исполнителя
    /// GET /artists/{artist_id}/brief-info + GET /artists/{artist_id}/tracks
    pub async fn get_artist_brief_info(&self, artist_id: u64) -> Result<ArtistBriefInfo, ApiError> {
        let brief_url = format!("{BASE_URL}/artists/{artist_id}/brief-info");
        let brief_fut = async {
            let resp = self
                .client
                .get(&brief_url)
                .send()
                .await?
                .error_for_status()?;
            let body: ApiResponse<ArtistBriefInfo> = resp.json().await?;
            Ok::<ArtistBriefInfo, ApiError>(body.result)
        };
        let tracks_fut = self.get_artist_tracks(artist_id, 0, 150);

        let (brief_res, tracks_res) = tokio::join!(brief_fut, tracks_fut);
        let mut info = brief_res?;
        if let Ok(tracks) = tracks_res {
            if !tracks.is_empty() {
                info.all_tracks = tracks;
            }
        }
        if info.all_tracks.is_empty() {
            info.all_tracks = info.popular_tracks.clone();
        }
        Ok(info)
    }

    /// Запрашивает следующую пачку треков для любой станции Rotor API
    /// (например, "user:onyourwave", "genre:rock", "genre:pop", "artist:41126", "activity:work" и т.д.)
    pub async fn get_station_tracks(
        &self,
        station_id: &str,
        prev_track_id: Option<&str>,
    ) -> Result<StationTracksResult, ApiError> {
        let url = format!("{BASE_URL}/rotor/station/{station_id}/tracks");
        let mut req = self.client.get(&url).query(&[("settings2", "true")]);
        if let Some(prev) = prev_track_id {
            req = req.query(&[("queue", prev)]);
        }
        let resp = req.send().await?.error_for_status()?;
        let body: ApiResponse<StationTracksResult> = resp.json().await?;
        Ok(body.result)
    }

    /// Запрашивает следующую пачку треков для стандартной «Моей Волны» (user:onyourwave)
    pub async fn get_wave_tracks(
        &self,
        prev_track_id: Option<&str>,
    ) -> Result<StationTracksResult, ApiError> {
        self.get_station_tracks("user:onyourwave", prev_track_id)
            .await
    }

    /// Получает список вариантов загрузки трека (битрейты, кодеки)
    pub async fn get_download_info(
        &self,
        track_id: &str,
    ) -> Result<Vec<DownloadInfoItem>, ApiError> {
        let url = format!("{BASE_URL}/tracks/{track_id}/download-info");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<Vec<DownloadInfoItem>> = resp.json().await?;
        Ok(body.result)
    }

    /// Получает прямую рабочую ссылку на MP3/AAC аудиопоток трека
    pub async fn get_stream_url(&self, track_id: &str) -> Result<String, ApiError> {
        let items = self.get_download_info(track_id).await?;

        // Выбираем аудиопоток с максимальным битрейтом (320 kbps > 192 kbps > 128 kbps), отдавая приоритет MP3
        let best_item = items
            .iter()
            .filter(|i| i.codec == "mp3")
            .max_by_key(|i| i.bitrate_in_kbps)
            .or_else(|| items.iter().max_by_key(|i| i.bitrate_in_kbps))
            .ok_or_else(|| ApiError::Format("Download info list is empty".to_string()))?;

        // Запрашиваем XML метаданные стрима
        let xml_resp = self
            .client
            .get(&best_item.download_info_url)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        let meta: DownloadInfoXml = quick_xml::de::from_str(&xml_resp)?;
        let direct_url =
            generate_stream_url(&meta.host, &meta.path, &meta.ts, &meta.s, DEFAULT_SALT);
        Ok(direct_url)
    }

    /// Скачивает аудиофайл трека в буфер памяти (Vec<u8>)
    pub async fn download_track_bytes(&self, stream_url: &str) -> Result<Vec<u8>, ApiError> {
        let resp = self
            .media_client
            .get(stream_url)
            .send()
            .await?
            .error_for_status()?;
        let bytes = resp.bytes().await?;
        Ok(bytes.to_vec())
    }

    /// Запускает асинхронное потоковое скачивание аудиофайла чанками в ProgressiveStreamBuffer
    pub async fn stream_track_into_buffer(
        &self,
        stream_url: &str,
        buffer: crate::core::audio::ProgressiveStreamBuffer,
    ) -> Result<(), ApiError> {
        let mut resp = self
            .media_client
            .get(stream_url)
            .send()
            .await?
            .error_for_status()?;
        if let Some(len) = resp.content_length() {
            buffer.set_total_size(len);
        }

        while let Some(chunk_res) = resp.chunk().await.transpose() {
            if buffer.is_aborted() {
                return Ok(());
            }
            match chunk_res {
                Ok(chunk) => {
                    buffer.append_chunk(&chunk);
                }
                Err(e) => {
                    let err_msg = format!("Ошибка чтения потока: {e}");
                    buffer.set_error(err_msg.clone());
                    return Err(ApiError::Network(e));
                }
            }
        }

        buffer.finish();
        Ok(())
    }

    /// Отправляет feedback-событие для обучения «Моей Волны» по конкретной станции
    pub async fn send_station_feedback(
        &self,
        station_id: &str,
        event: &FeedbackEvent<'_>,
    ) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/rotor/station/{station_id}/feedback");
        let _ = self.client.post(&url).json(event).send().await?;
        Ok(())
    }

    /// Отправляет feedback-событие для обучения «Моей Волны»
    pub async fn send_feedback(&self, event: &FeedbackEvent<'_>) -> Result<(), ApiError> {
        self.send_station_feedback("user:onyourwave", event).await
    }

    /// Ставит лайк треку (добавляет в «Мне нравится»)
    pub async fn like_track(&self, uid: u64, track_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/tracks/add-multiple");
        let params = [("track-ids", track_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Снимает лайк с трека (удаляет из «Мне нравится»)
    pub async fn unlike_track(&self, uid: u64, track_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/tracks/remove");
        let params = [("track-ids", track_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Ставит лайк альбому (добавляет в сохраненные альбомы)
    pub async fn like_album(&self, uid: u64, album_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/albums/add-multiple");
        let params = [("album-ids", album_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Снимает лайк с альбома (удаляет из сохраненных альбомов)
    pub async fn unlike_album(&self, uid: u64, album_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/albums/remove");
        let params = [("album-ids", album_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Выполняет поиск по каталогу Яндекс Музыки (лучший результат, треки, артисты, альбомы, плейлисты)
    /// GET /search?text={query}&type=all&page=0&nocorrect=false
    /// Десериализует через промежуточный `serde_json::Value`, так как эндпоинт `/search` Яндекс Музыки
    /// возвращает дублирующийся ключ `"albums"` внутри одного и того же JSON-объекта `Track`.
    pub async fn search(&self, query: &str) -> Result<SearchResult, ApiError> {
        let url = format!("{BASE_URL}/search");
        let resp = self
            .client
            .get(&url)
            .query(&[
                ("text", query),
                ("type", "all"),
                ("page", "0"),
                ("nocorrect", "false"),
            ])
            .send()
            .await?
            .error_for_status()?;
        let val: serde_json::Value = resp.json().await?;
        let result_val = val
            .get("result")
            .cloned()
            .ok_or_else(|| ApiError::Format("Missing 'result' in /search response".to_string()))?;
        let res: SearchResult = serde_json::from_value(result_val)
            .map_err(|e| ApiError::Format(format!("Ошибка разбора результатов поиска: {e}")))?;
        Ok(res)
    }

    /// Создает новый пользовательский плейлист
    /// POST /users/{uid}/playlists/create
    pub async fn create_playlist(
        &self,
        uid: u64,
        title: &str,
        visibility: PlaylistVisibility,
    ) -> Result<Playlist, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/playlists/create");
        let params = [("title", title), ("visibility", visibility.as_str())];
        let resp = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        let body: ApiResponse<Playlist> = resp.json().await?;
        Ok(body.result)
    }

    /// Применяет diff-операции к плейлисту пользователя (добавление, удаление треков)
    /// POST /users/{uid}/playlists/{kind}/change
    pub async fn change_playlist(
        &self,
        uid: u64,
        kind: u64,
        revision: u64,
        diff: &[PlaylistDiffOperation],
    ) -> Result<Playlist, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/playlists/{kind}/change");
        let diff_json = serde_json::to_string(diff)
            .map_err(|e| ApiError::Format(format!("Ошибка сериализации diff: {e}")))?;
        let rev_str = revision.to_string();
        let kind_str = kind.to_string();
        let params = [
            ("kind", kind_str.as_str()),
            ("revision", rev_str.as_str()),
            ("diff", diff_json.as_str()),
        ];
        let resp = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        let body: ApiResponse<Playlist> = resp.json().await?;
        Ok(body.result)
    }

    /// Добавляет пачку треков в плейлист по указанной позиции
    pub async fn add_tracks_to_playlist(
        &self,
        uid: u64,
        kind: u64,
        revision: u64,
        at: usize,
        tracks: Vec<DiffTrackItem>,
    ) -> Result<Playlist, ApiError> {
        let diff = vec![PlaylistDiffOperation::Insert { at, tracks }];
        self.change_playlist(uid, kind, revision, &diff).await
    }

    /// Добавляет один трек в плейлист по указанной позиции
    pub async fn add_track_to_playlist(
        &self,
        uid: u64,
        kind: u64,
        revision: u64,
        at: usize,
        track_id: u64,
        album_id: Option<u64>,
    ) -> Result<Playlist, ApiError> {
        let item = DiffTrackItem {
            id: track_id,
            album_id,
        };
        self.add_tracks_to_playlist(uid, kind, revision, at, vec![item])
            .await
    }

    /// Удаляет один трек из плейлиста по его порядковому номеру (позиции 0..N)
    pub async fn remove_track_from_playlist(
        &self,
        uid: u64,
        kind: u64,
        revision: u64,
        position: usize,
    ) -> Result<Playlist, ApiError> {
        let diff = vec![PlaylistDiffOperation::Delete {
            from: position,
            to: position + 1,
        }];
        self.change_playlist(uid, kind, revision, &diff).await
    }

    /// Удаляет все копии трека по списку позиций (позиции должны быть отсортированы по убыванию)
    pub async fn remove_track_positions_from_playlist(
        &self,
        uid: u64,
        kind: u64,
        revision: u64,
        positions_descending: &[usize],
    ) -> Result<Playlist, ApiError> {
        if positions_descending.is_empty() {
            return self.get_playlist_by_kind(uid, kind).await;
        }
        let diff: Vec<PlaylistDiffOperation> = positions_descending
            .iter()
            .map(|&pos| PlaylistDiffOperation::Delete {
                from: pos,
                to: pos + 1,
            })
            .collect();
        self.change_playlist(uid, kind, revision, &diff).await
    }

    /// Удаляет пользовательский плейлист
    /// POST /users/{uid}/playlists/{kind}/delete
    pub async fn delete_playlist(&self, uid: u64, kind: u64) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/playlists/{kind}/delete");
        let _ = self.client.post(&url).send().await?.error_for_status()?;
        Ok(())
    }

    /// Получает список сохраненных (лайкнутых) исполнителей пользователя.
    /// GET /users/{uid}/likes/artists -> при необходимости POST /artists (пакетная загрузка метаданных)
    pub async fn get_liked_artists(&self, uid: u64) -> Result<Vec<Artist>, ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/artists");
        let resp = self.client.get(&url).send().await?.error_for_status()?;
        let body: ApiResponse<Vec<LikedArtistIdItem>> = resp.json().await?;

        let items = body.result;
        if items.is_empty() {
            return Ok(Vec::new());
        }

        // Если элементы уже содержат полные данные артиста
        let already_full: Vec<Artist> = items.iter().filter_map(|it| it.artist.clone()).collect();
        if !already_full.is_empty() {
            return Ok(already_full);
        }

        // Иначе запрашиваем метаданные артистов пакетами (до 100 за запрос) через POST /artists
        let artist_ids: Vec<String> = items
            .iter()
            .filter_map(|it| it.get_id())
            .map(|id| id.to_string())
            .collect();
        if artist_ids.is_empty() {
            return Ok(already_full);
        }

        let mut artists = Vec::new();
        for chunk in artist_ids.chunks(100) {
            let ids_param = chunk.join(",");
            let post_url = format!("{BASE_URL}/artists");
            let resp = self
                .client
                .post(&post_url)
                .form(&[("artist-ids", ids_param.as_str())])
                .send()
                .await?
                .error_for_status()?;
            let chunk_res: ApiResponse<Vec<Artist>> = resp.json().await?;
            artists.extend(chunk_res.result);
        }

        if artists.is_empty() {
            Ok(already_full)
        } else {
            Ok(artists)
        }
    }

    /// Ставит лайк исполнителю (добавляет в сохраненные исполнители)
    pub async fn like_artist(&self, uid: u64, artist_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/artists/add-multiple");
        let params = [("artist-ids", artist_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }

    /// Снимает лайк с исполнителя (удаляет из сохраненных исполнителей)
    pub async fn unlike_artist(&self, uid: u64, artist_id: &str) -> Result<(), ApiError> {
        let url = format!("{BASE_URL}/users/{uid}/likes/artists/remove");
        let params = [("artist-ids", artist_id)];
        let _ = self
            .client
            .post(&url)
            .form(&params)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

/// Вычисляет подписанный URL аудиопотока по спецификации Яндекс Музыки
pub fn generate_stream_url(host: &str, path: &str, ts: &str, s: &str, salt: &str) -> String {
    let path_normalized = path.strip_prefix('/').unwrap_or(path);
    let to_hash = format!("{}{}{}", salt, path_normalized, s);

    let mut hasher = Md5::new();
    hasher.update(to_hash.as_bytes());
    let hash = format!("{:x}", hasher.finalize());

    let final_path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    };

    format!("https://{}/get-mp3/{}/{}{}", host, hash, ts, final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stream_url_generation() {
        let host = "s123iva.storage.yandex.net";
        let path = "/get-mp3/0123456789abcdef/track";
        let ts = "1234567890";
        let s = "abcdef123456";

        let url = generate_stream_url(host, path, ts, s, DEFAULT_SALT);
        assert!(url.starts_with("https://s123iva.storage.yandex.net/get-mp3/"));
        assert!(url.contains(&format!("/{ts}{path}")));
    }

    #[test]
    fn test_album_volumes_enrichment() {
        let json = r#"{
            "id": 554433,
            "title": "Test Album",
            "year": 2025,
            "coverUri": "avatars.yandex.net/get-music-content/123/abc/%%",
            "artists": [{"id": 777, "name": "Test Artist"}],
            "volumes": [
                [
                    {"id": 1001, "title": "Track 1", "durationMs": 180000, "artists": [{"id": 777, "name": "Test Artist"}]},
                    {"id": "1002", "title": "Track 2", "durationMs": 210000, "artists": [{"id": 777, "name": "Test Artist"}]}
                ]
            ]
        }"#;
        let album: AlbumWithTracks = serde_json::from_str(json).expect("Failed to parse Album");
        assert_eq!(album.id_u64(), Some(554433));
        assert_eq!(album.title_or_default(), "Test Album");

        let tracks = album.into_tracks();
        assert_eq!(tracks.len(), 2);
        assert_eq!(
            tracks[0].cover_url(200).as_deref(),
            Some("https://avatars.yandex.net/get-music-content/123/abc/200x200")
        );
        assert_eq!(
            tracks[0].albums.first().and_then(|a| a.id_u64()),
            Some(554433)
        );
    }

    /// Десериализация полной обёртки `ApiResponse<Vec<LikedAlbumIdItem>>`
    /// с смешанными числовыми и строковыми id (как в реальном API).
    #[test]
    fn test_liked_album_ids_deserialization() {
        let json = r#"{
            "invocationInfo": {"req-id": "123", "hostname": "hostname"},
            "result": [
                {"id": 123, "timestamp": "2023-08-11T19:17:40+00:00"},
                {"id": "456"},
                {"id": "789", "timestamp": "2021-01-22T20:31:01+00:00"}
            ]
        }"#;
        let body: ApiResponse<Vec<LikedAlbumIdItem>> =
            serde_json::from_str(json).expect("Failed to parse ApiResponse<Vec<LikedAlbumIdItem>>");
        assert_eq!(body.result.len(), 3);
        assert_eq!(body.result[0].get_id(), Some(123));
        assert_eq!(body.result[1].get_id(), Some(456));
        assert_eq!(body.result[2].get_id(), Some(789));
        assert_eq!(
            body.result[0].timestamp.as_deref(),
            Some("2023-08-11T19:17:40+00:00")
        );
    }

    #[test]
    fn test_artist_brief_info_deserialization() {
        let json = r#"{
            "artist": {
                "id": 9988,
                "name": "Cyber Artist",
                "genres": ["electronic", "synthwave"]
            },
            "albums": [
                {"id": 554433, "title": "First Album", "year": 2024, "trackCount": 10}
            ],
            "popularTracks": [
                {"id": 2001, "title": "Hit Song", "durationMs": 195000}
            ]
        }"#;
        let info: ArtistBriefInfo =
            serde_json::from_str(json).expect("Failed to parse ArtistBriefInfo");
        assert_eq!(info.artist.as_ref().and_then(|a| a.id_u64()), Some(9988));
        assert_eq!(info.albums.len(), 1);
        assert_eq!(info.popular_tracks.len(), 1);
    }

    #[test]
    fn test_track_resolved_artists_decomposed() {
        let json = r#"{
            "id": 9001,
            "title": "Collab Track",
            "durationMs": 180000,
            "artists": [
                {
                    "id": 111,
                    "name": "Artist One feat. Artist Two",
                    "decomposed": [
                        " feat. ",
                        {"id": 222, "name": "Artist Two"}
                    ]
                }
            ]
        }"#;
        let track: Track =
            serde_json::from_str(json).expect("Failed to parse Track with decomposed artists");
        let resolved = track.resolved_artists();
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0], ("Artist One".to_string(), Some(111)));
        assert_eq!(resolved[1], ("Artist Two".to_string(), Some(222)));
    }

    #[test]
    fn test_search_result_deserialization() {
        let json = r#"{
            "text": "oxxxymiron",
            "best": {
                "type": "artist",
                "result": {"id": 249991, "name": "Oxxxymiron"}
            },
            "tracks": {
                "total": 120,
                "perPage": 20,
                "results": [
                    {"id": 36781029, "title": "KONSTRUKT", "durationMs": 405000, "artists": [{"id": 249991, "name": "Oxxxymiron"}]}
                ]
            },
            "artists": {
                "total": 1,
                "perPage": 10,
                "results": [
                    {"id": 249991, "name": "Oxxxymiron", "genres": ["rusrap"]}
                ]
            },
            "albums": {
                "total": 15,
                "perPage": 10,
                "results": [
                    {"id": 2917265, "title": "ГОРГОРОД", "year": 2015, "trackCount": 11}
                ]
            }
        }"#;
        let res: SearchResult = serde_json::from_str(json).expect("Failed to parse SearchResult");
        assert_eq!(res.text.as_deref(), Some("oxxxymiron"));
        assert_eq!(res.tracks.as_ref().map(|t| t.results.len()), Some(1));
        assert_eq!(res.artists.as_ref().map(|a| a.results.len()), Some(1));
        assert_eq!(res.albums.as_ref().map(|al| al.results.len()), Some(1));
    }

    #[tokio::test]
    async fn test_live_search() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token);
            let res = client.search("oxxxymiron").await;
            println!(
                "LIVE SEARCH RESULT: {:?}",
                res.as_ref().map(|r| (
                    r.tracks.as_ref().map(|t| t.results.len()),
                    r.artists.as_ref().map(|a| a.results.len()),
                    r.albums.as_ref().map(|al| al.results.len()),
                ))
            );
            assert!(res.is_ok(), "Live search failed: {:?}", res.err());
        }
    }

    #[test]
    fn test_landing_chart_result_deserialization() {
        let json = r#"{
            "id": "TVF5Kj5J",
            "type": "chart",
            "title": "Треки, популярные на Яндекс Музыке прямо сейчас",
            "chartDescription": "Слушателей за день",
            "menu": {
                "items": [
                    { "title": "Россия", "url": "russia", "selected": true },
                    { "title": "Глобальный чарт", "url": "world", "selected": false }
                ]
            },
            "chart": {
                "uid": 414787002,
                "kind": 1076,
                "title": "Чарт",
                "trackCount": 1,
                "tracks": [
                    {
                        "id": 12345,
                        "track": {
                            "id": 12345,
                            "title": "Тестовый трек",
                            "durationMs": 180000,
                            "artists": [{"id": 1, "name": "Исполнитель"}],
                            "albums": []
                        },
                        "chart": {
                            "position": 1,
                            "progress": "same",
                            "listeners": 10000,
                            "shift": 0
                        }
                    }
                ]
            }
        }"#;
        let res: LandingChartResult =
            serde_json::from_str(json).expect("deserialize LandingChartResult");
        assert_eq!(res.chart.tracks.len(), 1);
        let tracks = res.chart.into_tracks();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Тестовый трек");
        assert_eq!(tracks[0].chart.as_ref().map(|c| c.position), Some(1));
    }

    #[tokio::test]
    async fn test_live_chart_and_personal_playlists() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token);
            let chart_res = client.get_chart(None).await;
            assert!(chart_res.is_ok(), "Get chart failed: {:?}", chart_res.err());
            let chart = chart_res.unwrap();
            assert!(!chart.tracks.is_empty(), "Chart tracks should not be empty");
            println!("LIVE CHART TRACKS COUNT: {}", chart.tracks.len());

            let playlists_res = client.get_personal_playlists().await;
            assert!(
                playlists_res.is_ok(),
                "Get personal playlists failed: {:?}",
                playlists_res.err()
            );
            let playlists = playlists_res.unwrap();
            assert!(
                !playlists.is_empty(),
                "Personal playlists should not be empty"
            );
            println!("LIVE PERSONAL PLAYLISTS COUNT: {}", playlists.len());
            for pl in &playlists {
                println!(
                    " - [{:?}] {} (uid: {:?}, kind: {:?})",
                    pl.kind_type(),
                    pl.data.title,
                    pl.data.uid,
                    pl.data.kind
                );
            }
        }
    }

    #[tokio::test]
    async fn test_live_liked_albums() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let albums_res = client.get_liked_albums(uid).await;
            assert!(
                albums_res.is_ok(),
                "Get liked albums failed: {:?}",
                albums_res.err()
            );
            let albums = albums_res.unwrap();
            println!("LIVE LIKED ALBUMS COUNT: {}", albums.len());
            for alb in albums.iter().take(5) {
                println!(
                    " - [{}] {} ({:?}) - {}",
                    alb.id_string(),
                    alb.title_or_default(),
                    alb.year,
                    alb.artist_names()
                );
            }
        }
    }

    #[test]
    fn test_playlist_diff_serde() {
        let diff = vec![
            PlaylistDiffOperation::Insert {
                at: 0,
                tracks: vec![DiffTrackItem::with_album(12345, 67890)],
            },
            PlaylistDiffOperation::Delete { from: 1, to: 2 },
        ];
        let json = serde_json::to_string(&diff).expect("diff serialize");
        assert!(json.contains(r#""op":"insert""#));
        assert!(json.contains(r#""albumId":67890"#));
        assert!(json.contains(r#""op":"delete""#));
    }

    #[tokio::test]
    async fn test_live_add_remove_track_cycle() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let pls = client
                .get_user_playlists(uid)
                .await
                .expect("get_user_playlists");
            if let Some(test_pl) = pls.first() {
                let kind = test_pl.kind_id();
                let full_pl = client
                    .get_playlist_by_kind(uid, kind)
                    .await
                    .expect("get_playlist_by_kind");
                let rev = full_pl.revision.unwrap_or(0);
                let at = 0;

                // Берем реальный существующий трек из любимых
                let liked = client
                    .get_liked_tracks(uid)
                    .await
                    .expect("get_liked_tracks");
                let test_track = liked.first().unwrap().clone();
                let test_track_id = test_track.id_u64().unwrap();
                let test_album_id = test_track.albums.first().and_then(|a| a.id_u64());

                println!("Testing add_track_to_playlist uid={uid}, kind={kind}, rev={rev}, at={at}, track_id={test_track_id}, album_id={test_album_id:?}...");
                let add_res = client
                    .add_track_to_playlist(uid, kind, rev, at, test_track_id, test_album_id)
                    .await;
                println!(
                    "Add result: {:?}",
                    add_res.as_ref().map(|p| (p.revision, p.tracks.len()))
                );
                assert!(add_res.is_ok(), "Add failed: {:?}", add_res.err());

                // Запрашиваем плейлист с сервера снова!
                let re_fetched = client
                    .get_playlist_by_kind(uid, kind)
                    .await
                    .expect("re-fetch playlist");
                let found_pos = re_fetched.track_position(test_track_id);
                println!("Found added track at pos: {:?}", found_pos);
                assert!(
                    found_pos.is_some(),
                    "Track was not found in re-fetched playlist!"
                );

                let new_rev = re_fetched.revision.unwrap_or(rev + 1);
                let pos = found_pos.unwrap();
                let rem_res = client
                    .remove_track_from_playlist(uid, kind, new_rev, pos)
                    .await;
                println!(
                    "Remove result: {:?}",
                    rem_res.as_ref().map(|p| (p.revision, p.tracks.len()))
                );
                assert!(rem_res.is_ok(), "Remove failed: {:?}", rem_res.err());
            }
        }
    }

    #[tokio::test]
    async fn test_live_inspect_user_playlists() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let pls = client
                .get_user_playlists(uid)
                .await
                .expect("get_user_playlists");
            println!("USER PLAYLISTS COUNT: {}", pls.len());
            for p in &pls {
                let full = client
                    .get_playlist_by_kind(uid, p.kind_id())
                    .await
                    .expect("get_playlist_by_kind");
                println!("=== PLAYLIST '{}' (kind={}) ===", full.title, p.kind_id());
                println!("Total tracks in full: {}", full.tracks.len());

                use std::collections::HashMap;
                let mut counts: HashMap<u64, (usize, String)> = HashMap::new();
                for item in &full.tracks {
                    if let Some(id) = item.track_id_u64() {
                        let title = item
                            .track
                            .as_ref()
                            .map(|t| t.title.clone())
                            .unwrap_or_else(|| "Unknown".to_string());
                        counts.entry(id).or_insert((0, title)).0 += 1;
                    }
                }
                let dups: Vec<_> = counts.iter().filter(|(_, (c, _))| *c > 1).collect();
                println!("Duplicates count: {}", dups.len());
                for (id, (c, title)) in dups {
                    println!("  DUPLICATE: track_id={id} ('{title}'): {c} copies!");
                }
            }

            // Сохранённые чужие плейлисты: отдельный эндпоинт, грузится по uid владельца
            let liked = client
                .get_liked_playlists(uid)
                .await
                .expect("get_liked_playlists");
            println!("LIKED PLAYLISTS COUNT: {}", liked.len());
            for p in &liked {
                let owner_uid = p.uid.expect("liked playlist uid");
                let full = client
                    .get_playlist_by_kind(owner_uid, p.kind_id())
                    .await
                    .expect("get_playlist_by_kind(owner)");
                println!(
                    "=== LIKED PLAYLIST '{}' (owner={} kind={}) tracks={} ===",
                    full.title,
                    owner_uid,
                    p.kind_id(),
                    full.tracks.len()
                );
                assert!(
                    !full.tracks.is_empty(),
                    "liked playlist '{}' returned no tracks",
                    full.title
                );
            }
        }
    }

    #[tokio::test]
    async fn test_live_dedup_playlists() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let pls = client
                .get_user_playlists(uid)
                .await
                .expect("get_user_playlists");
            for p in &pls {
                let full = client
                    .get_playlist_by_kind(uid, p.kind_id())
                    .await
                    .expect("get_playlist_by_kind");
                let mut seen = std::collections::HashSet::new();
                let mut dup_positions = Vec::new();
                for (idx, item) in full.tracks.iter().enumerate() {
                    if let Some(id) = item.track_id_u64() {
                        if !seen.insert(id) {
                            dup_positions.push(idx);
                        }
                    }
                }
                if !dup_positions.is_empty() {
                    dup_positions.reverse(); // от больших индексов к меньшим
                    println!("Deduplicating playlist '{}' (kind={}): removing {} duplicate positions: {:?}", full.title, p.kind_id(), dup_positions.len(), dup_positions);
                    let rev = full.revision.unwrap_or(0);
                    let res = client
                        .remove_track_positions_from_playlist(uid, p.kind_id(), rev, &dup_positions)
                        .await;
                    println!(
                        "Dedup result for '{}': {:?}",
                        full.title,
                        res.as_ref().map(|p| (p.revision, p.tracks.len()))
                    );
                    assert!(res.is_ok(), "Dedup failed: {:?}", res.err());
                } else {
                    println!(
                        "Playlist '{}' (kind={}) has no duplicates.",
                        full.title,
                        p.kind_id()
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn test_live_liked_artists() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let artists_res = client.get_liked_artists(uid).await;
            assert!(
                artists_res.is_ok(),
                "Get liked artists failed: {:?}",
                artists_res.err()
            );
            let artists = artists_res.unwrap();
            println!("LIVE LIKED ARTISTS COUNT: {}", artists.len());
            for art in artists.iter().take(5) {
                println!(
                    " - [{}] {} (likes: {:?})",
                    art.id_string(),
                    art.name,
                    art.likes_count
                );
            }
        }
    }

    #[tokio::test]
    async fn test_live_download_info_bitrates() {
        if let Some(auth) = crate::core::auth::storage::load_saved_token() {
            let client = YandexApiClient::new(auth.token.clone());
            let status = client.get_account_status().await.expect("account status");
            let uid = status.account.uid;

            let liked = client.get_liked_tracks(uid).await.expect("liked tracks");
            for track in liked.iter().take(3) {
                let tid = track.id_string();
                let info = client.get_download_info(&tid).await.expect("download info");
                println!(
                    "TRACK: {} — {} (id={})",
                    track.artist_names(),
                    track.title,
                    tid
                );
                for it in &info {
                    println!(
                        "  codec: {}, bitrate: {} kbps, direct: {}",
                        it.codec, it.bitrate_in_kbps, it.direct
                    );
                }
            }
        }
    }
}
