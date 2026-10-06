//! HTTP 绑定到 loopback 之外时，缺 SecurityPlugin 或 management 端口在启动期失败。

use kxed::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

struct RuntimeWarnings(Arc<AtomicUsize>);

impl Subscriber for RuntimeWarnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN && metadata.target() == "kxed::runtime"
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, _: &Event<'_>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn runtime(overrides: &[(&str, &str)]) -> RuntimeConfig {
    let mut loader = ConfigLoader::testing();
    for (path, value) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "0.0.0.0:0"),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ]
    .iter()
    .chain(overrides)
    {
        loader = loader.with_override(path, *value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("load")).expect("runtime config")
}

fn app(overrides: &[(&str, &str)]) -> App {
    App::new()
        .runtime_config(runtime(overrides))
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
}

/// 单线程 runtime：启动任务与 `ready` 都在本线程执行，线程级 subscriber 能看到全部事件。
async fn start_counting_warnings(app: App) -> (kxed::Result<Running>, usize) {
    let warnings = Arc::new(AtomicUsize::new(0));
    let _subscriber = tracing::subscriber::set_default(RuntimeWarnings(warnings.clone()));
    kxed_core::testing::pin_callsite_interest();
    let started = app.start().await;
    (started, warnings.load(Ordering::SeqCst))
}

#[tokio::test]
async fn a_public_bind_without_security_fails_start() {
    let error = app(&[("server.management.bind", "127.0.0.1:0")])
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(
        error.contains("server.http.allow_without_security"),
        "{error}"
    );
}

#[tokio::test]
async fn a_public_bind_without_management_fails_start_even_with_security() {
    let error = app(&[])
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(
        error.contains("server.management.bind is required"),
        "{error}"
    );
}

#[tokio::test]
async fn a_public_bind_with_an_unset_trusted_proxy_policy_fails_start() {
    let error = app(&[("server.management.bind", "127.0.0.1:0")])
        .plugin(kxed::plugins::security::SecurityPlugin::new())
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    for expected in [
        "security.trusted_proxy.policy",
        "\"peer\"",
        "\"forwarded_headers\"",
    ] {
        assert!(error.contains(expected), "{error}");
    }
}

#[tokio::test]
async fn security_and_a_management_port_start_quietly() {
    for policy in ["peer", "forwarded_headers"] {
        let app = app(&[
            ("server.management.bind", "127.0.0.1:0"),
            ("security.trusted_proxy.policy", policy),
        ])
        .plugin(kxed::plugins::security::SecurityPlugin::new());
        let (running, warnings) = start_counting_warnings(app).await;
        running.expect("start").shutdown().await.expect("shutdown");
        assert_eq!(warnings, 0, "{policy}");
    }
}

#[tokio::test]
async fn the_acknowledgement_starts_with_one_warning() {
    let app = app(&[
        ("server.management.bind", "127.0.0.1:0"),
        ("server.http.allow_without_security", "true"),
    ]);
    let (running, warnings) = start_counting_warnings(app).await;
    let running = running.expect("start");
    let body = get_hello(running.http_addr().port()).await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(warnings, 1);
    assert!(body.ends_with("world"), "{body}");
}

async fn get_hello(port: u16) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    stream
        .write_all(b"GET /hello HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).await.expect("read");
    response
}
