//! 业务 TCP 的 LengthPrefix 帧：4 字节小端长度加 payload。

use kxed::tokio::io::{AsyncReadExt, AsyncWriteExt};
use kxed::tokio::net::TcpStream;
use std::time::Duration;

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
