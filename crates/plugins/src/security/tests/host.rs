use super::support::{body_text, repository, secured, TestApp};
use crate::security::{SecurityConfig, SecurityMetrics, SecurityPlugin, SecurityRejectReason};
use axum::body::Body;
use axum::http::header::HOST;
use axum::http::{Request, StatusCode, Version};
use axum::routing::get;
use axum::Router;
use kxed_core::plugin::{Plugin, PluginManager, ProcessLocalProbe};
use serde_json::{json, Value};
use tower::ServiceExt;

async fn hosts_app(hosts: Value) -> TestApp {
    let routes = Router::new().route("/", get(|| async { "ok" }));
    secured(
        repository(&[("security.trusted_hosts", hosts)]),
        routes,
        None,
    )
    .await
}

fn with_host(host: &str) -> Request<Body> {
    Request::get("/")
        .header(HOST, host)
        .body(Body::empty())
        .unwrap()
}

async fn status(app: &TestApp, request: Request<Body>) -> StatusCode {
    app.http.clone().oneshot(request).await.unwrap().status()
}

fn host_rejects(app: &TestApp) -> u64 {
    let metrics = app.manager.app_state().require::<SecurityMetrics>();
    metrics.unwrap().reject_total(SecurityRejectReason::Host)
}

#[tokio::test]
async fn an_unlisted_host_is_denied_with_a_code_and_counted() {
    let mut app = hosts_app(json!(["app.example.com"])).await;
    let response = app
        .http
        .clone()
        .oneshot(with_host("evil.example"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(
        response.headers().contains_key("strict-transport-security"),
        "the rejection keeps the security response headers"
    );
    let body = body_text(response.into_body()).await;
    assert!(body.contains("\"http_host_denied\""), "{body}");
    assert_eq!(host_rejects(&app), 1);
    let metrics = app.manager.app_state().require::<SecurityMetrics>();
    let text = metrics.unwrap().render_metrics();
    assert!(
        text.contains("kxed_security_reject_total{reason=\"host\"} 1\n"),
        "{text}"
    );
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_port_and_letter_case_do_not_change_the_host() {
    let mut app = hosts_app(json!(["App.Example.com"])).await;
    for host in [
        "app.example.com",
        "APP.example.com:8443",
        "app.example.com.",
    ] {
        assert_eq!(
            status(&app, with_host(host)).await,
            StatusCode::OK,
            "{host}"
        );
    }
    for host in [
        "app.example.com:",
        "app.example.com:http",
        "app.example.com:99999",
    ] {
        let rejected = status(&app, with_host(host)).await;
        assert_eq!(rejected, StatusCode::BAD_REQUEST, "{host}");
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_wildcard_matches_subdomains_but_not_the_suffix_itself() {
    let mut app = hosts_app(json!(["*.example.com"])).await;
    for (host, expected) in [
        ("api.example.com", StatusCode::OK),
        ("a.b.example.com:443", StatusCode::OK),
        ("example.com", StatusCode::BAD_REQUEST),
        ("evilexample.com", StatusCode::BAD_REQUEST),
        ("evil.com#.example.com", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(status(&app, with_host(host)).await, expected, "{host}");
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn ipv6_literals_match_in_any_spelling() {
    let mut app = hosts_app(json!(["::1", "[2001:db8::7]", "192.0.2.10"])).await;
    for host in [
        "[::1]",
        "[::1]:8080",
        "[0:0::1]",
        "[2001:DB8:0::7]:443",
        "192.0.2.10:80",
    ] {
        assert_eq!(
            status(&app, with_host(host)).await,
            StatusCode::OK,
            "{host}"
        );
    }
    for host in ["::1", "[::2]", "[::1]8080", "[::1"] {
        let rejected = status(&app, with_host(host)).await;
        assert_eq!(rejected, StatusCode::BAD_REQUEST, "{host}");
    }
    app.manager.shutdown().await.unwrap();
}

/// HTTP/1.1 必须带 `Host`；HTTP/2 的 `:authority` 在 URI 里，没有 `Host` 头时取它。
#[tokio::test]
async fn a_missing_host_is_denied_and_the_uri_authority_stands_in_for_it() {
    let mut app = hosts_app(json!(["app.example.com"])).await;
    let missing = Request::get("/")
        .version(Version::HTTP_11)
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&app, missing).await, StatusCode::BAD_REQUEST);
    let authority = Request::get("https://app.example.com/")
        .version(Version::HTTP_2)
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&app, authority).await, StatusCode::OK);
    let mismatched = Request::get("https://evil.example/")
        .header(HOST, "app.example.com")
        .body(Body::empty())
        .unwrap();
    assert_eq!(status(&app, mismatched).await, StatusCode::BAD_REQUEST);
    let mut doubled = with_host("app.example.com");
    doubled
        .headers_mut()
        .append(HOST, "app.example.com".parse().unwrap());
    assert_eq!(status(&app, doubled).await, StatusCode::BAD_REQUEST);
    assert_eq!(host_rejects(&app), 3);
    app.manager.shutdown().await.unwrap();
}

/// 拒绝发生在限流之前：被拒的请求不消耗来源额度。
#[tokio::test]
async fn denied_hosts_do_not_spend_the_rate_limit() {
    let overrides = [
        ("security.trusted_hosts", json!(["app.example.com"])),
        ("security.rate_limit.requests_per_second", json!(1)),
        ("security.rate_limit.burst", json!(1)),
    ];
    let routes = Router::new().route("/", get(|| async { "ok" }));
    let mut app = secured(repository(&overrides), routes, None).await;
    for _ in 0..3 {
        let denied = status(&app, with_host("evil.example")).await;
        assert_eq!(denied, StatusCode::BAD_REQUEST);
    }
    let allowed = status(&app, with_host("app.example.com")).await;
    assert_eq!(allowed, StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_empty_list_checks_nothing() {
    let mut app = hosts_app(json!([])).await;
    let missing = Request::get("/").body(Body::empty()).unwrap();
    assert_eq!(status(&app, missing).await, StatusCode::OK);
    assert_eq!(
        status(&app, with_host("anything.test")).await,
        StatusCode::OK
    );
    app.manager.shutdown().await.unwrap();
}

/// 非法条目在预检与启动里是同一个结论，错误只报下标，不回显条目。
#[tokio::test]
async fn invalid_host_entries_fail_the_check_and_startup_alike() {
    for entry in [
        "https://app.example.com",
        "app.example.com:443",
        "app.example.com/",
        "*example.com",
        "api.*.example.com",
        "*",
        "",
        "secret-host.example.com.",
        "^app\\.example\\.com$",
    ] {
        let config = || repository(&[("security.trusted_hosts", json!(["ok.example", entry]))]);
        let checked =
            SecurityPlugin::check_type_config(&ProcessLocalProbe::new(config(), Vec::new()))
                .expect_err("the config check rejects the entry")
                .to_string();
        assert!(checked.contains("trusted_hosts[1]"), "{entry}: {checked}");
        assert!(!checked.contains("secret-host"), "{checked}");
        let mut manager = PluginManager::new();
        manager.provide_framework_state(config()).unwrap();
        manager.register(SecurityPlugin::new()).unwrap();
        let error = manager.boot().await.expect_err("startup fails closed");
        assert!(error.is_configuration(), "{error}");
        let started = error.to_string();
        assert!(started.contains("trusted_hosts[1]"), "{entry}: {started}");
        assert!(!started.contains("secret-host"), "{started}");
    }
}

#[test]
fn trusted_hosts_layer_defaults_file_and_env() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/security.toml"),
        "trusted_hosts = [\"file.example\"]\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SECURITY__TRUSTED_HOSTS=env.example,*.env.example\n",
    )
    .unwrap();
    let hosts = |loader: kxed_core::ConfigLoader| {
        let config = loader.load().unwrap().config::<SecurityConfig>().unwrap();
        config.trusted_hosts.clone()
    };
    let loader = || kxed_core::ConfigLoader::testing().root(root.path());
    assert!(hosts(loader()).is_empty());
    assert_eq!(hosts(loader().read_files(true)), ["file.example"]);
    assert_eq!(
        hosts(loader().read_files(true).read_dotenv(true)),
        ["env.example", "*.env.example"]
    );
}
