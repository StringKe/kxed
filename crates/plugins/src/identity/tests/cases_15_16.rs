//! 安全与并发回归矩阵（用例 15~16）：Passkey/TOTP/PAT 防护、多租户、模拟登录双向失效与合并防环。

use super::{TestIdentityHarness, default_test_config, rotated_keyring};
use crate::auth::TotpSecret;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::DeleteMode;
use crate::identity::error::IdentityError;
use crate::identity::factors::{PasskeyFinishLoginInput, PasskeyFinishRegisterInput};
use crate::identity::model::{CredentialStatus, IdentityType, TenantStatus, UserStatus};
use crate::identity::service::IdentityService;
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore};
use crate::identity::types::{DeleteAccountRequest, IssueApiKeyRequest, IssueSessionOptions};
use kxed_core::ExposeSecret;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

/// 批量运行用例 15~16。
pub async fn run_cases_15_to_16<F>(make_store: F)
where
    F: Fn() -> SharedIdentityStore,
{
    case_15_passkey_totp_apikey_security_guards(make_store()).await;
    case_16_tenancy_impersonation_and_merge_cycle(make_store()).await;
}

/// 用例 15：Passkey（`sign_count` 防克隆/注销清 `lookup_hash`）、TOTP（`last_step` 防重放/恢复码/密钥轮换）与 PAT（90d 上限/CIDR/限流）。
pub async fn case_15_passkey_totp_apikey_security_guards(store: SharedIdentityStore) {
    let _clock_read = super::shared_clock_guard().await;
    let h = TestIdentityHarness::with_store_and_config(store.clone(), default_test_config());
    let (user, _) = h
        .register_email("member", "mfa@example.com", "Pass#202612", true)
        .await
        .expect("register");

    let start_pk = h
        .service
        .start_passkey_register(user.id, "{}".to_owned())
        .await
        .expect("start passkey reg");
    let pk_cred = h
        .service
        .finish_passkey_register(
            user.id,
            PasskeyFinishRegisterInput {
                challenge_id: start_pk.challenge_id,
                credential_id_b64: "Y3JlZC1pZC0xMjM0NTY".to_owned(),
                passkey_json: "{\"cred\":1}".to_owned(),
                label: "MacBook TouchID".to_owned(),
                transports: vec!["internal".to_owned()],
                sign_count: 5,
                aaguid: None,
            },
            &AuditActorStamp::system(),
        )
        .await
        .expect("finish passkey reg");
    assert!(pk_cred.lookup_hash.is_some());

    let login_pk1 = h
        .service
        .start_passkey_login("member", None)
        .await
        .expect("start discoverable login");
    let pk_sess = h
        .service
        .finish_passkey_login(
            "member",
            PasskeyFinishLoginInput {
                challenge_id: login_pk1.challenge_id,
                credential_id_b64: "Y3JlZC1pZC0xMjM0NTY".to_owned(),
                new_sign_count: 6,
                updated_passkey_json: None,
            },
            IssueSessionOptions::default(),
        )
        .await
        .expect("passkey login with sign_count=6");
    assert_eq!(pk_sess.user.id, user.id);

    let login_pk2 = h
        .service
        .start_passkey_login("member", Some(user.id))
        .await
        .expect("start cloned login");
    let clone_err = h
        .service
        .finish_passkey_login(
            "member",
            PasskeyFinishLoginInput {
                challenge_id: login_pk2.challenge_id,
                credential_id_b64: "Y3JlZC1pZC0xMjM0NTY".to_owned(),
                new_sign_count: 4,
                updated_passkey_json: None,
            },
            IssueSessionOptions::default(),
        )
        .await;
    assert!(matches!(clone_err, Err(IdentityError::Unauthenticated(_))));

    let enrolled = h
        .service
        .begin_totp_enrollment(user.id, "mfa@example.com", &AuditActorStamp::system())
        .await
        .expect("begin totp");
    let step_now = UtcTimestamp::now().as_unix_secs().div_euclid(30);
    let code_now = TotpSecret::from_base32(enrolled.secret_base32.expose_secret())
        .expect("valid base32")
        .code(step_now);
    h.service
        .confirm_totp_enrollment(user.id, &code_now, &AuditActorStamp::system())
        .await
        .expect("confirm totp");
    assert!(
        h.service
            .verify_totp_or_recovery_for_user(user.id, &code_now)
            .await
            .is_err(),
        "replaying same TOTP step must be rejected"
    );
    let first_rc = enrolled.recovery_codes[0].clone();
    h.service
        .verify_totp_or_recovery_for_user(user.id, &first_rc)
        .await
        .expect("recovery code single use succeeds");
    assert!(
        h.service
            .verify_totp_or_recovery_for_user(user.id, &first_rc)
            .await
            .is_err(),
        "recovery code must not be reusable"
    );

    let rotated_svc = IdentityService::new(
        store,
        h.config.clone(),
        rotated_keyring(
            b"kxed-identity-rotated-new-key!!!",
            b"kxed-identity-test-primary-key!!",
        ),
    )
    .expect("rotated service");
    let rekey_report = rotated_svc
        .rekey_encrypted_secrets(100, &AuditActorStamp::system())
        .await
        .expect("rekey totp secrets");
    assert_eq!(rekey_report.rekeyed, 1);
    assert_eq!(rekey_report.unreadable, 0);

    let too_long_pat = h
        .service
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "too-long".to_owned(),
            abilities: vec!["read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(91 * 86_400),
            allowed_cidrs: Vec::new(),
            rate_limit_per_min: None,
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await;
    assert!(matches!(
        too_long_pat,
        Err(IdentityError::InvalidInput { .. })
    ));

    let pat = h
        .service
        .issue_api_key(IssueApiKeyRequest {
            user_id: user.id,
            label: "cidr-limited".to_owned(),
            abilities: vec!["sync:read".to_owned()],
            tenant_id: None,
            ttl: Duration::from_secs(86_400),
            allowed_cidrs: vec!["10.0.0.0/24".to_owned()],
            rate_limit_per_min: Some(1),
            on_behalf_of_allowed: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("issue constrained pat");
    let bad_ip = h
        .service
        .verify_api_key(
            pat.raw_token.expose_secret(),
            Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9))),
        )
        .await;
    assert!(matches!(bad_ip, Err(IdentityError::Forbidden(_))));

    let ok_ip = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 5));
    let verified = h
        .service
        .verify_api_key(pat.raw_token.expose_secret(), Some(ok_ip))
        .await
        .expect("allowed CIDR first call");
    assert_eq!(verified.abilities, vec!["sync:read".to_owned()]);
    let rate_hit = h
        .service
        .verify_api_key(pat.raw_token.expose_secret(), Some(ok_ip))
        .await;
    assert!(matches!(rate_hit, Err(IdentityError::RateLimited { .. })));

    h.service
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: user.id,
            mode: Some(DeleteMode::EraseAnonymize),
            reason: "member_request".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("erase clears passkey lookup_hash");
    let erased_pk = h
        .store
        .find_credential_by_id(pk_cred.id)
        .await
        .expect("find pk")
        .expect("pk row");
    assert_eq!(erased_pk.status, CredentialStatus::Revoked);
    assert!(erased_pk.lookup_hash.is_none());
}

/// 用例 16：多租户（租户停用仅撤该租户会话、`switch_tenant` 保留绝对上限、邀请、LastManager 保护）、模拟登录双向失效与合并防环。
pub async fn case_16_tenancy_impersonation_and_merge_cycle(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (owner, _) = h
        .register_email("member", "owner@example.com", "Pass#202612", true)
        .await
        .expect("owner");
    let (member, _) = h
        .register_email("member", "teammate@example.com", "Pass#202612", true)
        .await
        .expect("member");
    let (admin, _) = h
        .register_email("admin", "ops@example.com", "Pass#202612", true)
        .await
        .expect("admin");

    assert!(
        h.tenancy
            .provision_tenant(
                "t_alpha",
                "member",
                "Alpha",
                owner.id,
                "owner",
                &AuditActorStamp::system(),
            )
            .await
            .expect("provision t1")
    );
    assert!(
        h.tenancy
            .provision_tenant(
                "t_beta",
                "member",
                "Beta",
                owner.id,
                "owner",
                &AuditActorStamp::system(),
            )
            .await
            .expect("provision t2")
    );
    let last_mgr = h
        .tenancy
        .remove_member("t_alpha", owner.id, &AuditActorStamp::system())
        .await;
    assert!(matches!(last_mgr, Err(IdentityError::LastManagerProtected)));

    let inv = h
        .tenancy
        .create_invitation(
            "t_alpha",
            IdentityType::Email,
            "teammate@example.com",
            "member",
            Duration::from_secs(3600),
            &AuditActorStamp::system(),
        )
        .await
        .expect("create invite");
    let joined = h
        .tenancy
        .accept_invitation(
            inv.raw_token.expose_secret(),
            member.id,
            &AuditActorStamp::system(),
        )
        .await
        .expect("accept invite");
    assert_eq!(joined.tenant_id, "t_alpha");

    let owner_sess = h
        .service
        .issue_session(
            &owner,
            IssueSessionOptions {
                tenant_id: Some("t_alpha".to_owned()),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("owner t1 session");
    h.tenancy
        .switch_tenant(owner_sess.session.id, owner.id, "t_beta")
        .await
        .expect("switch to t2");
    let after_switch = h
        .service
        .authenticate_session(
            owner_sess.raw_token.expose_secret(),
            Some("member"),
            None,
            None,
        )
        .await
        .expect("switched session valid");
    assert_eq!(after_switch.session.tenant_id.as_deref(), Some("t_beta"));
    assert_eq!(
        after_switch.session.absolute_expires_at, owner_sess.session.absolute_expires_at,
        "switch_tenant must preserve absolute_expires_at"
    );

    let member_t1_sess = h
        .service
        .issue_session(
            &member,
            IssueSessionOptions {
                tenant_id: Some("t_alpha".to_owned()),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("member t1 session");
    h.tenancy
        .set_tenant_status(
            "t_alpha",
            TenantStatus::Suspended,
            Some("compliance".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
        .expect("suspend t1");
    assert!(
        h.service
            .authenticate_session(
                member_t1_sess.raw_token.expose_secret(),
                Some("member"),
                None,
                None,
            )
            .await
            .is_err(),
        "suspended tenant session must be revoked"
    );
    assert!(
        h.service
            .authenticate_session(
                owner_sess.raw_token.expose_secret(),
                Some("member"),
                None,
                None,
            )
            .await
            .is_ok(),
        "session on active t2 must survive t1 suspension"
    );

    let imp_sess = h
        .service
        .issue_session(
            &member,
            IssueSessionOptions {
                impersonator_user_id: Some(admin.id),
                ..IssueSessionOptions::default()
            },
        )
        .await
        .expect("impersonation session");
    assert!(
        h.service
            .authenticate_session(
                imp_sess.raw_token.expose_secret(),
                Some("member"),
                None,
                None
            )
            .await
            .is_ok()
    );
    h.service
        .set_user_status(
            admin.id,
            UserStatus::Suspended,
            Some("ops_left".to_owned()),
            &AuditActorStamp::system(),
        )
        .await
        .expect("suspend impersonator");
    assert!(
        h.service
            .authenticate_session(
                imp_sess.raw_token.expose_secret(),
                Some("member"),
                None,
                None
            )
            .await
            .is_err(),
        "disabling impersonator must immediately invalidate impersonated session"
    );

    let (u_a, _) = h
        .register_email("member", "merge-a@example.com", "Pass#202612", true)
        .await
        .expect("u_a");
    let (u_b, _) = h
        .register_email("member", "merge-b@example.com", "Pass#202612", true)
        .await
        .expect("u_b");
    let self_merge = h
        .service
        .merge_users(
            u_a.id,
            u_a.id,
            "verified_phone",
            "self",
            &AuditActorStamp::system(),
        )
        .await;
    assert!(matches!(self_merge, Err(IdentityError::Conflict(_))));
    h.service
        .merge_users(
            u_a.id,
            u_b.id,
            "verified_phone",
            "dedup",
            &AuditActorStamp::system(),
        )
        .await
        .expect("merge A -> B");
    assert_eq!(
        h.service
            .resolve_canonical_user_id(u_a.id)
            .await
            .expect("resolve"),
        u_b.id
    );
    let reverse = h
        .service
        .merge_users(
            u_b.id,
            u_a.id,
            "verified_phone",
            "cycle",
            &AuditActorStamp::system(),
        )
        .await;
    assert!(matches!(reverse, Err(IdentityError::Conflict(_))));
}

#[tokio::test]
async fn memory_security_cases_15_to_16() {
    run_cases_15_to_16(|| Arc::new(MemoryIdentityStore::new())).await;
}
