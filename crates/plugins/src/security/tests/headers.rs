use super::support::{from_peer, repository, secured, secured_with};
use crate::security::{CspPreset, SecurityConfig, SecurityPlugin};
use axum::body::Body;
use axum::http::uri::Scheme;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::Router;
use kxed_core::ConfigLoader;
use serde_json::json;
use tower::ServiceExt;

const HSTS: &str = "strict-transport-security";
const CSP: &str = "content-security-policy";
const XCTO: &str = "x-content-type-options";
const PROXY: [u8; 4] = [10, 0, 0, 5];
const OUTSIDER: [u8; 4] = [192, 0, 2, 9];

fn routes() -> Router {
    Router::new().route("/", get(|| async { "ok" }))
}

fn plain_get() -> Request<Body> {
    Request::builder().uri("/").body(Body::empty()).unwrap()
}

#[tokio::test]
async fn hsts_is_omitted_on_plain_http_and_emitted_on_tls_or_opt_in() {
    let mut app = secured(repository(&[]), routes(), None).await;

    let http_res = app.http.clone().oneshot(plain_get()).await.unwrap();
    assert_eq!(http_res.status(), StatusCode::OK);
    assert!(!http_res.headers().contains_key(HSTS));
    assert_eq!(http_res.headers()[XCTO], "nosniff");

    let mut tls_req = plain_get();
    tls_req.extensions_mut().insert(Scheme::HTTPS);
    let tls_res = app.http.oneshot(tls_req).await.unwrap();
    assert_eq!(tls_res.status(), StatusCode::OK);
    assert_eq!(
        tls_res.headers()[HSTS],
        "max-age=31536000; includeSubDomains"
    );
    app.manager.shutdown().await.unwrap();

    let mut opt_in = secured(
        repository(&[("security.headers.hsts_on_http", json!(true))]),
        routes(),
        None,
    )
    .await;
    let res = opt_in.http.oneshot(plain_get()).await.unwrap();
    assert_eq!(res.headers()[HSTS], "max-age=31536000; includeSubDomains");
    opt_in.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn hsts_respects_trusted_proxy_forwarded_proto() {
    let mut app = secured(
        repository(&[
            ("security.trusted_proxy.policy", json!("forwarded_headers")),
            ("security.trusted_proxy.cidrs", json!(["10.0.0.0/8"])),
        ]),
        routes(),
        None,
    )
    .await;

    let proxied = |proto: &str, peer: [u8; 4]| {
        let req = Request::builder()
            .uri("/")
            .header("x-forwarded-proto", proto)
            .header("x-forwarded-for", "198.51.100.7")
            .body(Body::empty())
            .unwrap();
        from_peer(req, peer)
    };

    let https_from_proxy = app
        .http
        .clone()
        .oneshot(proxied("https", PROXY))
        .await
        .unwrap();
    assert!(https_from_proxy.headers().contains_key(HSTS));

    let http_from_proxy = app
        .http
        .clone()
        .oneshot(proxied("http", PROXY))
        .await
        .unwrap();
    assert!(!http_from_proxy.headers().contains_key(HSTS));

    let forged_from_outsider = app.http.oneshot(proxied("https", OUTSIDER)).await.unwrap();
    assert!(!forged_from_outsider.headers().contains_key(HSTS));

    app.manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn csp_presets_work_from_config_and_plugin_and_explicit_policy_wins() {
    for (name, preset) in [
        ("strict", CspPreset::Strict),
        ("ssr", CspPreset::Ssr),
        ("miniapp", CspPreset::Miniapp),
    ] {
        let mut app = secured(
            repository(&[("security.headers.csp_preset", json!(name))]),
            routes(),
            None,
        )
        .await;
        let res = app.http.oneshot(plain_get()).await.unwrap();
        assert_eq!(res.headers()[CSP], preset.as_header_value(), "{name}");
        app.manager.shutdown().await.unwrap();
    }

    let mut plugin_ssr = secured_with(
        SecurityPlugin::new().with_csp_preset(CspPreset::Ssr),
        repository(&[]),
        routes(),
        None,
    )
    .await;
    let res = plugin_ssr.http.oneshot(plain_get()).await.unwrap();
    assert_eq!(res.headers()[CSP], CspPreset::Ssr.as_header_value());
    plugin_ssr.manager.shutdown().await.unwrap();

    let mut config_preset_overrides_plugin = secured_with(
        SecurityPlugin::new().with_csp_preset(CspPreset::Ssr),
        repository(&[("security.headers.csp_preset", json!("miniapp"))]),
        routes(),
        None,
    )
    .await;
    let res = config_preset_overrides_plugin
        .http
        .oneshot(plain_get())
        .await
        .unwrap();
    assert_eq!(res.headers()[CSP], CspPreset::Miniapp.as_header_value());
    config_preset_overrides_plugin
        .manager
        .shutdown()
        .await
        .unwrap();

    let custom = "default-src 'self'; img-src https:";
    let mut explicit_wins = secured_with(
        SecurityPlugin::new().with_csp_preset(CspPreset::Miniapp),
        repository(&[
            ("security.headers.csp_preset", json!("ssr")),
            ("security.headers.content_security_policy", json!(custom)),
        ]),
        routes(),
        None,
    )
    .await;
    let res = explicit_wins.http.oneshot(plain_get()).await.unwrap();
    assert_eq!(res.headers()[CSP], custom);
    explicit_wins.manager.shutdown().await.unwrap();
}

#[test]
fn csp_preset_loads_from_toml_config_file() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(
        root.path().join("config/security.toml"),
        "[headers]\ncsp_preset = \"miniapp\"\nhsts_on_http = true\n",
    )
    .unwrap();
    let repo = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .load()
        .unwrap();
    let cfg = repo.config::<SecurityConfig>().unwrap();
    assert_eq!(cfg.headers.csp_preset, Some(CspPreset::Miniapp));
    assert!(cfg.headers.hsts_on_http);
    assert_eq!(
        cfg.headers.effective_csp(None),
        CspPreset::Miniapp.as_header_value()
    );
}
