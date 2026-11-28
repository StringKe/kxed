//! 用户 codec 工厂 panic 只关闭那一条连接，accept 循环继续接新连接。

use kxed::net::codec::LengthDelimitedCodec;
use kxed::net::{Tcp, TcpService};
use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn handler_panics(addr: std::net::SocketAddr) -> u64 {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("response");
    response
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_handler_panic_total ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("kxed_handler_panic_total is exported")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_codec_factory_closes_only_its_connection() {
    let built = Arc::new(AtomicUsize::new(0));
    let factory = {
        let built = built.clone();
        move || {
            if built.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("codec construction fuse");
            }
            LengthDelimitedCodec::builder()
                .little_endian()
                .length_field_type::<u32>()
                .new_codec()
        }
    };
    let running = App::new()
        .config(crate::ephemeral::config())
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new(|mut socket: Tcp| async move {
                socket.send_bytes(Bytes::from_static(b"ready"))?;
                while socket.recv().await?.is_some() {}
                Ok(())
            })
            .with_codec(factory),
        )
        .start()
        .await
        .expect("start");
    let tcp = running.tcp_addr("main").expect("TCP listener");

    let mut first = tokio::net::TcpStream::connect(tcp)
        .await
        .expect("first connect");
    let mut leftover = Vec::new();
    let closed = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        first.read_to_end(&mut leftover),
    )
    .await;

    let mut second = tokio::net::TcpStream::connect(tcp)
        .await
        .expect("second connect");
    let greeting = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        let length = second.read_u32_le().await.expect("frame length") as usize;
        let mut body = vec![0; length];
        second.read_exact(&mut body).await.expect("frame body");
        body
    })
    .await;
    let panics = handler_panics(running.http).await;
    drop(second);
    running.shutdown().await.expect("shutdown");

    assert!(
        closed.is_ok(),
        "the connection whose codec factory panicked must be closed"
    );
    assert!(leftover.is_empty(), "{leftover:?}");
    assert_eq!(
        greeting.expect("the accept loop must keep serving after a codec panic"),
        b"ready"
    );
    // 第一条连接在第一次调用时 panic；第二条连接读写各建一个实例。
    assert_eq!(built.load(Ordering::SeqCst), 3);
    assert_eq!(panics, 1);
}
