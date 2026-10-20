//! `FlyAccounts::admin_for(actor)` 与内置页面同一组上限：加入与改角色不能越过调用者自己的角色，普通成员什么都改不了，
//! 开通租户只给 `with_operators` 登记的运维；越权一律 403，什么都不写。没有 `with_roles` 登记时取不到它。

use super::commands::{booted, booted_with, scratch, PASSWORD};
use crate::FlyAccounts;
use kxed_core::StatusCode;
use kxed_livecell_fly::account::{NewAccount, Operators, TenantRole, TenantRoles};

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
    let registered = |plugin: crate::FlyDatabaseAccountPlugin| {
        let operators = Operators::new("ops", ["operator"]);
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
    admin.add_member(alice, "acme", "admin").await.unwrap();
    admin.add_member(bob, "acme", "member").await.unwrap();
    admin.add_member(olivia, "ops", "operator").await.unwrap();
    let forbidden = |status: StatusCode| assert_eq!(status, StatusCode::FORBIDDEN);

    // 管理员 alice 能加入与自己同级及以下的角色，邀请 owner 越过了她的角色。
    let as_alice = accounts.admin_for(alice).unwrap();
    let above = as_alice.add_member(carol, "acme", "owner").await;
    forbidden(above.unwrap_err().status());
    assert_eq!(admin.find_role(carol, "acme").await.unwrap(), None);
    assert!(as_alice.add_member(carol, "acme", "admin").await.unwrap());
    // 不在登记清单里的角色先按 422 拒绝，与成员页的顺序相同。
    let typo = as_alice
        .add_member(dave, "acme", "Owner")
        .await
        .unwrap_err();
    assert_eq!(typo.code(), Some("fly_invalid_role"));
    // 普通成员 bob 加不了人，也改不了别人。
    let as_bob = accounts.admin_for(bob).unwrap();
    let invited = as_bob.add_member(dave, "acme", "member").await;
    forbidden(invited.unwrap_err().status());
    let changed = as_bob.update_member(carol, "acme", "member").await;
    forbidden(changed.unwrap_err().status());
    let removed = as_bob.remove_member(carol, "acme").await;
    forbidden(removed.unwrap_err().status());
    // 改角色在事务里判同一个上限：alice 不能把人升到 owner，也不能改自己；能把成员升到自己的角色。
    let promoted = as_alice.update_member(bob, "acme", "owner").await;
    forbidden(promoted.unwrap_err().status());
    let own = as_alice.update_member(alice, "acme", "member").await;
    forbidden(own.unwrap_err().status());
    as_alice.update_member(bob, "acme", "admin").await.unwrap();
    as_alice.remove_member(carol, "acme").await.unwrap();
    assert_eq!(admin.find_role(carol, "acme").await.unwrap(), None);

    // 开通租户与用户管理页同一个开放范围：业务租户的管理员是 403，运维 olivia 能开通。
    let opened = as_alice.provision_tenant("initech", "Initech", dave, "owner");
    forbidden(opened.await.unwrap_err().status());
    assert!(admin.find_tenant("initech").await.unwrap().is_none());
    let as_olivia = accounts.admin_for(olivia).unwrap();
    let opened = as_olivia.provision_tenant("initech", "Initech", dave, "owner");
    assert!(opened.await.unwrap());

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}

/// 没有 `with_roles` 登记就没有可比的角色：`admin_for` 是 500 `fly_roles_not_registered`，不退化成不设上限。
#[tokio::test]
async fn admin_for_needs_registered_roles() {
    let directory = scratch();
    let mut running = booted(&directory).await;
    let accounts = running.require_state::<FlyAccounts>().unwrap();
    let unregistered = accounts.admin_for(1).err().unwrap();
    assert_eq!(unregistered.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(unregistered.code(), Some("fly_roles_not_registered"));

    running.shutdown().await.unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
