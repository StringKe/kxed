use super::*;

pub(super) async fn wait_for_no_route(app: &AppCtx, uid: &'static [u8]) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let pushed = app
                .push(Uid(Bytes::from_static(uid)), Notice { value: 9 })
                .await;
            if pushed == Err(kxed::presence::PushError::Rejected(Reject::NoRoute)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("connection presence was not cleaned up");
    for _ in 0..8 {
        let pushed = app
            .push(Uid(Bytes::from_static(uid)), Notice { value: 9 })
            .await;
        assert_eq!(
            pushed,
            Err(kxed::presence::PushError::Rejected(Reject::NoRoute)),
            "单进程离线 uid 的每次推送都应是 NoRoute"
        );
    }
}

pub(super) async fn read_tcp_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut length = [0_u8; 4];
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_exact(&mut length),
    )
    .await
    .expect("tcp frame timeout")
    .expect("tcp frame length");
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    stream.read_exact(&mut body).await.expect("tcp frame body");
    body
}

pub(super) fn big_endian_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

pub(super) async fn read_big_endian_frame(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut length = [0_u8; 4];
    tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_exact(&mut length),
    )
    .await
    .expect("custom TCP frame timeout")
    .expect("custom TCP frame length");
    let mut body = vec![0_u8; u32::from_be_bytes(length) as usize];
    stream
        .read_exact(&mut body)
        .await
        .expect("custom TCP frame body");
    body
}

pub(super) async fn assert_tcp_eof(stream: &mut tokio::net::TcpStream) {
    let mut byte = [0_u8; 1];
    let read = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, stream.read(&mut byte))
        .await
        .expect("TCP connection was not closed");
    assert!(matches!(read, Ok(0) | Err(_)), "TCP stream remained open");
}

pub(super) async fn assert_tcp_eventual_eof(stream: &mut tokio::net::TcpStream) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            match stream.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    })
    .await
    .expect("TCP writer stayed alive after handler completion");
}

pub(super) async fn read_udp(socket: &tokio::net::UdpSocket) -> Vec<u8> {
    let mut buffer = [0_u8; 1024];
    let (length, _) = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        socket.recv_from(&mut buffer),
    )
    .await
    .expect("udp timeout")
    .expect("udp receive");
    buffer[..length].to_vec()
}

pub(super) async fn http_get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    let response = String::from_utf8(response).expect("HTTP UTF-8");
    let mut lines = response.lines();
    let status = lines
        .next()
        .expect("HTTP status")
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_string())
        .unwrap_or_default();
    (status, body)
}

pub(super) fn metric_value(metrics: &str, name: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| {
            let (metric, value) = line.split_once(' ')?;
            (metric == name).then(|| value.parse().ok()).flatten()
        })
        .unwrap_or(0)
}
