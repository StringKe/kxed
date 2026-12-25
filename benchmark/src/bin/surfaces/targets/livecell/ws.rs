use super::super::support::{connect, text};
use std::net::SocketAddr;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
const OP_CONTINUATION: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;
const OP_PING: u8 = 0x9;
const OP_PONG: u8 = 0xa;

/// 最小 RFC 6455 客户端：benchmark 不引入 WebSocket crate，只需文本帧收发、分片合并与 ping 应答。
pub(super) struct Socket {
    stream: BufReader<TcpStream>,
    mask: u32,
}

impl Socket {
    pub async fn connect(
        addr: SocketAddr,
        path: &str,
        cookie: Option<&str>,
    ) -> Result<Self, String> {
        let mut stream = BufReader::new(connect(addr).await?);
        let cookie = cookie
            .map(|cookie| format!("Cookie: {cookie}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{cookie}\r\n"
        );
        stream
            .get_mut()
            .write_all(request.as_bytes())
            .await
            .map_err(text)?;
        let mut line = String::new();
        stream.read_line(&mut line).await.map_err(text)?;
        if line.split_whitespace().nth(1) != Some("101") {
            return Err(format!("WebSocket upgrade returned {}", line.trim_end()));
        }
        loop {
            line.clear();
            if stream.read_line(&mut line).await.map_err(text)? == 0 {
                return Err("WebSocket upgrade response was truncated".into());
            }
            if line == "\r\n" {
                break;
            }
        }
        Ok(Self {
            stream,
            mask: 0x9e37_79b9,
        })
    }

    pub async fn send_text(&mut self, payload: &[u8]) -> Result<(), String> {
        self.send(OP_TEXT, payload).await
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
        self.mask = self.mask.rotate_left(5).wrapping_add(0x6d2b_79f5);
        let key = self.mask.to_be_bytes();
        frame.extend_from_slice(&key);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ key[index % 4]),
        );
        self.stream.get_mut().write_all(&frame).await.map_err(text)
    }

    /// 读出一条完整数据消息；控制帧可能插在分片之间，ping 就地应答，close 视为连接失败。
    pub async fn recv_text(&mut self) -> Result<String, String> {
        let mut message = Vec::new();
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
            if message.len().saturating_add(len) > MAX_MESSAGE_BYTES {
                return Err(format!(
                    "WebSocket message exceeded {MAX_MESSAGE_BYTES} bytes"
                ));
            }
            let mut key = None;
            if head[1] & 0x80 != 0 {
                let mut mask = [0_u8; 4];
                self.stream.read_exact(&mut mask).await.map_err(text)?;
                key = Some(mask);
            }
            let mut payload = vec![0_u8; len];
            self.stream.read_exact(&mut payload).await.map_err(text)?;
            if let Some(key) = key {
                payload
                    .iter_mut()
                    .enumerate()
                    .for_each(|(index, byte)| *byte ^= key[index % 4]);
            }
            match opcode {
                OP_CLOSE => {
                    return Err(format!(
                        "server closed WebSocket: {}",
                        String::from_utf8_lossy(payload.get(2..).unwrap_or_default())
                    ));
                }
                OP_PING => self.send(OP_PONG, &payload).await?,
                OP_PONG => {}
                OP_CONTINUATION | OP_TEXT | OP_BINARY => {
                    message.extend_from_slice(&payload);
                    if fin {
                        return String::from_utf8(message)
                            .map_err(|error| format!("WebSocket text: {error}"));
                    }
                }
                other => return Err(format!("unknown WebSocket opcode {other}")),
            }
        }
    }
}
