//! 租户切换、成员资格判定与移出成员后的会话失效。

use super::{fixture, source, Fixture, PASSWORD};
use crate::fly::account::{
    AccountAdmin, AccountError, AccountLogin, AccountService, AccountTenant, MemberRecord,
};
use sea_orm::DatabaseConnection;

#[cfg(feature = "fly-sqlite")]
#[tokio::test]
async fn membership_notifications_match_committed_changes_and_remaining_roles() {
    use crate::fly::account::{MembershipChange, MembershipSyncHook};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Changes(Mutex<Vec<MembershipChange>>);
    impl MembershipSyncHook for Changes {
        fn on_change<'a>(&'a self, change: MembershipChange) -> crate::ComponentFuture<'a, ()> {
            self.0.lock().unwrap().push(change);
            Box::pin(async {})
        }
    }

    let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
    let fixture = fixture(&db).await;
    let user_id = fixture.bob;
    let changes = Arc::new(Changes::default());
    let accounts = fixture.accounts.with_membership_hook(changes.clone());
    for (before, after) in [("member", "editor"), ("editor", "member")] {
        let tenant = "globex";
        for added in [true, false] {
            assert_eq!(
                accounts
                    .add_member_in_tenant(user_id, tenant, before)
                    .await
                    .unwrap(),
                added
            );
        }
        accounts
            .update_member_in_tenant(user_id, tenant, after)
            .await
            .unwrap();
        accounts
            .remove_member_in_tenant(user_id, tenant)
            .await
            .unwrap();
        assert_eq!(
            accounts.find_role_in_tenant(user_id, tenant).await.unwrap(),
            None
        );
        let events = std::mem::take(&mut *changes.0.lock().unwrap());
        assert_eq!(
            events,
            [
                MembershipChange::Added {
                    user_id,
                    tenant_id: tenant.into(),
                    role: before.into()
                },
                MembershipChange::Updated {
                    user_id,
                    tenant_id: tenant.into(),
                    previous_role: before.into(),
                    role: after.into(),
                    previous_role_still_held: before == "member"
                },
                MembershipChange::Removed {
                    user_id,
                    tenant_id: tenant.into(),
                    previous_role: after.into(),
                    previous_role_still_held: after == "member"
                },
            ]
        );
    }
}

/// 带上限的成员租户按 id 顺序截取，搜索按 id 或名称不区分大小写筛选；`find_member_tenant` 核对成员资格，管理面同名的 `find_tenant(id)` 只看租户是否存在。
pub(super) async fn capped_memberships(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    for (id, name) in [
        ("t1", "Northwind"),
        ("t2", "Contoso"),
        ("t3", "Northwind Labs"),
    ] {
        accounts.create_tenant(id, name).await.unwrap();
        accounts
            .add_member_in_tenant(fixture.carol, id, "member")
            .await
            .unwrap();
    }
    let carol = Fixture::viewer(fixture.carol);
    let ids = |tenants: Vec<AccountTenant>| -> Vec<String> {
        tenants.into_iter().map(|tenant| tenant.id).collect()
    };
    let all = ids(accounts.tenants(&carol).await.unwrap());
    assert_eq!(all, ["globex", "t1", "t2", "t3"]);
    let first = ids(accounts.tenants_capped(&carol, None, 2).await.unwrap());
    assert_eq!(first, all[..2]);
    let found = accounts.tenants_capped(&carol, Some("NORTHWIND"), 10);
    assert_eq!(ids(found.await.unwrap()), ["t1", "t3"]);
    let found = accounts.tenants_capped(&carol, Some("north"), 1);
    assert_eq!(ids(found.await.unwrap()), ["t1"]);
    // 搜索先于上限执行：命中的是按 id 排在上限之外的租户，也只回上限个。
    let found = accounts.tenants_capped(&carol, Some("LABS"), 1);
    assert_eq!(ids(found.await.unwrap()), ["t3"]);
    for literal in ["%", "_", "!"] {
        let found = accounts.tenants_capped(&carol, Some(literal), 10);
        assert!(found.await.unwrap().is_empty(), "{literal}");
    }
    // SQLite 的 LOWER 只转 ASCII：照名称原样输入的非 ASCII 大写名称，所有后端都搜得到。
    for (id, name) in [("t4", "Ärzte"), ("t5", "Москва")] {
        accounts.create_tenant(id, name).await.unwrap();
        accounts
            .add_member_in_tenant(fixture.carol, id, "member")
            .await
            .unwrap();
    }
    for (term, expected) in [("Ärzte", "t4"), ("Москва", "t5")] {
        let found = accounts.tenants_capped(&carol, Some(term), 10);
        assert_eq!(ids(found.await.unwrap()), [expected], "{term}");
    }

    let member = accounts.find_member_tenant(&carol, "t2").await.unwrap();
    assert_eq!(member.map(|tenant| tenant.name).as_deref(), Some("Contoso"));
    assert_eq!(
        accounts.find_member_tenant(&carol, "acme").await.unwrap(),
        None
    );
    let exists = AccountAdmin::find_tenant(accounts, "acme").await.unwrap();
    assert_eq!(exists.map(|tenant| tenant.id).as_deref(), Some("acme"));
}

pub(super) async fn memberships(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let carol = Fixture::viewer(fixture.carol);
    assert_eq!(
        accounts.select_tenant(&carol, "acme").await.unwrap_err(),
        AccountError::NotMember
    );
    accounts.select_tenant(&carol, "globex").await.unwrap();
    let tenants = accounts.tenants(&carol).await.unwrap();
    assert_eq!(
        tenants
            .iter()
            .map(|tenant| (tenant.id.as_str(), tenant.name.as_str()))
            .collect::<Vec<_>>(),
        [("globex", "Globex Inc")]
    );
    assert!(!accounts
        .allows("admin", &carol.clone().with_tenant("acme"), "/t/acme")
        .await
        .unwrap());
    assert!(accounts
        .allows("admin", &carol.clone().with_tenant("globex"), "/t/globex")
        .await
        .unwrap());
    assert!(!accounts
        .allows("admin", &Fixture::viewer(fixture.bob), "/t/acme")
        .await
        .unwrap());
    assert_eq!(
        accounts
            .find_role_in_tenant(fixture.alice, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );

    let AccountLogin::Authenticated(principal) =
        accounts.login("carol", PASSWORD, source(1)).await.unwrap()
    else {
        panic!("carol has no two-factor secret");
    };
    let session = carol.with_tenant("globex");
    assert!(accounts
        .is_session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    let removed = accounts.remove_member_in_tenant(fixture.carol, "globex");
    assert_eq!(removed.await, Ok(()));
    assert!(!accounts
        .is_session_valid(&session, &principal.security_stamp)
        .await
        .unwrap());
    assert!(accounts
        .tenants(&Fixture::viewer(fixture.carol))
        .await
        .unwrap()
        .is_empty());
}

/// 成员列表只含这个租户的成员，带各自的角色，按账户 id 翻页；别的租户的成员与不存在的租户都不出现。
pub(super) async fn members_are_listed_per_tenant(db: &DatabaseConnection) {
    let fixture = fixture(db).await;
    let accounts = &fixture.accounts;
    let listed = |members: Vec<MemberRecord>| -> Vec<(i64, String)> {
        members
            .into_iter()
            .map(|member| (member.account.id, member.role))
            .collect()
    };
    let acme = accounts
        .list_members_in_tenant("acme", None, 10)
        .await
        .unwrap();
    assert_eq!(
        listed(acme),
        [
            (fixture.alice, "admin".to_owned()),
            (fixture.bob, "member".to_owned()),
            (fixture.dave, "member".to_owned()),
        ]
    );
    let globex = accounts
        .list_members_in_tenant("globex", None, 10)
        .await
        .unwrap();
    assert_eq!(listed(globex), [(fixture.carol, "admin".to_owned())]);
    assert!(accounts
        .list_members_in_tenant("initech", None, 10)
        .await
        .unwrap()
        .is_empty());

    let first = accounts
        .list_members_in_tenant("acme", None, 2)
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].account.identifier, "alice");
    let rest = accounts.list_members_in_tenant("acme", Some(fixture.bob), 2);
    assert_eq!(
        listed(rest.await.unwrap()),
        [(fixture.dave, "member".to_owned())]
    );

    let removed = accounts.remove_member_in_tenant(fixture.bob, "acme");
    assert_eq!(removed.await, Ok(()));
    accounts.set_disabled(fixture.dave, true).await.unwrap();
    let after = accounts
        .list_members_in_tenant("acme", None, 10)
        .await
        .unwrap();
    assert_eq!(
        listed(after.clone()),
        [
            (fixture.alice, "admin".to_owned()),
            (fixture.dave, "member".to_owned())
        ]
    );
    assert!(after[1].account.disabled);
}
