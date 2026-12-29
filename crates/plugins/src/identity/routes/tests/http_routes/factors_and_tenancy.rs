use super::{assert_clean_response, build_test_handle, call, confirm_password, register_and_login};
use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::IdentityConfig;
use crate::identity::routes::{IdentityRoutes, RouteSlot};
use kxed_core::http::extract::Json;
use kxed_core::http::{Method, Request, Router, StatusCode, get};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn totp_api_key_pin_tenancy_and_route_override_work() {
    let _clock = crate::identity::tests::shared_clock_guard().await;
    let (handle, tenancy) = build_test_handle(IdentityConfig::default());
    let app = IdentityRoutes::new(handle)
        .prefix("/api/auth")
        .with_tenancy(tenancy.clone())
        .override_route(
            RouteSlot::SessionCurrent,
            get(|| async { Json(json!({ "overridden": true })) }),
        )
        .build();

    let (uid, tok, _) = register_and_login(&app, "bob_ops").await;
    let (st, _, ov) = call(
        &app,
        Method::GET,
        "/api/auth/session/current",
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ov["overridden"], json!(true));

    confirm_password(&app, &tok).await;
    let (st, _, begin) = call(
        &app,
        Method::POST,
        "/api/auth/totp/begin",
        Some(&tok),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let secret = TotpSecret::from_base32(begin["secret_base32"].as_str().unwrap()).unwrap();
    let code = secret.code(UtcTimestamp::now().as_unix_secs() / 30);
    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/totp/confirm",
        Some(&tok),
        None,
        Some(json!({ "code": code })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, chal) = call(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        None,
        Some(json!({ "identity_type": "username", "identifier": "bob_ops", "password": "StrongPassword#123" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(chal["status"], json!("challenge_required"));
    let (st, _, mfa) = call(
        &app,
        Method::POST,
        "/api/auth/mfa/verify",
        None,
        None,
        Some(json!({ "challenge_token": chal["challenge_token"], "code": begin["recovery_codes"][0] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let tok2 = mfa["access_token"].as_str().unwrap().to_owned();
    confirm_password(&app, &tok2).await;

    let (st, h, key_res) = call(
        &app,
        Method::POST,
        "/api/auth/api-keys",
        Some(&tok2),
        None,
        Some(json!({ "label": "ci-bot", "abilities": ["orders.read"], "ttl_days": 7 })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_clean_response(&h, &key_res);
    let key_id = key_res["credential"]["id"].as_str().unwrap();
    let (st, _, _) = call(
        &app,
        Method::DELETE,
        &format!("/api/auth/api-keys/{key_id}"),
        Some(&tok2),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = call(
        &app,
        Method::POST,
        "/api/auth/pin/set",
        Some(&tok2),
        None,
        Some(json!({ "pin": "123456" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _, pv) = call(
        &app,
        Method::POST,
        "/api/auth/pin/verify",
        Some(&tok2),
        None,
        Some(json!({ "pin": "123456" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pv["verified"], json!(true));

    tenancy
        .provision_tenant(
            "acme",
            "default",
            "Acme",
            uid,
            "owner",
            &AuditActorStamp::system(),
        )
        .await
        .unwrap();
    let (st, _, tenants) = call(
        &app,
        Method::GET,
        "/api/auth/tenants",
        Some(&tok2),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(tenants["tenants"].as_array().unwrap().len(), 1);
    let (st, _, sw) = call(
        &app,
        Method::POST,
        "/api/auth/tenants/switch",
        Some(&tok2),
        None,
        Some(json!({ "tenant_id": "acme" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sw["switched"], json!(true));
    let (st, _, inv) = call(
        &app,
        Method::POST,
        "/api/auth/tenants/acme/invitations",
        Some(&tok2),
        None,
        Some(json!({ "identity_type": "email", "identifier": "invitee@acme.test", "role": "member" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(inv["token"].is_string());
}

#[tokio::test]
async fn custom_router_inherits_prefix_session_and_prefix_rules() {
    use crate::identity::middleware::CurrentIdentity;
    use kxed_core::http::middleware::{Next, from_fn};
    use kxed_core::http::response::IntoResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (handle, _) = build_test_handle(IdentityConfig::default());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_for_mw = Arc::clone(&hits);

    let custom = Router::new().route(
        "/custom/whoami",
        get(|current: CurrentIdentity| async move {
            Json(json!({ "user_id": current.user.id.to_string() }))
        }),
    );
    let app = IdentityRoutes::new(handle)
        .prefix("/api/auth")
        .with_custom_router(custom)
        .build()
        .layer(from_fn(move |req: Request, next: Next| {
            let hits = Arc::clone(&hits_for_mw);
            async move {
                if req.uri().path().starts_with("/api/auth/") {
                    let count = hits.fetch_add(1, Ordering::Relaxed) + 1;
                    if req.uri().path() == "/api/auth/custom/whoami" && count > 4 {
                        return StatusCode::TOO_MANY_REQUESTS.into_response();
                    }
                }
                next.run(req).await
            }
        }));

    let (uid, token, _) = register_and_login(&app, "custom_route_user").await;

    let (st_unprefixed, _, _) = call(
        &app,
        Method::GET,
        "/custom/whoami",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(st_unprefixed, StatusCode::NOT_FOUND);

    let (st_anon, _, _) = call(
        &app,
        Method::GET,
        "/api/auth/custom/whoami",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st_anon, StatusCode::UNAUTHORIZED);

    let (st_ok, _, body) = call(
        &app,
        Method::GET,
        "/api/auth/custom/whoami",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK);
    assert_eq!(body["user_id"], json!(uid.to_string()));

    let (st_limited, _, _) = call(
        &app,
        Method::GET,
        "/api/auth/custom/whoami",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(st_limited, StatusCode::TOO_MANY_REQUESTS);
}
