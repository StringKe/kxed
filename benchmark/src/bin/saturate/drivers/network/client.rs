// 设置 socket 选项只有 libc FFI，std 没有对应的安全封装。
#![allow(unsafe_code)]

use super::support::{text, Registry};
use kxed::ConnCtx;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;

pub(super) const IO_LIMIT: Duration = Duration::from_secs(5);
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_FRAME: usize = 65_536;

/// 慢读客户端的接收缓冲上限。macOS 会把数百条慢读连接两端的缓冲自动扩到 MB 级，耗尽整机网络内存后
/// 服务端写入得到 ENOBUFS、连接被关；固定接收窗口让积压留在被测进程的出站队列里，那才是被测的边界。
const SLOW_READER_RECEIVE_BUFFER: u32 = 64 * 1024;

pub(super) async fn connect(addr: SocketAddr) -> Result<TcpStream, String> {
    let stream = TcpStream::connect(addr)
        .await
        .map_err(|error| format!("connect {addr}: {error}"))?;
    stream.set_nodelay(true).map_err(text)?;
    abortive(&stream)?;
    Ok(stream)
}

/// 接收缓冲要在建连前设置，窗口缩放在握手时协商。
async fn connect_slow_reader(addr: SocketAddr) -> Result<TcpStream, String> {
    let socket = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()
    } else {
        tokio::net::TcpSocket::new_v6()
    }
    .map_err(text)?;
    socket
        .set_recv_buffer_size(SLOW_READER_RECEIVE_BUFFER)
        .map_err(text)?;
    let stream = socket
        .connect(addr)
        .await
        .map_err(|error| format!("connect {addr}: {error}"))?;
    stream.set_nodelay(true).map_err(text)?;
    abortive(&stream)?;
    Ok(stream)
}

/// 关闭时发 RST 而不是 FIN：60s 持续建连若留下 TIME_WAIT，本机临时端口会先于被测上限耗尽。
fn abortive(stream: &TcpStream) -> Result<(), String> {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    // setsockopt 只读取 linger，描述符由 stream 持有且仍然打开。
    let status = unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&linger as *const libc::linger).cast(),
            std::mem::size_of::<libc::linger>() as libc::socklen_t,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("SO_LINGER: {}", std::io::Error::last_os_error()))
    }
}

pub(super) async fn write_frame(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await
}

pub(super) async fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut header = [0_u8; 4];
    stream.read_exact(&mut header).await?;
    let length = u32::from_le_bytes(header) as usize;
    if length > MAX_FRAME {
        return Err(std::io::Error::other("TCP frame exceeds 64KiB"));
    }
    let mut payload = vec![0_u8; length];
    stream.read_exact(&mut payload).await?;
    Ok(payload)
}

/// 业务 TCP 连接首帧携带编号，等 handler 登记后返回服务端 `ConnCtx`。
pub(super) async fn open_tcp(
    addr: SocketAddr,
    registry: &Registry,
    id: u32,
) -> Result<(TcpStream, ConnCtx), String> {
    let mut stream = connect_slow_reader(addr).await?;
    write_frame(&mut stream, &id.to_le_bytes())
        .await
        .map_err(text)?;
    Ok((stream, registry.wait(id).await?))
}

/// 手写 RFC 6455 握手与一个零掩码二进制帧：只需发送编号，此后客户端只丢弃读到的字节，不必解析帧。
pub(super) async fn open_ws(
    addr: SocketAddr,
    registry: &Registry,
    id: u32,
) -> Result<(TcpStream, ConnCtx), String> {
    let mut stream = connect_slow_reader(addr).await?;
    let request = format!(
        "GET /ws HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.map_err(text)?;
    let status = tokio::time::timeout(IO_LIMIT, read_response(&mut stream))
        .await
        .map_err(|_| "WebSocket upgrade was not answered".to_owned())??;
    if status != 101 {
        return Err(format!("WebSocket upgrade returned {status}"));
    }
    let id_bytes = id.to_le_bytes();
    let frame = [
        0x82,
        0x84,
        0,
        0,
        0,
        0,
        id_bytes[0],
        id_bytes[1],
        id_bytes[2],
        id_bytes[3],
    ];
    stream.write_all(&frame).await.map_err(text)?;
    Ok((stream, registry.wait(id).await?))
}

/// 每 `pause` 只读一块：socket 与 outbound 队列持续处于满载边缘，同时队列又不断腾出名额。
pub(super) fn slow_reader(mut stream: TcpStream, chunk: usize, pause: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut buffer = vec![0_u8; chunk];
        while let Ok(read) = stream.read(&mut buffer).await {
            if read == 0 {
                return;
            }
            tokio::time::sleep(pause).await;
        }
    })
}

/// 与 `slow_reader` 同速，但按 RFC 6455 解出服务端帧并回 Pong：服务端读空闲期限只认入站帧，不回 Ping 的客户端到期被关闭。
pub(super) fn slow_ws_reader(stream: TcpStream, chunk: usize, pause: Duration) -> JoinHandle<()> {
    tokio::spawn(async move {
        let (read, mut write) = stream.into_split();
        let mut read = tokio::io::BufReader::with_capacity(chunk, read);
        let mut payload = Vec::new();
        let mut since_pause = 0;
        loop {
            let mut head = [0_u8; 2];
            if read.read_exact(&mut head).await.is_err() {
                return;
            }
            let length = match head[1] & 0x7f {
                126 => read.read_u16().await.map(usize::from),
                127 => read.read_u64().await.map(|length| length as usize),
                length => Ok(usize::from(length)),
            };
            let Some(length) = length.ok().filter(|length| *length <= MAX_FRAME) else {
                return;
            };
            payload.resize(length, 0);
            if read.read_exact(&mut payload).await.is_err() {
                return;
            }
            if head[0] & 0x0f == 0x9 {
                let mut pong = vec![0x8a, 0x80 | length as u8, 0, 0, 0, 0];
                pong.extend_from_slice(&payload);
                if write.write_all(&pong).await.is_err() {
                    return;
                }
            }
            since_pause += 2 + length;
            if since_pause >= chunk {
                since_pause = 0;
                tokio::time::sleep(pause).await;
            }
        }
    })
}

pub(super) enum Reply {
    Status(u16, Vec<u8>),
    Closed,
}

/// 单请求连接：被拒的连接没有响应就被关闭或复位，记为 `Closed`。
pub(super) async fn request_until_close(addr: SocketAddr, path: &str) -> Result<Reply, String> {
    let mut stream = connect(addr).await?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: kxed\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).await.is_err() {
        return Ok(Reply::Closed);
    }
    let mut response = Vec::new();
    let mut limited = (&mut stream).take(MAX_RESPONSE_BYTES as u64 + 1);
    if tokio::time::timeout(IO_LIMIT, limited.read_to_end(&mut response))
        .await
        .is_err()
    {
        return Err(format!(
            "GET {path} was neither answered nor closed within {IO_LIMIT:?}"
        ));
    }
    let Some(head_end) = find_head_end(&response) else {
        return Ok(Reply::Closed);
    };
    let status = parse_status(&response[..head_end])?;
    Ok(Reply::Status(status, response.split_off(head_end + 4)))
}

/// keep-alive 连接上的一次 GET，按 Content-Length 读完响应，连接保持打开。
pub(super) async fn keep_alive_get(stream: &mut TcpStream, path: &str) -> Result<u16, String> {
    let request = format!("GET {path} HTTP/1.1\r\nHost: kxed\r\n\r\n");
    stream.write_all(request.as_bytes()).await.map_err(text)?;
    tokio::time::timeout(IO_LIMIT, read_response(stream))
        .await
        .map_err(|_| format!("keep-alive GET {path} exceeded {IO_LIMIT:?}"))?
}

async fn read_response(stream: &mut TcpStream) -> Result<u16, String> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        if let Some(head_end) = find_head_end(&buffer) {
            let head = std::str::from_utf8(&buffer[..head_end]).map_err(text)?;
            let length = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .map(|(_, value)| value.trim().parse::<usize>().map_err(text))
                .transpose()?
                .unwrap_or(0);
            let status = parse_status(&buffer[..head_end])?;
            while buffer.len() < head_end + 4 + length {
                let read = stream.read(&mut chunk).await.map_err(text)?;
                if read == 0 {
                    return Err("connection closed inside a response body".into());
                }
                buffer.extend_from_slice(&chunk[..read]);
            }
            return Ok(status);
        }
        let read = stream.read(&mut chunk).await.map_err(text)?;
        if read == 0 || buffer.len() > MAX_RESPONSE_BYTES {
            return Err("connection closed before a complete response head".into());
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

fn find_head_end(bytes: &[u8]) -> Option<usize> {
    bytes.windows(4).position(|window| window == b"\r\n\r\n")
}

fn parse_status(head: &[u8]) -> Result<u16, String> {
    std::str::from_utf8(head)
        .ok()
        .and_then(|head| head.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .ok_or_else(|| "HTTP response omitted its status".to_owned())
}

/// 读取 `/metrics` 中一个 series 的当前值，用于确认拒绝来自被测的那一道上限。
pub(super) async fn metric(addr: SocketAddr, series: &str) -> Result<u64, String> {
    let Reply::Status(200, body) = request_until_close(addr, "/metrics").await? else {
        return Err("/metrics did not answer 200".into());
    };
    let body = String::from_utf8(body).map_err(text)?;
    body.lines()
        .find_map(|line| {
            line.strip_prefix(series)?
                .strip_prefix(' ')?
                .trim()
                .parse()
                .ok()
        })
        .ok_or_else(|| format!("/metrics omitted {series}"))
}
