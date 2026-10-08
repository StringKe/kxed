//! 耗尽文件描述符会影响同进程的其他用例，因此单独成一个测试进程。
// 压低 RLIMIT_NOFILE 只有 libc FFI。
#![allow(unsafe_code)]

use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// 软上限压低后用 `/dev/null` 占满，listener 为新连接分配 fd 时只能得到 EMFILE。
struct Exhausted {
    held: Vec<std::fs::File>,
    limit: libc::rlimit,
}

impl Exhausted {
    fn new() -> Self {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
            0
        );
        let lowered = libc::rlimit {
            rlim_cur: limit.rlim_cur.min(1024),
            rlim_max: limit.rlim_max,
        };
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &lowered) }, 0);
        let mut held = Vec::new();
        loop {
            match std::fs::File::open("/dev/null") {
                Ok(file) => held.push(file),
                Err(error) => {
                    assert_eq!(error.raw_os_error(), Some(libc::EMFILE), "{error}");
                    break;
                }
            }
        }
        Self { held, limit }
    }
}

impl Drop for Exhausted {
    fn drop(&mut self) {
        self.held.clear();
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &self.limit) };
    }
}

async fn status(addr: std::net::SocketAddr, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("HTTP response");
    response.lines().next().unwrap_or_default().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tcp_listener_keeps_accepting_after_descriptor_exhaustion() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let running = App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp(
            "main",
            TcpService::new({
                let accepted = accepted.clone();
                move |_socket: Tcp| {
                    let accepted = accepted.clone();
                    async move {
                        accepted.fetch_add(1, Ordering::AcqRel);
                        std::future::pending::<Result<(), AppErr>>().await
                    }
                }
            }),
        )
        .start()
        .await
        .expect("start TCP app");
    let tcp = running.tcp_addr("main").expect("TCP listener");
    let mut exhausted = Exhausted::new();
    exhausted.held.pop();
    let starved = tokio::net::TcpStream::connect(tcp)
        .await
        .expect("the client takes the last free descriptor");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        accepted.load(Ordering::Acquire),
        0,
        "accept must fail while descriptors are exhausted"
    );
    drop(exhausted);
    // 内核可能在 EMFILE 时丢弃积压的那条连接，合同是 listener 之后仍接受新连接。
    let mut clients = vec![starved];
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while accepted.load(Ordering::Acquire) == 0 {
            if let Ok(client) = tokio::net::TcpStream::connect(tcp).await {
                clients.push(client);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the TCP listener stopped accepting after descriptors were freed");
    assert_eq!(status(running.http, "/readyz").await, "HTTP/1.1 200 OK");
    drop(clients);
    running.shutdown().await.expect("shutdown");
}
