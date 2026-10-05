use super::TestApp;
use bytes::{Buf, Bytes, BytesMut};
use std::io::{Error, ErrorKind};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};

const RECEIVE_TIMEOUT: Duration = Duration::from_secs(5);

impl TestApp {
    /// 连到 `App::tcp(name, ..)` 的监听；没有这个名字时返回 `NotConnected`。
    pub async fn tcp(&self, name: &str) -> std::io::Result<TestTcp> {
        let addr = self
            .running
            .tcp_addr(name)
            .ok_or_else(|| not_listening("TCP", name))?;
        Ok(TestTcp {
            stream: TcpStream::connect(addr).await?,
            buffer: BytesMut::new(),
        })
    }

    /// 绑定一个 loopback 临时端口并连到 `App::udp(name, ..)` 的监听。
    pub async fn udp(&self, name: &str) -> std::io::Result<TestUdp> {
        let addr = self
            .running
            .udp_addr(name)
            .ok_or_else(|| not_listening("UDP", name))?;
        let socket = UdpSocket::bind((addr.ip(), 0)).await?;
        socket.connect(addr).await?;
        Ok(TestUdp { socket })
    }
}

fn not_listening(protocol: &str, name: &str) -> Error {
    Error::new(
        ErrorKind::NotConnected,
        format!("the application has no {protocol} listener named {name:?}"),
    )
}

/// 按默认分帧 `u32le payload_length | payload` 收发的 TCP 客户端；接收有 5 秒上限。
/// 自定义 codec 的监听用 [`TestTcp::into_stream`] 拿原始连接。
pub struct TestTcp {
    stream: TcpStream,
    buffer: BytesMut,
}

impl TestTcp {
    pub async fn send(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let length = u32::try_from(payload.len())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "payload exceeds u32"))?;
        self.stream.write_all(&length.to_le_bytes()).await?;
        self.stream.write_all(payload).await
    }

    /// 下一帧的 payload；对端关闭连接时返回 `None`。
    pub async fn recv(&mut self) -> std::io::Result<Option<Bytes>> {
        loop {
            if self.buffer.len() >= 4 {
                let length = (&self.buffer[..4]).get_u32_le() as usize;
                if self.buffer.len() >= 4 + length {
                    self.buffer.advance(4);
                    return Ok(Some(self.buffer.split_to(length).freeze()));
                }
            }
            let read =
                tokio::time::timeout(RECEIVE_TIMEOUT, self.stream.read_buf(&mut self.buffer))
                    .await
                    .map_err(|_| {
                        Error::new(ErrorKind::TimedOut, "no TCP frame arrived within 5s")
                    })??;
            if read == 0 {
                return Ok(None);
            }
        }
    }

    pub fn into_stream(self) -> TcpStream {
        self.stream
    }
}

/// 已连到监听地址的 UDP 客户端；接收有 5 秒上限。
pub struct TestUdp {
    socket: UdpSocket,
}

impl TestUdp {
    pub async fn send(&self, payload: &[u8]) -> std::io::Result<()> {
        self.socket.send(payload).await.map(drop)
    }

    pub async fn recv(&self) -> std::io::Result<Bytes> {
        let mut buffer = vec![0_u8; 65_536];
        let length = tokio::time::timeout(RECEIVE_TIMEOUT, self.socket.recv(&mut buffer))
            .await
            .map_err(|_| Error::new(ErrorKind::TimedOut, "no UDP datagram arrived within 5s"))??;
        buffer.truncate(length);
        Ok(Bytes::from(buffer))
    }

    pub fn socket(&self) -> &UdpSocket {
        &self.socket
    }
}
