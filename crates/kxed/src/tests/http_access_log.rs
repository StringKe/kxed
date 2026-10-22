//! 访问日志：`server.http.access_log.enabled` 缺省开启，业务请求逐条写 `kxed::access` 的 info 事件，运维端口不写，
//! 配置或 `RUST_LOG=kxed::access=off` 都能关掉；`client_ip` 与 handler 的 `ClientIp` 同一结论。

use super::http_request_log::{get, logging_runtime};
use super::http_shutdown::serve_http_as;
use super::*;
use crate::logging::{filtered_layers, LogFormat};
use crate::runtime::HttpListener;
use parking_lot::Mutex;
use tracing_subscriber::layer::SubscriberExt as _;

const PROXIED_CLIENT: &str = "203.0.113.7";

fn access_log(repository: ConfigRepository) -> bool {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .limits
        .http_access_log
}

#[test]
fn access_log_is_on_by_default_and_layers_file_and_env() {
    assert!(access_log(ConfigLoader::testing().load().unwrap()));
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/server.toml"),
        "[http.access_log]\nenabled = false\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SERVER__HTTP__ACCESS_LOG__ENABLED=true\n",
    )
    .unwrap();
    let loader = || ConfigLoader::testing().root(root.path()).read_files(true);
    assert!(!access_log(loader().load().unwrap()));
    assert!(access_log(loader().read_dotenv(true).load().unwrap()));
}

#[test]
fn a_non_boolean_access_log_fails_closed_without_echoing_the_value() {
    let repository = ConfigLoader::testing()
        .with_override("server.http.access_log.enabled", "sometimes")
        .unwrap()
        .load()
        .unwrap();
    let error = RuntimeConfig::from_repository(repository)
        .err()
        .expect("a non-boolean access_log.enabled fails closed")
        .to_string();
    assert!(error.contains("server"), "{error}");
    assert!(!error.contains("sometimes"), "{error}");
}

#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Written {
    /// JSON 输出里 target 为 `kxed::access` 的行。
    fn access_lines(&self) -> Vec<serde_json::Value> {
        String::from_utf8(self.0.lock().clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("JSON log line"))
            .filter(|line| line["target"] == "kxed::access")
            .collect()
    }
}

/// 按 `directives` 装与 stdout 同一组 JSON 输出层，跑一轮请求后返回写出的访问日志行。
async fn requests_logged(directives: &str, access_log: bool) -> Vec<serde_json::Value> {
    let written = Written::default();
    let sink = written.clone();
    let layers = filtered_layers(
        directives,
        LogFormat::Json,
        move || sink.clone(),
        Vec::new(),
    )
    .expect("layers");
    let _subscriber = tracing::subscriber::set_default(tracing_subscriber::registry().with(layers));
    kxed_core::testing::pin_callsite_interest();
    let runtime = logging_runtime(TransportLimits {
        http_access_log: access_log,
        ..TransportLimits::default()
    })
    .await;
    let orders =
        || AxumRouter::new().route("/orders/{id}", axum::routing::get(|| async { "order" }));
    let proxied = crate::protocol::http::trace::carry_client_ip(orders()).layer(
        axum::middleware::map_request(|mut request: axum::extract::Request| async move {
            let client: std::net::IpAddr = PROXIED_CLIENT.parse().unwrap();
            request.extensions_mut().insert(kxed_core::ClientIp(client));
            request
        }),
    );
    let secured = serve_http_as(&runtime, proxied, HttpListener::Business).await;
    let peer = crate::protocol::http::trace::carry_client_ip(orders());
    let plain = serve_http_as(&runtime, peer, HttpListener::Business).await;
    let operations = serve_http_as(&runtime, orders(), HttpListener::Operations).await;
    for addr in [secured, plain, operations] {
        assert!(get(addr, "/orders/7").await.starts_with("HTTP/1.1 200"));
    }
    runtime.shutdown().await.expect("shutdown");
    written.access_lines()
}

#[tokio::test]
async fn access_log_writes_one_info_line_per_business_request() {
    let lines = requests_logged("info", true).await;
    assert_eq!(
        lines.len(),
        2,
        "two business ports, none for operations: {lines:?}"
    );
    for line in &lines {
        assert_eq!(line["level"], "INFO");
        let fields = &line["fields"];
        assert_eq!(fields["method"], "GET");
        assert_eq!(fields["route"], "/orders/{id}");
        assert_eq!(fields["status"], 200);
        assert_eq!(fields["request_id"], "log-1");
        assert!(fields["elapsed_ms"].is_u64(), "{line}");
    }
    let client_ips: Vec<_> = lines
        .iter()
        .map(|line| line["fields"]["client_ip"].as_str())
        .collect();
    assert_eq!(client_ips, [Some(PROXIED_CLIENT), Some("127.0.0.1")]);
}

#[tokio::test]
async fn access_log_is_silenced_by_config_or_by_its_target_filter() {
    assert!(requests_logged("info", false).await.is_empty());
    assert!(requests_logged("info,kxed::access=off", true)
        .await
        .is_empty());
}
