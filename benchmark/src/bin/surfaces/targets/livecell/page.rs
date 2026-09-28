use super::super::support::{connect, text};
use std::net::SocketAddr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

/// 首屏 page root 上的 page、connection 与 csrf，加上 Livecell session cookie，浏览器 runtime 也从这里取。
pub(super) struct Mounted {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub cookie: Option<String>,
}

/// 经业务 URL 的真实 GET 挂载一个 page；503 与 413 是 page 容量拒绝，这里同样按失败返回，因为 open 没有拒绝语义。
pub(super) async fn mount(addr: SocketAddr, path: &str) -> Result<Mounted, String> {
    let mut stream = connect(addr).await?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.map_err(text)?;
    let mut raw = Vec::new();
    stream
        .take((MAX_PAGE_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .await
        .map_err(text)?;
    if raw.len() > MAX_PAGE_BYTES {
        return Err("page response exceeded 4 MiB".into());
    }
    let raw = String::from_utf8(raw).map_err(|error| format!("page body: {error}"))?;
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .ok_or("page response omitted header boundary")?;
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default();
    if status != "200" {
        return Err(format!("mount {path} returned HTTP {status}: {body}"));
    }
    let mut cookie = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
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
    Ok(Mounted {
        page: attribute(&body, "data-livecell-page")?,
        connection: attribute(&body, "data-livecell-connection")?,
        csrf: attribute(&body, "data-livecell-csrf")?,
        cookie,
    })
}

fn dechunk(mut rest: &str) -> Result<String, String> {
    let mut body = String::new();
    loop {
        let (size, tail) = rest
            .split_once("\r\n")
            .ok_or("chunked body omitted a size line")?;
        let size = usize::from_str_radix(size.split(';').next().unwrap_or(size).trim(), 16)
            .map_err(|error| format!("invalid chunk size: {error}"))?;
        if size == 0 {
            return Ok(body);
        }
        body.push_str(tail.get(..size).ok_or("chunked body was truncated")?);
        rest = tail
            .get(size..)
            .and_then(|tail| tail.strip_prefix("\r\n"))
            .ok_or("chunk omitted its terminator")?;
    }
}

fn attribute(html: &str, name: &str) -> Result<String, String> {
    let (_, value) = html
        .split_once(&format!("{name}=\""))
        .ok_or_else(|| format!("page HTML omitted {name}"))?;
    let (value, _) = value
        .split_once('"')
        .ok_or_else(|| format!("page HTML truncated {name}"))?;
    Ok(value.to_owned())
}
