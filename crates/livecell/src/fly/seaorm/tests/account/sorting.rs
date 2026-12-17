//! 账户管理面 SQL 排序、游标多页翻页与页码分页回归测试：覆盖 `AccountAdminRef` 透传与 `SeaOrmAccountService` 索引排序。

use super::{fixture, Fixture, PASSWORD};
use crate::fly::account::{
    AccountAdminRef, AccountError, MemberListSort, NewAccount, SharedAccountService,
    TenantListSort, UserListSort,
};
use sea_orm::DatabaseConnection;

async fn collect_users(
    admin: AccountAdminRef<'_>,
    sort: UserListSort,
    page_size: u64,
) -> Vec<String> {
    let mut after: Option<String> = None;
    let mut names = Vec::new();
    loop {
        let mut rows = admin
            .list_users_sorted(sort, after.as_deref(), page_size + 1)
            .await
            .unwrap();
        let more = rows.len() > page_size as usize;
        rows.truncate(page_size as usize);
        after = rows.last().filter(|_| more).map(|row| sort.cursor_for(row));
        names.extend(rows.into_iter().map(|row| row.identifier));
        if after.is_none() {
            break;
        }
    }
    names
}

async fn collect_prefix_users(
    admin: AccountAdminRef<'_>,
    prefix: &str,
    sort: UserListSort,
    page_size: u64,
) -> Vec<String> {
    let mut after: Option<String> = None;
    let mut names = Vec::new();
    loop {
        let mut rows = admin
            .list_users_by_prefix_sorted(prefix, sort, after.as_deref(), page_size + 1)
            .await
            .unwrap();
        let more = rows.len() > page_size as usize;
        rows.truncate(page_size as usize);
        after = rows.last().filter(|_| more).map(|row| sort.cursor_for(row));
        names.extend(rows.into_iter().map(|row| row.identifier));
        if after.is_none() {
            break;
        }
    }
    names
}

async fn collect_tenants(
    admin: AccountAdminRef<'_>,
    sort: TenantListSort,
    page_size: u64,
) -> Vec<(String, String)> {
    let mut after: Option<String> = None;
    let mut items = Vec::new();
    loop {
        let mut rows = admin
            .list_tenants_sorted(sort, after.as_deref(), page_size + 1)
            .await
            .unwrap();
        let more = rows.len() > page_size as usize;
        rows.truncate(page_size as usize);
        after = rows.last().filter(|_| more).map(|row| sort.cursor_for(row));
        items.extend(rows.into_iter().map(|row| (row.id, row.name)));
        if after.is_none() {
            break;
        }
    }
    items
}

async fn collect_members(
    admin: AccountAdminRef<'_>,
    tenant: &str,
    sort: MemberListSort,
    page_size: u64,
) -> Vec<(String, String)> {
    let mut after: Option<String> = None;
    let mut items = Vec::new();
    loop {
        let mut rows = admin
            .list_members_in_tenant_sorted(tenant, sort, after.as_deref(), page_size + 1)
            .await
            .unwrap();
        let more = rows.len() > page_size as usize;
        rows.truncate(page_size as usize);
        after = rows.last().filter(|_| more).map(|row| sort.cursor_for(row));
        items.extend(
            rows.into_iter()
                .map(|row| (row.account.identifier, row.role)),
        );
        if after.is_none() {
            break;
        }
    }
    items
}

/// 验证 `AccountAdminRef` 透传全部 `*_sorted` 方法且 `SeaOrmAccountService` 的 SQL 排序与复合游标多页翻页准确。
pub(super) async fn seaorm_sorted_queries_and_cursors(db: &DatabaseConnection) {
    let Fixture { accounts, .. } = fixture(db).await;
    for (id, name) in [
        ("zeta", "Beta Org"),
        ("beta", "Beta Org"),
        ("alpha", "Alpha Org"),
    ] {
        accounts.create_tenant(id, name).await.unwrap();
    }
    for (username, role) in [
        ("alfred", "editor"),
        ("al_x", "member"),
        ("alicia", "guest"),
    ] {
        let id = accounts
            .create_user(NewAccount {
                username,
                display_name: username,
                password: PASSWORD,
            })
            .await
            .unwrap();
        if username != "alicia" {
            accounts
                .add_member_in_tenant(id, "acme", role)
                .await
                .unwrap();
        }
    }

    let shared = SharedAccountService::new(accounts);
    let admin = shared.admin_ref().unwrap();

    // 1. 全站用户：id 与 username 正反向多页游标遍历。
    assert_eq!(
        collect_users(admin, UserListSort::id_asc(), 2).await,
        ["alice", "bob", "carol", "dave", "alfred", "al_x", "alicia"]
    );
    assert_eq!(
        collect_users(admin, UserListSort::id_desc(), 2).await,
        ["alicia", "al_x", "alfred", "dave", "carol", "bob", "alice"]
    );
    assert_eq!(
        collect_users(admin, UserListSort::username_asc(), 2).await,
        ["al_x", "alfred", "alice", "alicia", "bob", "carol", "dave"]
    );
    assert_eq!(
        collect_users(admin, UserListSort::username_desc(), 2).await,
        ["dave", "carol", "bob", "alicia", "alice", "alfred", "al_x"]
    );
    assert_eq!(
        admin
            .list_users_sorted(UserListSort::id_desc(), Some("not-a-number"), 2)
            .await,
        Err(AccountError::InvalidName)
    );

    // 2. 前缀用户：username 与 id 正反向多页游标遍历。
    assert_eq!(
        collect_prefix_users(admin, "AL", UserListSort::username_asc(), 2).await,
        ["al_x", "alfred", "alice", "alicia"]
    );
    assert_eq!(
        collect_prefix_users(admin, "AL", UserListSort::username_desc(), 2).await,
        ["alicia", "alice", "alfred", "al_x"]
    );
    assert_eq!(
        collect_prefix_users(admin, "al", UserListSort::id_asc(), 2).await,
        ["alice", "alfred", "al_x", "alicia"]
    );
    assert_eq!(
        collect_prefix_users(admin, "al", UserListSort::id_desc(), 2).await,
        ["alicia", "al_x", "alfred", "alice"]
    );

    // 3. 租户：id 正反向 + name 正反向（同名 Beta Org 按同向 id 作 tie-breaker）。
    let tenant_ids = |rows: Vec<(String, String)>| -> Vec<String> {
        rows.into_iter().map(|(id, _)| id).collect()
    };
    assert_eq!(
        tenant_ids(collect_tenants(admin, TenantListSort::id_asc(), 2).await),
        ["acme", "alpha", "beta", "globex", "zeta"]
    );
    assert_eq!(
        tenant_ids(collect_tenants(admin, TenantListSort::id_desc(), 2).await),
        ["zeta", "globex", "beta", "alpha", "acme"]
    );
    assert_eq!(
        tenant_ids(collect_tenants(admin, TenantListSort::name_asc(), 2).await),
        ["acme", "alpha", "beta", "zeta", "globex"]
    );
    assert_eq!(
        tenant_ids(collect_tenants(admin, TenantListSort::name_desc(), 2).await),
        ["globex", "zeta", "beta", "alpha", "acme"]
    );
    assert_eq!(
        admin
            .list_tenants_sorted(TenantListSort::name_asc(), Some("bad-cursor"), 2)
            .await,
        Err(AccountError::InvalidName)
    );

    // 4. 成员：id、username、role 正反向（同角色 member 按同向 user_id 作 tie-breaker），并验证租户隔离。
    let member_names = |rows: Vec<(String, String)>| -> Vec<String> {
        rows.into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::id_asc(), 2).await),
        ["alice", "bob", "dave", "alfred", "al_x"]
    );
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::id_desc(), 2).await),
        ["al_x", "alfred", "dave", "bob", "alice"]
    );
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::username_asc(), 2).await),
        ["al_x", "alfred", "alice", "bob", "dave"]
    );
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::username_desc(), 2).await),
        ["dave", "bob", "alice", "alfred", "al_x"]
    );
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::role_asc(), 2).await),
        ["alice", "alfred", "bob", "dave", "al_x"]
    );
    assert_eq!(
        member_names(collect_members(admin, "acme", MemberListSort::role_desc(), 2).await),
        ["al_x", "dave", "bob", "alfred", "alice"]
    );
    assert_eq!(
        member_names(collect_members(admin, "globex", MemberListSort::role_desc(), 2).await),
        ["carol"]
    );
    assert_eq!(
        admin
            .list_members_in_tenant_sorted("acme", MemberListSort::role_asc(), Some("bad"), 2)
            .await,
        Err(AccountError::InvalidName)
    );

    // 5. 页码分页：与游标同序切页，总数带同样的前缀与租户条件。
    let (rows, total) = admin
        .list_users_page(None, UserListSort::username_asc(), 2, 2)
        .await
        .unwrap();
    let names: Vec<_> = rows.into_iter().map(|row| row.identifier).collect();
    assert_eq!((names, total), (vec!["alice".into(), "alicia".into()], 7));
    let (rows, total) = admin
        .list_users_page(Some("AL"), UserListSort::id_desc(), 3, 2)
        .await
        .unwrap();
    let names: Vec<String> = rows.into_iter().map(|row| row.identifier).collect();
    assert_eq!((names, total), (vec!["alice".into()], 4));
    let (rows, total) = admin
        .list_members_in_tenant_page("acme", MemberListSort::role_desc(), 0, 2)
        .await
        .unwrap();
    let names: Vec<String> = rows.into_iter().map(|row| row.account.identifier).collect();
    assert_eq!((names, total), (vec!["al_x".into(), "dave".into()], 5));
    let (_, total) = admin
        .list_members_in_tenant_page("globex", MemberListSort::id_asc(), 0, 2)
        .await
        .unwrap();
    assert_eq!(total, 1);
    let (rows, total) = admin
        .list_tenants_page(TenantListSort::name_asc(), 4, 2)
        .await
        .unwrap();
    let ids: Vec<String> = rows.into_iter().map(|row| row.id).collect();
    assert_eq!((ids, total), (vec!["globex".into()], 5));
}
