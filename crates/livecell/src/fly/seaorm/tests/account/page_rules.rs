//! 两页的规则：角色只能从声明的清单里选、不能授予高于自己的角色，最后一个管理员不会被降级或移出，错误落在对应的字段上，敏感动作要调用者自己的密码，别的 guard 的同号 viewer 什么都拿不到。

use super::pages::{
    confirmed, failure, first_page, grant_role, member_of, members_page, next, on, operator,
    usernames, users_page, Roles,
};
use super::{fixture, Fixture, PASSWORD, REFERENCES_TABLE};
use crate::fly::account::{
    AccountError, AccountService, ManagerGuard, SharedAccountService, TenantRoles,
};
use crate::fly::seaorm::account::tables::user;
use crate::fly::seaorm::account::MAX_CHALLENGE_FAILURES;
use crate::fly::{ActionTarget, ResourceContract, ResourceErrorKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, EntityTrait};
use serde_json::json;
use std::sync::Arc;

pub(super) async fn roles_come_from_the_declared_list_and_stop_at_the_callers_own(
    db: &DatabaseConnection,
) {
    let Fixture {
        accounts,
        alice,
        bob,
        dave,
        ..
    } = fixture(db).await;
    let accounts = Arc::new(accounts);
    let members = members_page(&SharedAccountService::new(accounts.clone()));
    let admin = member_of(alice, "acme");
    let bob_row = ActionTarget::Record(bob);

    for (role, key) in [("Admin", "role"), ("owner", "role")] {
        let refused = members
            .run_action(&admin, "change_role", &bob_row, &json!({ "role": role }))
            .await;
        assert_eq!(
            failure(refused),
            on(ResourceErrorKind::Invalid, key),
            "{role}"
        );
    }
    let created = members
        .create(&admin, &json!({"username": "carol", "role": "owner"}))
        .await;
    assert_eq!(failure(created), on(ResourceErrorKind::Invalid, "role"));
    assert_eq!(
        accounts
            .find_role_in_tenant(bob, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );

    // 管理员之间可以互相调整，但不能动比自己高的人；租户里只剩一个管理员时，降级与移出都被拒绝。
    members
        .run_action(&admin, "change_role", &bob_row, &json!({"role": "admin"}))
        .await
        .unwrap();
    let bob_admin = member_of(bob, "acme");
    let alice_row = ActionTarget::Record(alice);
    grant_role(&accounts, alice, "acme", "owner").await;
    assert!(!members
        .authorize_action(&bob_admin, "remove", Some(&alice))
        .await
        .unwrap());
    let refused = members
        .run_action(&bob_admin, "remove", &alice_row, &json!({}))
        .await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);
    grant_role(&accounts, alice, "acme", "admin").await;
    members
        .run_action(
            &bob_admin,
            "change_role",
            &alice_row,
            &json!({"role": "member"}),
        )
        .await
        .unwrap();
    let last = members
        .run_action(&admin, "remove", &bob_row, &json!({}))
        .await;
    assert_eq!(failure(last).0, ResourceErrorKind::Denied);
    grant_role(&accounts, dave, "acme", "admin").await;
    let dave_admin = member_of(dave, "acme");
    let managers = Roles::managers();
    let guard = ManagerGuard::keep(&managers).unwrap();
    let changed = accounts.remove_member_in_tenant(bob, "acme", guard).await;
    assert_eq!(changed, Ok(()));
    let last = accounts
        .update_member_in_tenant(dave, "acme", "member", guard)
        .await;
    assert_eq!(last, Err(AccountError::LastManager));
    assert_eq!(
        accounts
            .find_role_in_tenant(dave, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("admin")
    );
    let dave_row = ActionTarget::Record(dave);
    let refused = members
        .run_action(&dave_admin, "remove", &dave_row, &json!({}))
        .await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);
}

/// 被降级的管理员下一次写入就被拒，不等近期读数过期；别的 guard 下同一个账户 id 是另一个人。
pub(super) async fn a_demoted_or_foreign_caller_is_refused(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        ..
    } = fixture(db).await;
    let accounts = Arc::new(accounts);
    let shared = SharedAccountService::new(accounts.clone());
    let members = members_page(&shared);
    let admin = member_of(alice, "acme");
    let bob_row = ActionTarget::Record(bob);
    assert!(members
        .access(&admin, None)
        .await
        .unwrap()
        .allows(crate::fly::ResourceOperation::List));
    grant_role(&accounts, alice, "acme", "member").await;
    let refused = members
        .run_action(&admin, "change_role", &bob_row, &json!({"role": "editor"}))
        .await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);
    grant_role(&accounts, alice, "acme", "admin").await;

    let foreign = Fixture::viewer(alice)
        .with_guard("admin")
        .with_tenant("acme");
    for page_access in [
        members.access(&foreign, None).await.unwrap(),
        users_page(&shared).access(&foreign, None).await.unwrap(),
    ] {
        assert!(!page_access.allows(crate::fly::ResourceOperation::List));
    }
    let listed = members.list(&foreign, &first_page(10)).await;
    assert_eq!(failure(listed).0, ResourceErrorKind::Denied);
}

/// 停用、清除两步验证与删除都先核对调用者自己的密码，错误落在密码字段上；外键引用的账户什么都不删。
pub(super) async fn sensitive_actions_confirm_the_callers_password(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        dave,
        ..
    } = fixture(db).await;
    let operator = operator(&accounts, alice).await;
    let accounts = Arc::new(accounts);
    let pages = users_page(&SharedAccountService::new(accounts.clone()));
    let (bob_row, dave_row) = (ActionTarget::Record(bob), ActionTarget::Record(dave));

    for data in [json!({}), json!({"current_password": "not my password"})] {
        let refused = pages
            .run_action(&operator, "disable", &bob_row, &data)
            .await;
        assert_eq!(
            failure(refused),
            on(ResourceErrorKind::Invalid, "current_password")
        );
    }
    assert!(!accounts.find_by_id(bob).await.unwrap().unwrap().disabled);

    assert!(!pages
        .authorize_action(&operator, "reset_two_factor", Some(&bob))
        .await
        .unwrap());
    assert!(pages
        .authorize_action(&operator, "reset_two_factor", Some(&dave))
        .await
        .unwrap());
    pages
        .run_action(
            &operator,
            "reset_two_factor",
            &dave_row,
            &confirmed(json!({})),
        )
        .await
        .unwrap();
    assert!(
        !accounts
            .find_by_id(dave)
            .await
            .unwrap()
            .unwrap()
            .totp_enabled
    );

    let table = REFERENCES_TABLE;
    let create = format!("CREATE TABLE {table} (id BIGINT NOT NULL PRIMARY KEY, user_id BIGINT NOT NULL, FOREIGN KEY (user_id) REFERENCES fly_users (id))");
    db.execute_unprepared(&create).await.unwrap();
    let insert = format!("INSERT INTO {table} (id, user_id) VALUES (1, {bob})");
    db.execute_unprepared(&insert).await.unwrap();
    let kept = pages
        .run_action(&operator, "delete", &bob_row, &confirmed(json!({})))
        .await;
    assert_eq!(failure(kept).0, ResourceErrorKind::Conflict);
    assert!(accounts.find_by_id(bob).await.unwrap().is_some());
    db.execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}

/// 弹窗里的密码确认与改密共用失败计数：连错到上限之后页面给出限流，不落在密码字段上，这时改密同样被拒，正确的密码也不放行。
pub(super) async fn wrong_confirmations_share_the_password_quota(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        ..
    } = fixture(db).await;
    let operator = operator(&accounts, alice).await;
    let accounts = Arc::new(accounts);
    let pages = users_page(&SharedAccountService::new(accounts.clone()));
    let bob_row = ActionTarget::Record(bob);
    let wrong = json!({"current_password": "not my password"});
    for _ in 0..MAX_CHALLENGE_FAILURES {
        let refused = pages
            .run_action(&operator, "disable", &bob_row, &wrong)
            .await;
        assert_eq!(
            failure(refused),
            on(ResourceErrorKind::Invalid, "current_password")
        );
    }
    for data in [wrong, confirmed(json!({}))] {
        let limited = pages
            .run_action(&operator, "disable", &bob_row, &data)
            .await;
        assert_eq!(failure(limited), (ResourceErrorKind::Failed, None));
    }
    let changed = accounts
        .change_password(&operator, PASSWORD, "another long password")
        .await;
    assert_eq!(changed, Err(AccountError::RateLimited));
    assert!(!accounts.find_by_id(bob).await.unwrap().unwrap().disabled);
}

/// 开通租户已拆至独立 `TenantsResource`：`Tenancy::Multi` 建出新租户并把已有账户设为第一个管理员，`Tenancy::Single` 彻底隐藏并拒绝；`UsersResource` 不再暴露 `provision_tenant`。
pub(super) async fn operators_provision_a_tenant_with_its_first_manager(db: &DatabaseConnection) {
    use crate::fly::account::{Operators, Tenancy, TenantsResource};
    use crate::fly::ResourceOperation;
    use crate::sdui::TableQuery;
    let Fixture {
        accounts,
        alice,
        bob,
        ..
    } = fixture(db).await;
    let operator = operator(&accounts, alice).await;
    let accounts = Arc::new(accounts);
    let shared = SharedAccountService::new(accounts.clone());
    let users = users_page(&shared);
    assert!(!users
        .authorize_action(&operator, "provision_tenant", None)
        .await
        .unwrap());

    let tenants =
        TenantsResource::<Roles>::new(shared, "web", Operators::in_tenant("ops", ["operator"]))
            .unwrap();
    let access = tenants.access(&operator, None).await.unwrap();
    assert!(access.allows(ResourceOperation::List));
    assert!(access.allows(ResourceOperation::Create));
    let provision =
        |id: &str, username: &str| json!({"id": id, "name": "Initech", "username": username});
    let cases = [
        (
            provision("acme", "bob"),
            on(ResourceErrorKind::Conflict, "id"),
        ),
        (
            provision("a/b", "bob"),
            on(ResourceErrorKind::Invalid, "id"),
        ),
        (
            provision("initech", "nobody"),
            on(ResourceErrorKind::NotFound, "username"),
        ),
    ];
    for (data, expected) in cases {
        let refused = tenants.create(&operator, &data).await;
        assert_eq!(failure(refused), expected, "{data}");
    }
    let created_id = tenants
        .create(&operator, &provision("initech", "Bob"))
        .await
        .unwrap();
    assert_eq!(created_id, "initech");
    assert_eq!(
        accounts.find_tenant("initech").await.unwrap().unwrap().name,
        "Initech"
    );
    assert_eq!(
        accounts
            .find_role_in_tenant(bob, "initech")
            .await
            .unwrap()
            .as_deref(),
        Some("owner")
    );
    let found = tenants
        .find(&operator, &"initech".to_owned())
        .await
        .unwrap();
    assert_eq!(found["name"], "Initech");
    let listed = tenants.list(&operator, &TableQuery::new()).await.unwrap();
    assert!(listed.records().iter().any(|r| r.key() == "initech"));

    let plain = member_of(bob, "acme");
    let refused = tenants.create(&plain, &provision("umbrella", "bob")).await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);

    // Tenancy::Single 时完全隐藏且服务端拒绝全部操作。
    let single = tenants.clone().tenancy(Tenancy::Single);
    let single_access = single.access(&operator, None).await.unwrap();
    assert!(!single_access.allows(ResourceOperation::List));
    assert!(!single_access.allows(ResourceOperation::Create));
    let blocked = single.create(&operator, &provision("blocked", "bob")).await;
    assert_eq!(failure(blocked).0, ResourceErrorKind::Denied);
    assert!(accounts.find_tenant("blocked").await.unwrap().is_none());
}

/// 没有账户行的成员行不占一页的名额：先 LIMIT 再过滤时第二页取不到 dave。
pub(super) async fn members_without_an_account_row_do_not_hide_later_pages(
    db: &DatabaseConnection,
) {
    let Fixture {
        accounts,
        alice,
        bob,
        ..
    } = fixture(db).await;
    user::Entity::delete_by_id(bob).exec(db).await.unwrap();
    let members = members_page(&SharedAccountService::new(Arc::new(accounts)));
    let admin = member_of(alice, "acme");
    let first = members.list(&admin, &first_page(1)).await.unwrap();
    assert_eq!(usernames(&first), ["alice"]);
    assert!(next(&first).is_some());
    let rest = members
        .list(&admin, &super::pages::after(&first, 1))
        .await
        .unwrap();
    assert_eq!(usernames(&rest), ["dave"]);
}
