use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

pub const AUTH_PORT: u16 = 40123;
pub const AUTH_CALLBACK_PATH: &str = "/callback";

#[derive(Debug, thiserror::Error)]
pub enum AuthServerError {
    #[error("Порт {0} уже занят другим приложением")]
    PortBusy(u16),
    #[error("Таймаут ожидания авторизации в браузере")]
    Timeout,
    #[error("Сетевая ошибка ввода-вывода: {0}")]
    Io(#[from] std::io::Error),
    #[error("Токен не совпадает с ожидаемым (возможна попытка CSRF)")]
    TokenMismatch,
    #[error("Токен отсутствует в запросе")]
    MissingToken,
}

/// Запускает одноразовый локальный HTTP-сервер для перехвата редиректа от Last.fm
pub async fn wait_for_auth_callback(
    expected_token: &str,
    timeout_duration: Duration,
) -> Result<String, AuthServerError> {
    let addr = format!("127.0.0.1:{AUTH_PORT}");
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|_| AuthServerError::PortBusy(AUTH_PORT))?;

    tokio::select! {
        accept_res = listener.accept() => {
            let (mut socket, _) = accept_res?;
            let mut buf = [0u8; 2048];
            let n = socket.read(&mut buf).await?;
            let request = String::from_utf8_lossy(&buf[..n]);

            // Парсим первую строку HTTP: "GET /callback?token=... HTTP/1.1"
            let first_line = request.lines().next().unwrap_or("");
            let token_opt = parse_token_from_request(first_line);

            match token_opt {
                Some(token) if token == expected_token => {
                    let html = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>YaMusic Desktop — Авторизация Last.fm</title>
<style>
body { background: #121316; color: #fff; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; display: flex; align-items: center; justify-content: center; height: 100vh; margin: 0; }
.card { background: #1c1d22; padding: 40px; border-radius: 16px; box-shadow: 0 8px 32px rgba(0,0,0,0.4); text-align: center; max-width: 420px; border: 1px solid #2d2f38; }
h1 { color: #d51007; margin-top: 0; font-size: 26px; }
p { color: #a0a5b5; line-height: 1.5; font-size: 15px; }
.btn { margin-top: 20px; display: inline-block; background: #d51007; color: white; padding: 10px 24px; border-radius: 8px; text-decoration: none; font-weight: bold; }
</style>
</head>
<body>
<div class="card">
<h1>✓ Вход выполнен!</h1>
<p>Аккаунт Last.fm успешно подключен к <b>YaMusic Desktop</b>.<br>Вы можете закрыть эту вкладку браузера.</p>
</div>
</body>
</html>"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        html.len(),
                        html
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                    Ok(token)
                }
                Some(_) => {
                    let response = "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n403 Forbidden: Token Mismatch";
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                    Err(AuthServerError::TokenMismatch)
                }
                None => {
                    let response = "HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n400 Bad Request: Missing token parameter";
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                    Err(AuthServerError::MissingToken)
                }
            }
        }
        _ = tokio::time::sleep(timeout_duration) => {
            Err(AuthServerError::Timeout)
        }
    }
}

/// Извлекает значение параметра `token` из строки запроса
fn parse_token_from_request(first_line: &str) -> Option<String> {
    // "GET /callback?token=XYZ HTTP/1.1"
    let mut parts = first_line.split_whitespace();
    let _method = parts.next()?;
    let path = parts.next()?;

    let query_idx = path.find('?')?;
    let query = &path[query_idx + 1..];
    for pair in query.split('&') {
        let mut kv = pair.split('=');
        if let (Some(k), Some(v)) = (kv.next(), kv.next()) {
            if k == "token" {
                return Some(v.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_token() {
        let line = "GET /callback?token=abc123xyz&utm=none HTTP/1.1";
        assert_eq!(
            parse_token_from_request(line),
            Some("abc123xyz".to_string())
        );

        let line2 = "GET /callback?foo=bar&token=target_token HTTP/1.1";
        assert_eq!(
            parse_token_from_request(line2),
            Some("target_token".to_string())
        );

        let line3 = "GET /callback HTTP/1.1";
        assert_eq!(parse_token_from_request(line3), None);
    }
}
