//! 安全与并发回归矩阵（用例 13~14）：Settings 热策略覆盖、OAuth Login CSRF 与 30s 一次性跨源换票。

use super::{TestIdentityHarness, default_test_config};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::RuntimePolicyOverrides;
use crate::identity::error::IdentityError;
use crate::identity::factors::{OAuthCallbackInput, OAuthProviderProfile};
use crate::identity::hooks::RiskCtx;
use crate::identity::model::IdentityType;
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::{IssueApiKeyRequest, IssueSessionOptions};
use kxed_core::ExposeSecret;
use std::sync::Arc;
use std::time::Duration;

/// 批量运行用例 13~14。
pub async fn run_cases_13_to_14<F>(make_store: F)
where
    F: Fn() -> SharedIdentityStore,
{
    case_13_settings_runtime_policy_overrides(make_store()).await;
    case_14_oauth_login_csrf_and_session_ticket(make_store()).await;
}

/// 用例 13：`Settings` 热策略覆盖立即生效（暂停注册、封禁特定 Realm、暂停 API Key 签发，无需重启）。
pub async fn case_13_settings_runtime_policy_overrides(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (user, _) = h
        .register_email("member", "hot@example.com", "Pass#202612", true)
        .await
        .expect("register before override");

    let ov = RuntimePolicyOverrides {
        self_registration_enabled: Some(false),
        api_key_issuance_paused: Some(true),
        ..RuntimePolicyOverrides::default()
    };
    h.service.apply_runtime_overrides(ov);

    let blocked_reg = h
        .register_email("member", "blocked@example.com", "Pass#202612", true)
        .await;
    assert!(matches!(
        blocked_reg,
        Err(IdentityError::FeatureDisabled(_))
    ));

    let blocked_key = h
        .service
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "paused".to_owned(),
            abilities: vec!["read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(3600),
            allowed_cidrs: Vec::new(),
            rate_limit_per_min: None,
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await;
    assert!(matches!(
        blocked_key,
        Err(IdentityError::FeatureDisabled(_))
    ));

    h.service
        .apply_runtime_overrides(RuntimePolicyOverrides::default());
    assert!(
        h.register_email("member", "resumed@example.com", "Pass#202612", true)
            .await
            .is_ok()
    );
}

/// 用例 14：OAuth Login CSRF 浏览器 Cookie 不匹配拒绝 + 30s 一次性跨源 `SessionTicket` 换票与防重放。
pub async fn case_14_oauth_login_csrf_and_session_ticket(store: SharedIdentityStore) {
    let _clock_read = super::shared_clock_guard().await;
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let start = h
        .service
        .oauth_factor()
        .begin_authorization("google", "member", None, None)
        .expect("start oauth");
    let bad_csrf = h
        .service
        .complete_oauth_login(
            "google",
            OAuthCallbackInput {
                state: start.state,
                csrf_cookie_value: Some("wrong-browser-cookie".to_owned()),
                profile: OAuthProviderProfile {
                    identity_type: IdentityType::Google,
                    external_sub: "g-csrf-1".to_owned(),
                    email: Some("csrf@example.com".to_owned()),
                    email_verified: true,
                    email_trusted_for_auto_link: true,
                    display_name: None,
                    avatar_url: None,
                    meta_json: None,
                },
            },
            IssueSessionOptions::default(),
            RiskCtx::default(),
        )
        .await;
    assert!(matches!(bad_csrf, Err(IdentityError::Unauthenticated(_))));

    let (user, _) = h
        .register_email("member", "ticket@example.com", "Pass#202612", true)
        .await
        .expect("register");
    let src_sess = h
        .service
        .issue_session(&user, IssueSessionOptions::default())
        .await
        .expect("src session");
    let (ticket, _) = h
        .service
        .issue_session_ticket(&src_sess.session, "app-b.example.test")
        .expect("issue ticket");

    let wrong_aud = h
        .service
        .exchange_session_ticket(
            ticket.expose_secret(),
            "evil.example.test",
            IssueSessionOptions::default(),
        )
        .await;
    assert!(matches!(wrong_aud, Err(IdentityError::InvalidChallenge)));

    let (ticket2, _) = h
        .service
        .issue_session_ticket(&src_sess.session, "app-b.example.test")
        .expect("issue ticket 2");
    let exchanged = h
        .service
        .exchange_session_ticket(
            ticket2.expose_secret(),
            "app-b.example.test",
            IssueSessionOptions::default(),
        )
        .await
        .expect("first exchange succeeds");
    assert_eq!(exchanged.user.id, user.id);

    let replay = h
        .service
        .exchange_session_ticket(
            ticket2.expose_secret(),
            "app-b.example.test",
            IssueSessionOptions::default(),
        )
        .await;
    assert!(
        matches!(replay, Err(IdentityError::InvalidChallenge)),
        "ticket must be single-use"
    );
}

#[tokio::test]
async fn memory_security_cases_13_to_14() {
    run_cases_13_to_14(|| Arc::new(MemoryIdentityStore::new())).await;
}
