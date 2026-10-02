use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const RESPONSE_LIMIT: Duration = Duration::from_secs(5);

pub(super) struct Response {
    pub status: u16,
    pub cookie: Option<String>,
    pub body: String,
}

pub(super) async fn get(
    addr: SocketAddr,
    path: &str,
    cookie: Option<&str>,
    source: Option<&str>,
) -> Result<Response, String> {
    let cookie = cookie
        .map(|cookie| format!("Cookie: {cookie}\r\n"))
        .unwrap_or_default();
    let source = forwarded_for(source);
    exchange(
        addr,
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie}{source}\r\n"),
    )
    .await
}

pub(super) async fn post(
    addr: SocketAddr,
    path: &str,
    body: &str,
    source: Option<&str>,
) -> Result<Response, String> {
    let source = forwarded_for(source);
    exchange(
        addr,
        format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{source}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    )
    .await
}

fn forwarded_for(source: Option<&str>) -> String {
    source
        .map(|source| format!("X-Forwarded-For: {source}\r\n"))
        .unwrap_or_default()
}

/// 每次请求独占一条 `Connection: close` 连接，返回前连接已关闭，客户端 fd 数恒等于在途请求数。
async fn exchange(addr: SocketAddr, request: String) -> Result<Response, String> {
    let exchanged = tokio::time::timeout(RESPONSE_LIMIT, async {
        let mut stream = TcpStream::connect(addr)
            .await
            .map_err(|error| format!("HTTP connect: {error}"))?;
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| format!("HTTP write: {error}"))?;
        let mut response = Vec::new();
        let mut limited = stream.take((MAX_RESPONSE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut response)
            .await
            .map_err(|error| format!("HTTP read: {error}"))?;
        Ok::<_, String>(response)
    })
    .await
    .map_err(|_| format!("HTTP exchange exceeded {RESPONSE_LIMIT:?}"))??;
    if exchanged.len() > MAX_RESPONSE_BYTES {
        return Err("HTTP response exceeded 4 MiB".into());
    }
    decode(exchanged)
}

fn decode(response: Vec<u8>) -> Result<Response, String> {
    let response = String::from_utf8(response).map_err(|error| format!("HTTP body: {error}"))?;
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or_else(|| "HTTP response omitted header boundary".to_owned())?;
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or_else(|| "HTTP response omitted status".to_owned())?
        .parse::<u16>()
        .map_err(|error| format!("invalid HTTP status: {error}"))?;
    let mut cookie = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err("HTTP response contained an invalid header".into());
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("set-cookie") {
            cookie = value.split(';').next().map(str::to_owned);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        }
    }
    let body = if chunked {
        dechunk(body)?
    } else {
        body.to_owned()
    };
    Ok(Response {
        status,
        cookie,
        body,
    })
}

fn dechunk(mut rest: &str) -> Result<String, String> {
    let mut body = String::new();
    loop {
        let (size, tail) = rest
            .split_once("\r\n")
            .ok_or_else(|| "chunked body omitted a size line".to_owned())?;
        let size = usize::from_str_radix(size.split(';').next().unwrap_or(size).trim(), 16)
            .map_err(|error| format!("invalid chunk size: {error}"))?;
        if size == 0 {
            return Ok(body);
        }
        let chunk = tail
            .get(..size)
            .ok_or_else(|| "chunked body was truncated".to_owned())?;
        body.push_str(chunk);
        rest = tail
            .get(size..)
            .and_then(|tail| tail.strip_prefix("\r\n"))
            .ok_or_else(|| "chunk omitted its terminator".to_owned())?;
    }
}

/// 首屏把 page、connection 与 csrf 写在 page root 属性上，浏览器 runtime 同样从这里读取。
pub(super) fn attribute(html: &str, name: &str) -> Result<String, String> {
    let (_, value) = html
        .split_once(&format!("{name}=\""))
        .ok_or_else(|| format!("page HTML omitted {name}"))?;
    let (value, _) = value
        .split_once('"')
        .ok_or_else(|| format!("page HTML truncated {name}"))?;
    Ok(value.to_owned())
}
