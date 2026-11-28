use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_HTTP_RESPONSE_BYTES: usize = 2 * 1_024 * 1_024;

pub(super) struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

pub(super) async fn get(addr: SocketAddr, path: &str) -> Result<String, String> {
    let response = request(addr, path, &[]).await?;
    if response.status != 200 {
        return Err(format!("unexpected HTTP status: {}", response.status));
    }
    Ok(response.body)
}

pub(super) async fn request(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<Response, String> {
    let mut stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("HTTP connect: {error}"))?;
    let mut request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (name, value) in headers {
        if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            return Err("HTTP benchmark header contained a line break".into());
        }
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| format!("HTTP write: {error}"))?;
    let mut response = Vec::new();
    let mut limited = stream.take((MAX_HTTP_RESPONSE_BYTES + 1) as u64);
    tokio::time::timeout(Duration::from_secs(2), limited.read_to_end(&mut response))
        .await
        .map_err(|_| "HTTP response exceeded 2s".to_owned())?
        .map_err(|error| format!("HTTP read: {error}"))?;
    if response.len() > MAX_HTTP_RESPONSE_BYTES {
        return Err("HTTP response exceeded 2 MiB".into());
    }
    decode(response)
}

fn decode(response: Vec<u8>) -> Result<Response, String> {
    let mut response =
        String::from_utf8(response).map_err(|error| format!("HTTP body: {error}"))?;
    let boundary = response
        .find("\r\n\r\n")
        .ok_or_else(|| "HTTP response omitted header boundary".to_owned())?;
    let body = response.split_off(boundary + 4);
    response.truncate(boundary);
    let mut lines = response.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or_else(|| "HTTP response omitted status".to_owned())?
        .parse::<u16>()
        .map_err(|error| format!("invalid HTTP status: {error}"))?;
    let mut headers = BTreeMap::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| "HTTP response contained an invalid header".to_owned())?;
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let length = headers
        .get("content-length")
        .map(|value| value.parse::<usize>())
        .transpose()
        .map_err(|error| format!("invalid Content-Length: {error}"))?;
    if length.is_some_and(|length| length != body.len()) {
        return Err("HTTP body length differed from Content-Length".into());
    }
    Ok(Response {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_complete_response() {
        let response = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec();
        let response = decode(response).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, "ok");
        assert_eq!(response.header("Content-Length"), Some("2"));
    }
}
