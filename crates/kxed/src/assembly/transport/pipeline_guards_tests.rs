//! HTTP 管线反代顺序、`SitePolicyLayer`/`HostDispatch`、自定义 `ErrorPages` 接管 400/503 与 `ProcedurePlugin` 排序端到端回归测试。

use crate::App;
use crate::plugin::{HttpStage, Plugin, PluginDeclaration, PluginResult, PluginRun};
use kxed_core::ConfigLoader;
use kxed_core::http::Request;
use kxed_core::http::Response;
use kxed_core::http::header::{ACCEPT, CONTENT_TYPE};
use kxed_core::http::middleware::Next;
use kxed_core::http::{HeaderValue, StatusCode};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::procedure::{ProcedurePlugin, RpcEndpoint, RpcState};
use kxed_runtime::task::{Maintenance, TaskService};
#[cfg(feature = "security")]
use kxed_web_site::SitePolicy;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn test_config(overrides: &[(&str, Value)]) -> ConfigLoader {
    let mut loader = ConfigLoader::testing()
        .with_override("fabric.cluster.bind", json!("127.0.0.1:0"))
        .unwrap()
        .with_override("fabric.gossip.bind", json!("127.0.0.1:0"))
        .unwrap()
        .with_override("server.http.bind", json!("127.0.0.1:0"))
        .unwrap()
        .with_override("server.http.allow_without_security", json!(true))
        .unwrap();
    #[cfg(feature = "task-sqlite")]
    {
        loader = loader
            .with_override("tasks.storage.url", json!("sqlite::memory:"))
            .unwrap();
    }
    for (key, value) in overrides {
        loader = loader.with_override(key, value.clone()).unwrap();
    }
    loader
}

async fn raw_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> (u16, Vec<(String, String)>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(EVENT_LIMIT, stream.read_to_end(&mut bytes)).await;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, payload) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid HTTP response: {text:?}"));
    let parsed_headers = lines
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    (status, parsed_headers, payload.to_owned())
}

#[cfg(feature = "security")]
fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .collect()
}

struct CustomErrorPagesPlugin;

impl Plugin for CustomErrorPagesPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.http_transform(HttpStage::ErrorPages, |graphs| {
            graphs.layer_all(kxed_core::http::middleware::from_fn(
                |request: Request, next: Next| async move {
                    let wants_html = request
                        .headers()
                        .get(ACCEPT)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.contains("text/html"));
                    let response = next.run(request).await;
                    let status = response.status();
                    if wants_html && (status.is_client_error() || status.is_server_error()) {
                        let mut custom = Response::new(kxed_core::http::Body::from(format!(
                            "custom-error-page:{}",
                            status.as_u16()
                        )));
                        *custom.status_mut() = status;
                        custom.headers_mut().insert(
                            CONTENT_TYPE,
                            HeaderValue::from_static("text/html; charset=utf-8"),
                        );
                        return custom;
                    }
                    response
                },
            ))
        })
    }
}

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverse_proxy_tls_termination_preserves_https_redirect_hsts_host_guard_and_host_dispatch()
{
    use crate::plugins::security::SecurityPlugin;

    let running = App::new()
        .config(test_config(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["127.0.0.1/32"])),
            ("security.trusted_proxy.trust_forwarded_host", json!(true)),
            (
                "security.trusted_hosts",
                json!(["www.site.test", "app.site.test", "site.test"]),
            ),
        ]))
        .plugin(SecurityPlugin::new())
        .routes(|router| {
            router
                .get("/default", || async { "default-site" })
                .host_redirect("www.site.test", "site.test", StatusCode::MOVED_PERMANENTLY)
                .host_redirect(
                    "blocked.site.test",
                    "site.test",
                    StatusCode::MOVED_PERMANENTLY,
                )
                .host("app.site.test", |app| {
                    app.with_site_policy(
                        SitePolicy::new().with_frame_ancestors(["https://partner.example"]),
                    )
                    .get("/home", || async { "app-site-home" });
                });
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    // 1. 反代 TLS 终止 + X-Forwarded-Host：301 保持 https:// 且携带 HSTS 与安全响应头。
    let (status, headers, _) = raw_http(
        addr,
        "GET",
        "/docs/a%20b?k=1%2B2",
        &[
            ("Host", "origin.internal:8080"),
            ("X-Forwarded-For", "203.0.113.7"),
            ("X-Forwarded-Proto", "https"),
            ("X-Forwarded-Host", "www.site.test"),
        ],
    )
    .await;
    assert_eq!(status, 301);
    assert_eq!(
        header_values(&headers, "location"),
        vec!["https://site.test/docs/a%20b?k=1%2B2"]
    );
    assert!(
        !header_values(&headers, "strict-transport-security").is_empty(),
        "301 redirect behind HTTPS proxy must carry HSTS: {headers:?}"
    );
    assert_eq!(
        header_values(&headers, "x-content-type-options"),
        vec!["nosniff"]
    );

    // 2. HostDispatch 统一读取 TrustedForwardedHost 分发到 app.site.test，且 Edge 合并该站点 extra_frame_ancestors。
    let (status, headers, body) = raw_http(
        addr,
        "GET",
        "/home",
        &[
            ("Host", "origin.internal:8080"),
            ("X-Forwarded-For", "203.0.113.8"),
            ("X-Forwarded-Proto", "https"),
            ("X-Forwarded-Host", "app.site.test"),
        ],
    )
    .await;
    assert_eq!((status, body.as_str()), (200, "app-site-home"));
    assert!(
        header_values(&headers, "content-security-policy")
            .iter()
            .any(|v| v.contains("frame-ancestors 'self' https://partner.example")),
        "{headers:?}"
    );
    assert!(!header_values(&headers, "strict-transport-security").is_empty());

    // 3. 不在 security.trusted_hosts 内的域名绝不绕过 HostGuard 触发 host_redirect 301。
    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/docs",
        &[
            ("Host", "origin.internal:8080"),
            ("X-Forwarded-For", "203.0.113.9"),
            ("X-Forwarded-Proto", "https"),
            ("X-Forwarded-Host", "blocked.site.test"),
        ],
    )
    .await;
    assert_eq!(status, 400);
    assert!(body.contains("http_host_denied"), "{body}");

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_error_pages_intercept_site_policy_400_and_maintenance_503_without_security() {
    let running = App::new()
        .config(test_config(&[]))
        .plugin(CustomErrorPagesPlugin)
        .routes(|router| {
            router.get("/ping", || async { "pong" }).host_redirect(
                "www.site.test",
                "site.test",
                StatusCode::MOVED_PERMANENTLY,
            );
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    // SitePolicyLayer 400（重复 Host 头）必须被自定义 ErrorPages 接管。
    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/ping",
        &[
            ("Host", "a.site.test"),
            ("Host", "b.site.test"),
            ("Accept", "text/html"),
        ],
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body, "custom-error-page:400");

    // 启用维护模式后，maintenance::guard 503 必须被自定义 ErrorPages 接管。
    let tasks = running.app().state::<TaskService>().expect("task service");
    tasks
        .set_maintenance(Some(Maintenance::new()))
        .await
        .expect("enter maintenance");
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        let (status, _, body) = raw_http(
            addr,
            "GET",
            "/ping",
            &[("Host", "a.site.test"), ("Accept", "text/html")],
        )
        .await;
        if status == 503 {
            assert_eq!(body, "custom-error-page:503");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "maintenance mode did not return 503 within EVENT_LIMIT"
        );
        tokio::task::yield_now().await;
    }

    running.shutdown().await.expect("shutdown");
}

#[cfg(feature = "security")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_error_pages_intercept_site_policy_400_and_maintenance_503_with_security() {
    use crate::plugins::security::SecurityPlugin;

    let running = App::new()
        .config(test_config(&[]))
        .plugin(SecurityPlugin::new())
        .plugin(CustomErrorPagesPlugin)
        .routes(|router| {
            router.get("/ping", || async { "pong" }).host_redirect(
                "www.site.test",
                "site.test",
                StatusCode::MOVED_PERMANENTLY,
            );
        })
        .start()
        .await
        .expect("app start");
    let addr = running.http_addr();

    let (status, _, body) = raw_http(
        addr,
        "GET",
        "/ping",
        &[
            ("Host", "a.site.test"),
            ("Host", "b.site.test"),
            ("Accept", "text/html"),
        ],
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body, "custom-error-page:400");

    let tasks = running.app().state::<TaskService>().expect("task service");
    tasks
        .set_maintenance(Some(Maintenance::new()))
        .await
        .expect("enter maintenance");
    let deadline = tokio::time::Instant::now() + EVENT_LIMIT;
    loop {
        let (status, _, body) = raw_http(
            addr,
            "GET",
            "/ping",
            &[("Host", "a.site.test"), ("Accept", "text/html")],
        )
        .await;
        if status == 503 {
            assert_eq!(body, "custom-error-page:503");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "maintenance mode did not return 503 within EVENT_LIMIT"
        );
        tokio::task::yield_now().await;
    }

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn custom_plugins_after_procedure_read_rpc_endpoint_and_rpc_state_without_cycle() {
    struct ExplicitAfterProcedure {
        observed: Arc<AtomicBool>,
    }

    impl Plugin for ExplicitAfterProcedure {
        fn declare(&self, dependencies: &mut PluginDeclaration) {
            dependencies.after::<ProcedurePlugin>();
        }

        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            let endpoint = ctx.app_state().get::<RpcEndpoint>();
            let state = ctx.app_state().get::<Arc<RpcState>>();
            assert_eq!(endpoint.map(|e| e.api_version), Some(3));
            assert!(
                state.is_some(),
                "RpcState must be available after ProcedurePlugin"
            );
            self.observed.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    struct ImplicitOrderObserver {
        observed: Arc<AtomicBool>,
    }

    impl Plugin for ImplicitOrderObserver {
        async fn start(&mut self, ctx: PluginRun) -> PluginResult {
            let endpoint = ctx.app_state().get::<RpcEndpoint>();
            let state = ctx.app_state().get::<Arc<RpcState>>();
            assert_eq!(endpoint.map(|e| e.api_version), Some(3));
            assert!(state.is_some());
            self.observed.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    let explicit_seen = Arc::new(AtomicBool::new(false));
    #[cfg_attr(not(feature = "security"), allow(unused_mut))]
    let mut app =
        App::new()
            .config(test_config(&[]))
            .api_version(3)
            .plugin(ExplicitAfterProcedure {
                observed: Arc::clone(&explicit_seen),
            });
    #[cfg(feature = "security")]
    {
        app = app.plugin(crate::plugins::security::SecurityPlugin::new());
    }
    let running = app
        .routes(|router| {
            router.get("/ok", || async { "ok" });
        })
        .start()
        .await
        .expect("app start without dependency cycle");
    assert!(explicit_seen.load(Ordering::SeqCst));
    running.shutdown().await.expect("shutdown");

    let implicit_seen = Arc::new(AtomicBool::new(false));
    let running = App::new()
        .config(test_config(&[]))
        .api_version(3)
        .plugin(ImplicitOrderObserver {
            observed: Arc::clone(&implicit_seen),
        })
        .routes(|router| {
            router.get("/ok", || async { "ok" });
        })
        .start()
        .await
        .expect("app start without security");
    assert!(implicit_seen.load(Ordering::SeqCst));
    running.shutdown().await.expect("shutdown");
}
