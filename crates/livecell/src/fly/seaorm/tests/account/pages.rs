//! 内置成员页经公开的 `ResourceContract` 方法驱动：只看见 viewer 所在租户的成员，没有管理角色的成员与别的租户的管理员什么都拿不到，列表按账户 id 用游标翻页；两页用例共用的角色、viewer 与页面构造也在这里。

use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::{
    ManagerGuard, MembersResource, Operators, SharedAccountService, TenantRole, TenantRoles,
    UsersResource,
};
use crate::fly::seaorm::account::SeaOrmAccountService;
use crate::fly::{
    ActionTarget, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{cell_text, RecordPage, TableQuery, Viewer};
use sea_orm::DatabaseConnection;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub(super) const GUARD: &str = "web";
const OPERATIONS: &str = "ops";
const OPERATOR: &str = "operator";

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

/// 用户管理页对运维租户 `ops` 里的 `operator` 开放；删除后撤销的账户 id 记进 `revoked`。
pub(super) fn users_page_recording(
    shared: &SharedAccountService,
    revoked: Arc<Mutex<Vec<i64>>>,
) -> UsersResource<Roles> {
    let operators = Operators::in_tenant(OPERATIONS, [OPERATOR]);
    let revoke = move |user| {
        revoked.lock().unwrap().push(user);
        std::future::ready(())
    };
    UsersResource::new(shared.clone(), GUARD, operators, revoke).unwrap()
}

pub(super) fn users_page(shared: &SharedAccountService) -> UsersResource<Roles> {
    users_page_recording(shared, Arc::default())
}

/// 只用于布置测试数据：不经页面、不保留管理员，直接改成 `role`。
pub(super) async fn grant_role(
    accounts: &SeaOrmAccountService,
    user: i64,
    tenant: &str,
    role: &str,
) {
    let changed = accounts.update_member_in_tenant(user, tenant, role, ManagerGuard::ALLOW_NONE);
    assert_eq!(changed.await, Ok(()));
}

/// 把账户加进运维租户当运维，返回它在运维租户里的 viewer。
pub(super) async fn operator(accounts: &SeaOrmAccountService, id: i64) -> Viewer {
    accounts
        .add_member_in_tenant(id, OPERATIONS, OPERATOR)
        .await
        .unwrap();
    member_of(id, OPERATIONS)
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
        accounts
            .find_role_in_tenant(bob, "acme")
            .await
            .unwrap()
            .as_deref(),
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
        accounts
            .find_role_in_tenant(carol, "globex")
            .await
            .unwrap()
            .as_deref(),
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
        accounts
            .find_role_in_tenant(carol, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );
    let again = json!({"username": "carol", "role": "admin"});
    let again = members.create(&admin, &again).await;
    assert_eq!(failure(again), on(ResourceErrorKind::Conflict, "username"));
    assert_eq!(
        accounts
            .find_role_in_tenant(carol, "acme")
            .await
            .unwrap()
            .as_deref(),
        Some("member")
    );
    let unknown = json!({"username": "nobody", "role": "member"});
    let unknown = members.create(&admin, &unknown).await;
    assert_eq!(
        failure(unknown),
        on(ResourceErrorKind::NotFound, "username")
    );
}

/// 运维租户里的租户管理员动不了运维：运维角色不在 `R` 里，成员页与事务里的守卫对不在 `R` 里的角色一律不放行，改角色、移出与授予都被拒，运维照旧。
pub(super) async fn operators_are_not_managed_from_the_members_page(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        dave,
        ..
    } = fixture(db).await;
    let accounts = Arc::new(accounts);
    let shared = SharedAccountService::new(accounts.clone());
    let members = members_page(&shared);
    operator(&accounts, bob).await;
    accounts
        .add_member_in_tenant(alice, OPERATIONS, "owner")
        .await
        .unwrap();
    let owner = member_of(alice, OPERATIONS);
    let bob_row = ActionTarget::Record(bob);
    let managed = members.authorize_action(&owner, "change_role", Some(&bob));
    assert!(!managed.await.unwrap());
    let demoted = json!({"role": "member"});
    let refused = members
        .run_action(&owner, "change_role", &bob_row, &demoted)
        .await;
    assert_eq!(failure(refused).0, ResourceErrorKind::Denied);
    let refused = members.run_action(&owner, "remove", &bob_row, &Value::Null);
    assert_eq!(failure(refused.await).0, ResourceErrorKind::Denied);
    let granted = json!({"username": "carol", "role": OPERATOR});
    let granted = members.create(&owner, &granted).await;
    assert_eq!(failure(granted), on(ResourceErrorKind::Invalid, "role"));
    // 清单外的角色同样不归租户管理员管，只能经运维命令或运维改走。
    assert!(accounts
        .add_member_in_tenant(dave, OPERATIONS, "auditor")
        .await
        .unwrap());
    let legacy = members.authorize_action(&owner, "remove", Some(&dave));
    assert!(!legacy.await.unwrap());
    let dave_row = ActionTarget::Record(dave);
    let refused = members.run_action(&owner, "remove", &dave_row, &Value::Null);
    assert_eq!(failure(refused.await).0, ResourceErrorKind::Denied);
    let role = |user| accounts.find_role_in_tenant(user, OPERATIONS);
    assert_eq!(role(bob).await.unwrap().as_deref(), Some(OPERATOR));
    assert_eq!(role(carol).await.unwrap(), None);
    assert_eq!(role(dave).await.unwrap().as_deref(), Some("auditor"));
}
