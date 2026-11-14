use std::collections::BTreeMap;
use md5::{Digest, Md5};
use reqwest::Client;
use serde::{Deserialize, Serialize};

pub const DEFAULT_LASTFM_API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
pub const DEFAULT_LASTFM_AUTH_URL: &str = "https://www.last.fm/api/auth/";

#[derive(Debug, thiserror::Error)]
pub enum ScrobbleError {
    #[error("Сетевая ошибка: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Ошибка формата JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Сессия Last.fm недействительна (код {code}): {message}")]
    AuthRevoked { code: u32, message: String },
    #[error("Некорректные параметры запроса (код {code}): {message}")]
    InvalidParams { code: u32, message: String },
    #[error("Ошибка Last.fm API (код {code}): {message}")]
    Api { code: u32, message: String },
    #[error("Ключи API Last.fm не настроены")]
    MissingCredentials,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScrobbleItem {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub timestamp: u64,
    pub duration_secs: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SessionResponse {
    session: Option<SessionData>,
}

#[derive(Debug, Deserialize)]
struct SessionData {
    name: String,
    key: String,
}

#[derive(Clone)]
pub struct LastFmClient {
    client: Client,
    api_url: String,
    api_key: String,
    api_secret: String,
}

impl LastFmClient {
    pub fn new(api_key: String, api_secret: String) -> Self {
        Self {
            client: Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .unwrap_or_default(),
            api_url: DEFAULT_LASTFM_API_URL.to_string(),
            api_key,
            api_secret,
        }
    }

    /// Вычисляет цифровую подпись `api_sig` по стандарту Last.fm API 2.0:
    /// 1. Все параметры, кроме `format` и `callback`, сортируются по алфавиту ключей.
    /// 2. Конкатенируются в формате `{key}{val}{key}{val}...{shared_secret}`.
    /// 3. Вычисляется MD5-хеш в нижнем регистре.
    pub fn calculate_signature(params: &BTreeMap<String, String>, secret: &str) -> String {
        let mut sig_base = String::new();
        for (k, v) in params {
            if k != "format" && k != "callback" {
                sig_base.push_str(k);
                sig_base.push_str(v);
            }
        }
        sig_base.push_str(secret);

        let mut hasher = Md5::new();
        hasher.update(sig_base.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    /// Проверяет JSON-ответ на наличие ошибки Last.fm
    fn check_error(json_val: &serde_json::Value) -> Result<(), ScrobbleError> {
        if let Some(err_code) = json_val.get("error").and_then(|v| v.as_u64()) {
            let code = err_code as u32;
            let msg = json_val
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("Unknown Last.fm error")
                .to_string();

            return match code {
                4 | 9 => Err(ScrobbleError::AuthRevoked { code, message: msg }),
                6 => Err(ScrobbleError::InvalidParams { code, message: msg }),
                _ => Err(ScrobbleError::Api { code, message: msg }),
            };
        }
        Ok(())
    }

    /// Шаг 1 авторизации: получает разовый request token
    pub async fn get_auth_token(&self) -> Result<String, ScrobbleError> {
        let mut params = BTreeMap::new();
        params.insert("method".to_string(), "auth.getToken".to_string());
        params.insert("api_key".to_string(), self.api_key.clone());
        let sig = Self::calculate_signature(&params, &self.api_secret);
        params.insert("api_sig".to_string(), sig);
        params.insert("format".to_string(), "json".to_string());

        let resp = self.client.get(&self.api_url).query(&params).send().await?;
        let json_val: serde_json::Value = resp.json().await?;
        Self::check_error(&json_val)?;

        let token_data: TokenResponse = serde_json::from_value(json_val)?;
        token_data
            .token
            .ok_or_else(|| ScrobbleError::Api {
                code: 0,
                message: "Last.fm did not return token".to_string(),
            })
    }

    /// Генерирует Web URL для перехода пользователя в браузер
    pub fn build_auth_url(&self, token: &str, callback_url: Option<&str>) -> String {
        if let Some(cb) = callback_url {
            format!(
                "{}?api_key={}&token={}&cb={}",
                DEFAULT_LASTFM_AUTH_URL, self.api_key, token, cb
            )
        } else {
            format!(
                "{}?api_key={}&token={}",
                DEFAULT_LASTFM_AUTH_URL, self.api_key, token
            )
        }
    }

    /// Шаг 2 авторизации: обменивает подтвержденный `token` на постоянный `session_key` и `username`
    pub async fn get_session(&self, token: &str) -> Result<(String, String), ScrobbleError> {
        let mut params = BTreeMap::new();
        params.insert("method".to_string(), "auth.getSession".to_string());
        params.insert("api_key".to_string(), self.api_key.clone());
        params.insert("token".to_string(), token.to_string());
        let sig = Self::calculate_signature(&params, &self.api_secret);
        params.insert("api_sig".to_string(), sig);
        params.insert("format".to_string(), "json".to_string());

        let resp = self.client.get(&self.api_url).query(&params).send().await?;
        let json_val: serde_json::Value = resp.json().await?;
        Self::check_error(&json_val)?;

        let sess_data: SessionResponse = serde_json::from_value(json_val)?;
        if let Some(session) = sess_data.session {
            Ok((session.key, session.name))
        } else {
            Err(ScrobbleError::Api {
                code: 0,
                message: "No session object in Last.fm response".to_string(),
            })
        }
    }

    /// Отправляет статус «Сейчас играет» (Now Playing)
    pub async fn update_now_playing(
        &self,
        session_key: &str,
        artist: &str,
        track: &str,
        album: Option<&str>,
        duration_secs: Option<u32>,
    ) -> Result<(), ScrobbleError> {
        let mut params = BTreeMap::new();
        params.insert("method".to_string(), "track.updateNowPlaying".to_string());
        params.insert("api_key".to_string(), self.api_key.clone());
        params.insert("sk".to_string(), session_key.to_string());
        params.insert("artist".to_string(), artist.to_string());
        params.insert("track".to_string(), track.to_string());

        if let Some(alb) = album {
            if !alb.is_empty() {
                params.insert("album".to_string(), alb.to_string());
            }
        }
        if let Some(dur) = duration_secs {
            if dur > 0 {
                params.insert("duration".to_string(), dur.to_string());
            }
        }

        let sig = Self::calculate_signature(&params, &self.api_secret);
        params.insert("api_sig".to_string(), sig);
        params.insert("format".to_string(), "json".to_string());

        let resp = self.client.post(&self.api_url).form(&params).send().await?;
        let json_val: serde_json::Value = resp.json().await?;
        Self::check_error(&json_val)
    }

    /// Отправляет пакет скробблов (от 1 до 50 треков в одном POST)
    pub async fn scrobble_batch(
        &self,
        session_key: &str,
        items: &[ScrobbleItem],
    ) -> Result<usize, ScrobbleError> {
        if items.is_empty() {
            return Ok(0);
        }

        let chunk = &items[..items.len().min(50)];
        let mut params = BTreeMap::new();
        params.insert("method".to_string(), "track.scrobble".to_string());
        params.insert("api_key".to_string(), self.api_key.clone());
        params.insert("sk".to_string(), session_key.to_string());

        for (i, item) in chunk.iter().enumerate() {
            params.insert(format!("artist[{i}]"), item.artist.clone());
            params.insert(format!("track[{i}]"), item.track.clone());
            params.insert(format!("timestamp[{i}]"), item.timestamp.to_string());
            if let Some(alb) = &item.album {
                if !alb.is_empty() {
                    params.insert(format!("album[{i}]"), alb.clone());
                }
            }
            if let Some(dur) = item.duration_secs {
                if dur > 0 {
                    params.insert(format!("duration[{i}]"), dur.to_string());
                }
            }
        }

        let sig = Self::calculate_signature(&params, &self.api_secret);
        params.insert("api_sig".to_string(), sig);
        params.insert("format".to_string(), "json".to_string());

        let resp = self.client.post(&self.api_url).form(&params).send().await?;
        let json_val: serde_json::Value = resp.json().await?;
        Self::check_error(&json_val)?;

        // Подсчитываем успешно принятые скробблы
        let accepted = json_val
            .pointer("/scrobbles/@attr/accepted")
            .and_then(|v| v.as_u64())
            .unwrap_or(chunk.len() as u64) as usize;

        Ok(accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lastfm_signature_calculation() {
        let mut params = BTreeMap::new();
        params.insert("method".to_string(), "auth.getSession".to_string());
        params.insert("api_key".to_string(), "d6801734a77e016b25d5d6cde43540c2".to_string());
        params.insert("token".to_string(), "mytoken123".to_string());
        params.insert("format".to_string(), "json".to_string()); // format должен игнорироваться

        let secret = "mysecret456";
        let sig = LastFmClient::calculate_signature(&params, secret);

        // Ручной расчёт: MD5("api_keyd6801734a77e016b25d5d6cde43540c2methodauth.getSessiontokenmytoken123mysecret456")
        let mut hasher = Md5::new();
        hasher.update(b"api_keyd6801734a77e016b25d5d6cde43540c2methodauth.getSessiontokenmytoken123mysecret456");
        let expected = format!("{:x}", hasher.finalize());

        assert_eq!(sig, expected);
    }

    #[test]
    fn test_error_classification() {
        let auth_err = serde_json::json!({
            "error": 9,
            "message": "Invalid session key - Please re-authenticate"
        });
        match LastFmClient::check_error(&auth_err) {
            Err(ScrobbleError::AuthRevoked { code, .. }) => assert_eq!(code, 9),
            other => panic!("Expected AuthRevoked, got {:?}", other),
        }

        let param_err = serde_json::json!({
            "error": 6,
            "message": "Invalid parameters"
        });
        match LastFmClient::check_error(&param_err) {
            Err(ScrobbleError::InvalidParams { code, .. }) => assert_eq!(code, 6),
            other => panic!("Expected InvalidParams, got {:?}", other),
        }
    }
}
