//! 业务请求的慢请求日志：`server.http.slow_request_threshold` 的取值来源、越界 fail-closed 与实际写出的 warn。

use super::http_shutdown::{read_until, serve_http_as};
use super::*;
use crate::protocol::support::{Capture, CapturedEvent};
use crate::runtime::HttpListener;

const SLOW_MESSAGE: &str = "HTTP request exceeded server.http.slow_request_threshold";
const THRESHOLD: Duration = Duration::from_millis(100);
const SLOW_HANDLER: Duration = Duration::from_millis(300);

fn limits(repository: ConfigRepository) -> TransportLimits {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
}

#[test]
fn slow_request_threshold_layers_default_file_and_env() {
    let defaults = limits(ConfigLoader::testing().load().unwrap());
    assert_eq!(defaults.http_slow_request_threshold, Duration::ZERO);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http]\nslow_request_threshold = \"2s\"\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__SLOW_REQUEST_THRESHOLD=750ms\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    let file = limits(loader().load().unwrap());
    assert_eq!(file.http_slow_request_threshold, Duration::from_secs(2));
    let env = limits(loader().read_dotenv(true).load().unwrap());
    assert_eq!(env.http_slow_request_threshold, Duration::from_millis(750));
}

/// `config check` 与 `start` 读同一个 `ServerConfig::validate`，越界值在两处给出同一条错误，且不回显取值。
#[tokio::test]
async fn slow_request_threshold_outside_its_range_fails_closed_in_check_and_start() {
    for value in ["500us", "61s"] {
        let loader = || {
            let mut loader = ConfigLoader::testing();
            for (path, value) in [
                ("fabric.cluster.bind", "127.0.0.1:0"),
                ("fabric.gossip.bind", "127.0.0.1:0"),
                ("server.http.bind", "127.0.0.1:0"),
                ("tasks.storage.url", "sqlite::memory:"),
                ("server.http.slow_request_threshold", value),
            ] {
                loader = loader.with_override(path, value).unwrap();
            }
            loader
        };
        let expected = "http.slow_request_threshold must be between";
        let report = crate::App::new().config(loader()).check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{value}: {report}"
        );
        let started = crate::App::new().config(loader()).start().await;
        let message = started.err().expect("start fails").to_string();
        assert!(message.contains(expected), "{value}: {message}");
        assert!(!message.contains(value), "{message}");
    }
}

pub(super) async fn logging_runtime(transport: TransportLimits) -> Arc<Runtime> {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime_with(config, transport, None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    runtime
}

pub(super) async fn get(addr: SocketAddr, path: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nx-request-id: log-1\r\nConnection: close\r\n\r\n"
    );
    tokio::io::AsyncWriteExt::write_all(&mut client, request.as_bytes())
        .await
        .expect("request");
    read_until(&mut client, "\r\n\r\n").await
}

pub(super) fn with_message<'a>(
    events: &'a [CapturedEvent],
    message: &str,
) -> Vec<&'a CapturedEvent> {
    events
        .iter()
        .filter(|event| event.fields.get("message").map(String::as_str) == Some(message))
        .collect()
}

fn slow_router() -> AxumRouter {
    AxumRouter::new()
        .route(
            "/slow/{id}",
            axum::routing::get(|| async {
                tokio::time::sleep(SLOW_HANDLER).await;
                "slow"
            }),
        )
        .route("/fast", axum::routing::get(|| async { "fast" }))
}

/// 超过阈值的业务请求写一条 warn，同一路由模板在窗口内只写一条；没超过的与运维端口的请求不写。
#[tokio::test]
async fn slow_request_warnings_name_the_route_and_are_windowed_per_route() {
    let (capture, events) = Capture::new();
    let _subscriber = tracing::subscriber::set_default(capture);
    kxed_core::testing::pin_callsite_interest();
    let runtime = logging_runtime(TransportLimits {
        http_slow_request_threshold: THRESHOLD,
        ..TransportLimits::default()
    })
    .await;
    let business = serve_http_as(&runtime, slow_router(), HttpListener::Business).await;
    let operations = serve_http_as(&runtime, slow_router(), HttpListener::Operations).await;
    for path in ["/slow/1", "/slow/2", "/fast"] {
        assert!(get(business, path).await.starts_with("HTTP/1.1 200"));
    }
    assert!(get(operations, "/slow/3").await.starts_with("HTTP/1.1 200"));
    runtime.shutdown().await.expect("shutdown");

    let events = events.lock().clone();
    let warnings = with_message(&events, SLOW_MESSAGE);
    assert_eq!(warnings.len(), 1, "one per route and window: {warnings:?}");
    let warning = warnings[0];
    assert_eq!(warning.level, tracing::Level::WARN);
    for (field, value) in [
        ("route", "/slow/{id}"),
        ("method", "GET"),
        ("status", "200"),
        ("request_id", "log-1"),
    ] {
        assert_eq!(
            warning.fields.get(field).map(String::as_str),
            Some(value),
            "{field}"
        );
    }
    let elapsed: u128 = warning.fields["elapsed_ms"].parse().expect("elapsed_ms");
    assert!(elapsed >= SLOW_HANDLER.as_millis(), "{elapsed}");
}
