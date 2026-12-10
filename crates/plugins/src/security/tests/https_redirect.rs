use super::support::{body_text, from_peer, repository, secured, TestApp};
use crate::security::SecurityConfig;
use axum::body::Body;
use axum::http::header::{HOST, LOCATION};
use axum::http::uri::Scheme;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use kxed_core::ConfigLoader;
use serde_json::{json, Value};
use tower::ServiceExt;

const PROXY: [u8; 4] = [10, 0, 0, 5];
const OUTSIDER: [u8; 4] = [192, 0, 2, 9];

async fn redirecting(extra: &[(&str, Value)]) -> TestApp {
    let mut overrides = vec![("security.https_redirect.enabled", json!(true))];
    if !extra
        .iter()
        .any(|(key, _)| *key == "security.trusted_hosts")
    {
        overrides.push(("security.trusted_hosts", json!(["app.example.com"])));
    }
    overrides.extend(extra.iter().cloned());
    let routes = Router::new().route(
        "/orders",
        get(|| async { "orders" }).post(|| async { "posted" }),
    );
    secured(repository(&overrides), routes, None).await
}

fn request(method: Method, host: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri("/orders?id=7")
        .header(HOST, host)
        .body(Body::empty())
        .unwrap()
}

async fn send(app: &TestApp, request: Request<Body>) -> Response {
    app.http.clone().oneshot(request).await.unwrap()
}

fn proxied(proto: &str, peer: [u8; 4]) -> Request<Body> {
    let mut request = request(Method::GET, "app.example.com");
    let headers = request.headers_mut();
    headers.insert("x-forwarded-proto", proto.parse().unwrap());
    headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
    from_peer(request, peer)
}

#[tokio::test]
async fn https_redirect_sends_plain_get_and_head_to_the_same_https_path() {
    let mut app = redirecting(&[]).await;
    for method in [Method::GET, Method::HEAD] {
        let response = send(&app, request(method.clone(), "App.Example.com:8080")).await;
        assert_eq!(
            response.status(),
            StatusCode::PERMANENT_REDIRECT,
            "{method}"
        );
        assert_eq!(
            response.headers()[LOCATION],
            "https://app.example.com/orders?id=7"
        );
        assert!(response.headers().contains_key("x-content-type-options"));
        assert!(!response.headers().contains_key("strict-transport-security"));
    }
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn https_redirect_rejects_other_methods_and_requests_without_a_host() {
    let mut app = redirecting(&[]).await;
    let posted = send(&app, request(Method::POST, "app.example.com")).await;
    assert_eq!(posted.status(), StatusCode::BAD_REQUEST);
    let body = body_text(posted.into_body()).await;
    assert!(body.contains("\"http_https_required\""), "{body}");
    let hostless = Request::get("/orders").body(Body::empty()).unwrap();
    assert_eq!(send(&app, hostless).await.status(), StatusCode::BAD_REQUEST);
    let forged = send(&app, request(Method::GET, "evil.com#.example.com")).await;
    assert_eq!(forged.status(), StatusCode::BAD_REQUEST);
    app.manager.shutdown().await.unwrap();
}

/// host 为进程内 TLS listener 写入 `Scheme::HTTPS`；客户端在 URI 里自称 https 不算。
#[tokio::test]
async fn https_redirect_passes_requests_the_host_marks_as_tls() {
    let mut app = redirecting(&[]).await;
    let mut tls = request(Method::POST, "app.example.com");
    tls.extensions_mut().insert(Scheme::HTTPS);
    assert_eq!(send(&app, tls).await.status(), StatusCode::OK);
    let claimed = Request::get("https://app.example.com/orders")
        .body(Body::empty())
        .unwrap();
    let response = send(&app, claimed).await;
    assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT);
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn https_redirect_trusts_forwarded_proto_only_from_a_trusted_proxy() {
    let mut app = redirecting(&[
        ("security.trusted_proxy.policy", json!("forwarded_headers")),
        ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
    ])
    .await;
    for (proto, peer, expected) in [
        ("https", PROXY, StatusCode::OK),
        ("HTTPS, http", PROXY, StatusCode::OK),
        ("http", PROXY, StatusCode::PERMANENT_REDIRECT),
        ("https", OUTSIDER, StatusCode::PERMANENT_REDIRECT),
    ] {
        let response = send(&app, proxied(proto, peer)).await;
        assert_eq!(response.status(), expected, "{proto} from {peer:?}");
    }
    app.manager.shutdown().await.unwrap();
}

/// 没有列出网段时连接对端就是那一层代理；按连接对端计的策略一概不读转发头。
#[tokio::test]
async fn https_redirect_follows_the_trusted_proxy_policy() {
    let single = [("security.trusted_proxy.policy", json!("forwarded_headers"))];
    let mut app = redirecting(&single).await;
    assert_eq!(
        send(&app, proxied("https", OUTSIDER)).await.status(),
        StatusCode::OK
    );
    app.manager.shutdown().await.unwrap();
    for policy in ["unset", "peer"] {
        let mut app = redirecting(&[("security.trusted_proxy.policy", json!(policy))]).await;
        let response = send(&app, proxied("https", PROXY)).await;
        assert_eq!(
            response.status(),
            StatusCode::PERMANENT_REDIRECT,
            "{policy}"
        );
        app.manager.shutdown().await.unwrap();
    }
}

/// Host 白名单在跳转外层：`Location` 只会指向白名单里的主机名。
#[tokio::test]
async fn https_redirect_never_points_outside_the_trusted_hosts() {
    let mut app = redirecting(&[("security.trusted_hosts", json!(["app.example.com"]))]).await;
    let denied = send(&app, request(Method::GET, "evil.example")).await;
    assert_eq!(denied.status(), StatusCode::BAD_REQUEST);
    assert!(!denied.headers().contains_key(LOCATION));
    let body = body_text(denied.into_body()).await;
    assert!(body.contains("\"http_host_denied\""), "{body}");
    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn https_redirect_is_off_by_default() {
    let routes = Router::new().route("/orders", get(|| async { "orders" }));
    let mut app = secured(repository(&[]), routes, None).await;
    let response = send(&app, request(Method::GET, "app.example.com")).await;
    assert_eq!(response.status(), StatusCode::OK);
    app.manager.shutdown().await.unwrap();
}

#[test]
fn https_redirect_layers_defaults_file_and_env_and_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/security.toml"),
        "trusted_hosts = [\"app.example.com\"]\n[https_redirect]\nenabled = true\n",
    )
    .unwrap();
    std::fs::write(
        root.path().join(".env"),
        "KXED__SECURITY__HTTPS_REDIRECT__ENABLED=false\n",
    )
    .unwrap();
    let enabled = |loader: ConfigLoader| {
        let config = loader.load().unwrap().config::<SecurityConfig>().unwrap();
        config.https_redirect.enabled
    };
    let loader = || ConfigLoader::testing().root(root.path());
    assert!(!enabled(loader()));
    assert!(enabled(loader().read_files(true)));
    assert!(!enabled(loader().read_files(true).read_dotenv(true)));
    let error = repository(&[("security.https_redirect.enabled", json!("secret-yes"))])
        .config::<SecurityConfig>()
        .err()
        .expect("a value that is not a boolean fails closed")
        .to_string();
    assert!(error.contains("https_redirect.enabled"), "{error}");
    assert!(!error.contains("secret-yes"), "{error}");

    let missing_hosts = repository(&[("security.https_redirect.enabled", json!(true))])
        .config::<SecurityConfig>()
        .err()
        .expect("https_redirect without trusted_hosts must fail closed")
        .to_string();
    assert!(missing_hosts.contains("trusted_hosts"), "{missing_hosts}");
}
