//! 内置账户资源（用户、租户、成员）的表头排序能力、默认排序、正反切换与多页翻页回归测试。

use super::pages::{
    failure, member_with_auth, members_page, operator, usernames, users_page,
    TestAccountAuthorizer, GUARD,
};
use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::{
    MembersResource, NewAccount, SharedAccountService, TenantsResource, UsersResource,
};
use crate::fly::{ResourceContract, ResourceErrorKind};
use crate::sdui::table::{MemoryRecords, TableState};
use crate::sdui::{TableQuery, TableSort};
use sea_orm::DatabaseConnection;
use std::sync::Arc;

/// 验证三大内置账户资源的默认排序、表头 `.sortable()` 能力、正反切换与多页游标翻页。
pub(super) async fn account_resources_sort_and_paginate(db: &DatabaseConnection) {
    assert_eq!(
        UsersResource::table_defaults().sort(),
        Some(&TableSort::descending("id"))
    );
    assert_eq!(
        TenantsResource::table_defaults().sort(),
        Some(&TableSort::ascending("id"))
    );
    assert_eq!(
        MembersResource::table_defaults().sort(),
        Some(&TableSort::descending("id"))
    );

    let state = TableState::new("account-sort-cap", MemoryRecords::new([]));
    let user_caps = UsersResource::table(&state).capabilities();
    assert_eq!(
        user_caps.sortable_columns().collect::<Vec<_>>(),
        vec!["id", "username"]
    );
    let tenant_caps = TenantsResource::table(&state).capabilities();
    assert_eq!(
        tenant_caps.sortable_columns().collect::<Vec<_>>(),
        vec!["id", "name"]
    );
    let member_caps = MembersResource::table(&state).capabilities();
    assert_eq!(
        member_caps.sortable_columns().collect::<Vec<_>>(),
        vec!["id", "role", "username"]
    );

    let Fixture {
        accounts, alice, ..
    } = fixture(db).await;
    accounts.create_tenant("zeta", "Beta Org").await.unwrap();
    accounts.create_tenant("beta", "Beta Org").await.unwrap();
    let alfred = accounts
        .create_user(NewAccount {
            username: "alfred",
            display_name: "Alfred",
            password: PASSWORD,
        })
        .await
        .unwrap();
    accounts
        .add_member_in_tenant(alfred, "acme", "editor")
        .await
        .unwrap();

    let op = operator(&accounts, alice).await;
    let shared = SharedAccountService::new(Arc::new(accounts));
    let op = op.with_authorizer(TestAccountAuthorizer::shared(&shared));
    let acme_admin = member_with_auth(&shared, alice, "acme");

    // 1. UsersResource：切换 username DESC 并分页。
    let users = users_page(&shared);
    let mut user_query = UsersResource::table_defaults()
        .with_per_page(2)
        .with_sort(TableSort::descending("username"));
    let mut user_names = Vec::new();
    for page_no in 1.. {
        user_query.set_page(page_no);
        let page = users.list(&op, &user_query).await.unwrap();
        user_names.extend(usernames(&page));
        if page.records().len() < 2 {
            break;
        }
    }
    assert_eq!(user_names, ["dave", "carol", "bob", "alice", "alfred"]);
    let bad_user = users
        .list(
            &op,
            &TableQuery::new()
                .cursor_pagination()
                .with_sort(TableSort::ascending("display_name")),
        )
        .await;
    assert_eq!(failure(bad_user).0, ResourceErrorKind::Invalid);

    // 2. TenantsResource：切换 name DESC（同名 Beta Org 按 id DESC）并分页。
    let tenants = TenantsResource::new(shared.clone(), GUARD);
    let mut tenant_query = TenantsResource::table_defaults()
        .with_per_page(2)
        .with_sort(TableSort::descending("name"));
    let mut tenant_ids = Vec::new();
    for page_no in 1.. {
        tenant_query.set_page(page_no);
        let page = tenants.list(&op, &tenant_query).await.unwrap();
        tenant_ids.extend(page.records().iter().map(|r| r.key().to_owned()));
        if page.records().len() < 2 {
            break;
        }
    }
    assert_eq!(tenant_ids, ["globex", "zeta", "beta", "acme"]);
    let bad_tenant = tenants
        .list(
            &op,
            &TableQuery::new()
                .cursor_pagination()
                .with_sort(TableSort::ascending("unknown")),
        )
        .await;
    assert_eq!(failure(bad_tenant).0, ResourceErrorKind::Invalid);

    // 3. MembersResource：切换 role DESC 与 username ASC 并分页。
    let members = members_page(&shared);
    let mut member_query = MembersResource::table_defaults()
        .with_per_page(2)
        .with_sort(TableSort::descending("role"));
    let mut role_order = Vec::new();
    for page_no in 1.. {
        member_query.set_page(page_no);
        let page = members.list(&acme_admin, &member_query).await.unwrap();
        role_order.extend(usernames(&page));
        if page.records().len() < 2 {
            break;
        }
    }
    assert_eq!(role_order, ["dave", "bob", "alfred", "alice"]);

    let mut by_name = MembersResource::table_defaults()
        .with_per_page(2)
        .with_sort(TableSort::ascending("username"));
    let mut name_order = Vec::new();
    for page_no in 1.. {
        by_name.set_page(page_no);
        let page = members.list(&acme_admin, &by_name).await.unwrap();
        name_order.extend(usernames(&page));
        if page.records().len() < 2 {
            break;
        }
    }
    assert_eq!(name_order, ["alfred", "alice", "bob", "dave"]);
    let bad_member = members
        .list(
            &acme_admin,
            &TableQuery::new()
                .cursor_pagination()
                .with_sort(TableSort::ascending("disabled")),
        )
        .await;
    assert_eq!(failure(bad_member).0, ResourceErrorKind::Invalid);
}
