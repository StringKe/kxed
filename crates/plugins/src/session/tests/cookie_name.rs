use super::support::{body, counter, request};
use crate::session::SessionPlugin;
use axum::http::header::SET_COOKIE;
use axum::routing::get;
use axum::Router;
use kxed_core::crypto::slugify_app_name;
use kxed_core::testing::PluginHarness;
use kxed_web_site::{SitePolicy, SiteSessionCookieOverride, SiteSessionPolicy};
use std::sync::Arc;
use tower::ServiceExt;

fn cookie_name_of(set_cookie: &str) -> &str {
    set_cookie
        .split(';')
        .next()
        .unwrap()
        .split_once('=')
        .unwrap()
        .0
}

#[tokio::test]
async fn default_session_cookie_name_derives_from_app_name_and_slug() {
    // 1. 均未配置时保持历史默认 "id"
    let mut legacy = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = legacy.http().unwrap().oneshot(request(None)).await.unwrap();
    assert_eq!(
        cookie_name_of(res.headers()[SET_COOKIE].to_str().unwrap()),
        "id"
    );
    legacy.shutdown().await.unwrap();

    // 2. 英文 app.name 派生 <slug>_session
    let mut ascii = PluginHarness::new()
        .config_override("app.name", "Acme Shop")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = ascii.http().unwrap().oneshot(request(None)).await.unwrap();
    let set_cookie = res.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert_eq!(cookie_name_of(&set_cookie), "acme_shop_session");
    let cookie = set_cookie.split(';').next().unwrap();
    let res2 = ascii
        .http()
        .unwrap()
        .oneshot(request(Some(cookie)))
        .await
        .unwrap();
    assert_eq!(body(res2.into_body()).await, "1");
    ascii.shutdown().await.unwrap();

    // 3. 中文 app.name 派生确定性 app_<hash>_session
    let expected_zh = format!("{}_session", slugify_app_name("星辰商店"));
    assert!(expected_zh.starts_with("app_"), "{expected_zh}");
    let mut zh = PluginHarness::new()
        .config_override("app.name", "星辰商店")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = zh.http().unwrap().oneshot(request(None)).await.unwrap();
    assert_eq!(
        cookie_name_of(res.headers()[SET_COOKIE].to_str().unwrap()),
        expected_zh
    );
    zh.shutdown().await.unwrap();

    // 4. app.slug 优先于 app.name
    let mut slug = PluginHarness::new()
        .config_override("app.name", "Acme Shop")
        .config_override("app.slug", "custom_portal")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = slug.http().unwrap().oneshot(request(None)).await.unwrap();
    assert_eq!(
        cookie_name_of(res.headers()[SET_COOKIE].to_str().unwrap()),
        "custom_portal_session"
    );
    slug.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_session_cookie_name_is_used_verbatim_without_prefixing() {
    let mut running = PluginHarness::new()
        .config_override("app.name", "Acme Shop")
        .config_override("session.cookie.name", "__Host-sid")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = running
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    assert_eq!(
        cookie_name_of(res.headers()[SET_COOKIE].to_str().unwrap()),
        "__Host-sid"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn site_policy_override_inherits_or_replaces_derived_cookie_name() {
    let mut running = PluginHarness::new()
        .config_override("app.name", "Acme Shop")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();

    let mut req_inherit = request(None);
    let policy = SitePolicy {
        session: SiteSessionPolicy::Override(SiteSessionCookieOverride {
            path: Some("/admin".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    req_inherit.extensions_mut().insert(Arc::new(policy));
    let res = router.clone().oneshot(req_inherit).await.unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert_eq!(cookie_name_of(header), "acme_shop_session");
    assert!(header.contains("Path=/admin"), "{header}");

    let mut req_replace = request(None);
    let policy = SitePolicy {
        session: SiteSessionPolicy::Override(SiteSessionCookieOverride {
            name: Some("tenant_sid".to_owned()),
            ..Default::default()
        }),
        ..Default::default()
    };
    req_replace.extensions_mut().insert(Arc::new(policy));
    let res = router.oneshot(req_replace).await.unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert_eq!(cookie_name_of(header), "tenant_sid");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn session_cookie_secure_follows_http_app_url_unless_explicit_or_rfc_required() {
    let mut http_app = PluginHarness::new()
        .config_override("app.url", "http://192.168.1.10:3000")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = http_app
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert!(!header.contains("Secure"), "plain http app.url: {header}");
    http_app.shutdown().await.unwrap();

    let mut explicit = PluginHarness::new()
        .config_override("app.url", "http://192.168.1.10:3000")
        .config_override("session.cookie.secure", true)
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = explicit
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert!(header.contains("Secure"), "explicit secure=true: {header}");
    explicit.shutdown().await.unwrap();

    let mut host_prefix = PluginHarness::new()
        .config_override("app.url", "http://192.168.1.10:3000")
        .config_override("session.cookie.name", "__Host-sid")
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let res = host_prefix
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert!(header.contains("Secure"), "__Host- keeps Secure: {header}");
    host_prefix.shutdown().await.unwrap();
}
