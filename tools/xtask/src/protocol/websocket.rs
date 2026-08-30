use super::http;
use super::{retry, Options};
use anyhow::{bail, ensure, Context, Result};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub fn check(options: &Options) -> Result<()> {
    let key = client_key()?;
    let mut stream = TcpStream::connect((&*options.host, options.http_port))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write!(
        stream,
        "GET /ws HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        options.http_host
    )?;
    stream.flush()?;
    validate_handshake(&mut stream, &key)?;
    send_frame(
        &mut stream,
        0x1,
        &serde_json::to_vec(&json!({"text": "websocket-smoke-user"}))?,
    )?;
    let (opcode, payload) = next_data_frame(&mut stream)?;
    ensure!(opcode == 0x2, "login returned WebSocket opcode {opcode}");
    ensure!(
        payload == b"bound to uid and joined lobby",
        "unexpected WebSocket login response"
    );
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    dispatch_task(options)?;
    let (opcode, payload) = next_data_frame(&mut stream)?;
    ensure!(
        matches!(opcode, 0x1 | 0x2),
        "Job event used opcode {opcode}"
    );
    check_event(&payload, "report.ready", "protocol-smoke-report")?;
    dispatch_delayed_job(options)?;
    let (opcode, payload) = next_data_frame(&mut stream)?;
    ensure!(
        matches!(opcode, 0x1 | 0x2),
        "delayed Job event used opcode {opcode}"
    );
    check_event(&payload, "report.ready", "protocol-smoke-delayed-report")?;
    send_frame(
        &mut stream,
        0x1,
        &serde_json::to_vec(&json!({"text": "websocket-smoke-message"}))?,
    )?;
    let (opcode, payload) = next_data_frame(&mut stream)?;
    ensure!(
        matches!(opcode, 0x1 | 0x2),
        "chat event used opcode {opcode}"
    );
    check_event(&payload, "chat.posted", "websocket-smoke-message")?;
    send_frame(&mut stream, 0x8, &1000_u16.to_be_bytes())?;
    Ok(())
}

fn dispatch_task(options: &Options) -> Result<()> {
    retry("Task dispatch", Duration::from_secs(30), || {
        let response = http::ok(
            options,
            "POST",
            "/jobs/websocket-smoke-user",
            Some(br#"{"text":"protocol-smoke-report"}"#),
        )?;
        ensure!(response == b"queued\n", "unexpected Task response");
        Ok(())
    })
}

fn dispatch_delayed_job(options: &Options) -> Result<()> {
    retry("delayed Task dispatch", Duration::from_secs(30), || {
        let response = http::ok(
            options,
            "POST",
            "/jobs/websocket-smoke-user?delay_ms=50",
            Some(br#"{"text":"protocol-smoke-delayed-report"}"#),
        )?;
        ensure!(response == b"queued\n", "unexpected delayed Task response");
        Ok(())
    })
}

fn check_event(payload: &[u8], message_type: &str, text: &str) -> Result<()> {
    let event: Value = serde_json::from_slice(payload).context("invalid event JSON")?;
    ensure!(
        event["body"]["message_type"] == message_type,
        "unexpected event message_type"
    );
    ensure!(event["body"]["text"] == text, "unexpected event text");
    Ok(())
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
            bail!("WebSocket handshake headers exceeded 32 KiB");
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

fn next_data_frame(stream: &mut TcpStream) -> Result<(u8, Vec<u8>)> {
    loop {
        let (opcode, payload) = server_frame(stream)?;
        if opcode == 0x9 {
            send_frame(stream, 0xa, &payload)?;
        } else if matches!(opcode, 0x1 | 0x2 | 0x8) {
            return Ok((opcode, payload));
        }
    }
}
