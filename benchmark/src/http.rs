use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

pub const CAPACITY_REQUEST: &[u8] =
    b"GET /capacity HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\n\r\n";
const MAX_HEADER_LINE_BYTES: usize = 8_192;

pub async fn run(addr: SocketAddr, duration: Duration) -> Result<u64, String> {
    run_request(addr, duration, CAPACITY_REQUEST).await
}

/// 与 `run` 共用同一响应校验，仅请求字节可变，供需要额外请求头（如 Authorization）的调用方复用。
pub async fn run_request(
    addr: SocketAddr,
    duration: Duration,
    request: &[u8],
) -> Result<u64, String> {
    let mut connection = KeepAlive::connect(addr).await?;
    let started = Instant::now();
    let mut count = 0u64;
    while started.elapsed() < duration {
        tokio::time::timeout(Duration::from_secs(1), connection.round_trip(request))
            .await
            .map_err(|_| "HTTP response exceeded 1s".to_owned())??;
        count += 1;
    }
    Ok(count)
}

/// 一条 keep-alive 连接上逐次往返，供按单次请求计延迟的负载复用同一响应校验。
pub struct KeepAlive {
    stream: BufReader<TcpStream>,
    line: String,
}

impl KeepAlive {
    pub async fn connect(addr: SocketAddr) -> Result<Self, String> {
        let stream = TcpStream::connect(addr)
            .await
            .map_err(|error| format!("HTTP connect: {error}"))?;
        let _ = stream.set_nodelay(true);
        Ok(Self {
            stream: BufReader::new(stream),
            line: String::with_capacity(256),
        })
    }

    pub async fn round_trip(&mut self, request: &[u8]) -> Result<(), String> {
        round_trip(&mut self.stream, &mut self.line, request)
            .await
            .map(drop)
    }

    /// 返回响应最后一个 `Set-Cookie` 的 `name=value`，供登录后在请求头里带上 cookie。
    pub async fn round_trip_cookie(&mut self, request: &[u8]) -> Result<String, String> {
        round_trip(&mut self.stream, &mut self.line, request)
            .await?
            .ok_or_else(|| "HTTP response omitted Set-Cookie".to_owned())
    }
}

async fn round_trip(
    stream: &mut BufReader<TcpStream>,
    line: &mut String,
    request: &[u8],
) -> Result<Option<String>, String> {
    stream
        .get_mut()
        .write_all(request)
        .await
        .map_err(|error| format!("HTTP write: {error}"))?;
    stream
        .get_mut()
        .flush()
        .await
        .map_err(|error| format!("HTTP flush: {error}"))?;

    line.clear();
    read_line(stream, line).await?;
    if line.split_whitespace().nth(1) != Some("200") {
        return Err(format!("unexpected HTTP status: {}", line.trim()));
    }

    let mut content_length = None;
    let mut cookie = None;
    loop {
        line.clear();
        read_line(stream, line).await?;
        if line == "\r\n" {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err("malformed HTTP response header".into());
        };
        if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(
                value
                    .trim()
                    .parse::<usize>()
                    .map_err(|error| format!("invalid Content-Length: {error}"))?,
            );
        } else if name.eq_ignore_ascii_case("set-cookie") {
            cookie = value.split(';').next().map(|pair| pair.trim().to_owned());
        }
    }

    let length = content_length.ok_or_else(|| "HTTP response omitted Content-Length".to_owned())?;
    if length != 2 {
        return Err(format!("unexpected HTTP body length: {length}"));
    }
    let mut body = [0u8; 2];
    stream
        .read_exact(&mut body)
        .await
        .map_err(|error| format!("HTTP body: {error}"))?;
    if body != *b"ok" {
        return Err("unexpected HTTP response body".into());
    }
    Ok(cookie)
}

async fn read_line(stream: &mut BufReader<TcpStream>, line: &mut String) -> Result<(), String> {
    let mut limited = stream.take((MAX_HEADER_LINE_BYTES + 1) as u64);
    let bytes = limited
        .read_line(line)
        .await
        .map_err(|error| format!("HTTP read: {error}"))?;
    if bytes == 0 {
        return Err("HTTP server closed the keep-alive connection".into());
    }
    if bytes > MAX_HEADER_LINE_BYTES {
        return Err("HTTP response header line exceeded 8 KiB".into());
    }
    Ok(())
}
