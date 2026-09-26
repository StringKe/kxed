use kxed::prelude::*;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[dispatch]
async fn add_one(x: u32) -> std::result::Result<u32, AppErr> {
    Ok(x + 1)
}

#[dispatch]
async fn explode(fuse: u32) -> std::result::Result<u32, AppErr> {
    if fuse > 0 {
        panic!("dispatch fuse {fuse}");
    }
    Ok(fuse)
}

async fn get(addr: SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = String::new();
    tokio::time::timeout(
        Duration::from_secs(10),
        stream.read_to_string(&mut response),
    )
    .await
    .expect("HTTP response in time")
    .expect("HTTP response bytes");
    response
}

fn handler_panics(metrics: &str) -> u64 {
    metrics
        .lines()
        .find_map(|line| {
            line.strip_prefix("kxed_handler_panic_total ")?
                .trim()
                .parse()
                .ok()
        })
        .expect("kxed_handler_panic_total is exported")
}

#[tokio::test]
async fn dispatch_local_ask() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let v = add_one(3).await.expect("dispatch");
    assert_eq!(v, 4);
    running.shutdown().await.expect("shutdown");
}

/// 远端执行进程把 handler panic 收成 500；N=1 的本机路径必须给出同一结果，而不是打断 HTTP 连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_panicking_local_dispatch_answers_500_and_is_counted() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/explode", || async {
                explode(1).await.map(|value| value.to_string())
            });
        })
        .start()
        .await
        .expect("start");
    let response = get(running.http, "/explode").await;
    let direct = explode(2).await;
    let after = add_one(1).await;
    let metrics = get(running.http, "/metrics").await;
    running.shutdown().await.expect("shutdown");

    assert!(response.starts_with("HTTP/1.1 500"), "{response}");
    assert_eq!(direct.unwrap_err().status().as_u16(), 500);
    assert_eq!(after.unwrap(), 2);
    assert_eq!(handler_panics(&metrics), 2);
}
