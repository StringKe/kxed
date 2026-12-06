//! 内置用户管理页经公开的 `ResourceContract` 方法驱动：只对运维租户里的运维角色开放，调用者不能对自己停用、重置或删除，搜索时按用户名翻页，删除后撤销被删账户的认证记录；运维角色为空或与 `TenantRoles` 里的角色同名时页面建不出来。

use super::pages::{
    after, confirmed, failure, first_page, member_of, next, on, operator, usernames,
    users_page_recording, Roles, GUARD,
};
use super::{fixture, source, Fixture, PASSWORD};
use crate::fly::account::{
    AccountLogin, Operators, OperatorsError, SharedAccountService, UsersResource,
};
use crate::fly::{ActionTarget, ResourceContract, ResourceErrorKind, ResourceOperation};
use sea_orm::DatabaseConnection;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

pub(super) async fn users_page_is_for_operators_only(db: &DatabaseConnection) {
    let Fixture {
        accounts,
        alice,
        bob,
        carol,
        ..
    } = fixture(db).await;
    let operator = operator(&accounts, alice).await;
    let shared = SharedAccountService::new(Arc::new(accounts));
    // 同名时任何业务租户的管理员都能在成员页授予运维角色，为空时页面对谁都隐藏。
    let built = |tenant: &str, roles: &[&str]| {
        let operators = Operators::in_tenant(tenant, roles.iter().copied());
        UsersResource::<Roles>::new(shared.clone(), GUARD, operators, |_| async {}).err()
    };
    assert_eq!(built("ops", &[]), Some(OperatorsError::NoRoles));
    let admin = Some(OperatorsError::TenantRole("admin".to_owned()));
    assert_eq!(built("ops", &["operator", "admin"]), admin);
    let invalid = Some(OperatorsError::InvalidName("a/b".to_owned()));
    assert_eq!(built("a/b", &["operator"]), invalid);
    assert_eq!(built("ops", &["operator"]), None);

    let revoked = Arc::new(Mutex::new(Vec::new()));
    let pages = users_page_recording(&shared, revoked.clone());
    let (list, create, delete) = (
        ResourceOperation::List,
        ResourceOperation::Create,
        ResourceOperation::Delete,
    );

    let access = pages.access(&operator, None).await.unwrap();
    assert!(access.allows(list) && access.allows(create));
    // 业务租户的管理员不是运维，同一个人在运维租户之外也不是。
    let others = [
        member_of(bob, "acme"),
        member_of(carol, "globex"),
        member_of(alice, "acme"),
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
    // 搜索时按用户名翻页，游标是上一页最后一个用户名。
    let ernie = json!({"username": "ernie", "password": PASSWORD});
    pages.create(&operator, &ernie).await.unwrap();
    let mut query = first_page(1).with_search("er");
    let first = pages.list(&operator, &query).await.unwrap();
    assert_eq!(usernames(&first), ["erin"]);
    assert_eq!(next(&first).as_deref(), Some("erin"));
    query.set_cursor(next(&first));
    let rest = pages.list(&operator, &query).await.unwrap();
    assert_eq!(usernames(&rest), ["ernie"]);
    assert_eq!(next(&rest), None);

    let own = pages
        .run_action(
            &operator,
            "delete",
            &ActionTarget::Record(alice),
            &confirmed(json!({})),
        )
        .await;
    assert_eq!(failure(own).0, ResourceErrorKind::Denied);
    assert!(revoked.lock().unwrap().is_empty());
    let carol_row = ActionTarget::Record(carol);
    pages
        .run_action(&operator, "delete", &carol_row, &confirmed(json!({})))
        .await
        .unwrap();
    assert_eq!(
        failure(pages.find(&operator, &carol).await).0,
        ResourceErrorKind::NotFound
    );
    assert_eq!(*revoked.lock().unwrap(), [carol]);
}
