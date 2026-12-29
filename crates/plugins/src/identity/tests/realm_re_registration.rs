//! Realm 级 `identity_rules.<type>.re_registration` 的回落顺序与生效路径。

use super::{TestIdentityHarness, default_test_config, shared_clock_guard};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::{IdentityConfig, ReRegistrationPolicy, ScopeRule};
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{IdentityType, User, UserKind};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::types::{DeleteAccountRequest, RegisterRequest, ReopenAccountRequest};
use std::sync::Arc;

fn override_realm_rule(
    cfg: &mut IdentityConfig,
    identity_type: &str,
    re_registration: Option<ReRegistrationPolicy>,
) {
    let mut rule = cfg.policy.identity_rules[identity_type].clone();
    rule.re_registration = re_registration;
    cfg.policy
        .realms
        .get_mut("member")
        .unwrap()
        .identity_rules
        .insert(identity_type.to_owned(), rule);
}

fn harness(cfg: IdentityConfig) -> TestIdentityHarness {
    TestIdentityHarness::with_store_and_config(Arc::new(MemoryIdentityStore::new()), cfg)
}

async fn register(
    h: &TestIdentityHarness,
    realm: &str,
    identity_type: IdentityType,
    identifier: &str,
) -> Result<User, IdentityError> {
    h.service
        .register(RegisterRequest {
            realm_id: realm.to_owned(),
            kind: UserKind::Member,
            identity_type,
            identifier: identifier.to_owned(),
            scope_override: None,
            password: None,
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
        .map(|(user, _)| user)
}

async fn register_then_erase(
    h: &TestIdentityHarness,
    identity_type: IdentityType,
    identifier: &str,
) {
    register_then_erase_in(h, "member", identity_type, identifier).await;
}

async fn register_then_erase_in(
    h: &TestIdentityHarness,
    realm: &str,
    identity_type: IdentityType,
    identifier: &str,
) {
    let user = register(h, realm, identity_type, identifier)
        .await
        .expect("register");
    h.service
        .delete_or_erase_account(DeleteAccountRequest {
            user_id: user.id,
            mode: None,
            reason: "member_request".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("erase");
}

#[tokio::test]
async fn realm_forbid_applies_to_accounts_erased_from_that_realm() {
    let _clock = shared_clock_guard().await;
    let mut cfg = default_test_config();
    cfg.policy.identity_rules.get_mut("email").unwrap().scope = ScopeRule::Global;
    override_realm_rule(&mut cfg, "email", Some(ReRegistrationPolicy::Forbid));
    let h = harness(cfg);
    register_then_erase(&h, IdentityType::Email, "gone@example.com").await;

    for realm in ["member", "partner"] {
        let retry = register(&h, realm, IdentityType::Email, "gone@example.com").await;
        assert!(
            matches!(retry, Err(IdentityError::IdentityRetired)),
            "{realm}: {retry:?}"
        );
    }
    let reopen = h
        .service
        .reopen_erased_account(ReopenAccountRequest {
            realm_id: "partner".to_owned(),
            identity_type: IdentityType::Email,
            identifier: "gone@example.com".to_owned(),
            scope_override: None,
            verified_source: "email_otp".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await;
    assert!(matches!(reopen, Err(IdentityError::IdentityRetired)));
}

/// 全局唯一的邮箱先在允许再注册的 member 删除，又在禁止的 partner 注册并删除：恢复不能绕过 partner 的禁止。
#[tokio::test]
async fn reopening_is_refused_when_any_erased_owner_forbids_it() {
    let _clock = shared_clock_guard().await;
    let mut cfg = default_test_config();
    cfg.policy.identity_rules.get_mut("email").unwrap().scope = ScopeRule::Global;
    let allow = ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 };
    override_realm_rule(&mut cfg, "email", Some(allow));
    let mut forbidding = cfg.policy.identity_rules["email"].clone();
    forbidding.re_registration = Some(ReRegistrationPolicy::Forbid);
    let partner = cfg.policy.realms.get_mut("partner").unwrap();
    partner
        .identity_rules
        .insert("email".to_owned(), forbidding);
    let h = harness(cfg);
    for realm in ["member", "partner"] {
        register_then_erase_in(&h, realm, IdentityType::Email, "twice@example.com").await;
    }

    let reopen = h
        .service
        .reopen_erased_account(ReopenAccountRequest {
            realm_id: "member".to_owned(),
            identity_type: IdentityType::Email,
            identifier: "twice@example.com".to_owned(),
            scope_override: None,
            verified_source: "email_otp".to_owned(),
            actor: AuditActorStamp::system(),
        })
        .await;
    assert!(
        matches!(reopen, Err(IdentityError::IdentityRetired)),
        "{reopen:?}"
    );
}

#[tokio::test]
async fn realm_allow_new_account_overrides_global_forbid() {
    let _clock = shared_clock_guard().await;
    let mut cfg = default_test_config();
    override_realm_rule(
        &mut cfg,
        "username",
        Some(ReRegistrationPolicy::AllowNewAccount { cooldown_days: 0 }),
    );
    let h = harness(cfg);
    register_then_erase(&h, IdentityType::Username, "reusable_name").await;

    register(&h, "member", IdentityType::Username, "reusable_name")
        .await
        .expect("realm rule releases the name");
}

#[tokio::test]
async fn realm_rule_without_re_registration_keeps_global_forbid() {
    let _clock = shared_clock_guard().await;
    let mut cfg = default_test_config();
    override_realm_rule(&mut cfg, "username", None);
    let h = harness(cfg);
    register_then_erase(&h, IdentityType::Username, "retired_name").await;

    let retry = register(&h, "member", IdentityType::Username, "retired_name").await;
    assert!(matches!(retry, Err(IdentityError::IdentityRetired)));
}
