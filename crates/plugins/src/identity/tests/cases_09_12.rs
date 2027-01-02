//! 安全与并发回归矩阵（用例 9~12）：绝对过期硬上限与单设备互斥、停用/软删恢复清权、3 档删号再注册与多 Realm 应急处置。

use super::{SerialClock, TestIdentityHarness, default_test_config, rotated_blind_ring};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::{DeleteMode, ReRegistrationPolicy};
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityType, SessionKind, UserKind, UserStatus};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::{
    DeleteAccountRequest, IssueApiKeyRequest, IssueSessionOptions, RegisterRequest,
    ReopenAccountRequest,
};
use kxed_core::{ExposeSecret, SecretString};
use std::sync::Arc;
use std::time::Duration;

pub async fn run_cases_09_to_12<F>(make_store: F)
where
    F: Fn() -> SharedIdentityStore,
{
    case_09_absolute_ttl_single_device_and_device_id(make_store()).await;
    case_10_disable_revoke_and_soft_delete_reopen_clears_permissions(make_store()).await;
    case_11_three_tier_erasure_and_reregistration(make_store()).await;
    case_12_multi_realm_isolation_and_emergency_ops(make_store()).await;
}

/// 用例 9：绝对过期硬上限（滑动续期不突破）、单设备互踢与 `device_id` 强校验 401。
pub async fn case_09_absolute_ttl_single_device_and_device_id(store: SharedIdentityStore) {
    Box::pin(case_09_absolute_ttl_single_device_and_device_id_inner(
        store,
    ))
    .await
}

async fn case_09_absolute_ttl_single_device_and_device_id_inner(store: SharedIdentityStore) {
    let clock = SerialClock::lock().await;
    let mut cfg = default_test_config();
    let app_cfg = &mut cfg
        .policy
        .realms
        .get_mut("member")
        .unwrap()
        .sessions
        .as_mut()
        .unwrap()
        .app_device;
    app_cfg.idle_ttl_secs = 600;
    app_cfg.absolute_ttl_secs = 1000;
    app_cfg.sliding_renew_percent = 50;
    app_cfg.single_device_exclusive = true;
    app_cfg.bind_device_id = true;

    let h = TestIdentityHarness::with_store_and_config(store, cfg);
    let _ = h
        .register_email("member", "mobile@example.com", "Pass#202612", true)
        .await
        .expect("register");

    let missing_dev = h
        .login_email(
            "member",
            "mobile@example.com",
            "Pass#202612",
            IssueSessionOptions {
                session_kind: Some(SessionKind::AppDevice),
                device_id: None,
                ..IssueSessionOptions::default()
            },
        )
        .await;
    assert!(matches!(
        missing_dev,
        Err(IdentityError::InvalidInput { .. })
    ));

    let s1 = h
        .login_email(
            "member",
            "mobile@example.com",
            "Pass#202612",
            IssueSessionOptions {
                session_kind: Some(SessionKind::AppDevice),
                device_id: Some("dev-A".to_owned()),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("app login dev-A");

    let wrong_dev = h
        .service
        .authenticate_session(
            s1.raw_token.expose_secret(),
            Some("member"),
            Some("dev-WRONG"),
            None,
        )
        .await;
    assert!(matches!(wrong_dev, Err(IdentityError::Unauthenticated(_))));

    clock.advance(Duration::from_secs(450));
    let renewed = h
        .service
        .authenticate_session(
            s1.raw_token.expose_secret(),
            Some("member"),
            Some("dev-A"),
            None,
        )
        .await
        .expect("sliding renew before absolute");
    assert!(
        renewed.session.expires_at <= renewed.session.absolute_expires_at,
        "sliding renewal must never exceed absolute_expires_at"
    );

    let s2 = h
        .login_email(
            "member",
            "mobile@example.com",
            "Pass#202612",
            IssueSessionOptions {
                session_kind: Some(SessionKind::AppDevice),
                device_id: Some("dev-B".to_owned()),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("dev-B login evicts dev-A");
    assert!(
        h.service
            .authenticate_session(
                s1.raw_token.expose_secret(),
                Some("member"),
                Some("dev-A"),
                None,
            )
            .await
            .is_err(),
        "single_device_exclusive must revoke dev-A"
    );
    assert!(
        h.service
            .authenticate_session(
                s2.raw_token.expose_secret(),
                Some("member"),
                Some("dev-B"),
                None,
            )
            .await
            .is_ok()
    );

    clock.advance(Duration::from_secs(1200));
    let expired = h
        .service
        .authenticate_session(
            s2.raw_token.expose_secret(),
            Some("member"),
            Some("dev-B"),
            None,
        )
        .await;
    assert!(matches!(expired, Err(IdentityError::AuthenticationExpired)));
}

/// 用例 10：停用立即撤销会话与 PAT；软删恢复自动触发 `on_reopen_clear_permissions` 清权钩子。
pub async fn case_10_disable_revoke_and_soft_delete_reopen_clears_permissions(
    store: SharedIdentityStore,
) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (user, _) = h
        .register_email("member", "emp@example.com", "Pass#202612", true)
        .await
        .expect("register");
    let sess = h
        .login_email(
            "member",
            "emp@example.com",
            "Pass#202612",
            IssueSessionOptions::default(),
        )
        .await
        .expect("login");
    let pat = h
        .service
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "ci-key".to_owned(),
            abilities: vec!["read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(3600),
            allowed_cidrs: Vec::new(),
            rate_limit_per_min: None,
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("issue pat");

    h.service
        .set_user_status(
            user.id,
            UserStatus::Suspended,
            Some("offboard".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
        .expect("suspend user");
    assert!(
        h.service
            .authenticate_session(sess.raw_token.expose_secret(), Some("member"), None, None)
            .await
            .is_err()
    );
    assert!(
        h.service
            .verify_api_key(pat.raw_token.expose_secret(), None)
            .await
            .is_err()
    );

    h.service
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: user.id,
            mode: Some(DeleteMode::SoftDelete),
            reason: "member_request".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("soft delete");
    h.service
        .set_user_status(
            user.id,
            UserStatus::Active,
            None,
            &AuditActorStamp::system(),
        )
        .await
        .expect("reopen soft-deleted user");
    assert_eq!(h.hooks.cleared_users(), vec![user.id]);
}

/// 用例 11：账号删除 3 档再注册策略（`Forbid`、`ReopenOriginalAfterCooldown` 含轮换密钥、`AllowNewAccount` 多次删号零冲突）。
pub async fn case_11_three_tier_erasure_and_reregistration(store: SharedIdentityStore) {
    Box::pin(case_11_three_tier_erasure_and_reregistration_inner(store)).await
}

async fn case_11_three_tier_erasure_and_reregistration_inner(store: SharedIdentityStore) {
    let clock = SerialClock::lock().await;
    let mut cfg = default_test_config();
    cfg.policy
        .identity_rules
        .get_mut("username")
        .unwrap()
        .re_registration = Some(ReRegistrationPolicy::Forbid);
    cfg.policy
        .identity_rules
        .get_mut("email")
        .unwrap()
        .re_registration =
        Some(ReRegistrationPolicy::ReopenOriginalAfterCooldown { cooldown_days: 7 });
    cfg.policy
        .identity_rules
        .get_mut("phone")
        .unwrap()
        .re_registration = Some(ReRegistrationPolicy::AllowNewAccount { cooldown_days: 2 });

    let h = TestIdentityHarness::with_store_and_config(store, cfg);
    let (u_forbid, _) = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "retired_name".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("Pass#202612".to_owned())),
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("register forbid user");
    h.service
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: u_forbid.id,
            mode: Some(DeleteMode::EraseAnonymize),
            reason: "member_request".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("erase forbid user");
    let retry_forbid = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "retired_name".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("Pass#202612".to_owned())),
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await;
    assert!(matches!(retry_forbid, Err(IdentityError::IdentityRetired)));

    let (u_reopen, _) = h
        .register_email("member", "reopen@example.com", "Pass#202612", true)
        .await
        .expect("register reopen");
    h.service
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: u_reopen.id,
            mode: Some(DeleteMode::EraseAnonymize),
            reason: "member_request".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("erase reopen");
    let too_early = h
        .register_email("member", "reopen@example.com", "Pass#202612", true)
        .await;
    assert!(matches!(
        too_early,
        Err(IdentityError::AccountErasedRecently { .. })
    ));

    h.service.set_blind_index_ring(rotated_blind_ring(
        b"kxed-identity-rotated-new-key!!!",
        b"kxed-identity-test-primary-key!!",
    ));
    clock.advance(Duration::from_secs(8 * 86_400));
    let reg_must_reopen = h
        .register_email("member", "reopen@example.com", "Pass#202612", true)
        .await;
    assert!(matches!(
        reg_must_reopen,
        Err(IdentityError::ReopenRequired)
    ));
    let reopened = h
        .service
        .reopen_erased_account(ReopenAccountRequest {
            realm_id: "member".to_owned(),
            identity_type: IdentityType::Email,
            identifier: "reopen@example.com".to_owned(),
            scope_override: None,
            verified_source: "email_otp".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("reopen original with rotated blind index ring");
    assert_eq!(reopened.id, u_reopen.id);
    assert!(h.hooks.cleared_users().contains(&u_reopen.id));

    let mut seen_ids = Vec::new();
    for _round in 0..3 {
        let (u_new, _) = h
            .register_phone("member", "+8613700008888", None, "Pass#202612")
            .await
            .expect("allow new account round");
        seen_ids.push(u_new.id);
        h.service
            .delete_or_erase_account(DeleteAccountRequest {
                user_id: u_new.id,
                mode: Some(DeleteMode::EraseAnonymize),
                reason: "member_request".to_owned(),
                actor: AuditActorStamp::system(),
            })
            .await
            .expect("erase phone round");
        assert!(matches!(
            h.register_phone("member", "+8613700008888", None, "Pass#202612")
                .await,
            Err(IdentityError::AccountErasedRecently { .. })
        ));
        clock.advance(Duration::from_secs(3 * 86_400));
    }
    assert_eq!(seen_ids.len(), 3);
    assert_ne!(seen_ids[0], seen_ids[1]);
    assert_ne!(seen_ids[1], seen_ids[2]);
}

/// 用例 12：多 Realm（3 个 Realm）自由隔离与一键全 Realm 应急撤权/批量强制改密。
pub async fn case_12_multi_realm_isolation_and_emergency_ops(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (m_u, _) = h
        .register_email("member", "same@example.com", "Pass#202612", true)
        .await
        .expect("member");
    let (a_u, _) = h
        .register_email("admin", "same@example.com", "Pass#202612", true)
        .await
        .expect("admin");
    let (p_u, _) = h
        .register_email("partner", "same@example.com", "Pass#202612", true)
        .await
        .expect("partner");
    assert_ne!(m_u.id, a_u.id);
    assert_ne!(a_u.id, p_u.id);

    let m_sess = h
        .login_email(
            "member",
            "same@example.com",
            "Pass#202612",
            IssueSessionOptions::default(),
        )
        .await
        .expect("member login");
    let a_sess = h
        .login_email(
            "admin",
            "same@example.com",
            "Pass#202612",
            IssueSessionOptions::default(),
        )
        .await
        .expect("admin login");

    assert!(
        h.service
            .authenticate_session(m_sess.raw_token.expose_secret(), Some("admin"), None, None)
            .await
            .is_err(),
        "member token must never authenticate in admin realm"
    );

    let revoked = h
        .service
        .emergency_revoke_realm("member", "incident_response", &AuditActorStamp::system())
        .await
        .expect("emergency revoke member realm");
    assert_eq!(revoked, 1);
    assert!(
        h.service
            .authenticate_session(m_sess.raw_token.expose_secret(), Some("member"), None, None)
            .await
            .is_err()
    );
    assert!(
        h.service
            .authenticate_session(a_sess.raw_token.expose_secret(), Some("admin"), None, None)
            .await
            .is_ok(),
        "admin realm must remain unaffected"
    );

    let forced = h
        .service
        .emergency_force_rotate_passwords("admin", &AuditActorStamp::system())
        .await
        .expect("force rotate admin passwords");
    assert_eq!(forced, 1);
    let summary = h.handle.account_summary(a_u.id).await.expect("summary");
    assert!(summary.is_must_rotate_password);
}

#[tokio::test]
async fn memory_security_cases_09_to_12() {
    run_cases_09_to_12(|| Arc::new(MemoryIdentityStore::new())).await;
}
