use super::support::{body, counter_with_id, request};
use crate::session::{
    session_block, Session, SessionError, SessionMetrics, SessionPlugin, SessionStoreLocality,
    SessionStoreScope,
};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::plugin::{Plugin, ProcessLocalProbe};
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use kxed_web_site::{SitePolicy, SiteSameSite, SiteSessionCookieOverride, SiteSessionPolicy};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

fn key_b64(byte: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn cookie_pair(response: &axum::response::Response) -> Option<String> {
    let header = response.headers().get(SET_COOKIE)?.to_str().ok()?;
    Some(header.split(';').next()?.to_owned())
}

#[tokio::test]
async fn cookie_backend_key_rotation_reencrypts_on_read_and_drops_removed_key() {
    let router = || {
        Router::new().route("/write", get(counter_with_id)).route(
            "/read",
            get(|session: Session| async move {
                session
                    .get::<u64>("counter")
                    .await
                    .unwrap()
                    .unwrap_or(0)
                    .to_string()
            }),
        )
    };

    let mut before = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(1))
        .plugin(SessionPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let res = before
        .http()
        .unwrap()
        .oneshot(
            Request::builder()
                .uri("/write")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let old = cookie_pair(&res).unwrap();
    before.shutdown().await.unwrap();

    // 轮换至新密钥 key=2, previous=[1]：只读 GET 也应自动重加密下发新 Set-Cookie
    let mut rotated = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(2))
        .config_override("app.previous_keys", vec![key_b64(1)])
        .plugin(SessionPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let res = rotated
        .http()
        .unwrap()
        .oneshot(
            Request::builder()
                .uri("/read")
                .header(COOKIE, &old)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let fresh = cookie_pair(&res).expect("old key cookie must be re-encrypted on response");
    assert_ne!(fresh, old);
    assert_eq!(body(res.into_body()).await, "1");
    rotated.shutdown().await.unwrap();

    // 移出旧密钥后，新 Cookie 可读，旧 Cookie 被拒
    let mut dropped = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(2))
        .plugin(SessionPlugin::new())
        .boot_http(router(), None)
        .await
        .unwrap();
    let http = dropped.http().unwrap();
    let res = http
        .clone()
        .oneshot(
            Request::builder()
                .uri("/read")
                .header(COOKIE, &fresh)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(res.headers().get(SET_COOKIE).is_none());
    assert_eq!(body(res.into_body()).await, "1");

    let res = http
        .oneshot(
            Request::builder()
                .uri("/read")
                .header(COOKIE, &old)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "0");
    dropped.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_shared_across_two_instances_and_cluster_topology() {
    let make = || {
        PluginHarness::new()
            .config_override("session.backend", "cookie")
            .config_override("app.name", "Cluster App")
            .config_override("app.key", key_b64(5))
            .plugin(SessionPlugin::new())
            .boot_http(Router::new().route("/", get(counter_with_id)), None)
    };
    let mut node_a = make().await.unwrap();
    let mut node_b = make().await.unwrap();

    let scope = node_a.state::<SessionStoreScope>().unwrap();
    assert_eq!(scope.locality(), SessionStoreLocality::Shared);
    assert!(!scope.is_degraded());

    let res = node_a.http().unwrap().oneshot(request(None)).await.unwrap();
    let cookie = cookie_pair(&res).unwrap();
    assert!(cookie.starts_with("cluster_app_session="), "{cookie}");

    let res = node_b
        .http()
        .unwrap()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert!(body(res.into_body()).await.starts_with("1|"));
    node_a.shutdown().await.unwrap();
    node_b.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_fail_closed_config_checks() {
    // 1. 缺密钥退 78（is_configuration）
    let probe = ProcessLocalProbe::new(
        ConfigLoader::testing()
            .with_override("session.backend", "cookie")
            .unwrap()
            .load()
            .unwrap(),
        Vec::new(),
    );
    assert!(<SessionPlugin as Plugin>::check_type_config(&probe).is_err());
    let err = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("missing key must fail");
    assert!(err.is_configuration(), "{err}");

    // 2. 显式 plaintext 或 signed 退 78
    for bad_mode in ["plaintext", "signed"] {
        let err = PluginHarness::new()
            .config_override("session.backend", "cookie")
            .config_override("app.key", key_b64(7))
            .config_override("session.cookie.protection.mode", bad_mode)
            .plugin(SessionPlugin::new())
            .boot()
            .await
            .err()
            .expect("plaintext/signed must be rejected for cookie backend");
        assert!(err.is_configuration(), "{bad_mode}: {err}");
    }

    // 3. 显式 max_record_bytes > 2800 退 78
    let err = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(7))
        .config_override("session.max_record_bytes", 2801)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("max_record_bytes > 2800 must fail");
    assert!(err.is_configuration(), "{err}");
}

#[tokio::test]
async fn cookie_backend_4kib_guard_returns_record_too_large_and_increments_metric() {
    let router = Router::new()
        .route(
            "/explicit_save",
            get(|session: Session| async move {
                session.insert("blob", "x".repeat(2_200)).await.unwrap();
                let res = session.save().await;
                session.clear().await;
                match res {
                    Err(SessionError::RecordTooLarge) => "record_too_large",
                    other => panic!("expected RecordTooLarge, got {other:?}"),
                }
            }),
        )
        .route(
            "/implicit_save",
            get(|session: Session| async move {
                session.insert("blob", "x".repeat(2_200)).await.unwrap();
                "ok"
            }),
        );

    let mut running = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(9))
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let http = running.http().unwrap();

    let res = http
        .clone()
        .oneshot(
            Request::builder()
                .uri("/explicit_save")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "record_too_large");
    assert_eq!(metrics.record_write_reject_total(), 1);

    let res = http
        .oneshot(
            Request::builder()
                .uri("/implicit_save")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(res.headers().get(SET_COOKIE).is_none());
    assert_eq!(metrics.record_write_reject_total(), 2);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_rejects_session_block_and_supports_partitioned_override() {
    // session_block 在 Cookie 后端启动期拒绝
    let blocked = Router::new().route(
        "/",
        get(counter_with_id).layer(session_block(
            Duration::from_secs(5),
            Duration::from_secs(1),
        )),
    );
    let err = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(8))
        .plugin(SessionPlugin::new())
        .boot_http(blocked, None)
        .await
        .err()
        .expect("session_block must fail on cookie backend")
        .to_string();
    assert!(err.contains("CookieSessionStore"), "{err}");

    // SitePolicy::Override + Partitioned (CHIPS)
    let mut running = PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(8))
        .plugin(SessionPlugin::new())
        .boot_http(Router::new().route("/", get(counter_with_id)), None)
        .await
        .unwrap();
    let mut req = request(None);
    let policy = SitePolicy {
        session: SiteSessionPolicy::Override(SiteSessionCookieOverride {
            name: Some("embed_sid".to_owned()),
            same_site: Some(SiteSameSite::None),
            secure: Some(true),
            partitioned: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    req.extensions_mut().insert(Arc::new(policy));
    let res = running.http().unwrap().oneshot(req).await.unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    assert!(header.starts_with("embed_sid="), "{header}");
    assert!(header.contains("SameSite=None"), "{header}");
    assert!(header.contains("Secure"), "{header}");
    assert!(header.contains("Partitioned"), "{header}");
    running.shutdown().await.unwrap();
}
