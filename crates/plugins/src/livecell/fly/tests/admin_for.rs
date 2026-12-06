//! `FlyAccounts::admin_for(actor)` 与内置页面同一组上限：加入与改角色不能越过调用者自己的角色，普通成员什么都改不了，开通租户与其余成员关系以外的写入只给 `with_operators` 登记的运维；越权一律 403，什么都不写。没有 `with_roles` 登记时取不到它。

use super::commands::{booted, booted_with, scratch, PASSWORD};
use crate::auth::LoginStep;
use crate::livecell::{AppCtxLivecell, FlyAccounts, FlyActor};
use crate::seaorm::sea_orm::TransactionTrait;
use crate::seaorm::AppCtxDatabase;
use kxed_core::{SecretString, StatusCode};
use kxed_livecell::fly::account::{NewAccount, Operators, TenantRole, TenantRoles};
use kxed_livecell::Viewer;

struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("owner"),
        TenantRole::manager("admin"),
        TenantRole::new("member"),
    ];
}

fn account(username: &str) -> NewAccount<'_> {
    NewAccount {
        username,
        display_name: username,
        password: PASSWORD,
    }
}

#[tokio::test]
async fn an_actor_grants_no_more_than_their_own_role() {
    let directory = scratch();
    let registered = |plugin: crate::livecell::FlyDatabaseAccountPlugin| {
        let operators = Operators::in_tenant("ops", ["operator"]);
        plugin.with_roles::<Roles>().with_operators(operators)
    };
    let mut running = booted_with(&directory, registered).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    assert!(admin.create_tenant("ops", "Operations").await.unwrap());
    let alice = admin.create_user(account("alice")).await.unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    let carol = admin.create_user(account("carol")).await.unwrap();
    let dave = admin.create_user(account("dave")).await.unwrap();
    let olivia = admin.create_user(account("olivia")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "admin")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "member")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(olivia, "ops", "operator")
        .await
        .unwrap();
    let forbidden = |status: StatusCode| assert_eq!(status, StatusCode::FORBIDDEN);

    // 管理员 alice 能加入与自己同级及以下的角色，邀请 owner 越过了她的角色。
    let as_alice = accounts
        .admin_for(FlyActor::trusted_unchecked(alice))
        .unwrap();
    let above = as_alice.add_member_in_tenant(carol, "acme", "owner").await;
    forbidden(above.unwrap_err().status());
    assert_eq!(
        admin.find_role_in_tenant(carol, "acme").await.unwrap(),
        None
    );
    assert!(as_alice
        .add_member_in_tenant(carol, "acme", "admin")
        .await
        .unwrap());
    // 不在登记清单里的角色先按 422 拒绝，与成员页的顺序相同。
    let typo = as_alice
        .add_member_in_tenant(dave, "acme", "Owner")
        .await
        .unwrap_err();
    assert_eq!(typo.code(), Some("fly_invalid_role"));
    // 普通成员 bob 加不了人，也改不了别人。
    let as_bob = accounts
        .admin_for(FlyActor::trusted_unchecked(bob))
        .unwrap();
    let invited = as_bob.add_member_in_tenant(dave, "acme", "member").await;
    forbidden(invited.unwrap_err().status());
    let changed = as_bob
        .update_member_in_tenant(carol, "acme", "member")
        .await;
    forbidden(changed.unwrap_err().status());
    let removed = as_bob.remove_member_in_tenant(carol, "acme").await;
    forbidden(removed.unwrap_err().status());
    // 改角色在事务里判同一个上限：alice 不能把人升到 owner，也不能改自己；能把成员升到自己的角色。
    let promoted = as_alice.update_member_in_tenant(bob, "acme", "owner").await;
    forbidden(promoted.unwrap_err().status());
    let own = as_alice
        .update_member_in_tenant(alice, "acme", "member")
        .await;
    forbidden(own.unwrap_err().status());
    as_alice
        .update_member_in_tenant(bob, "acme", "admin")
        .await
        .unwrap();
    as_alice
        .remove_member_in_tenant(carol, "acme")
        .await
        .unwrap();
    assert_eq!(
        admin.find_role_in_tenant(carol, "acme").await.unwrap(),
        None
    );

    // 开通租户与用户管理页同一个开放范围：业务租户的管理员是 403，运维 olivia 能开通。
    let opened = as_alice.provision_tenant("initech", "Initech", dave, "owner");
    forbidden(opened.await.unwrap_err().status());
    assert!(admin.find_tenant("initech").await.unwrap().is_none());
    let as_olivia = accounts
        .admin_for(FlyActor::trusted_unchecked(olivia))
        .unwrap();
    let opened = as_olivia.provision_tenant("initech", "Initech", dave, "owner");
    assert!(opened.await.unwrap());

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 运维角色不在 `R` 里，租户管理员动不了它：运维租户里的租户管理员授予、降级或移出运维都是 403，什么都不写；运维自己能做这三件事。
#[tokio::test]
async fn only_an_operator_grants_or_revokes_an_operator_role() {
    let directory = scratch();
    let registered = |plugin: crate::livecell::FlyDatabaseAccountPlugin| {
        let operators = Operators::in_tenant("ops", ["operator"]);
        plugin.with_roles::<Roles>().with_operators(operators)
    };
    let mut running = booted_with(&directory, registered).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    assert!(admin.create_tenant("ops", "Operations").await.unwrap());
    let alice = admin.create_user(account("alice")).await.unwrap();
    let dave = admin.create_user(account("dave")).await.unwrap();
    let olivia = admin.create_user(account("olivia")).await.unwrap();
    let oscar = admin.create_user(account("oscar")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "ops", "owner")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(olivia, "ops", "operator")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(oscar, "ops", "operator")
        .await
        .unwrap();
    let forbidden = |status: StatusCode| assert_eq!(status, StatusCode::FORBIDDEN);
    let role = |user| admin.find_role_in_tenant(user, "ops");

    let as_alice = accounts
        .admin_for(FlyActor::trusted_unchecked(alice))
        .unwrap();
    let granted = as_alice.add_member_in_tenant(dave, "ops", "operator").await;
    forbidden(granted.unwrap_err().status());
    assert_eq!(role(dave).await.unwrap(), None);
    let demoted = as_alice
        .update_member_in_tenant(oscar, "ops", "member")
        .await;
    forbidden(demoted.unwrap_err().status());
    let promoted = as_alice
        .update_member_in_tenant(alice, "ops", "operator")
        .await;
    forbidden(promoted.unwrap_err().status());
    let removed = as_alice.remove_member_in_tenant(oscar, "ops").await;
    forbidden(removed.unwrap_err().status());
    assert_eq!(role(oscar).await.unwrap().as_deref(), Some("operator"));
    assert_eq!(role(alice).await.unwrap().as_deref(), Some("owner"));

    let as_olivia = accounts
        .admin_for(FlyActor::trusted_unchecked(olivia))
        .unwrap();
    assert!(as_olivia
        .add_member_in_tenant(dave, "ops", "operator")
        .await
        .unwrap());
    as_olivia
        .update_member_in_tenant(dave, "ops", "member")
        .await
        .unwrap();
    as_olivia
        .update_member_in_tenant(dave, "ops", "operator")
        .await
        .unwrap();
    as_olivia
        .remove_member_in_tenant(oscar, "ops")
        .await
        .unwrap();
    assert_eq!(role(dave).await.unwrap().as_deref(), Some("operator"));
    assert_eq!(role(oscar).await.unwrap(), None);

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 成员关系以外的写入与用户管理页同一个开放范围：业务租户的管理员开户、建租户、停用、改密码、删号与两步验证的写入都是 403 `fly_account_denied`，库里什么都不变，原密码照常登录；运维照常写入，`admin()` 不判定。
#[tokio::test]
async fn account_writes_need_an_operator() {
    let directory = scratch();
    let registered = |plugin: crate::livecell::FlyDatabaseAccountPlugin| {
        let operators = Operators::in_tenant("ops", ["operator"]);
        plugin.with_roles::<Roles>().with_operators(operators)
    };
    let mut running = booted_with(&directory, registered).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    assert!(admin.create_tenant("ops", "Operations").await.unwrap());
    let alice = admin.create_user(account("alice")).await.unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    let olivia = admin.create_user(account("olivia")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "owner")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "member")
        .await
        .unwrap();
    admin
        .add_member_in_tenant(olivia, "ops", "operator")
        .await
        .unwrap();
    let denied = |error: kxed_core::AppErr| {
        assert_eq!(error.status(), StatusCode::FORBIDDEN);
        assert_eq!(error.code(), Some("fly_account_denied"));
    };

    let as_alice = accounts
        .admin_for(FlyActor::trusted_unchecked(alice))
        .unwrap();
    denied(as_alice.create_user(account("erin")).await.unwrap_err());
    assert_eq!(admin.find_user_id("erin").await.unwrap(), None);
    denied(
        as_alice
            .create_tenant("initech", "Initech")
            .await
            .unwrap_err(),
    );
    assert!(admin.find_tenant("initech").await.unwrap().is_none());
    denied(as_alice.set_disabled(bob, true).await.unwrap_err());
    let password = SecretString::from("another long password");
    denied(as_alice.set_password(bob, password).await.unwrap_err());
    let ctx = running.app().clone();
    let two_factor = ctx.fly_two_factor().unwrap();
    let login = two_factor.login("bob", SecretString::from(PASSWORD), Some("acme"));
    assert!(matches!(login.await, Ok(LoginStep::Authenticated(_))));
    admin
        .import_totp(bob, b"kxed-fly-admin-bob-1")
        .await
        .unwrap();
    denied(as_alice.reset_totp(bob).await.unwrap_err());
    denied(
        as_alice
            .import_totp(alice, b"kxed-fly-admin-alice")
            .await
            .unwrap_err(),
    );
    denied(as_alice.rekey_totp().await.unwrap_err());
    denied(as_alice.delete_user(bob).await.unwrap_err());
    let db = ctx.db().unwrap();
    let txn = db.begin().await.unwrap();
    denied(as_alice.delete_user_within(&txn, bob).await.unwrap_err());
    txn.commit().await.unwrap();
    let bob_row = admin.find_by_id(bob).await.unwrap().unwrap();
    assert!(!bob_row.disabled && bob_row.totp_enabled);
    let alice_row = admin.find_by_id(alice).await.unwrap().unwrap();
    assert!(!alice_row.totp_enabled);

    let as_olivia = accounts
        .admin_for(FlyActor::trusted_unchecked(olivia))
        .unwrap();
    as_olivia.set_disabled(bob, true).await.unwrap();
    assert!(as_olivia.create_tenant("initech", "Initech").await.unwrap());
    as_olivia.delete_user(bob).await.unwrap();
    assert!(admin.find_by_id(bob).await.unwrap().is_none());

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 只登记 `with_roles` 而没有 `with_operators` 时谁都不是运维：租户的 owner 经 `admin_for` 开户也是 403，不退化成不判定，`with_manager_guard` 上自己挂的运维范围同样不放行成员写入。
#[tokio::test]
async fn account_writes_are_denied_without_registered_operators() {
    let directory = scratch();
    let registered =
        |plugin: crate::livecell::FlyDatabaseAccountPlugin| plugin.with_roles::<Roles>();
    let mut running = booted_with(&directory, registered).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let alice = admin.create_user(account("alice")).await.unwrap();
    admin
        .add_member_in_tenant(alice, "acme", "owner")
        .await
        .unwrap();
    let as_alice = accounts
        .admin_for(FlyActor::trusted_unchecked(alice))
        .unwrap();
    let error = as_alice.create_user(account("erin")).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::FORBIDDEN);
    assert_eq!(error.code(), Some("fly_account_denied"));
    assert_eq!(admin.find_user_id("erin").await.unwrap(), None);

    // 应用经 with_manager_guard 自己挂的运维范围不算数：未登记角色名恰好是 operator 的 alice 仍不是运维，改不了别人的角色。
    let raw = accounts.service().unwrap().admin_ref().unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    raw.add_member_in_tenant(alice, "ops", "operator")
        .await
        .unwrap();
    raw.add_member_in_tenant(bob, "ops", "member")
        .await
        .unwrap();
    let operators = Operators::in_tenant("ops", ["operator"]);
    let scoped = accounts.manager_guard().unwrap();
    let scoped = scoped.with_operators_in(Some(&operators), "ops");
    let as_alice = as_alice.with_manager_guard(scoped);
    let error = as_alice
        .update_member_in_tenant(bob, "ops", "admin")
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("fly_account_denied"));
    assert_eq!(
        admin
            .find_role_in_tenant(bob, "ops")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// `actor_of` 只认账户所属 guard 下的账户 id：匿名是 401，别的 guard 或不是账户 id 的 subject 是 403 `fly_account_denied`；
/// 取得的 id 交给 `admin_for`，越权的 403 文案说明权限不足，不叫人重新登录。
#[tokio::test]
async fn the_actor_comes_from_a_viewer_of_the_account_guard() {
    let directory = scratch();
    let registered =
        |plugin: crate::livecell::FlyDatabaseAccountPlugin| plugin.with_roles::<Roles>();
    let mut running = booted_with(&directory, registered).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let admin = accounts.admin().unwrap();
    let bob = admin.create_user(account("bob")).await.unwrap();
    let carol = admin.create_user(account("carol")).await.unwrap();
    admin
        .add_member_in_tenant(bob, "acme", "member")
        .await
        .unwrap();
    let guard = accounts.installed().unwrap().auth.guard().clone();
    let signed_in = |subject: &str| Viewer::authenticated(subject).with_guard(guard.as_str());

    let actor = accounts.actor_of(&signed_in(&bob.to_string())).await;
    let actor = actor.unwrap();
    assert_eq!(actor.id(), bob);
    let anonymous = accounts.actor_of(&Viewer::anonymous()).await.unwrap_err();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let elsewhere = Viewer::authenticated(bob.to_string()).with_guard("partner");
    for viewer in [elsewhere, signed_in("bob")] {
        let error = accounts.actor_of(&viewer).await.unwrap_err();
        assert_eq!(error.status(), StatusCode::FORBIDDEN);
        assert_eq!(error.code(), Some("fly_account_denied"));
    }
    let as_bob = accounts.admin_for(actor).unwrap();
    let error = as_bob
        .add_member_in_tenant(carol, "acme", "member")
        .await
        .unwrap_err();
    assert_eq!(error.code(), Some("fly_account_denied"));
    assert!(!error.to_string().contains("sign in"), "{error}");
    assert_eq!(
        admin.find_role_in_tenant(carol, "acme").await.unwrap(),
        None
    );

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 没有 `with_roles` 登记就没有可比的角色：`admin_for` 是 500 `fly_roles_not_registered`，不退化成不设上限。
#[tokio::test]
async fn admin_for_needs_registered_roles() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let unregistered = accounts
        .admin_for(FlyActor::trusted_unchecked(1))
        .err()
        .unwrap();
    assert_eq!(unregistered.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(unregistered.code(), Some("fly_roles_not_registered"));

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
