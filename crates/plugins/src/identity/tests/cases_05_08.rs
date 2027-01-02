//! 安全与并发回归矩阵（用例 5~8）：游客全闭环、未验证邮箱 OAuth 防抢号、解绑保护与换绑、改密轮换安全戳。

use super::fake_verifiers::{authenticated, oauth_callback};
use super::{SerialClock, TestIdentityHarness, default_test_config};
use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{
    CredentialStatus, IdentityStatus, IdentityType, SessionKind, UserKind,
};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::{BindIdentityRequest, IssueSessionOptions, RebindIdentityRequest};
use kxed_core::{ExposeSecret, SecretString};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

pub async fn run_cases_05_to_08<F>(make_store: F)
where
    F: Fn() -> SharedIdentityStore,
{
    case_05_guest_lazy_ratelimit_upgrade_purge_forgery(make_store()).await;
    case_06_unverified_email_oauth_anti_takeover(make_store()).await;
    case_07_unbind_last_guard_failover_and_rebind(make_store()).await;
    case_08_password_change_rotates_stamp_and_invalidates_sessions(make_store()).await;
}

/// 用例 5：游客惰性建号、IP 频控、原位转正保持 `user_id` 不变、过期游客定时清理与伪造 `user_id` 拒认。
pub async fn case_05_guest_lazy_ratelimit_upgrade_purge_forgery(store: SharedIdentityStore) {
    let clock = SerialClock::lock().await;
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let ip = IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40));
    let risk = RiskCtx {
        realm_id: "member".to_owned(),
        client_ip: Some(ip),
        ..RiskCtx::default()
    };

    let g1 = h
        .service
        .create_guest_session("member", Some(ip), Some("zh-CN"), &risk)
        .await
        .expect("guest 1");
    let g2 = h
        .service
        .create_guest_session("member", Some(ip), None, &risk)
        .await
        .expect("guest 2");
    let _g3 = h
        .service
        .create_guest_session("member", Some(ip), None, &risk)
        .await
        .expect("guest 3");
    let g4 = h
        .service
        .create_guest_session("member", Some(ip), None, &risk)
        .await;
    assert!(matches!(g4, Err(IdentityError::RateLimited { .. })));

    let forged = h
        .service
        .authenticate_session(&g1.user.id.to_string(), Some("member"), None, None)
        .await;
    assert!(matches!(forged, Err(IdentityError::Unauthenticated(_))));

    let (upgraded, _) = h
        .service
        .upgrade_guest_in_place(
            g1.user.id,
            IdentityType::Email,
            "upgraded@example.com",
            None,
            Some(SecretString::from("UpgradePass#2026".to_owned())),
            Some("email_code"),
            &AuditActorStamp::system(),
        )
        .await
        .expect("upgrade guest");
    assert_eq!(upgraded.id, g1.user.id, "guest upgrade must keep user_id");
    assert_eq!(upgraded.kind, UserKind::Member);

    clock.advance(Duration::from_secs(2 * 86_400));
    let purged = h
        .service
        .purge_expired_guests("member", 100)
        .await
        .expect("purge expired guests");
    assert!(
        purged >= 2,
        "g2 and g3 must be purged while upgraded g1 survives"
    );
    let g1_after = h.store.find_user_by_id(g1.user.id).await.expect("find g1");
    assert!(g1_after.is_some_and(|u| u.is_operable()));
    let g2_after = h.store.find_user_by_id(g2.user.id).await.expect("find g2");
    assert!(
        g2_after.is_none_or(|u| !u.is_operable()),
        "expired guest must be purged or marked non-operable"
    );
}

/// 用例 6：未验证邮箱防抢号，已验证 OAuth 接管时必须撤销全部旧凭据并吊销攻击者旧会话。
pub async fn case_06_unverified_email_oauth_anti_takeover(store: SharedIdentityStore) {
    Box::pin(case_06_unverified_email_oauth_anti_takeover_inner(store)).await
}

async fn case_06_unverified_email_oauth_anti_takeover_inner(store: SharedIdentityStore) {
    let _clock_read = super::shared_clock_guard().await;
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (victim_holder, _) = h
        .register_email("member", "target@example.com", "AttackerPass#1", false)
        .await
        .expect("unverified pre-register");
    assert!(
        h.login_email(
            "member",
            "target@example.com",
            "AttackerPass#1",
            IssueSessionOptions::default(),
        )
        .await
        .is_err(),
        "unverified email must not be accepted for password login"
    );
    let attacker_sess = h
        .service
        .issue_session(&victim_holder, IssueSessionOptions::default())
        .await
        .expect("pre-existing attacker session");
    let system = AuditActorStamp::system();
    let planted = h
        .service
        .begin_totp_enrollment(victim_holder.id, "target@example.com", &system)
        .await
        .expect("attacker begins totp");
    let code = TotpSecret::from_base32(planted.secret_base32.expose_secret())
        .expect("valid base32")
        .code(UtcTimestamp::now().as_unix_secs().div_euclid(30));
    h.service
        .confirm_totp_enrollment(victim_holder.id, &code, &system)
        .await
        .expect("attacker plants totp");

    let start = h
        .service
        .oauth_factor()
        .begin_authorization("google", "member", None, None)
        .expect("oauth start");
    let outcome = h
        .service
        .complete_oauth_login(
            "google",
            oauth_callback(start, "ok:google-real-owner-99:target@example.com"),
            IssueSessionOptions::default(),
            RiskCtx::default(),
        )
        .await
        .expect("oauth takeover protection");
    assert_eq!(authenticated(outcome).user.id, victim_holder.id);

    let attacker_check = h
        .service
        .authenticate_session(
            attacker_sess.raw_token.expose_secret(),
            Some("member"),
            None,
            None,
        )
        .await;
    assert!(
        attacker_check.is_err(),
        "attacker old session must be revoked"
    );

    let attacker_pwd_retry = h
        .login_email(
            "member",
            "target@example.com",
            "AttackerPass#1",
            IssueSessionOptions::default(),
        )
        .await;
    assert!(
        attacker_pwd_retry.is_err(),
        "attacker old password must be cleared"
    );
    let active = h
        .store
        .list_credentials_by_user(victim_holder.id, None, Some(CredentialStatus::Active))
        .await
        .expect("list credentials");
    assert!(active.is_empty(), "{active:?}");
}

/// 用例 7：最后身份解绑保护、主身份自动顺位切换、以及换绑释放本人槽位但仍阻断他人抢占旧标识。
pub async fn case_07_unbind_last_guard_failover_and_rebind(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (user, email_id) = h
        .register_email("member", "only@example.com", "Pass#202612", true)
        .await
        .expect("register");
    let last_err = h
        .service
        .unbind_identity(user.id, email_id.id, &AuditActorStamp::system())
        .await;
    assert!(matches!(
        last_err,
        Err(IdentityError::LastIdentityCannotUnbind)
    ));

    let phone_id = h
        .service
        .bind_identity(BindIdentityRequest {
            user_id: user.id,
            identity_type: IdentityType::Phone,
            identifier: "+8613900001111".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("sms".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("bind phone");

    h.service
        .unbind_identity(user.id, email_id.id, &AuditActorStamp::system())
        .await
        .expect("unbind email now allowed");
    let refreshed_phone = h
        .store
        .list_identities_by_user(user.id, Some(IdentityStatus::Active))
        .await
        .expect("list active");
    assert_eq!(refreshed_phone.len(), 1);
    assert_eq!(refreshed_phone[0].id, phone_id.id);
    assert!(
        refreshed_phone[0].is_primary,
        "primary must failover to phone"
    );

    let rebound = h
        .service
        .rebind_identity(RebindIdentityRequest {
            user_id: user.id,
            identity_type: IdentityType::Phone,
            new_identifier: "+8613900002222".to_owned(),
            scope_override: None,
            verified_source: Some("sms".to_owned()),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("rebind phone");
    assert_eq!(rebound.identifier_key.as_deref(), Some("+8613900002222"));

    let hijack = h
        .register_phone("member", "+8613900001111", None, "OtherPass#123")
        .await;
    assert!(
        matches!(hijack, Err(IdentityError::IdentityAlreadyBound)),
        "unbound historical phone must still be protected by uk_uid_scope_type_key"
    );
}

/// 用例 8：修改密码必须轮换 `security_stamp`、推进 `revoked_before_at` 并立即失效旧会话。
pub async fn case_08_password_change_rotates_stamp_and_invalidates_sessions(
    store: SharedIdentityStore,
) {
    let _clock_read = super::shared_clock_guard().await;
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (user, _) = h
        .register_email("member", "rotate@example.com", "OldPass#2026", true)
        .await
        .expect("register");
    let old_sess = h
        .login_email(
            "member",
            "rotate@example.com",
            "OldPass#2026",
            IssueSessionOptions {
                session_kind: Some(SessionKind::Web),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("login");

    let updated = h
        .service
        .change_password(
            user.id,
            Some(&SecretString::from("OldPass#2026".to_owned())),
            &SecretString::from("NewPass#202699".to_owned()),
            None,
            false,
            &AuditActorStamp::system(),
        )
        .await
        .expect("change password");
    assert_ne!(updated.security_stamp, user.security_stamp);
    assert!(updated.revoked_before_at.is_some());

    let verify_old = h
        .service
        .authenticate_session(
            old_sess.raw_token.expose_secret(),
            Some("member"),
            None,
            None,
        )
        .await;
    assert!(
        verify_old.is_err(),
        "old session must be invalid after password change"
    );

    let new_sess = h
        .login_email(
            "member",
            "rotate@example.com",
            "NewPass#202699",
            IssueSessionOptions::default(),
        )
        .await
        .expect("login with new password");
    let verified = h
        .service
        .authenticate_session(
            new_sess.raw_token.expose_secret(),
            Some("member"),
            None,
            None,
        )
        .await
        .expect("new session valid");
    assert_eq!(verified.user.id, user.id);
}

#[tokio::test]
async fn memory_security_cases_05_to_08() {
    run_cases_05_to_08(|| Arc::new(MemoryIdentityStore::new())).await;
}
