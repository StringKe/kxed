use super::response::{display, mismatch, to_value};
use super::TestApp;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, ORIGIN};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;

const RECEIVE_TIMEOUT: Duration = Duration::from_secs(5);
/// 断言「没有推送」时等的时长：回环上一帧在毫秒内到达，这段足以看到漏发的帧又不拖慢测试。
const QUIET_WINDOW: Duration = Duration::from_millis(200);

impl TestApp {
    /// 以同源 `Origin` 握手；被拒时返回 [`TestWsError::Rejected`] 并带上 HTTP 状态码。
    pub async fn ws(&self, path: &str) -> Result<TestWs, TestWsError> {
        self.ws_with(path, HeaderMap::new()).await
    }

    /// 附加请求头（如 `Authorization`）后握手；`headers` 里的 `Origin` 覆盖默认的同源值。
    pub async fn ws_with(&self, path: &str, headers: HeaderMap) -> Result<TestWs, TestWsError> {
        let addr = self.running.ws_addr().unwrap_or(self.running.http_addr());
        let mut request = format!("ws://{addr}{path}")
            .into_client_request()
            .map_err(TestWsError::Transport)?;
        let origin = HeaderValue::from_str(&format!("http://{addr}"))
            .expect("socket addresses are valid header values");
        request.headers_mut().insert(ORIGIN, origin);
        request.headers_mut().extend(headers);
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|error| TestWsError::Transport(error.into()))?;
        match tokio_tungstenite::client_async(request, stream).await {
            Ok((socket, _)) => Ok(TestWs { socket }),
            Err(tungstenite::Error::Http(response)) => Err(TestWsError::Rejected {
                status: response.status(),
                body: String::from_utf8_lossy(response.body().as_deref().unwrap_or_default())
                    .into_owned(),
            }),
            Err(error) => Err(TestWsError::Transport(error)),
        }
    }
}

/// 已握手的 WebSocket 客户端；接收有 5 秒上限，测试不会因服务端漏发而挂起。
pub struct TestWs {
    socket: WebSocketStream<TcpStream>,
}

impl TestWs {
    pub async fn send_text(&mut self, text: impl Into<String>) -> Result<(), TestWsError> {
        let text: String = text.into();
        self.socket
            .send(Message::text(text))
            .await
            .map_err(TestWsError::Transport)
    }

    pub async fn send_binary(&mut self, bytes: impl Into<bytes::Bytes>) -> Result<(), TestWsError> {
        self.socket
            .send(Message::binary(bytes))
            .await
            .map_err(TestWsError::Transport)
    }

    /// 跳过 ping 与 pong，返回下一帧文本。
    pub async fn recv_text(&mut self) -> Result<String, TestWsError> {
        match self.recv().await? {
            Message::Text(text) => Ok(text.as_str().to_owned()),
            other => Err(TestWsError::UnexpectedFrame(format!("{other:?}"))),
        }
    }

    /// 跳过 ping 与 pong，返回下一帧二进制。
    pub async fn recv_binary(&mut self) -> Result<bytes::Bytes, TestWsError> {
        match self.recv().await? {
            Message::Binary(bytes) => Ok(bytes),
            other => Err(TestWsError::UnexpectedFrame(format!("{other:?}"))),
        }
    }

    /// 把 `value` 编成 JSON 文本帧发出。
    pub async fn send_json(&mut self, value: &impl Serialize) -> Result<(), TestWsError> {
        let text = serde_json::to_string(value)
            .unwrap_or_else(|error| panic!("the WebSocket payload is not JSON: {error}"));
        self.send_text(text).await
    }

    /// 下一帧文本按 JSON 解成 `T`；解不开时返回 [`TestWsError::UnexpectedFrame`] 并带上原文。
    pub async fn recv_json<T: DeserializeOwned>(&mut self) -> Result<T, TestWsError> {
        let text = self.recv_text().await?;
        serde_json::from_str(&text)
            .map_err(|error| TestWsError::UnexpectedFrame(format!("{text} ({error})")))
    }

    /// 下一帧文本是包含 `expected` 的 JSON，比较规则同 `TestResponse::assert_json`；不符、超时或断开时 panic。
    pub async fn assert_receive_json(&mut self, expected: impl Serialize) -> Value {
        let expected = to_value(expected);
        let actual: Value = match self.recv_json().await {
            Ok(actual) => actual,
            Err(error) => panic!("expected the WebSocket frame {expected}: {error}"),
        };
        if let Some(path) = mismatch(&actual, &expected, String::new()) {
            panic!(
                "the WebSocket frame {actual} differs from {expected} at {}",
                display(&path)
            );
        }
        actual
    }

    /// 在 `QUIET_WINDOW` 内没有收到数据帧，用来断言服务端没有推送；ping 与 pong 不算。
    pub async fn assert_no_frame(&mut self) {
        let quiet = tokio::time::timeout(QUIET_WINDOW, async {
            loop {
                match self.socket.next().await {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    other => return other,
                }
            }
        });
        if let Ok(frame) = quiet.await {
            panic!("expected no WebSocket frame within {QUIET_WINDOW:?}, received {frame:?}");
        }
    }

    pub async fn close(mut self) -> Result<(), TestWsError> {
        self.socket
            .close(None)
            .await
            .map_err(TestWsError::Transport)
    }

    async fn recv(&mut self) -> Result<Message, TestWsError> {
        self.recv_within(RECEIVE_TIMEOUT).await
    }

    async fn recv_within(&mut self, limit: Duration) -> Result<Message, TestWsError> {
        loop {
            let next = tokio::time::timeout(limit, self.socket.next())
                .await
                .map_err(|_| TestWsError::TimedOut)?;
            match next {
                None | Some(Ok(Message::Close(_))) => return Err(TestWsError::Closed),
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(message)) => return Ok(message),
                Some(Err(error)) => return Err(TestWsError::Transport(error)),
            }
        }
    }
}

#[non_exhaustive]
#[derive(Debug)]
pub enum TestWsError {
    /// 握手没有得到 101。
    Rejected {
        status: StatusCode,
        body: String,
    },
    TimedOut,
    Closed,
    UnexpectedFrame(String),
    Transport(tungstenite::Error),
}

impl TestWsError {
    /// 握手被拒时的 HTTP 状态码。
    pub fn status(&self) -> Option<StatusCode> {
        match self {
            Self::Rejected { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl std::fmt::Display for TestWsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected { status, body } => {
                write!(
                    formatter,
                    "WebSocket handshake was rejected with {status}: {body}"
                )
            }
            Self::TimedOut => formatter.write_str("no WebSocket frame arrived within 5s"),
            Self::Closed => formatter.write_str("the WebSocket was closed"),
            Self::UnexpectedFrame(frame) => write!(formatter, "unexpected WebSocket frame {frame}"),
            Self::Transport(error) => write!(formatter, "WebSocket transport failed: {error}"),
        }
    }
}

impl std::error::Error for TestWsError {}
