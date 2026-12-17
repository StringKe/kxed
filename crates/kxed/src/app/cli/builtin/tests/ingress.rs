use super::super::doctor::DOCTOR;
use super::super::ingress::client::{ProbeTarget, RawResponse};
use super::super::ingress::{evaluate_proxy_headers, evaluate_sse_stream, Layer};
use super::call;
use crate::app::cli::exit::UNAVAILABLE;
use crate::App;
use kxed_core::command::ParsedArgs;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Responder = Arc<dyn Fn(&str) -> String + Send + Sync>;

async fn spawn_mock_ingress(responder: Responder) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let responder = responder.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                if let Ok(n) = stream.read(&mut buf).await {
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = responder(&req);
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            });
        }
    });
    addr
}

fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .expect("checks array")
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no row named {name}: {report}"))
}

fn url_args(url: String) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    args.set_flag("json");
    args.push("url", url);
    args
}

fn header_value<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    req.lines().skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then_some(v.trim())
    })
}

fn request_path(req: &str) -> &str {
    req.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
}

#[tokio::test]
async fn ingress_doctor_passes_when_http_ok_same_origin_ws_101_and_cross_origin_403() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        let path = request_path(req);
        if path == "/_livecell" {
            let origin = header_value(req, "origin").unwrap_or_default();
            let host = header_value(req, "host").unwrap_or_default();
            if origin == format!("http://{host}") {
                return "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n".to_owned();
            }
            return "HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden".to_owned();
        }
        if path == "/_livecell/stream" {
            return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nX-Accel-Buffering: no\r\nContent-Length: 8\r\n\r\n: ping\n\n".to_owned();
        }
        "HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, 0, "{report}");
    assert_eq!(report["status"], "PASS", "{report}");
    assert_eq!(row(&report, "ingress_http")["status"], "PASS");
    assert_eq!(row(&report, "ingress_ws_upgrade")["status"], "PASS");
    assert_eq!(row(&report, "ingress_origin_host")["status"], "PASS");
    assert_eq!(row(&report, "ingress_sse_stream")["status"], "PASS");
    assert_eq!(row(&report, "ingress_proxy_headers")["status"], "PASS");
}

#[tokio::test]
async fn ingress_doctor_attributes_stripped_ws_upgrade_to_proxy_layer() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        if request_path(req) == "/_livecell" {
            return "HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Type: application/json\r\nContent-Length: 14\r\n\r\n{\"version\":1}\n".to_owned();
        }
        "HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    assert_eq!(row(&report, "ingress_http")["status"], "PASS");
    let ws = row(&report, "ingress_ws_upgrade");
    assert_eq!(ws["status"], "FAIL");
    assert_eq!(ws["layer"], "proxy");
    assert!(
        ws["remediation"]
            .as_str()
            .expect("remediation")
            .contains("proxy_http_version 1.1"),
        "{ws}"
    );
}

#[tokio::test]
async fn ingress_doctor_attributes_cloudfront_502_on_ws_to_cdn_layer() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        if request_path(req) == "/_livecell" {
            return "HTTP/1.1 502 Bad Gateway\r\nServer: CloudFront\r\nX-Amz-Cf-Id: test-cf-id\r\nContent-Length: 11\r\n\r\nBad Gateway".to_owned();
        }
        "HTTP/1.1 200 OK\r\nX-Amz-Cf-Id: test-cf-id\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    let ws = row(&report, "ingress_ws_upgrade");
    assert_eq!(ws["status"], "FAIL");
    assert_eq!(ws["layer"], "cdn");
    assert!(
        ws["remediation"]
            .as_str()
            .expect("remediation")
            .contains("SNI"),
        "{ws}"
    );
}

#[tokio::test]
async fn ingress_doctor_detects_origin_host_mismatch_403_and_explains_host_contract() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        if request_path(req) == "/_livecell" {
            return "HTTP/1.1 403 Forbidden\r\nServer: nginx\r\nContent-Length: 0\r\n\r\n"
                .to_owned();
        }
        "HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    let ws = row(&report, "ingress_ws_upgrade");
    assert_eq!(ws["status"], "FAIL");
    assert_eq!(ws["layer"], "app");
    let origin = row(&report, "ingress_origin_host");
    assert_eq!(origin["status"], "FAIL");
    assert_eq!(origin["layer"], "proxy");
    assert!(
        origin["remediation"]
            .as_str()
            .expect("remediation")
            .contains("X-Forwarded-Host"),
        "{origin}"
    );
}

#[tokio::test]
async fn ingress_doctor_flags_cross_site_ws_acceptance() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        if request_path(req) == "/_livecell" {
            return "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n".to_owned();
        }
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    assert_eq!(row(&report, "ingress_ws_upgrade")["status"], "PASS");
    let origin = row(&report, "ingress_origin_host");
    assert_eq!(origin["status"], "FAIL");
    assert_eq!(origin["layer"], "app");
}

#[tokio::test]
async fn ingress_doctor_attributes_origin_verify_secret_rejection() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        if request_path(req) == "/_livecell" {
            return "HTTP/1.1 403 Forbidden\r\nX-Amz-Cf-Id: cf-123\r\nContent-Type: application/json\r\nContent-Length: 42\r\n\r\n{\"code\":\"http_origin_verification_failed\"}".to_owned();
        }
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let outcome = call(&DOCTOR, App::new(), url_args(format!("http://{addr}"))).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, UNAVAILABLE, "{report}");
    let ws = row(&report, "ingress_ws_upgrade");
    assert_eq!(ws["status"], "FAIL");
    assert_eq!(ws["layer"], "cdn");
    assert!(
        ws["remediation"]
            .as_str()
            .expect("remediation")
            .contains("origin_secret_header"),
        "{ws}"
    );
}

#[test]
fn proxy_header_check_detects_https_to_http_redirect_downgrade() {
    let target = ProbeTarget::parse("https://app.example.com").expect("target");
    let downgraded = RawResponse {
        status: 302,
        headers: vec![(
            "location".to_owned(),
            "http://app.example.com/login".to_owned(),
        )],
        body_preview: String::new(),
    };
    let check = evaluate_proxy_headers(&target, &Ok(downgraded));
    assert_eq!(check.status, "FAIL");
    assert_eq!(check.layer, Some(Layer::Proxy));
}

#[test]
fn sse_stream_check_detects_buffering_and_wrong_content_type() {
    let ok = RawResponse {
        status: 200,
        headers: vec![
            (
                "content-type".to_owned(),
                "text/event-stream; charset=utf-8".to_owned(),
            ),
            (
                "cache-control".to_owned(),
                "no-cache, no-transform".to_owned(),
            ),
            ("x-accel-buffering".to_owned(), "no".to_owned()),
        ],
        body_preview: ": ping\n\n".to_owned(),
    };
    assert_eq!(
        evaluate_sse_stream("/_livecell/stream", &Ok(ok)).status,
        "PASS"
    );

    let gzipped = RawResponse {
        status: 200,
        headers: vec![
            ("content-type".to_owned(), "text/event-stream".to_owned()),
            ("cache-control".to_owned(), "no-cache".to_owned()),
            ("content-encoding".to_owned(), "gzip".to_owned()),
        ],
        body_preview: String::new(),
    };
    let gzip_check = evaluate_sse_stream("/_livecell/stream", &Ok(gzipped));
    assert_eq!(gzip_check.status, "FAIL");
    assert_eq!(gzip_check.layer, Some(Layer::Proxy));

    let buffered = RawResponse {
        status: 200,
        headers: vec![
            ("content-type".to_owned(), "text/event-stream".to_owned()),
            ("cache-control".to_owned(), "no-cache".to_owned()),
            ("x-accel-buffering".to_owned(), "yes".to_owned()),
        ],
        body_preview: String::new(),
    };
    assert_eq!(
        evaluate_sse_stream("/_livecell/stream", &Ok(buffered)).status,
        "FAIL"
    );

    let html = RawResponse {
        status: 200,
        headers: vec![("content-type".to_owned(), "text/html".to_owned())],
        body_preview: String::new(),
    };
    assert_eq!(
        evaluate_sse_stream("/_livecell/stream", &Ok(html)).status,
        "FAIL"
    );
}

#[tokio::test]
async fn ingress_doctor_supports_custom_sse_path() {
    let addr = spawn_mock_ingress(Arc::new(|req| {
        let path = request_path(req);
        if path == "/_livecell" {
            let origin = header_value(req, "origin").unwrap_or_default();
            let host = header_value(req, "host").unwrap_or_default();
            if origin == format!("http://{host}") {
                return "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n".to_owned();
            }
            return "HTTP/1.1 403 Forbidden\r\nContent-Length: 9\r\n\r\nforbidden".to_owned();
        }
        if path == "/custom/sse" {
            return "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache, no-transform\r\nX-Accel-Buffering: no\r\nContent-Length: 8\r\n\r\n: ping\n\n".to_owned();
        }
        "HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Length: 2\r\n\r\nok".to_owned()
    }))
    .await;

    let mut args = url_args(format!("http://{addr}"));
    args.push("sse-path", "/custom/sse".to_owned());
    let outcome = call(&DOCTOR, App::new(), args).await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, 0, "{report}");
    assert_eq!(report["sse_path"], "/custom/sse");
    assert_eq!(row(&report, "ingress_sse_stream")["status"], "PASS");
}

#[cfg(all(feature = "livecell-fly", feature = "security"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ingress_doctor_and_login_page_pass_under_required_default_policy_without_manual_rules() {
    use crate::plugins::auth::{AuthPlugin, MemoryAuthStore};
    use crate::plugins::livecell::fly::account::{
        AccountError, AccountProfile, AccountService, AccountTenant,
    };
    use crate::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, Viewer};
    use crate::plugins::security::SecurityPlugin;
    use crate::plugins::session::SessionPlugin;
    use kxed_core::ConfigLoader;

    struct DummyAccounts;
    impl AccountService for DummyAccounts {
        async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
            Ok(false)
        }
        async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
            Err(AccountError::SignedOut)
        }
        async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
        async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
            Ok(Vec::new())
        }
        async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
            Ok(())
        }
    }

    // default_policy=required 且不手写任何 auth.anonymous_paths，验证 doctor 三项与登录页均通过。
    let config = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("audit.actor_id_type", "varchar")
        .unwrap()
        .with_override("auth.default_policy", "required")
        .unwrap();
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/admin", Arc::new(DummyAccounts)).unwrap());
    let running = App::new()
        .config(config)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(SecurityPlugin::new())
        .plugin(SessionPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(16).unwrap(), accounts.clone())
                .with_sessions(),
        )
        .plugin(FlyAccountPlugin::new(accounts))
        .plugin(LivecellPlugin::new())
        .start()
        .await
        .unwrap();
    let addr = running.http;

    let outcome = call(
        &DOCTOR,
        App::new(),
        url_args(format!("http://{addr}/account/login")),
    )
    .await;
    let report = outcome.output.to_json();
    assert_eq!(outcome.code, 0, "{report}");
    assert_eq!(row(&report, "ingress_http")["status"], "PASS", "{report}");
    assert_eq!(
        row(&report, "ingress_ws_upgrade")["status"],
        "PASS",
        "{report}"
    );
    assert_eq!(
        row(&report, "ingress_origin_host")["status"],
        "PASS",
        "{report}"
    );
    assert_eq!(
        row(&report, "ingress_sse_stream")["status"],
        "PASS",
        "{report}"
    );

    // POST /_livecell 与 POST /_livecell/upload 无凭据仍必须返回 401。
    for path in ["/_livecell", "/_livecell/upload"] {
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).await.unwrap();
        assert!(
            resp.starts_with("HTTP/1.1 401"),
            "POST {path} must require authentication, got: {resp}"
        );
    }

    running.shutdown().await.unwrap();
}
