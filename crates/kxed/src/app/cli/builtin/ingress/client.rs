//! 入口自检专用轻量 HTTP/1.1 与 WebSocket 握手探测客户端（零额外依赖）。

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_HEADER_BYTES: usize = 32 * 1024;
const MAX_BODY_PREVIEW: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProbeTarget {
    pub(crate) scheme: &'static str,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) authority: String,
    pub(crate) path: String,
}

impl ProbeTarget {
    pub(crate) fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let (scheme, default_port, rest) = if let Some(rest) = trimmed.strip_prefix("https://") {
            ("https", 443u16, rest)
        } else if let Some(rest) = trimmed.strip_prefix("http://") {
            ("http", 80u16, rest)
        } else {
            return Err(format!("URL must start with http:// or https://: {raw:?}"));
        };
        let (auth_part, path_part) = match rest.find(['/', '?', '#']) {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        if auth_part.is_empty() || auth_part.contains('@') {
            return Err(format!("invalid host in URL: {raw:?}"));
        }
        let (host, explicit_port) = split_host_port(auth_part)?;
        if host.is_empty() {
            return Err(format!("empty host in URL: {raw:?}"));
        }
        let port = explicit_port.unwrap_or(default_port);
        let authority = match explicit_port {
            Some(p) if p != default_port => format!("{host}:{p}"),
            _ => host.clone(),
        };
        let path = path_part
            .split('#')
            .next()
            .filter(|p| !p.is_empty())
            .map(|p| {
                if p.starts_with('/') {
                    p.to_owned()
                } else {
                    format!("/{p}")
                }
            })
            .unwrap_or_else(|| "/".to_owned());
        Ok(Self {
            scheme,
            host,
            port,
            authority,
            path,
        })
    }

    pub(crate) fn default_origin(&self) -> String {
        format!("{}://{}", self.scheme, self.authority)
    }

    pub(crate) fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    fn connect_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn full_url(&self, path: &str) -> String {
        format!("{}://{}{}", self.scheme, self.authority, path)
    }
}

fn split_host_port(authority: &str) -> Result<(String, Option<u16>), String> {
    if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err(format!("unclosed IPv6 host: {authority:?}"));
        };
        let host = authority[..=end].to_ascii_lowercase();
        let tail = &authority[end + 1..];
        if tail.is_empty() {
            return Ok((host, None));
        }
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p > 0)
            .ok_or_else(|| format!("invalid port in {authority:?}"))?;
        return Ok((host, Some(port)));
    }
    match authority.rsplit_once(':') {
        Some((host, port_str)) => {
            let port = port_str
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| format!("invalid port in {authority:?}"))?;
            Ok((host.to_ascii_lowercase(), Some(port)))
        }
        None => Ok((authority.to_ascii_lowercase(), None)),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RawResponse {
    pub(crate) status: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body_preview: String,
}

impl RawResponse {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn header_contains_token(&self, name: &str, token: &str) -> bool {
        self.headers.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case(name)
                && v.split(',')
                    .any(|part| part.trim().eq_ignore_ascii_case(token))
        })
    }
}

pub(crate) async fn send_request(
    target: &ProbeTarget,
    path: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<RawResponse, String> {
    if target.is_https() {
        let url = target.full_url(path);
        let owned_headers: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        tokio::task::spawn_blocking(move || send_via_curl(&url, &owned_headers, timeout))
            .await
            .map_err(|error| format!("https probe task failed: {error}"))?
    } else {
        tokio::time::timeout(timeout, send_plain_http(target, path, headers))
            .await
            .map_err(|_| format!("request timed out after {}ms", timeout.as_millis()))?
    }
}

async fn send_plain_http(
    target: &ProbeTarget,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<RawResponse, String> {
    let mut stream = TcpStream::connect(target.connect_addr())
        .await
        .map_err(|error| format!("cannot connect to {}: {error}", target.connect_addr()))?;
    let mut wire = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: kxed-doctor\r\n",
        target.authority
    );
    let mut has_connection = false;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("connection") {
            has_connection = true;
        }
        wire.push_str(name);
        wire.push_str(": ");
        wire.push_str(value);
        wire.push_str("\r\n");
    }
    if !has_connection {
        wire.push_str("Connection: close\r\n");
    }
    wire.push_str("\r\n");
    stream
        .write_all(wire.as_bytes())
        .await
        .map_err(|error| format!("write request failed: {error}"))?;

    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|error| format!("read response failed: {error}"))?;
        if read == 0 {
            return Err("connection closed before HTTP response headers".to_owned());
        }
        buf.extend_from_slice(&chunk[..read]);
        if let Some(pos) = find_header_end(&buf) {
            break pos;
        }
        if buf.len() > MAX_HEADER_BYTES {
            return Err("HTTP response headers exceeded 32 KiB".to_owned());
        }
    };

    let (status, parsed_headers) = parse_head(&buf[..header_end])?;
    let mut body = buf[header_end + 4..].to_vec();
    if status != 101 && body.len() < MAX_BODY_PREVIEW {
        let want = content_length(&parsed_headers).map(|len| len.min(MAX_BODY_PREVIEW));
        let deadline = Duration::from_millis(300);
        while body.len() < want.unwrap_or(MAX_BODY_PREVIEW) {
            match tokio::time::timeout(deadline, stream.read(&mut chunk)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
                Ok(Err(_)) => break,
            }
        }
    }
    body.truncate(MAX_BODY_PREVIEW);
    Ok(RawResponse {
        status,
        headers: parsed_headers,
        body_preview: String::from_utf8_lossy(&body).into_owned(),
    })
}

/// 通过本机 `curl --http1.1` 执行 HTTPS 探测，复用系统 CA 与 SNI，且不在默认构建中引入额外 TLS 依赖。
fn send_via_curl(
    url: &str,
    headers: &[(String, String)],
    timeout: Duration,
) -> Result<RawResponse, String> {
    let secs = timeout.as_secs().max(1).to_string();
    let mut cmd = Command::new("curl");
    cmd.args(["--http1.1", "-sS", "-i", "-N", "--max-time", &secs]);
    for (name, value) in headers {
        cmd.arg("-H").arg(format!("{name}: {value}"));
    }
    cmd.arg("-H")
        .arg("User-Agent: kxed-doctor")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|error| format!("https probe requires curl in PATH: {error}"))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "curl stdout unavailable".to_owned())?;
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let mut header_end = None;
    while buf.len() < MAX_HEADER_BYTES + MAX_BODY_PREVIEW {
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = find_header_end(&buf) {
                        header_end = Some(pos);
                        if parse_head(&buf[..pos]).is_ok_and(|(status, _)| status == 101) {
                            let _ = child.kill();
                            break;
                        }
                    }
                }
            }
            Err(error) => return Err(format!("read curl output failed: {error}")),
        }
    }
    let _ = child.wait();
    let Some(pos) = header_end else {
        let mut stderr = String::new();
        if let Some(mut err) = child.stderr.take() {
            let _ = err.read_to_string(&mut stderr);
        }
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            "TLS/HTTPS request returned no HTTP response".to_owned()
        } else {
            format!("TLS/HTTPS request failed: {detail}")
        });
    };
    let (status, parsed_headers) = parse_head(&buf[..pos])?;
    let body = &buf[(pos + 4)..buf.len().min(pos + 4 + MAX_BODY_PREVIEW)];
    Ok(RawResponse {
        status,
        headers: parsed_headers,
        body_preview: String::from_utf8_lossy(body).into_owned(),
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|window| window == b"\r\n\r\n")
}

fn parse_head(head: &[u8]) -> Result<(u16, Vec<(String, String)>), String> {
    let text = std::str::from_utf8(head)
        .map_err(|_| "HTTP response headers are not valid UTF-8".to_owned())?;
    let mut lines = text.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| "empty HTTP response".to_owned())?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {status_line:?}"))?;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    Ok((status, headers))
}

fn content_length(headers: &[(String, String)]) -> Option<usize> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
}
