use super::TestApp;
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, ORIGIN};
use reqwest::StatusCode;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::WebSocketStream;

const RECEIVE_TIMEOUT: Duration = Duration::from_secs(5);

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

    pub async fn close(mut self) -> Result<(), TestWsError> {
        self.socket
            .close(None)
            .await
            .map_err(TestWsError::Transport)
    }

    async fn recv(&mut self) -> Result<Message, TestWsError> {
        loop {
            let next = tokio::time::timeout(RECEIVE_TIMEOUT, self.socket.next())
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
