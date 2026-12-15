//! 内置用户管理页经公开的 `ResourceContract` 方法驱动：只对运维租户里的运维角色开放，调用者不能对自己停用、重置或删除，搜索时按用户名翻页，删除后撤销被删账户的认证记录；运维角色为空或与 `TenantRoles` 里的角色同名时页面建不出来。

use super::pages::{
    after, confirmed, failure, first_page, member_with_auth, next, on, operator, usernames,
    users_page_recording, TestAccountAuthorizer,
};
use super::{fixture, source, Fixture, PASSWORD};
use crate::fly::account::{AccountLogin, SharedAccountService};
use crate::fly::{ActionTarget, ResourceContract, ResourceErrorKind, ResourceOperation};
use crate::sdui::TableSort;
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
    let operator = operator.with_authorizer(TestAccountAuthorizer::shared(&shared));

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
        member_with_auth(&shared, bob, "acme"),
        member_with_auth(&shared, carol, "globex"),
        member_with_auth(&shared, alice, "acme"),
        member_with_auth(&shared, alice, "globex"),
    ];
    for viewer in &others {
        assert!(!pages.access(viewer, None).await.unwrap().allows(list));
        let listed = pages.list(viewer, &first_page(10)).await;
        assert_eq!(failure(listed).0, ResourceErrorKind::Denied);
    }

    let all = pages.list(&operator, &first_page(10)).await.unwrap();
    assert_eq!(usernames(&all), ["dave", "carol", "bob", "alice"]);
    let first = pages.list(&operator, &first_page(3)).await.unwrap();
    assert_eq!(usernames(&first), ["dave", "carol", "bob"]);
    let rest = pages.list(&operator, &after(&first, 3)).await.unwrap();
    assert_eq!(usernames(&rest), ["alice"]);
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
    assert_eq!(found["id"], erin.to_string());
    assert_eq!(found["username"], "erin");
    assert_eq!(found["display_name"], "Erin");
    let taken = json!({"username": "erin", "password": PASSWORD});
    let taken = pages.create(&operator, &taken).await;
    assert_eq!(failure(taken), on(ResourceErrorKind::Conflict, "username"));
    // 默认按 id 倒序翻页，显式切到用户名升序时游标是上一页最后一个用户名。
    let ernie = json!({"username": "ernie", "password": PASSWORD});
    pages.create(&operator, &ernie).await.unwrap();
    let mut default_search = first_page(1).with_search("er");
    let first_by_id = pages.list(&operator, &default_search).await.unwrap();
    assert_eq!(usernames(&first_by_id), ["ernie"]);
    default_search.set_cursor(next(&first_by_id));
    let rest_by_id = pages.list(&operator, &default_search).await.unwrap();
    assert_eq!(usernames(&rest_by_id), ["erin"]);
    assert_eq!(next(&rest_by_id), None);

    let mut query = first_page(1)
        .with_search("er")
        .with_sort(TableSort::ascending("username"));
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
