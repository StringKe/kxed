//! 安全与并发回归矩阵（用例 1~4）：并发注册、归一与大小写隔离、跨作用域唯一性、多标识共享凭据与零机密 DTO。

use super::{default_test_config, TestIdentityHarness};
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{CredentialType, IdentityType, UserKind, UserStatus};
use crate::identity::store::{MemoryIdentityStore, SharedIdentityStore, UserSortBy};
use crate::identity::types::{
    BindIdentityRequest, IssueSessionOptions, LoginOutcome, PasswordLoginRequest, RegisterRequest,
};
use kxed_core::SecretString;
use std::sync::Arc;

/// 批量运行用例 1~4。
pub async fn run_cases_01_to_04<F>(make_store: F)
where
    F: Fn() -> SharedIdentityStore,
{
    case_01_concurrent_duplicate_registration(make_store()).await;
    case_02_normalization_and_case_sensitivity(make_store()).await;
    case_03_cross_scope_isolation_and_global_username(make_store()).await;
    case_04_credential_sharing_and_zero_secret_dto(make_store()).await;
}

/// 用例 1：16 并发 `Barrier` 对齐同邮箱注册，底层唯一索引与单事务确保仅 1 笔成功且库内严格只产出 1 个 `user_id`（0 孤儿行）。
pub async fn case_01_concurrent_duplicate_registration(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let barrier = Arc::new(tokio::sync::Barrier::new(16));
    let mut handles = Vec::new();
    for _ in 0..16 {
        let svc = h.service.clone();
        let gate = barrier.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            svc.register(RegisterRequest {
                realm_id: "member".to_owned(),
                kind: UserKind::Member,
                identity_type: IdentityType::Email,
                identifier: "RaceUser@Example.COM".to_owned(),
                scope_override: None,
                password: None,
                display_name: None,
                preferred_locale: None,
                timezone: None,
                verified: true,
                verified_source: Some("email".to_owned()),
                is_must_rotate_password: false,
                risk: RiskCtx::default(),
                actor: AuditActorStamp::system(),
            })
            .await
        }));
    }
    let mut ok_count = 0usize;
    let mut conflict_count = 0usize;
    for jh in handles {
        match jh.await.expect("join") {
            Ok(_) => ok_count += 1,
            Err(IdentityError::IdentityAlreadyBound) | Err(IdentityError::Conflict(_)) => {
                conflict_count += 1;
            }
            Err(other) => panic!("expected 409 conflict, got {other:?}"),
        }
    }
    assert_eq!(ok_count, 1, "exactly one concurrent registration must win");
    assert_eq!(conflict_count, 15, "remaining 15 must return clean 409");
    assert_eq!(
        h.store
            .count_users_by_status("member", UserStatus::Active)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        h.store
            .count_users_by_status("member", UserStatus::Deleted)
            .await
            .unwrap(),
        0,
        "atomic transaction must leave zero orphan deleted user rows"
    );
    let page = h
        .store
        .list_users(Some("member"), None, UserSortBy::IdAsc, 0, 100)
        .await
        .unwrap();
    assert_eq!(page.total, 1, "exactly 1 user_id must exist in store");
}

/// 用例 2：格式/大小写等价冲突（手机号/用户名归一）与 OAuth `sub` 大小写敏感隔离。
pub async fn case_02_normalization_and_case_sensitivity(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    h.register_phone("member", "+91 98765-43210", None, "StrongPass#2026")
        .await
        .expect("first phone");
    let dup_phone = h
        .register_phone("member", "+919876543210", None, "StrongPass#2026")
        .await;
    assert!(matches!(
        dup_phone,
        Err(IdentityError::IdentityAlreadyBound)
    ));

    let (u1, _) = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "AdminUser".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("StrongPass#2026".to_owned())),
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
        .expect("first username");
    assert!(u1.id > 0);
    let dup_user = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "adminuser".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("StrongPass#2026".to_owned())),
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
    assert!(matches!(dup_user, Err(IdentityError::IdentityAlreadyBound)));

    let (oa1, _) = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Google,
            identifier: "SubCaseAbC".to_owned(),
            scope_override: None,
            password: None,
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("google".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("oauth sub AbC");
    let (oa2, _) = h
        .service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Google,
            identifier: "subcaseabc".to_owned(),
            scope_override: None,
            password: None,
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("google".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("oauth sub abc must be distinct");
    assert_ne!(oa1.id, oa2.id);
}

/// 用例 3：跨作用域隔离（`region:in` 与 `region:br` 同号并存）与全局唯一用户名跨 Realm 互斥。
pub async fn case_03_cross_scope_isolation_and_global_username(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (in_u, _) = h
        .register_phone("member", "+919999000111", Some("region:in"), "Pass#123456")
        .await
        .expect("in scope");
    let (br_u, _) = h
        .register_phone("member", "+919999000111", Some("region:br"), "Pass#123456")
        .await
        .expect("br scope");
    assert_ne!(in_u.id, br_u.id);

    h.service
        .register(RegisterRequest {
            realm_id: "member".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: "global_uniq_1".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("Pass#123456".to_owned())),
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
        .expect("global username in member");
    let cross_realm = h
        .service
        .register(RegisterRequest {
            realm_id: "admin".to_owned(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: "GLOBAL_UNIQ_1".to_owned(),
            scope_override: None,
            password: Some(SecretString::from("Pass#123456".to_owned())),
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
    assert!(matches!(
        cross_realm,
        Err(IdentityError::IdentityAlreadyBound)
    ));
}

/// 用例 4：同主体手机+邮箱共用 1 条密码凭据；公开视图 DTO 与隐私快照零机密字段泄露。
pub async fn case_04_credential_sharing_and_zero_secret_dto(store: SharedIdentityStore) {
    let h = TestIdentityHarness::with_store_and_config(store, default_test_config());
    let (user, _) = h
        .register_email("member", "dual@example.com", "SharedSecret#99", true)
        .await
        .expect("register email");
    h.service
        .bind_identity(BindIdentityRequest {
            user_id: user.id,
            identity_type: IdentityType::Phone,
            identifier: "+8613800138000".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("sms".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .expect("bind phone");

    let by_phone = h
        .service
        .login_with_password(PasswordLoginRequest {
            realm_id: "member".to_owned(),
            identity_type: IdentityType::Phone,
            identifier: "+8613800138000".to_owned(),
            scope_override: None,
            password: SecretString::from("SharedSecret#99".to_owned()),
            session: IssueSessionOptions::default(),
            risk: RiskCtx::default(),
        })
        .await
        .expect("login via bound phone with shared password");
    assert!(matches!(by_phone, LoginOutcome::Authenticated(_)));

    let creds = h
        .store
        .list_credentials_by_user(user.id, Some(CredentialType::Password), None)
        .await
        .expect("list password creds");
    assert_eq!(creds.len(), 1);
    assert!(creds[0].lookup_hash.is_none());

    let snap = h
        .service
        .export_user_snapshot(user.id)
        .await
        .expect("export snapshot");
    let json_text = serde_json::to_string(&snap).expect("serialize snapshot");
    for forbidden in [
        "secret_hash",
        "secret_enc",
        "token_hash",
        "security_stamp",
        "$argon2",
    ] {
        assert!(
            !json_text.contains(forbidden),
            "public snapshot leaked forbidden secret token: {forbidden}"
        );
    }
}

#[tokio::test]
async fn memory_security_cases_01_to_04() {
    run_cases_01_to_04(|| Arc::new(MemoryIdentityStore::new())).await;
}
