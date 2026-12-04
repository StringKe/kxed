use kxed::config::ConfigLoader;
use kxed::serde_json::Value;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

pub(crate) const IO_LIMIT: Duration = Duration::from_secs(5);
const LOOPBACK_BINDS: [&str; 5] = [
    "fabric.cluster.bind",
    "fabric.gossip.bind",
    "server.http.bind",
    "server.tcp.bind",
    "server.udp.bind",
];

pub(crate) fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// 指令数测量设了它：Task 的空闲领取每 100ms 一次，在 valgrind 里按墙钟计，会随吞吐摇摆地混进每请求的 Ir。
pub(crate) const QUIET_ENV: &str = "KXED_BENCH_SURFACES_QUIET_BACKGROUND";

/// 全部 listener 用 loopback 临时端口，Task 用每实例隔离临时 SQLite 文件，同机多个 worker 进程互不冲突。
fn base_loader() -> Result<ConfigLoader, String> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("kxed-s-{}-{n}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&p);
    let url = format!("sqlite://{}?mode=rwc", p.display());
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", url)
        .map_err(text)?;
    if std::env::var_os(QUIET_ENV).is_some() {
        loader = loader
            .with_override("tasks.storage.lease_duration", "3h")
            .and_then(|loader| loader.with_override("tasks.storage.poll_interval", "1h"))
            .map_err(text)?;
    }
    for key in LOOPBACK_BINDS {
        loader = loader.with_override(key, "127.0.0.1:0").map_err(text)?;
    }
    Ok(loader)
}

pub(crate) fn config(overrides: &[(&str, &str)]) -> Result<ConfigLoader, String> {
    let mut loader = base_loader()?;
    for (key, value) in overrides {
        loader = loader.with_override(key, *value).map_err(text)?;
    }
    Ok(loader)
}

/// redis/seaorm 插件的池大小、超时这类数值或枚举配置不能塞进字符串 override，用带类型 Value 的版本。
pub(crate) fn config_values(overrides: &[(&str, Value)]) -> Result<ConfigLoader, String> {
    let mut loader = base_loader()?;
    for (key, value) in overrides {
        loader = loader.with_override(key, value).map_err(text)?;
    }
    Ok(loader)
}

/// secured 模式的限流放到上限：对照的是安全层每请求的固定成本，不是限流是否拒绝请求。
pub(super) const SECURED_OVERRIDES: &[(&str, &str)] = &[
    ("security.rate_limit.requests_per_second", "1000000"),
    ("security.rate_limit.burst", "1000000"),
];

pub(crate) async fn connect(addr: std::net::SocketAddr) -> Result<TcpStream, String> {
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("connect {addr}: {error}"))?;
    stream.set_nodelay(true).map_err(text)?;
    Ok(stream)
}

/// 4 字节小端长度前缀帧，与 `LengthPrefixTcpFramer` 相同。
pub(crate) async fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await
}

pub(crate) async fn read_frame(
    stream: &mut TcpStream,
    buffer: &mut Vec<u8>,
) -> std::io::Result<()> {
    let mut header = [0_u8; 4];
    stream.read_exact(&mut header).await?;
    let length = u32::from_le_bytes(header) as usize;
    if length > kxed::limits::MAX_TCP_PAYLOAD {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "TCP frame exceeds MAX_TCP_PAYLOAD",
        ));
    }
    buffer.resize(length, 0);
    stream.read_exact(buffer).await?;
    Ok(())
}

/// 请求携带递增序号，应答必须原样回显，防止把错位或截断的帧计为完成。
pub(crate) fn payload(sequence: u64, size: usize) -> Vec<u8> {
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

pub(crate) enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

/// 最小 RFC 6455 客户端：S5/S6 共用，只发二进制帧、收文本或二进制帧，ping 就地应答。
pub(crate) struct WsSocket {
    stream: TcpStream,
    mask: u32,
}

impl WsSocket {
    pub(crate) async fn connect(addr: SocketAddr, path: &str) -> Result<Self, String> {
        Self::connect_with(addr, path, "").await
    }

    /// `headers` 是已带 `\r\n` 结尾的附加请求头，例如 `Authorization: Bearer ..\r\n`。
    pub(crate) async fn connect_with(
        addr: SocketAddr,
        path: &str,
        headers: &str,
    ) -> Result<Self, String> {
        let mut stream = connect(addr).await?;
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{headers}\r\n"
        );
        stream.write_all(request.as_bytes()).await.map_err(text)?;
        read_handshake_status(&mut stream).await?;
        Ok(Self {
            stream,
            mask: 0x9e37_79b9,
        })
    }

    pub(crate) async fn send_binary(&mut self, payload: &[u8]) -> Result<(), String> {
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
    pub(crate) async fn recv(&mut self) -> Result<WsMessage, String> {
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
            if opcode & 0x8 != 0 && (!fin || len > 125) {
                return Err("invalid WebSocket control frame".into());
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (client, server) = tokio::join!(
            TcpStream::connect(listener.local_addr().unwrap()),
            listener.accept()
        );
        (client.unwrap(), server.unwrap().0)
    }

    #[tokio::test]
    async fn tcp_rejects_oversized_header_without_reading_body() {
        let (mut client, mut peer) = pair().await;
        peer.write_all(&[0xff; 4]).await.unwrap();
        let mut buffer = vec![1, 2, 3];
        let error = tokio::time::timeout(IO_LIMIT, read_frame(&mut client, &mut buffer))
            .await
            .unwrap()
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(buffer, [1, 2, 3]);
    }

    #[tokio::test]
    async fn tcp_normal_frame_round_trip() {
        let (mut client, mut peer) = pair().await;
        write_frame(&mut peer, b"echo").await.unwrap();
        let mut buffer = Vec::new();
        read_frame(&mut client, &mut buffer).await.unwrap();
        assert_eq!(buffer, b"echo");
    }

    #[tokio::test]
    async fn websocket_rejects_invalid_controls_before_body() {
        for header in [&[0x89, 126, 0, 126][..], &[0x09, 1][..]] {
            let (client, mut peer) = pair().await;
            peer.write_all(header).await.unwrap();
            let mut socket = WsSocket {
                stream: client,
                mask: 0,
            };
            let result = tokio::time::timeout(IO_LIMIT, socket.recv()).await.unwrap();
            assert!(matches!(result, Err(error) if error == "invalid WebSocket control frame"));
        }
    }

    #[tokio::test]
    async fn websocket_ping_and_binary_keep_working() {
        let (client, mut peer) = pair().await;
        peer.write_all(&[0x89, 1, 42, 0x82, 2, 1, 2]).await.unwrap();
        let mut socket = WsSocket {
            stream: client,
            mask: 0,
        };
        assert!(matches!(socket.recv().await.unwrap(), WsMessage::Binary(body) if body == [1, 2]));
        let mut pong = [0; 7];
        peer.read_exact(&mut pong).await.unwrap();
        assert_eq!(&pong[..2], &[0x8a, 0x81]);
        assert_eq!(pong[6] ^ pong[2], 42);
    }
}
