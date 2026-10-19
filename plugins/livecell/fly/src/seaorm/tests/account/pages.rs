//! 内置成员页与用户管理页经公开的 `ResourceContract` 方法驱动：成员页只看见 viewer 所在租户的成员，没有管理角色的成员与别的租户的管理员什么都拿不到，
//! 列表按账户 id 用游标翻页；用户管理页只对运维租户里的运维角色开放，调用者不能对自己停用、重置或删除。

use super::{fixture, source, Fixture, PASSWORD};
use crate::account::{
    AccountLogin, AccountsResource, MembersResource, Operators, SharedAccountService, TenantRole,
    TenantRoles,
};
use crate::{ActionTarget, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation};
use kxed_livecell_sdui::{cell_text, RecordPage, TableQuery, Viewer};
use sea_orm::DatabaseConnection;
use serde_json::{json, Value};
use std::sync::Arc;

pub(super) const GUARD: &str = "web";

/// 从高到低：`owner` 与 `admin` 管成员，`editor` 与 `member` 不管。
pub(super) struct Roles;

impl TenantRoles for Roles {
    const ROLES: &'static [TenantRole] = &[
        TenantRole::manager("owner"),
        TenantRole::manager("admin"),
        TenantRole::new("editor"),
        TenantRole::new("member"),
    ];
}

pub(super) fn member_of(id: i64, tenant: &str) -> Viewer {
    Fixture::viewer(id).with_guard(GUARD).with_tenant(tenant)
}

pub(super) fn members_page(shared: &SharedAccountService) -> MembersResource<Roles> {
    MembersResource::new(shared.clone(), GUARD)
}

pub(super) fn accounts_page(shared: &SharedAccountService) -> AccountsResource<Roles> {
    let operators = Operators {
        tenant: "acme",
        roles: &["admin"],
    };
    AccountsResource::new(shared.clone(), GUARD, operators)
}

pub(super) fn usernames(page: &RecordPage) -> Vec<String> {
    page.records()
        .iter()
        .map(|record| cell_text(record.value().get("username")))
        .collect()
}

pub(super) fn next(page: &RecordPage) -> Option<String> {
    page.cursors()
        .and_then(|cursors| cursors.next())
        .map(str::to_owned)
}

pub(super) fn first_page(per_page: u32) -> TableQuery {
    MembersResource::<Roles>::table_defaults().with_per_page(per_page)
}

pub(super) fn after(page: &RecordPage, per_page: u32) -> TableQuery {
    let mut query = first_page(per_page);
    query.set_cursor(next(page));
    query
}

pub(super) fn failure<T: std::fmt::Debug>(
    result: Result<T, ResourceError>,
) -> (ResourceErrorKind, Option<String>) {
    let error = result.unwrap_err();
    (error.kind(), error.field().map(str::to_owned))
}

pub(super) fn on(kind: ResourceErrorKind, field: &str) -> (ResourceErrorKind, Option<String>) {
    (kind, Some(field.to_owned()))
}

/// 用户管理页的敏感动作要调用者自己的密码。
pub(super) fn confirmed(mut data: Value) -> Value {
    data["current_password"] = json!(PASSWORD);
    data
}

pub(super) async fn members_page_is_scoped_to_the_viewer_tenant(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        dave,
        ..
    } = fixture(db).await;
    let accounts = Arc::new(accounts);
    let members = members_page(&SharedAccountService::new(accounts.clone()));
    let (admin, plain) = (member_of(alice, "acme"), member_of(bob, "acme"));
    let (outsider, globex) = (member_of(carol, "acme"), member_of(carol, "globex"));
    let (list, create) = (ResourceOperation::List, ResourceOperation::Create);

    let access = members.access(&admin, None).await.unwrap();
    assert!(access.allows(list) && access.allows(create));
    for viewer in [&plain, &outsider] {
        assert!(!members.access(viewer, None).await.unwrap().allows(list));
        let denied = members.list(viewer, &first_page(10)).await;
        assert_eq!(failure(denied).0, ResourceErrorKind::Denied);
    }
    let all = members.list(&admin, &first_page(10)).await.unwrap();
    assert_eq!(usernames(&all), ["alice", "bob", "dave"]);
    let you: Vec<bool> = all
        .records()
        .iter()
        .map(|row| row.value()["you"] == true)
        .collect();
    assert_eq!(you, [true, false, false]);
    let other = members.list(&globex, &first_page(10)).await.unwrap();
    assert_eq!(usernames(&other), ["carol"]);
    let hidden = members.access(&admin, Some(&carol)).await;
    assert_eq!(failure(hidden).0, ResourceErrorKind::NotFound);
    assert_eq!(
        failure(members.find(&admin, &carol).await).0,
        ResourceErrorKind::NotFound
    );
    let shown = members.find(&admin, &bob).await.unwrap();
    assert_eq!(
        (shown["role"].as_str(), shown["disabled"].as_bool()),
        (Some("member"), Some(false))
    );

    let first = members.list(&admin, &first_page(2)).await.unwrap();
    assert_eq!(usernames(&first), ["alice", "bob"]);
    let rest = members.list(&admin, &after(&first, 2)).await.unwrap();
    assert_eq!(usernames(&rest), ["dave"]);
    assert_eq!(next(&rest), None);

    let (own, bob_row, carol_row, dave_row) = (
        ActionTarget::Record(alice),
        ActionTarget::Record(bob),
        ActionTarget::Record(carol),
        ActionTarget::Record(dave),
    );
    assert!(!members
        .authorize_action(&admin, "change_role", Some(&alice))
        .await
        .unwrap());
    assert!(members
        .authorize_action(&admin, "change_role", Some(&bob))
        .await
        .unwrap());
    let role = json!({"role": "editor"});
    let refused = members
        .run_action(&plain, "change_role", &bob_row, &role)
        .await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);
    members
        .run_action(&admin, "change_role", &bob_row, &role)
        .await
        .unwrap();
    assert_eq!(
        accounts.role(bob, "acme").await.unwrap().as_deref(),
        Some("editor")
    );
    let removed = members
        .run_action(&admin, "remove", &own, &Value::Null)
        .await;
    assert_eq!(failure(removed).0, ResourceErrorKind::Denied);
    let removed = members
        .run_action(&admin, "remove", &carol_row, &Value::Null)
        .await;
    assert_eq!(failure(removed).0, ResourceErrorKind::NotFound);
    assert_eq!(
        accounts.role(carol, "globex").await.unwrap().as_deref(),
        Some("admin")
    );
    members
        .run_action(&admin, "remove", &dave_row, &Value::Null)
        .await
        .unwrap();
    let remaining = members.list(&admin, &first_page(10)).await.unwrap();
    assert_eq!(usernames(&remaining), ["alice", "bob"]);

    let joined = json!({"username": "Carol", "role": "member"});
    assert_eq!(members.create(&admin, &joined).await.unwrap(), carol);
    assert_eq!(
        accounts.role(carol, "acme").await.unwrap().as_deref(),
        Some("member")
    );
    let again = json!({"username": "carol", "role": "admin"});
    let again = members.create(&admin, &again).await;
    assert_eq!(failure(again), on(ResourceErrorKind::Conflict, "username"));
    assert_eq!(
        accounts.role(carol, "acme").await.unwrap().as_deref(),
        Some("member")
    );
    let unknown = json!({"username": "nobody", "role": "member"});
    let unknown = members.create(&admin, &unknown).await;
    assert_eq!(
        failure(unknown),
        on(ResourceErrorKind::NotFound, "username")
    );
}

pub(super) async fn accounts_page_is_for_operators_only(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        ..
    } = fixture(db).await;
    let shared = SharedAccountService::new(Arc::new(accounts));
    let pages = accounts_page(&shared);
    let operator = member_of(alice, "acme");
    let (list, create, delete) = (
        ResourceOperation::List,
        ResourceOperation::Create,
        ResourceOperation::Delete,
    );

    let access = pages.access(&operator, None).await.unwrap();
    assert!(access.allows(list) && access.allows(create));
    let others = [
        member_of(bob, "acme"),
        member_of(carol, "globex"),
        member_of(alice, "globex"),
    ];
    for viewer in &others {
        assert!(!pages.access(viewer, None).await.unwrap().allows(list));
        let listed = pages.list(viewer, &first_page(10)).await;
        assert_eq!(failure(listed).0, ResourceErrorKind::Denied);
    }

    let all = pages.list(&operator, &first_page(10)).await.unwrap();
    assert_eq!(usernames(&all), ["alice", "bob", "carol", "dave"]);
    let first = pages.list(&operator, &first_page(3)).await.unwrap();
    let rest = pages.list(&operator, &after(&first, 3)).await.unwrap();
    assert_eq!(usernames(&rest), ["dave"]);
    let searched = first_page(10).with_search(" DA");
    let searched = pages.list(&operator, &searched).await.unwrap();
    assert_eq!(usernames(&searched), ["dave"]);

    let own = pages.access(&operator, Some(&alice)).await.unwrap();
    assert!(own.allows(ResourceOperation::View) && !own.allows(delete));
    for action in ["disable", "reset_password", "delete"] {
        assert!(!pages
            .authorize_action(&operator, action, Some(&alice))
            .await
            .unwrap());
    }
    assert!(pages
        .authorize_action(&operator, "disable", Some(&bob))
        .await
        .unwrap());
    assert!(!pages
        .authorize_action(&operator, "enable", Some(&bob))
        .await
        .unwrap());
    let bob_row = ActionTarget::Record(bob);
    pages
        .run_action(&operator, "disable", &bob_row, &confirmed(json!({})))
        .await
        .unwrap();
    assert_eq!(pages.find(&operator, &bob).await.unwrap()["disabled"], true);
    assert!(pages
        .authorize_action(&operator, "enable", Some(&bob))
        .await
        .unwrap());
    pages
        .run_action(&operator, "enable", &bob_row, &Value::Null)
        .await
        .unwrap();
    let short = confirmed(json!({"password": "short"}));
    let short = pages
        .run_action(&operator, "reset_password", &bob_row, &short)
        .await;
    assert_eq!(failure(short), on(ResourceErrorKind::Invalid, "password"));
    let reset = confirmed(json!({"password": "a brand new password"}));
    pages
        .run_action(&operator, "reset_password", &bob_row, &reset)
        .await
        .unwrap();
    let login = shared.login("bob", "a brand new password", source(9)).await;
    assert!(matches!(login, Ok(AccountLogin::Authenticated(_))));

    let erin = json!({"username": "Erin", "display_name": "", "password": PASSWORD});
    let erin = pages.create(&operator, &erin).await.unwrap();
    let found = pages.find(&operator, &erin).await.unwrap();
    assert_eq!(found["username"], "erin");
    assert_eq!(found["display_name"], "Erin");
    let taken = json!({"username": "erin", "password": PASSWORD});
    let taken = pages.create(&operator, &taken).await;
    assert_eq!(failure(taken), on(ResourceErrorKind::Conflict, "username"));

    let own = pages
        .run_action(
            &operator,
            "delete",
            &ActionTarget::Record(alice),
            &confirmed(json!({})),
        )
        .await;
    assert_eq!(failure(own).0, ResourceErrorKind::Denied);
    let carol_row = ActionTarget::Record(carol);
    pages
        .run_action(&operator, "delete", &carol_row, &confirmed(json!({})))
        .await
        .unwrap();
    assert_eq!(
        failure(pages.find(&operator, &carol).await).0,
        ResourceErrorKind::NotFound
    );
}
