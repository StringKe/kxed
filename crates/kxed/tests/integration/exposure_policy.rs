//! HTTP 绑定到 loopback 之外时，缺 SecurityPlugin、management 端口、来源策略或读到隐式 local overlay 在启动期失败。

use kxed::app::Running;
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

fn config(overrides: &[(&str, &str)]) -> ConfigLoader {
    configure(ConfigLoader::testing(), overrides)
}

fn configure(mut loader: ConfigLoader, overrides: &[(&str, &str)]) -> ConfigLoader {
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
    loader
}

fn app(overrides: &[(&str, &str)]) -> App {
    App::new().config(config(overrides)).routes(|router| {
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

const IMPLICIT_ENVIRONMENT: &str = "is reachable beyond loopback while KXED_ENV is unset";

/// 工作目录里有 local overlay、没选环境的公网进程：其余三项都满足，只剩缺省环境这一项。
fn local_overlay_app(root: &std::path::Path, environment: Option<&str>) -> App {
    overlay_app_on(root, environment, "0.0.0.0:0")
}

fn overlay_app_on(root: &std::path::Path, environment: Option<&str>, http_bind: &str) -> App {
    let overlay = root.join("config/environments/local");
    std::fs::create_dir_all(&overlay).expect("overlay directory");
    let bind = "[http]\nbind = \"0.0.0.0:0\"\n";
    std::fs::write(root.join("config/server.toml"), bind).expect("base config");
    std::fs::write(overlay.join("server.toml"), bind).expect("overlay");
    let mut loader = ConfigLoader::new()
        .root(root)
        .read_process_environment(false);
    if let Some(environment) = environment {
        loader = loader.environment(environment).expect("environment");
    }
    let overrides = [
        ("server.http.bind", http_bind),
        ("server.management.bind", "127.0.0.1:0"),
        ("security.trusted_proxy.policy", "peer"),
    ];
    App::new()
        .config(configure(loader, &overrides))
        .plugin(kxed::plugins::security::SecurityPlugin::new())
}

#[tokio::test]
async fn an_implicit_local_overlay_fails_the_check_and_start_alike() {
    let root = tempfile::tempdir().expect("tempdir");
    let report = local_overlay_app(root.path(), None).check_config();
    let checked = report.errors.join("\n");
    assert!(checked.contains(IMPLICIT_ENVIRONMENT), "{report}");
    let started = local_overlay_app(root.path(), None)
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(started.contains(IMPLICIT_ENVIRONMENT), "{started}");

    let selected = local_overlay_app(root.path(), Some("local"));
    let report = selected.check_config();
    assert!(
        !report.errors.join("\n").contains(IMPLICIT_ENVIRONMENT),
        "{report}"
    );
    let running = selected
        .start()
        .await
        .expect("an explicit environment starts");
    running.shutdown().await.expect("shutdown");
}

const RELEASE_IMPLICIT_ENVIRONMENT: &str =
    "this release build serves public connections while KXED_ENV is unset";

/// 回环绑定加隐式 overlay：`cargo run` 的 debug 构建照常启动，release 构建在预检与 start 里同样拒绝。
#[tokio::test]
async fn an_implicit_overlay_on_loopback_is_refused_only_by_a_release_build() {
    let root = tempfile::tempdir().expect("tempdir");
    let report = overlay_app_on(root.path(), None, "127.0.0.1:0").check_config();
    let checked = report.errors.join("\n");
    let started = overlay_app_on(root.path(), None, "127.0.0.1:0")
        .start()
        .await;
    if cfg!(debug_assertions) {
        assert!(!checked.contains(RELEASE_IMPLICIT_ENVIRONMENT), "{report}");
        let running = started.expect("a debug build starts on loopback");
        running.shutdown().await.expect("shutdown");
    } else {
        assert!(checked.contains(RELEASE_IMPLICIT_ENVIRONMENT), "{report}");
        let error = started
            .err()
            .expect("a release build must refuse")
            .to_string();
        assert!(error.contains(RELEASE_IMPLICIT_ENVIRONMENT), "{error}");
    }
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
