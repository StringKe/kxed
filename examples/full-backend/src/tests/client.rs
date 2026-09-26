use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use std::net::SocketAddr;

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) head: String,
    pub(super) body: String,
}

pub(super) async fn post_json(address: SocketAddr, path: &str, body: &str) -> Response {
    send(
        address,
        "POST",
        path,
        body,
        "content-type: application/json\r\n",
    )
    .await
}

pub(super) async fn get(address: SocketAddr, path: &str) -> Response {
    send(address, "GET", path, "", "").await
}

async fn send(
    address: SocketAddr,
    method: &str,
    path: &str,
    body: &str,
    headers: &str,
) -> Response {
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let boundary = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let head = String::from_utf8(bytes[..boundary].to_vec()).unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    let raw = &bytes[boundary + 4..];
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        dechunk(raw)
    } else {
        raw.to_vec()
    };
    Response {
        status,
        head,
        body: String::from_utf8(body).unwrap(),
    }
}

fn dechunk(mut source: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let line = source
            .windows(2)
            .position(|window| window == b"\r\n")
            .unwrap();
        let size = std::str::from_utf8(&source[..line])
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let size = usize::from_str_radix(size, 16).unwrap();
        source = &source[line + 2..];
        if size == 0 {
            return body;
        }
        body.extend_from_slice(&source[..size]);
        source = &source[size + 2..];
    }
}
