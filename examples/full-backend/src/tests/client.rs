use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use std::net::SocketAddr;
use std::time::Duration;

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) head: String,
    pub(super) body: String,
}

pub(super) async fn post_json(
    address: SocketAddr,
    path: &str,
    body: &str,
    token: Option<&str>,
) -> Response {
    let headers = format!("content-type: application/json\r\n{}", authorization(token));
    send(address, "POST", path, body, &headers).await
}

pub(super) async fn get(address: SocketAddr, path: &str, token: Option<&str>) -> Response {
    send(address, "GET", path, "", &authorization(token)).await
}

/// 只读握手响应头并交回连接：升级成功后连接保持打开，读到 EOF 会一直阻塞。
pub(super) async fn upgrade(
    address: SocketAddr,
    path: &str,
    token: Option<&str>,
) -> (u16, TcpStream) {
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{}\r\n",
        authorization(token)
    );
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut head = Vec::new();
    let mut chunk = [0_u8; 512];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = kxed::tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(read, 0, "server closed before the handshake response");
        head.extend_from_slice(&chunk[..read]);
    }
    let head = String::from_utf8_lossy(&head);
    (
        head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        stream,
    )
}

fn authorization(token: Option<&str>) -> String {
    token
        .map(|token| format!("authorization: Bearer {token}\r\n"))
        .unwrap_or_default()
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

pub(super) async fn write_frame(stream: &mut TcpStream, payload: &[u8]) {
    let length = u32::try_from(payload.len()).unwrap().to_le_bytes();
    stream.write_all(&length).await.unwrap();
    stream.write_all(payload).await.unwrap();
}

pub(super) async fn read_frame(stream: &mut TcpStream) -> Vec<u8> {
    kxed::tokio::time::timeout(Duration::from_secs(5), async {
        let mut length = [0_u8; 4];
        stream.read_exact(&mut length).await.unwrap();
        let mut payload = vec![0; u32::from_le_bytes(length) as usize];
        stream.read_exact(&mut payload).await.unwrap();
        payload
    })
    .await
    .unwrap()
}
