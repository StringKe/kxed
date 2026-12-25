//! 缺口 3 回归：按 Realm 策略已启用标识解析（含工号、确定顺序、禁用隔离、防枚举与故障 503）。

use super::faulty_store::FaultyFindStore;
use super::{PASSWORD, seed_staff, staff_config, test_keyring};
use crate::identity::compat::AuditActorStamp;
use crate::identity::config::{IdentityConfig, IdentityRule, RealmConfig, ScopeRule};
use crate::identity::model::{IdentityType, UserStatus};
use crate::identity::service::{IdentityHandle, IdentityService};
use crate::identity::store::MemoryIdentityStore;
use crate::identity::types::BindIdentityRequest;
use kxed_livecell::fly::account::{AccountError, AccountLogin, AccountService};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[tokio::test]
async fn gap3_fly_login_resolves_enabled_employee_no_and_prevents_enumeration() {
    let store = Arc::new(MemoryIdentityStore::new());
    let handle = IdentityHandle::new(
        IdentityService::new(store, staff_config(true), test_keyring()).unwrap(),
    );
    let user = seed_staff(&handle, "emp_alice", false).await;
    handle
        .bind_identity(BindIdentityRequest {
            user_id: user.id,
            identity_type: IdentityType::EmployeeNo,
            identifier: "10086".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("hr".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await
        .unwrap();

    let fly = crate::identity::FlyIdentityAdapter::new(handle).with_realm("staff");
    let ok = fly.login("10086", PASSWORD, None).await;
    assert!(
        matches!(ok, Ok(AccountLogin::Authenticated(ref p)) if p.subject == user.id.to_string()),
        "enabled employee_no must login via Fly login box, got: {ok:?}"
    );
    assert_eq!(
        fly.login("99999", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        fly.login("!!!invalid!!!", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        fly.login("10086", "WrongPassword#999", None).await,
        Err(AccountError::InvalidCredentials)
    );
}

#[tokio::test]
async fn gap3_realm_scoped_rules_deterministic_order_and_anti_enumeration() {
    let mut cfg = IdentityConfig {
        default_realm: "staff".to_owned(),
        ..IdentityConfig::default()
    };
    let mut staff_realm = RealmConfig::new("staff");
    staff_realm.identity_rules.insert(
        "employee_no".to_owned(),
        IdentityRule::employee_no_default(),
    );
    staff_realm.identity_rules.insert(
        "telegram".to_owned(),
        IdentityRule {
            enabled: true,
            scope: ScopeRule::ByRealm,
            single_active_per_user: true,
            require_verify_on_signup: false,
            auto_link_verified_oauth_email: false,
            re_registration: None,
        },
    );
    // 显式指定优先按 telegram 解析，再按 employee_no 解析（两者对纯数字均合法）。
    staff_realm.login_identifiers = vec![
        IdentityType::Telegram,
        IdentityType::EmployeeNo,
        IdentityType::Username,
    ];
    cfg.policy.realms.insert("staff".to_owned(), staff_realm);
    cfg.policy
        .realms
        .insert("customer".to_owned(), RealmConfig::new("customer"));

    let store = Arc::new(MemoryIdentityStore::new());
    let handle =
        IdentityHandle::new(IdentityService::new(store.clone(), cfg, test_keyring()).unwrap());
    let actor = AuditActorStamp::system();

    let u_tg = seed_staff(&handle, "tg_first", false).await;
    let u_emp = seed_staff(&handle, "emp_second", false).await;
    handle
        .bind_identity(BindIdentityRequest {
            user_id: u_tg.id,
            identity_type: IdentityType::Telegram,
            identifier: "888001".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("seed".to_owned()),
            set_primary: false,
            actor: actor.clone(),
        })
        .await
        .unwrap();
    handle
        .bind_identity(BindIdentityRequest {
            user_id: u_emp.id,
            identity_type: IdentityType::EmployeeNo,
            identifier: "888001".to_owned(),
            scope_override: None,
            verified: true,
            verified_source: Some("hr".to_owned()),
            set_primary: false,
            actor: actor.clone(),
        })
        .await
        .unwrap();

    // staff 优先命中 telegram 绑定的 u_tg；customer 未启用两类标识，返回 InvalidCredentials。
    let staff_fly = crate::identity::FlyIdentityAdapter::new(handle.clone()).with_realm("staff");
    let customer_fly =
        crate::identity::FlyIdentityAdapter::new(handle.clone()).with_realm("customer");
    assert!(matches!(
        staff_fly.login("888001", PASSWORD, None).await,
        Ok(AccountLogin::Authenticated(p)) if p.subject == u_tg.id.to_string()
    ));
    assert_eq!(
        customer_fly.login("888001", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );

    handle
        .set_user_status(u_tg.id, UserStatus::Suspended, None, &actor)
        .await
        .unwrap();
    assert_eq!(
        staff_fly.login("888001", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );
    assert_eq!(
        staff_fly.login("bad!!format", PASSWORD, None).await,
        Err(AccountError::InvalidCredentials)
    );

    // 存储故障须向上返回 Unavailable，不被吞成 InvalidCredentials。
    let faulty_store = FaultyFindStore {
        inner: store,
        fail: Arc::new(AtomicBool::new(true)),
    };
    let faulty_handle = IdentityHandle::new(
        IdentityService::new(
            Arc::new(faulty_store),
            IdentityConfig::default(),
            test_keyring(),
        )
        .unwrap(),
    );
    let faulty_fly = crate::identity::FlyIdentityAdapter::new(faulty_handle);
    assert_eq!(
        faulty_fly.login("emp_second", PASSWORD, None).await,
        Err(AccountError::Unavailable)
    );
}
