//! 中间件单元测试：Cookie/Bearer/Hybrid、多 Realm 独立 Cookie、device_id 与 `auth_outage` 503 不误踢合同。

use super::faulty_store::FaultyStore;
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::{IdentityConfig, RealmConfig, SessionPolicy, SessionTransport};
use crate::identity::hooks::RiskCtx;
use crate::identity::middleware::{
    AuthSession, CurrentIdentity, IdentitySessionExtractor, IdentitySessionMiddleware,
};
use crate::identity::model::{IdentityType, SessionKind, UserKind};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::types::{IssueSessionOptions, RegisterRequest};
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::http::extract::{Extension, Json};
use kxed_core::http::header::{AUTHORIZATION, COOKIE, RETRY_AFTER, SET_COOKIE};
use kxed_core::http::middleware::map_request;
use kxed_core::http::{Body, Request, Router, StatusCode, get, to_bytes};
use kxed_core::{ExposeSecret, Identity, SecretString};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

fn setup_multi_realm(outage: Arc<AtomicBool>) -> IdentityHandle {
    let mut cfg = IdentityConfig::default();
    let mut corp = RealmConfig::new("corp");
    let mut corp_sess = SessionPolicy::default();
    corp_sess.web.transport = SessionTransport::CookieOrBearer;
    corp.sessions = Some(corp_sess);
    let mut store = RealmConfig::new("store");
    let mut store_sess = SessionPolicy::default();
    store_sess.web.transport = SessionTransport::Cookie;
    store.sessions = Some(store_sess);
    cfg.policy.realms.insert("corp".to_owned(), corp);
    cfg.policy.realms.insert("store".to_owned(), store);
    let raw_key: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(41).wrapping_add(7));
    let ring = AppKeyRing::new(AppKey::from_bytes(&raw_key).unwrap(), None);
    let svc = IdentityService::new(Arc::new(FaultyStore::new(outage)), cfg, ring).unwrap();
    IdentityHandle::new(svc)
}

async fn seed_user(
    handle: &IdentityHandle,
    realm: &str,
    username: &str,
    locale: Option<&str>,
    tz: Option<&str>,
) -> crate::identity::model::User {
    handle
        .register(RegisterRequest {
            realm_id: realm.to_owned(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: username.to_owned(),
            scope_override: None,
            password: Some(SecretString::from("StrongPassword#123".to_owned())),
            display_name: None,
            preferred_locale: locale.map(str::to_owned),
            timezone: tz.map(str::to_owned),
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn middleware_handles_multi_realm_cookies_device_id_and_503_outage() {
    let outage = Arc::new(AtomicBool::new(false));
    let handle = setup_multi_realm(Arc::clone(&outage));

    let corp_user = seed_user(
        &handle,
        "corp",
        "corp_admin",
        Some("zh-CN"),
        Some("Asia/Dubai"),
    )
    .await;
    let corp_sess = handle
        .issue_session(
            &corp_user,
            IssueSessionOptions {
                session_kind: Some(SessionKind::AppDevice),
                device_id: Some("dev-01".to_owned()),
                tenant_id: Some("hq".to_owned()),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .unwrap();

    let store_user = seed_user(&handle, "store", "shopper_1", None, None).await;
    let store_sess = handle
        .issue_session(&store_user, IssueSessionOptions::default())
        .await
        .unwrap();

    let corp_app = Router::new()
        .route(
            "/whoami",
            get(
                |cur: CurrentIdentity,
                 sess: AuthSession,
                 Extension(core_id): Extension<Arc<Identity>>| async move {
                    Json(json!({
                        "subject": core_id.subject(),
                        "realm": core_id.metadata("realm"),
                        "public_id": core_id.metadata("public_id"),
                        "locale": core_id.metadata("preferred_locale"),
                        "tz": core_id.metadata("timezone"),
                        "tenant": core_id.metadata("tenant_id"),
                        "session_id": sess.session.id.to_string(),
                        "from_cookie": cur.from_cookie,
                    }))
                },
            ),
        )
        .layer(IdentitySessionMiddleware::required(handle.clone(), "corp"));

    // 仅带 store Realm Cookie 访问 corp 端点必须 401（多 Realm Cookie 物理隔离）。
    let resp = corp_app
        .call_oneshot(
            Request::builder()
                .uri("/whoami")
                .header(
                    COOKIE,
                    format!("kxed_sid_store={}", store_sess.raw_token.expose_secret()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 携带正确 corp Cookie 但错误 X-Device-Id 必须 401。
    let resp = corp_app
        .call_oneshot(
            Request::builder()
                .uri("/whoami")
                .header(
                    COOKIE,
                    format!("kxed_sid_corp={}", corp_sess.raw_token.expose_secret()),
                )
                .header("x-device-id", "wrong-dev")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);

    // 携带正确 corp Cookie + 匹配 device_id -> 200 且扩展完整注入。
    let resp = corp_app
        .call_oneshot(
            Request::builder()
                .uri("/whoami")
                .header(
                    COOKIE,
                    format!("kxed_sid_corp={}", corp_sess.raw_token.expose_secret()),
                )
                .header("x-device-id", "dev-01")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(body["subject"], json!(corp_user.id.to_string()));
    assert_eq!(body["realm"], json!("corp"));
    assert_eq!(body["locale"], json!("zh-CN"));
    assert_eq!(body["tz"], json!("Asia/Dubai"));
    assert_eq!(body["tenant"], json!("hq"));
    assert_eq!(body["from_cookie"], json!(true));

    // 存储故障（auth_outage）：Required 与 Optional 模式均返回 503 + Retry-After: 1 且绝不删 Cookie。
    outage.store(true, Ordering::SeqCst);
    let optional_app = Router::new()
        .route("/pub", get(|| async { "ok" }))
        .layer(IdentitySessionMiddleware::optional(handle.clone(), "corp"));
    for (app_ref, uri) in [(corp_app, "/whoami"), (optional_app, "/pub")] {
        let resp = app_ref
            .call_oneshot(
                Request::builder()
                    .uri(uri)
                    .header(
                        COOKIE,
                        format!("kxed_sid_corp={}", corp_sess.raw_token.expose_secret()),
                    )
                    .header("x-device-id", "dev-01")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            resp.headers()
                .get(RETRY_AFTER)
                .and_then(|v| v.to_str().ok()),
            Some("1")
        );
        assert!(
            resp.headers().get(SET_COOKIE).is_none(),
            "503 outage must never clear cookie"
        );
        let err_json: Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(
            err_json["error"]["code"],
            json!("authentication_unavailable")
        );
    }

    // 恢复正常后，验证独立提取器 `IdentitySessionExtractor` 与 Bearer 模式。
    outage.store(false, Ordering::SeqCst);
    let default_user = seed_user(&handle, "default", "ext_user", None, None).await;
    let default_sess = handle
        .issue_session(&default_user, IssueSessionOptions::default())
        .await
        .unwrap();
    let extractor_app = Router::new()
        .route(
            "/extract",
            get(
                |IdentitySessionExtractor(cur): IdentitySessionExtractor| async move {
                    Json(json!({ "uid": cur.user.id.to_string(), "cookie": cur.from_cookie }))
                },
            ),
        )
        .layer(map_request(move |mut req: Request| {
            let handle = handle.clone();
            async move {
                req.extensions_mut().insert(handle);
                req
            }
        }));
    let resp = extractor_app
        .call_oneshot(
            Request::builder()
                .uri("/extract")
                .header(
                    AUTHORIZATION,
                    format!("Bearer {}", default_sess.raw_token.expose_secret()),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let v: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), 65536).await.unwrap()).unwrap();
    assert_eq!(v["uid"], json!(default_user.id.to_string()));
    assert_eq!(v["cookie"], json!(false));
}
