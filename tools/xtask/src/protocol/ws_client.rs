//! protocol smoke 与 livewire cluster smoke 共用的阻塞 WebSocket 客户端。握手、掩码、
//! 分片重组与 ping/pong 应答由 tungstenite 负责，这里只保留 smoke 需要的超时与容量上限。

use anyhow::{bail, Context, Result};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::client::client_with_config;
use tungstenite::handshake::client::generate_key;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tungstenite::{Message, WebSocket};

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
        let stream = TcpStream::connect((host, port))?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        let request = tungstenite::http::Request::builder()
            .method("GET")
            .uri(format!("ws://{host_header}{path}"))
            .header("Host", host_header)
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", generate_key())
            .body(())
            .context("could not build the WebSocket handshake request")?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE_BYTES))
            .max_frame_size(Some(MAX_MESSAGE_BYTES));
        let (socket, _) = client_with_config(request, stream, Some(config))
            .map_err(|error| anyhow::anyhow!("WebSocket upgrade failed: {error}"))?;
        Ok(Self { socket })
    }

    pub(crate) fn set_read_timeout(&mut self, timeout: Duration) -> Result<()> {
        self.socket.get_ref().set_read_timeout(Some(timeout))?;
        Ok(())
    }

    pub(crate) fn send_text(&mut self, text: &str) -> Result<()> {
        self.socket.send(Message::text(text))?;
        Ok(())
    }

    /// 控制帧不是 smoke 的断言对象，只有数据帧返回；服务端提前关闭视为失败。
    pub(crate) fn recv(&mut self) -> Result<Payload> {
        loop {
            match self.socket.read()? {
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

    pub(crate) fn close_normally(&mut self) -> Result<()> {
        self.socket.close(Some(CloseFrame {
            code: CloseCode::Normal,
            reason: Default::default(),
        }))?;
        Ok(())
    }
}
