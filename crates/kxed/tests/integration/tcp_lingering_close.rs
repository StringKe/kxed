//! 服务端先结束的业务 TCP 连接，对端在关闭前后继续发送，也不能让 RST 冲掉已经排队写出的尾帧。

use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const TRAILING_BYTES: usize = 64 * 1024;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn data_in_flight_when_the_server_closes_does_not_reset_the_final_frame() {
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new(|socket: Tcp| async move {
                socket.send_bytes(Bytes::from_static(b"BYE"))?;
                Ok(())
            }),
        )
        .start()
        .await
        .expect("start");
    let mut stream =
        tokio::net::TcpStream::connect(running.tcp_addr("main").expect("TCP listener"))
            .await
            .expect("connect");
    // handler 从不 recv：这一帧在服务端关闭时仍躺在它的接收缓冲里。
    let before = stream.write_all(b"\x05\x00\x00\x00hello").await;
    // 等服务端写完尾帧并关闭写端，再继续发送。
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = stream.write_all(&vec![b'x'; TRAILING_BYTES]).await;
    let mut received = Vec::new();
    let read = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut received))
        .await
        .expect("the server must close the connection");
    running.shutdown().await.expect("shutdown");

    assert!(before.is_ok(), "{before:?}");
    assert!(after.is_ok(), "{after:?}");
    assert!(read.is_ok(), "{read:?}");
    assert_eq!(received, b"\x03\x00\x00\x00BYE");
}
