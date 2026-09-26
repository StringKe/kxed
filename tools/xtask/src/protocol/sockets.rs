use super::http;
use super::{retry, Options};
use anyhow::{ensure, Context, Result};
use std::io::{Read, Write};
use std::net::{TcpStream, UdpSocket};
use std::time::Duration;

pub fn check_tcp(options: &Options) -> Result<()> {
    let mut stream = TcpStream::connect((&*options.host, options.tcp_port))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    for payload in [
        b"tcp-smoke-user".as_slice(),
        b"tcp-smoke-payload".as_slice(),
    ] {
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
    let payload = b"udp-smoke-user";
    retry("UDP bind and echo", Duration::from_secs(30), || {
        socket.send(payload)?;
        let response = receive(&socket)?;
        ensure!(response == payload, "unexpected UDP echo");
        Ok(())
    })?;
    // 未认证的 UDP 登录落在 `udp:` 前缀下，与 JWT 证明的 WebSocket uid 分开。
    let path = format!(
        "/push/{}",
        percent_encode(&[b"udp:", payload.as_slice()].concat())
    );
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

fn percent_encode(input: &[u8]) -> String {
    let mut output = String::new();
    for byte in input {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_' | b'.' | b'~') {
            output.push(*byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}
