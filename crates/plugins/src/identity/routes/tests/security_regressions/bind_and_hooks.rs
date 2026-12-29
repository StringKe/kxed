use super::{confirm_password, send_json, test_handle, test_handle_with_hooks};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::IdentityConfig;
use crate::identity::error::IdentityError;
use crate::identity::factors::OtpPurpose;
use crate::identity::hooks::{IdentityHooks, RiskCtx};
use crate::identity::model::{IdentityType, User, UserIdentity};
use crate::identity::routes::IdentityRoutes;
use crate::identity::types::{AutoPasswordLoginRequest, BindIdentityRequest, IssueSessionOptions};
use kxed_core::SecretString;
use kxed_core::auth::BoxFuture;
use kxed_core::http::{Method, StatusCode};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn bind_identity_without_verification_stays_unverified_and_cannot_login_or_claim_oidc() {
    let _clock = crate::identity::tests::shared_clock_guard().await;
    let handle = test_handle(IdentityConfig::default());

    // 默认路由不开放自助身份绑解绑。
    let default_app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .build();
    let (st, _) = send_json(
        &default_app,
        Method::POST,
        "/api/auth/register",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "bind_sec_user",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, login) = send_json(
        &default_app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "bind_sec_user",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let uid: i64 = login["user"]["id"].as_str().unwrap().parse().unwrap();
    let token = login["access_token"].as_str().unwrap().to_owned();

    let (st_closed, _) = send_json(
        &default_app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        Some(json!({ "identity_type": "email", "identifier": "blocked@example.com" })),
    )
    .await;
    assert_eq!(
        st_closed,
        StatusCode::NOT_FOUND,
        "self-service identity routes must stay disabled by default"
    );

    // 显式开启自助绑定路由：未走 OTP 校验必须记为未验证，不能登录也不能在 OIDC 声明 email_verified=true。
    let app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .allow_self_service_identities()
        .build();
    confirm_password(&app, &token, "StrongPassword#123").await;
    let (st, bound) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        Some(json!({
            "identity_type": "email",
            "identifier": "unverified@example.com",
            "verified_source": "self_claimed"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(bound["identity"]["verified"], json!(false));
    assert!(bound["identity"]["verified_at"].is_null());

    let identities = handle
        .store()
        .list_identities_by_user(uid, None)
        .await
        .unwrap();
    let email_row = identities
        .iter()
        .find(|row| row.identity_type == IdentityType::Email)
        .expect("bound email row");
    assert!(email_row.verified_at.is_none());
    assert!(email_row.verified_source.is_none());

    #[cfg(feature = "auth-oauth-provider")]
    {
        use crate::auth::provider::OAuthSubjectSource;
        use crate::identity::adapters::IdentityOAuthSubjectSource;
        let oidc = IdentityOAuthSubjectSource::new(handle.clone(), "/login");
        let claims = oidc
            .load_subject_claims(&uid.to_string(), &["email".to_owned()], "client-a")
            .await
            .unwrap()
            .expect("claims");
        assert_eq!(claims.email_verified, Some(false));
    }

    // 未验证邮箱不能通过显式登录或单框自动登录进入系统。
    let (st_login, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "email",
            "identifier": "unverified@example.com",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st_login, StatusCode::UNAUTHORIZED);
    assert!(
        handle
            .login_with_password_auto(AutoPasswordLoginRequest {
                realm_id: "default".to_owned(),
                identifier: "unverified@example.com".to_owned(),
                scope_override: None,
                password: SecretString::from("StrongPassword#123".to_owned()),
                session: IssueSessionOptions::default(),
                risk: RiskCtx::default(),
            })
            .await
            .is_err()
    );

    // 走完 BindIdentity OTP 验证后再绑定，才记为 verified=true，可进 OIDC email_verified 且允许登录。
    let otp = handle
        .send_otp(
            OtpPurpose::BindIdentity,
            "default",
            &IdentityType::Email,
            "unverified@example.com",
            None,
            false,
            &RiskCtx::default(),
        )
        .await
        .unwrap();
    let (st_verified, bound_ok) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        Some(json!({
            "identity_type": "email",
            "identifier": "unverified@example.com",
            "otp_code": otp.code
        })),
    )
    .await;
    assert_eq!(st_verified, StatusCode::CREATED);
    assert_eq!(bound_ok["identity"]["verified"], json!(true));

    #[cfg(feature = "auth-oauth-provider")]
    {
        use crate::auth::provider::OAuthSubjectSource;
        use crate::identity::adapters::IdentityOAuthSubjectSource;
        let oidc = IdentityOAuthSubjectSource::new(handle.clone(), "/login");
        let claims = oidc
            .load_subject_claims(&uid.to_string(), &["email".to_owned()], "client-a")
            .await
            .unwrap()
            .expect("claims");
        assert_eq!(claims.email_verified, Some(true));
    }

    let (st_login_ok, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "email",
            "identifier": "unverified@example.com",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st_login_ok, StatusCode::OK);
}

struct GuardedIdentityHooks;

impl IdentityHooks for GuardedIdentityHooks {
    fn before_bind_identity<'a>(
        &'a self,
        _user: &'a User,
        req: &'a BindIdentityRequest,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async move {
            if req.identity_type == IdentityType::Username
                && req.identifier.trim().starts_with("admin_")
            {
                return Err(IdentityError::Forbidden(
                    "reserved username prefix".to_owned(),
                ));
            }
            Ok(())
        })
    }

    fn before_unbind_identity<'a>(
        &'a self,
        _user: &'a User,
        identity: &'a UserIdentity,
        _actor: &'a AuditActorStamp,
    ) -> BoxFuture<'a, Result<(), IdentityError>> {
        Box::pin(async move {
            if identity.identity_type == IdentityType::Username {
                return Err(IdentityError::Forbidden(
                    "username cannot be unbound".to_owned(),
                ));
            }
            Ok(())
        })
    }
}

#[tokio::test]
async fn identity_bind_and_unbind_invoke_hooks_and_record_auth_events() {
    let _clock = crate::identity::tests::shared_clock_guard().await;
    let handle = test_handle_with_hooks(
        IdentityConfig::default(),
        Some(Arc::new(GuardedIdentityHooks)),
    );
    let app = IdentityRoutes::new(handle.clone())
        .prefix("/api/auth")
        .allow_self_service_identities()
        .build();

    let (st, reg) = send_json(
        &app,
        Method::POST,
        "/api/auth/register",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "staff_alice",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let username_id = reg["identity"]["id"].as_str().unwrap().to_owned();
    let (st, login) = send_json(
        &app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(json!({
            "identity_type": "username",
            "identifier": "staff_alice",
            "password": "StrongPassword#123"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let uid: i64 = login["user"]["id"].as_str().unwrap().parse().unwrap();
    let token = login["access_token"].as_str().unwrap().to_owned();

    confirm_password(&app, &token, "StrongPassword#123").await;

    // 绑定违规保留前缀用户名：被 before_bind_identity 钩子拦截 403。
    let (st_blocked, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        Some(json!({ "identity_type": "username", "identifier": "admin_spoof" })),
    )
    .await;
    assert_eq!(st_blocked, StatusCode::FORBIDDEN);

    // 绑定合规邮箱：放行并写入 identity_bound 审计事件。
    let (st_ok, bound) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/bind",
        Some(&token),
        Some(json!({ "identity_type": "email", "identifier": "alice@corp.test" })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::CREATED);
    let email_id = bound["identity"]["id"].as_str().unwrap().to_owned();

    // 解绑受保护用户名：被 before_unbind_identity 钩子拦截 403。
    let (st_unbind_blocked, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/unbind",
        Some(&token),
        Some(json!({ "identity_id": username_id })),
    )
    .await;
    assert_eq!(st_unbind_blocked, StatusCode::FORBIDDEN);

    // 解绑普通邮箱：放行并写入 identity_unbound 审计事件。
    let (st_unbind_ok, _) = send_json(
        &app,
        Method::POST,
        "/api/auth/identities/unbind",
        Some(&token),
        Some(json!({ "identity_id": email_id })),
    )
    .await;
    assert_eq!(st_unbind_ok, StatusCode::OK);

    let events = handle
        .store()
        .list_auth_events_by_user(uid, 20)
        .await
        .unwrap();
    assert!(
        events.iter().any(|e| e.event_type == "identity_bound"),
        "bind must write identity_bound auth_event: {events:?}"
    );
    assert!(
        events.iter().any(|e| e.event_type == "identity_unbound"),
        "unbind must write identity_unbound auth_event: {events:?}"
    );
}
