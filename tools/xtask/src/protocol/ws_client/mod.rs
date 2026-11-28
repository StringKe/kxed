//! protocol smoke 与 livecell cluster smoke 共用的阻塞 WebSocket 客户端。握手、掩码、分片重组与 ping/pong 应答由 tungstenite 负责，这里只保留 smoke 需要的超时与容量上限。

use anyhow::{bail, Context, Result};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::client::client_with_config;
use tungstenite::handshake::client::generate_key;
use tungstenite::handshake::HandshakeError;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tungstenite::{Message, WebSocket};

#[cfg(test)]
mod tests;

/// smoke 只交换小 JSON 消息，收紧上限让异常服务端立刻失败而不是撑爆内存。
const MAX_MESSAGE_BYTES: usize = 65_536;

pub(crate) enum Payload {
    Text(String),
    Binary(Vec<u8>),
}

impl Payload {
    pub(crate) fn bytes(&self) -> &[u8] {
        match self {
            Self::Text(text) => text.as_bytes(),
            Self::Binary(bytes) => bytes,
        }
    }

    pub(crate) fn is_binary(&self) -> bool {
        matches!(self, Self::Binary(_))
    }

    pub(crate) fn into_text(self) -> Result<String> {
        match self {
            Self::Text(text) => Ok(text),
            Self::Binary(bytes) => {
                String::from_utf8(bytes).context("WebSocket frame was not valid UTF-8")
            }
        }
    }
}

pub(crate) struct WsClient {
    socket: WebSocket<TcpStream>,
    read_timeout: Duration,
}

impl WsClient {
    /// `host_header` 与连接目标分开传递，反向代理 smoke 需要用 vhost 名字握手但连真实地址。
    pub(crate) fn connect(
        host: &str,
        port: u16,
        host_header: &str,
        path: &str,
        timeout: Duration,
    ) -> Result<Self> {
        Self::connect_with_bearer(host, port, host_header, path, None, timeout)
    }

    pub(crate) fn connect_with_bearer(
        host: &str,
        port: u16,
        host_header: &str,
        path: &str,
        bearer: Option<&str>,
        timeout: Duration,
    ) -> Result<Self> {
        let header = bearer.map(|token| ("Authorization", format!("Bearer {token}")));
        match handshake(host, port, host_header, path, header, timeout)? {
            Ok(socket) => Ok(Self {
                socket,
                read_timeout: timeout,
            }),
            Err(status) => bail!("WebSocket upgrade failed with HTTP {status}"),
        }
    }

    /// cookie session 认证的页面只接受带 `Cookie` 头的握手。
    pub(crate) fn connect_with_cookie(
        port: u16,
        path: &str,
        cookie: &str,
        timeout: Duration,
    ) -> Result<Self> {
        let header = Some(("Cookie", cookie.to_owned()));
        match handshake("127.0.0.1", port, "127.0.0.1", path, header, timeout)? {
            Ok(socket) => Ok(Self {
                socket,
                read_timeout: timeout,
            }),
            Err(status) => bail!("WebSocket upgrade failed with HTTP {status}"),
        }
    }

    /// 期望服务端拒绝握手时返回它给出的 HTTP 状态；升级成功视为失败。
    pub(crate) fn rejected_status(
        host: &str,
        port: u16,
        host_header: &str,
        path: &str,
        bearer: Option<&str>,
        timeout: Duration,
    ) -> Result<u16> {
        let header = bearer.map(|token| ("Authorization", format!("Bearer {token}")));
        match handshake(host, port, host_header, path, header, timeout)? {
            Ok(_) => bail!("WebSocket upgrade to {path} was accepted"),
            Err(status) => Ok(status),
        }
    }

    pub(crate) fn set_read_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.socket.get_ref().set_read_timeout(Some(timeout))?;
        self.read_timeout = timeout;
        Ok(())
    }

    pub(crate) fn send_text(&mut self, text: &str) -> Result<()> {
        self.socket.send(Message::text(text))?;
        Ok(())
    }

    /// 控制帧不是 smoke 的断言对象，只有数据帧返回；服务端提前关闭视为失败。
    pub(crate) fn recv(&mut self) -> Result<Payload> {
        let deadline = Instant::now() + self.read_timeout;
        loop {
            match self.read_before(deadline)? {
                Message::Text(text) => return Ok(Payload::Text(text.as_str().to_owned())),
                Message::Binary(bytes) => return Ok(Payload::Binary(bytes.to_vec())),
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => continue,
                Message::Close(frame) => {
                    let reason = frame.map_or_else(
                        || "no close frame".to_owned(),
                        |frame| format!("close code {}", u16::from(frame.code)),
                    );
                    bail!("server closed the WebSocket before a data frame: {reason}");
                }
            }
        }
    }

    /// 等服务端发起关闭：数据帧照常丢弃，收到 Close 后继续读，让 tungstenite 回送 Close 完成握手。
    /// Close 之前的读错误（含超时与 reset）都是失败。
    pub(crate) fn await_server_close(&mut self) -> Result<()> {
        let deadline = Instant::now() + self.read_timeout;
        loop {
            match self.read_before(deadline) {
                Ok(Message::Close(_)) => return self.finish_close(deadline),
                Ok(_) => continue,
                Err(error) => bail!("WebSocket ended without a server close frame: {error}"),
            }
        }
    }

    /// 读到服务端结束连接为止：Close 帧、对端关闭或 reset 都算结束，数据帧丢弃；`within` 是总期限，服务端持续发 Ping 时单次读超时每帧重置，不能代替它。超时说明连接仍开着，返回错误。
    pub(crate) fn await_end(&mut self, within: Duration) -> Result<()> {
        let deadline = Instant::now() + within;
        loop {
            match self.read_before(deadline) {
                Ok(Message::Close(_)) => return self.finish_close(deadline),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    bail!("WebSocket was still open when the read timed out: {error}")
                }
                Err(_) => return Ok(()),
            }
        }
    }

    /// 期限只在开始读之前判定；已完整读到的帧不能因为刚好越过期限而丢弃，否则以短超时轮询的接收线程会随机丢掉一个到达的数据帧。
    fn read_before(&mut self, deadline: Instant) -> tungstenite::Result<Message> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "WebSocket read deadline expired",
            )
            .into());
        }
        self.socket.get_ref().set_read_timeout(Some(remaining))?;
        self.socket.read()
    }

    fn finish_close(&mut self, deadline: Instant) -> Result<()> {
        loop {
            match self.read_before(deadline) {
                Ok(_) => continue,
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    bail!("WebSocket close handshake timed out: {error}")
                }
                Err(_) => return Ok(()),
            }
        }
    }

    pub(crate) fn close_normally(&mut self) -> Result<()> {
        self.socket.close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: Default::default(),
        }))?;
        Ok(())
    }
}

/// 外层错误是连接或协议失败，内层 `Err` 是服务端用非 101 状态拒绝了握手。
fn handshake(
    host: &str,
    port: u16,
    host_header: &str,
    path: &str,
    header: Option<(&str, String)>,
    timeout: Duration,
) -> Result<std::result::Result<WebSocket<TcpStream>, u16>> {
    let stream = TcpStream::connect((host, port))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut request = tungstenite::http::Request::builder()
        .method("GET")
        .uri(format!("ws://{host_header}{path}"))
        .header("Host", host_header)
        .header("Origin", format!("http://{host_header}"))
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", generate_key());
    if let Some((name, value)) = header {
        request = request.header(name, value);
    }
    let request = request
        .body(())
        .context("could not build the WebSocket handshake request")?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_MESSAGE_BYTES));
    match client_with_config(request, stream, Some(config)) {
        Ok((socket, _)) => Ok(Ok(socket)),
        Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
            Ok(Err(response.status().as_u16()))
        }
        Err(error) => bail!("WebSocket upgrade failed: {error}"),
    }
}
