//! `server.addr_file`：就绪后写出的地址与 `Running` 实际监听一致；写不进去时启动失败并回滚。

use kxed::app::AddrFile;
use kxed::net::{Tcp, TcpService, Udp, UdpService};
use kxed::prelude::*;
use std::path::Path;

fn config(addr_file: &Path) -> ConfigLoader {
    ConfigLoader::testing()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.tcp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.udp.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("tasks.storage.url", "sqlite::memory:"))
        .and_then(|loader| {
            loader.with_override("server.addr_file", addr_file.display().to_string())
        })
        .expect("config loader")
}

fn app(addr_file: &Path) -> App {
    App::new()
        .config(config(addr_file))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "game",
            TcpService::new(|_socket: Tcp| async move { Ok(()) }),
        )
        .udp(
            "voice",
            UdpService::new(|_packet: Udp| async move { Ok(()) }),
        )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_address_file_lists_every_bound_listener_once_ready() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let path = directory.path().join("addr.json");
    let running = app(&path).start().await.expect("start");
    let written = AddrFile::read(&path).expect("address file");
    assert_eq!(written.http, running.http_addr());
    assert_eq!(written.tcp.get("game").copied(), running.tcp_addr("game"));
    assert_eq!(written.udp.get("voice").copied(), running.udp_addr("voice"));
    assert_ne!(written.http.port(), 0);
    assert!(written.fabric_cluster.is_some_and(|addr| addr.port() != 0));
    assert!(written.fabric_gossip.is_some_and(|addr| addr.port() != 0));
    assert_eq!(written.pid, std::process::id());
    running.shutdown().await.expect("shutdown");
    assert!(!path.exists(), "addr_file must be removed on shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unwritable_address_file_fails_startup_and_releases_the_process() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let missing = directory.path().join("missing").join("addr.json");
    let error = match app(&missing).start().await {
        Ok(_) => panic!("startup succeeded without an address file"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("server.addr_file"), "{error}");
    // 回滚释放了进程级 App 槽位，下一次启动才能拿到它。
    let path = directory.path().join("addr.json");
    let running = app(&path).start().await.expect("restart after rollback");
    assert!(AddrFile::read(&path).is_ok());
    running.shutdown().await.expect("shutdown");
    assert!(!path.exists(), "addr_file must be removed on shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_only_removes_the_unchanged_address_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("addr.json");
    for replacement in [Some(&b""[..]), Some(b"{}"), Some(b"\xff\0"), None] {
        let running = app(&path).start().await.unwrap();
        assert_eq!(AddrFile::read(&path).unwrap().http, running.http_addr());
        if let Some(bytes) = replacement {
            std::fs::write(&path, bytes).unwrap();
        }
        running.shutdown().await.unwrap();
        match replacement {
            Some(bytes) => assert_eq!(std::fs::read(&path).unwrap(), bytes),
            None => assert!(!path.exists(), "stale address file after shutdown"),
        }
    }
}
