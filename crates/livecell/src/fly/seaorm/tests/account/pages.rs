//! 内置成员页经公开的 `ResourceContract` 方法驱动：只看见 viewer 所在租户的成员，没有管理角色的成员与别的租户的管理员什么都拿不到，列表按账户 id 用游标翻页；两页用例共用的角色、viewer 与页面构造也在这里。

use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::{MembersResource, SharedAccountService, UsersResource};
use crate::fly::seaorm::account::SeaOrmAccountService;
use crate::fly::{
    ActionTarget, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use crate::sdui::{cell_text, RecordPage, TableQuery, Viewer};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use sea_orm::DatabaseConnection;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub(super) const GUARD: &str = "web";
const OPERATIONS: &str = "ops";
const OPERATOR: &str = "operator";

/// 供账户页测试使用的 `kxed_core::auth::Authorizer` 替身：
/// 依据当前数据库中的成员角色执行判定。
pub(super) struct TestAccountAuthorizer {
    service: SharedAccountService,
}

impl TestAccountAuthorizer {
    pub(super) fn shared(service: &SharedAccountService) -> Arc<dyn Authorizer> {
        Arc::new(Self {
            service: service.clone(),
        })
    }
}

impl Authorizer for TestAccountAuthorizer {
    fn inspect<'a>(
        &'a self,
        req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let Ok(user_id) = req.principal.id().parse::<i64>() else {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ));
            };
            let Some(tenant) = req.context.tenant.as_deref() else {
                return Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ));
            };
            let Some(admin) = self.service.admin_ref() else {
                return Err(AuthzError::Unavailable("missing admin".to_owned()));
            };
            let role = admin
                .find_role_in_tenant(user_id, tenant)
                .await
                .map_err(|e| AuthzError::Unavailable(format!("{e:?}")))?;
            let allowed = match req.action.as_str() {
                "Account::Action::ManageUsers" | "Account::Action::ManageTenants" => {
                    tenant == OPERATIONS && role.as_deref() == Some(OPERATOR)
                }
                "Account::Action::ManageMembers" => {
                    matches!(role.as_deref(), Some("owner" | "admin"))
                }
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(
                    vec!["test-account-allow".to_owned()],
                    1,
                ))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

pub(super) fn member_of(id: i64, tenant: &str) -> Viewer {
    Fixture::viewer(id).with_guard(GUARD).with_tenant(tenant)
}

pub(super) fn member_with_auth(shared: &SharedAccountService, id: i64, tenant: &str) -> Viewer {
    member_of(id, tenant).with_authorizer(TestAccountAuthorizer::shared(shared))
}

pub(super) fn members_page(shared: &SharedAccountService) -> MembersResource {
    MembersResource::new(shared.clone(), GUARD)
}

/// 用户管理页；删除后撤销的账户 id 记进 `revoked`。
pub(super) fn users_page_recording(
    shared: &SharedAccountService,
    revoked: Arc<Mutex<Vec<i64>>>,
) -> UsersResource {
    let revoke = move |user| {
        revoked.lock().unwrap().push(user);
        std::future::ready(())
    };
    UsersResource::new(shared.clone(), GUARD, revoke)
}

pub(super) fn users_page(shared: &SharedAccountService) -> UsersResource {
    users_page_recording(shared, Arc::default())
}

/// 只用于布置测试数据：直接改成 `role`。
pub(super) async fn grant_role(
    accounts: &SeaOrmAccountService,
    user: i64,
    tenant: &str,
    role: &str,
) {
    let changed = accounts.update_member_in_tenant(user, tenant, role);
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
    MembersResource::table_defaults().with_per_page(per_page)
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
    let shared = SharedAccountService::new(accounts.clone());
    let members = members_page(&shared);
    let (admin, plain) = (
        member_with_auth(&shared, alice, "acme"),
        member_with_auth(&shared, bob, "acme"),
    );
    let (outsider, globex) = (
        member_with_auth(&shared, carol, "acme"),
        member_with_auth(&shared, carol, "globex"),
    );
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
