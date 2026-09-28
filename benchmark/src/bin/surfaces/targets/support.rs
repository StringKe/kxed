use kxed::serde_json::Value;
use kxed::{ConfigLoader, RuntimeConfig};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(super) const IO_LIMIT: Duration = Duration::from_secs(5);
const LOOPBACK_BINDS: [&str; 5] = [
    "fabric.cluster.bind",
    "fabric.gossip.bind",
    "server.http.bind",
    "server.tcp.bind",
    "server.udp.bind",
];

pub(super) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// 全部 listener 用 loopback 临时端口，Task 用内存 SQLite，同机多个 worker 进程互不冲突。
fn base_loader() -> Result<ConfigLoader, String> {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .map_err(text)?;
    for key in LOOPBACK_BINDS {
        loader = loader.with_override(key, "127.0.0.1:0").map_err(text)?;
    }
    Ok(loader)
}

pub(super) fn runtime_config(overrides: &[(&str, &str)]) -> Result<RuntimeConfig, String> {
    let mut loader = base_loader()?;
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).map_err(text)?;
    }
    RuntimeConfig::from_repository(loader.load().map_err(text)?).map_err(text)
}

/// redis/seaorm 插件的池大小、超时这类数值或枚举配置不能塞进字符串 override，用带类型 Value 的版本。
pub(super) fn runtime_config_values(overrides: &[(&str, Value)]) -> Result<RuntimeConfig, String> {
    let mut loader = base_loader()?;
    for (key, value) in overrides {
        loader = loader.with_override(key, value).map_err(text)?;
    }
    RuntimeConfig::from_repository(loader.load().map_err(text)?).map_err(text)
}

pub(super) async fn connect(addr: std::net::SocketAddr) -> Result<TcpStream, String> {
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("connect {addr}: {error}"))?;
    stream.set_nodelay(true).map_err(text)?;
    Ok(stream)
}

/// 4 字节小端长度前缀帧，与 `LengthPrefixTcpFramer` 相同。
pub(super) async fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await
}

pub(super) async fn read_frame(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
) -> std::io::Result<()> {
    let mut header = [0_u8; 4];
    stream.read_exact(&mut header).await?;
    buffer.resize(u32::from_le_bytes(header) as usize, 0);
    stream.read_exact(buffer).await?;
    Ok(())
}

/// 请求携带递增序号，应答必须原样回显，防止把错位或截断的帧计为完成。
pub(super) fn payload(sequence: u64, size: usize) -> Vec<u8> {
    let mut payload = vec![0x5a_u8; size.max(8)];
    payload[..8].copy_from_slice(&sequence.to_le_bytes());
    payload
}

const WS_OP_TEXT: u8 = 0x1;
const WS_OP_BINARY: u8 = 0x2;
const WS_OP_CLOSE: u8 = 0x8;
const WS_OP_PING: u8 = 0x9;
const WS_OP_PONG: u8 = 0xa;
const WS_MAX_MESSAGE_BYTES: usize = 1024 * 1024;

pub(super) enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

/// 最小 RFC 6455 客户端：S5/S6 共用，只发二进制帧、收文本或二进制帧，ping 就地应答。
pub(super) struct WsSocket {
    stream: TcpStream,
    mask: u32,
}

impl WsSocket {
    pub(super) async fn connect(addr: SocketAddr, path: &str) -> Result<Self, String> {
        let mut stream = connect(addr).await?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.map_err(text)?;
        read_handshake_status(&mut stream).await?;
        Ok(Self {
            stream,
            mask: 0x9e37_79b9,
        })
    }

    pub(super) async fn send_binary(&mut self, payload: &[u8]) -> Result<(), String> {
        self.send(WS_OP_BINARY, payload).await
    }

    async fn send(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        match payload.len() {
            len @ 0..=125 => frame.push(0x80 | len as u8),
            len @ 126..=0xffff => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(len as u16).to_be_bytes());
            }
            len => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(len as u64).to_be_bytes());
            }
        }
        // 掩码按 RFC 6455 客户端要求逐帧轮换，而不是像握手探针那样固定用全零掩码。
        self.mask = self.mask.rotate_left(5).wrapping_add(0x6d2b_79f5);
        let key = self.mask.to_be_bytes();
        frame.extend_from_slice(&key);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ key[index % 4]),
        );
        self.stream.write_all(&frame).await.map_err(text)
    }

    /// 读出一条完整消息；控制帧可能插在分片之间，ping 就地应答，close 视为连接失败。
    pub(super) async fn recv(&mut self) -> Result<WsMessage, String> {
        let mut message = Vec::new();
        let mut kind = WS_OP_BINARY;
        loop {
            let mut head = [0_u8; 2];
            self.stream.read_exact(&mut head).await.map_err(text)?;
            let fin = head[0] & 0x80 != 0;
            let opcode = head[0] & 0x0f;
            let len = match head[1] & 0x7f {
                126 => {
                    let mut extended = [0_u8; 2];
                    self.stream.read_exact(&mut extended).await.map_err(text)?;
                    u16::from_be_bytes(extended) as usize
                }
                127 => {
                    let mut extended = [0_u8; 8];
                    self.stream.read_exact(&mut extended).await.map_err(text)?;
                    usize::try_from(u64::from_be_bytes(extended)).map_err(text)?
                }
                len => len as usize,
            };
            if message.len().saturating_add(len) > WS_MAX_MESSAGE_BYTES {
                return Err(format!(
                    "WebSocket message exceeded {WS_MAX_MESSAGE_BYTES} bytes"
                ));
            }
            let mut mask = None;
            if head[1] & 0x80 != 0 {
                let mut key = [0_u8; 4];
                self.stream.read_exact(&mut key).await.map_err(text)?;
                mask = Some(key);
            }
            let mut payload = vec![0_u8; len];
            self.stream.read_exact(&mut payload).await.map_err(text)?;
            if let Some(key) = mask {
                payload
                    .iter_mut()
                    .enumerate()
                    .for_each(|(index, byte)| *byte ^= key[index % 4]);
            }
            match opcode {
                WS_OP_CLOSE => return Err("server closed the WebSocket".into()),
                WS_OP_PING => self.send(WS_OP_PONG, &payload).await?,
                WS_OP_PONG => {}
                0x0 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return finish_message(kind, message);
                    }
                }
                WS_OP_TEXT | WS_OP_BINARY => {
                    kind = opcode;
                    message.extend_from_slice(&payload);
                    if fin {
                        return finish_message(kind, message);
                    }
                }
                other => return Err(format!("unknown WebSocket opcode {other}")),
            }
        }
    }
}

fn finish_message(kind: u8, message: Vec<u8>) -> Result<WsMessage, String> {
    if kind == WS_OP_TEXT {
        String::from_utf8(message)
            .map(WsMessage::Text)
            .map_err(|error| format!("WebSocket text: {error}"))
    } else {
        Ok(WsMessage::Binary(message))
    }
}

async fn read_handshake_status(stream: &mut TcpStream) -> Result<(), String> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 512];
    loop {
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = std::str::from_utf8(&buffer[..end]).map_err(text)?;
            let status: u16 = head
                .split_whitespace()
                .nth(1)
                .and_then(|value| value.parse().ok())
                .ok_or("WebSocket upgrade response omitted a status")?;
            return if status == 101 {
                Ok(())
            } else {
                Err(format!("WebSocket upgrade returned {status}"))
            };
        }
        let read = stream.read(&mut chunk).await.map_err(text)?;
        if read == 0 {
            return Err("connection closed during WebSocket upgrade".into());
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}
