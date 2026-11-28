use super::http;
use super::{retry, Options};
use anyhow::{ensure, Context, Result};
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::time::Duration;

/// 业务 TCP 与 UDP 的凭据是与 HTTP 同一把密钥签发的 JWT，验过后 uid 是 `tcp:<sub>`、`udp:<sub>`。
const SOCKET_SUBJECT: &str = "2001";

pub fn check_tcp(options: &Options) -> Result<()> {
    let login = options.signer.user(SOCKET_SUBJECT)?;
    let mut stream = TcpStream::connect((&*options.host, options.tcp_port))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    for payload in [login.as_bytes(), b"tcp-smoke-payload".as_slice()] {
        stream.write_all(&(payload.len() as u32).to_le_bytes())?;
        stream.write_all(payload)?;
    }
    let mut length = [0_u8; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    ensure!(length <= 65_536, "TCP response exceeded 64 KiB");
    let mut response = vec![0; length];
    stream.read_exact(&mut response)?;
    ensure!(response == b"tcp-smoke-payload", "unexpected TCP echo");
    Ok(())
}

pub fn check_udp(options: &Options) -> Result<()> {
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.connect((&*options.host, options.udp_port))?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let token = options.signer.user(SOCKET_SUBJECT)?;
    let payload = token.as_bytes();
    retry("UDP bind and echo", Duration::from_secs(30), || {
        socket.send(payload)?;
        let response = receive(&socket)?;
        ensure!(response == payload, "unexpected UDP echo");
        Ok(())
    })?;
    let path = format!("/push/udp%3A{SOCKET_SUBJECT}");
    let body = br#"{"text":"udp-server-push"}"#;
    retry("UDP server push", Duration::from_secs(30), || {
        let response = http::ok(options, "POST", &path, Some(body))?;
        ensure!(response == b"accepted\n", "unexpected UDP push acceptance");
        let notification = receive(&socket)?;
        ensure!(
            notification
                .windows(b"udp-server-push".len())
                .any(|value| value == b"udp-server-push"),
            "UDP notification omitted the pushed payload"
        );
        Ok(())
    })
}

fn receive(socket: &UdpSocket) -> Result<Vec<u8>> {
    let mut response = vec![0_u8; 65_535];
    let length = socket
        .recv(&mut response)
        .context("could not receive UDP datagram")?;
    response.truncate(length);
    Ok(response)
}
