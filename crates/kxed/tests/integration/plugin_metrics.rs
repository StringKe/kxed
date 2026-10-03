//! 官方 plugin 的 `kxed_*` family 由固定 renderer 输出：注册前后都稳定存在，零值不省略。

use kxed::plugins::{
    auth::AuthPlugin, authz::AuthorizationPlugin, security::SecurityPlugin, session::SessionPlugin,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn http_get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("HTTP connect");
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("HTTP request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("HTTP response");
    let response = String::from_utf8(response).expect("HTTP UTF-8");
    let status = response
        .split_whitespace()
        .nth(1)
        .expect("HTTP status")
        .parse()
        .unwrap();
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

fn assert_series(metrics: &str, series: &[&str]) {
    for line in series {
        assert!(
            metrics.lines().any(|candidate| candidate == *line),
            "{line} missing from /metrics:\n{metrics}"
        );
    }
}

fn assert_single_type_line(metrics: &str, family: &str) {
    let declaration = format!("# TYPE {family} counter");
    assert_eq!(
        metrics.lines().filter(|line| *line == declaration).count(),
        1,
        "{family}:\n{metrics}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn registered_plugins_render_decisions_evictions_and_rejects_from_zero() {
    let running = kxed::App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(AuthPlugin::new())
        .plugin(AuthorizationPlugin::new())
        .routes(|router| {
            router.get("/api/hello", || async { "world" });
        })
        .start()
        .await
        .expect("start");

    let (status, metrics) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    assert_series(
        &metrics,
        &[
            "kxed_auth_decisions_total{guard=\"user\",outcome=\"anonymous\"} 0",
            "kxed_auth_decisions_total{guard=\"user\",outcome=\"unauthorized\"} 0",
            "kxed_authz_decisions_total{guard=\"user\",outcome=\"allow\"} 0",
            "kxed_authz_decisions_total{guard=\"user\",outcome=\"unauthorized\"} 0",
            "kxed_authz_decisions_total{guard=\"user\",outcome=\"unavailable\"} 0",
            "kxed_session_evicted_total 0",
            "kxed_session_anonymous_evicted_total 0",
            "kxed_session_record_reject_total{op=\"write\"} 0",
            "kxed_session_record_reject_total{op=\"load\"} 0",
            "kxed_security_reject_total{reason=\"rate_limit\"} 0",
            "kxed_security_reject_total{reason=\"websocket_origin\"} 0",
        ],
    );

    let (status, _) = http_get(running.http, "/api/hello").await;
    assert_eq!(status, 401);
    let (_, metrics) = http_get(running.http, "/metrics").await;
    assert_series(
        &metrics,
        &[
            "kxed_auth_decisions_total{guard=\"user\",outcome=\"unauthorized\"} 1",
            "kxed_auth_decisions_total{guard=\"user\",outcome=\"anonymous\"} 0",
            "kxed_authz_decisions_total{guard=\"user\",outcome=\"unauthorized\"} 0",
            "kxed_authz_decisions_total{guard=\"user\",outcome=\"allow\"} 0",
        ],
    );
    for family in [
        "kxed_auth_decisions_total",
        "kxed_authz_decisions_total",
        "kxed_session_evicted_total",
        "kxed_session_anonymous_evicted_total",
        "kxed_session_record_reject_total",
        "kxed_security_reject_total",
    ] {
        assert_single_type_line(&metrics, family);
    }
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn families_are_declared_when_the_plugins_are_not_registered() {
    let running = kxed::App::new()
        .runtime_config(kxed::RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("start");
    let (status, metrics) = http_get(running.http, "/metrics").await;
    assert_eq!(status, 200);
    assert_series(
        &metrics,
        &[
            "# TYPE kxed_auth_decisions_total counter",
            "# TYPE kxed_authz_decisions_total counter",
            "kxed_session_evicted_total 0",
            "kxed_session_anonymous_evicted_total 0",
            "kxed_session_record_reject_total{op=\"write\"} 0",
            "kxed_security_reject_total{reason=\"body_limit\"} 0",
        ],
    );
    for family in ["kxed_auth_decisions_total{", "kxed_authz_decisions_total{"] {
        assert!(!metrics.contains(family), "{metrics}");
    }
    running.shutdown().await.expect("shutdown");
}
