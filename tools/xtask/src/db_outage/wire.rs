//! 带 JSON 请求体的单次 HTTP/1.1 交换。`request_within` 不带请求体，发布 Event 的 `/audit` 需要它；
//! 读写期限与 `request_within` 一样由调用方按被测上限给出，挂到 handler 期限的应答不会被客户端提前截断。

use crate::protocol::http::{parse, Response};
use anyhow::{ensure, Context, Result};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const HOST: &str = "127.0.0.1";
const MAX_RESPONSE_BYTES: u64 = 2 * 1_024 * 1_024;

pub fn post_json_within(
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<Response> {
    let mut stream = TcpStream::connect((HOST, port))
        .with_context(|| format!("could not connect to {HOST}:{port}"))?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\nOrigin: http://{HOST}\r\n"
    )?;
    for (name, value) in headers {
        write!(stream, "{name}: {value}\r\n")?;
    }
    write!(
        stream,
        "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut raw = Vec::new();
    stream
        .take(MAX_RESPONSE_BYTES + 1)
        .read_to_end(&mut raw)
        .with_context(|| format!("reading POST {path} response from {HOST}:{port}"))?;
    ensure!(
        raw.len() as u64 <= MAX_RESPONSE_BYTES,
        "HTTP response exceeded 2 MiB"
    );
    parse(&raw)
}
