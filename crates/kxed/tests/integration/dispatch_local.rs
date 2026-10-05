use kxed::prelude::*;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[dispatch]
async fn add_one(_ctx: &kxed::AppCtx, x: u32) -> std::result::Result<u32, AppErr> {
    Ok(x + 1)
}

/// 参数名与公开入口内部的局部绑定同名时，编码的必须仍是业务参数。
#[dispatch]
async fn move_unit(
    _ctx: &kxed::AppCtx,
    route: u32,
    deadline: u64,
    payload: u8,
) -> std::result::Result<u64, AppErr> {
    Ok(u64::from(route) * 100 + deadline * 10 + u64::from(payload))
}

#[dispatch]
async fn explode(_ctx: &kxed::AppCtx, fuse: u32) -> std::result::Result<u32, AppErr> {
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
        .start()
        .await
        .expect("start");
    let ctx = running.app().clone();
    let v = add_one(&ctx, 3).await.expect("dispatch");
    assert_eq!(v, 4);
    assert_eq!(move_unit(&ctx, 1, 2, 3).await.expect("dispatch"), 123);
    running.shutdown().await.expect("shutdown");
}

/// 声明了 `expected_nodes` 的集群在成员未到齐前拒绝 dispatch，而不是把调用全压到先起的进程上。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dispatch_answers_503_until_the_declared_membership_forms() {
    let repository = kxed::ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.allow_process_local", ["task_storage"]))
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.seeds", ["127.0.0.1:9"]))
        .and_then(|loader| loader.with_override("fabric.placement.expected_nodes", 2))
        .and_then(|loader| loader.load())
        .expect("config repository");
    let running = App::new()
        .runtime_config(RuntimeConfig::from_repository(repository).expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let error = add_one(running.app(), 3)
        .await
        .expect_err("a lone member of a two-node cluster must not dispatch");
    assert_eq!(
        error.status(),
        kxed::axum::http::StatusCode::SERVICE_UNAVAILABLE
    );
    running.shutdown().await.expect("shutdown");
}

/// 远端执行进程把 handler panic 收成 500；N=1 的本机路径必须给出同一结果，而不是打断 HTTP 连接。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_panicking_local_dispatch_answers_500_and_is_counted() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .routes(|router| {
            router.get("/explode", |ctx: AppCtx| async move {
                explode(&ctx, 1).await.map(|value| value.to_string())
            });
        })
        .start()
        .await
        .expect("start");
    let response = get(running.http, "/explode").await;
    let ctx = running.app().clone();
    let direct = explode(&ctx, 2).await;
    let after = add_one(&ctx, 1).await;
    let metrics = get(running.http, "/metrics").await;
    running.shutdown().await.expect("shutdown");

    assert!(response.starts_with("HTTP/1.1 500"), "{response}");
    assert_eq!(direct.unwrap_err().status().as_u16(), 500);
    assert_eq!(after.unwrap(), 2);
    assert_eq!(handler_panics(&metrics), 2);
}
