//! 极简 WebSocket 客户端，只用于证明 Livewire push/broadcast 能真实跨进程扇出到
//! 另一个进程持有的连接。不复用 `protocol::websocket`：该模块是私有子模块，只服务
//! `/ws` 协议 smoke，对 `livewire_cluster_smoke` 不可见。

use anyhow::{ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub(super) struct WsClient {
    stream: TcpStream,
}

impl WsClient {
    pub(super) fn connect(port: u16, path: &str) -> Result<Self> {
        let key = client_key()?;
        let mut stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        )?;
        stream.flush()?;
        validate_handshake(&mut stream, &key)?;
        Ok(Self { stream })
    }

    pub(super) fn send_text(&mut self, text: &str) -> Result<()> {
        send_frame(&mut self.stream, 0x1, text.as_bytes())
    }

    pub(super) fn recv_text(&mut self) -> Result<String> {
        loop {
            let (opcode, payload) = server_frame(&mut self.stream)?;
            if opcode == 0x9 {
                send_frame(&mut self.stream, 0xa, &payload)?;
                continue;
            }
            ensure!(
                matches!(opcode, 0x1 | 0x2),
                "unexpected WebSocket opcode {opcode}"
            );
            return String::from_utf8(payload).context("WebSocket frame was not valid UTF-8");
        }
    }
}

fn client_key() -> Result<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| anyhow::anyhow!("could not create WebSocket client key: {error}"))?;
    Ok(STANDARD.encode(bytes))
}

fn validate_handshake(stream: &mut TcpStream, key: &str) -> Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0_u8; 1];
        stream.read_exact(&mut byte)?;
        head.push(byte[0]);
        if head.len() > 32 * 1024 {
            anyhow::bail!("WebSocket handshake headers exceeded 32 KiB");
        }
    }
    let head = std::str::from_utf8(&head)?;
    let mut lines = head.split("\r\n");
    let status = lines.next().context("WebSocket response omitted status")?;
    ensure!(
        status.split_whitespace().nth(1) == Some("101"),
        "WebSocket upgrade returned {status}"
    );
    let headers: BTreeMap<_, _> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let expected = STANDARD.encode(Sha1::digest(format!("{key}{GUID}").as_bytes()));
    ensure!(
        headers.get("sec-websocket-accept") == Some(&expected),
        "invalid Sec-WebSocket-Accept"
    );
    Ok(())
}

fn send_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<()> {
    let mut frame = vec![0x80 | opcode];
    if payload.len() < 126 {
        frame.push(0x80 | payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    let mut mask = [0_u8; 4];
    getrandom::fill(&mut mask)
        .map_err(|error| anyhow::anyhow!("could not create WebSocket frame mask: {error}"))?;
    frame.extend_from_slice(&mask);
    frame.extend(
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ mask[index % 4]),
    );
    stream.write_all(&frame)?;
    stream.flush()?;
    Ok(())
}

fn server_frame(stream: &mut TcpStream) -> Result<(u8, Vec<u8>)> {
    let mut header = [0_u8; 2];
    stream.read_exact(&mut header)?;
    ensure!(
        header[0] & 0x80 != 0,
        "fragmented server frame is unsupported"
    );
    ensure!(header[1] & 0x80 == 0, "server WebSocket frame was masked");
    let mut length = u64::from(header[1] & 0x7f);
    if length == 126 {
        let mut bytes = [0_u8; 2];
        stream.read_exact(&mut bytes)?;
        length = u64::from(u16::from_be_bytes(bytes));
    } else if length == 127 {
        let mut bytes = [0_u8; 8];
        stream.read_exact(&mut bytes)?;
        length = u64::from_be_bytes(bytes);
    }
    let length = usize::try_from(length).context("WebSocket frame length exceeded usize")?;
    ensure!(length <= 65_536, "WebSocket smoke frame exceeded 64 KiB");
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload)?;
    Ok((header[0] & 0x0f, payload))
}
