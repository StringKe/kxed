//! 迁移建出的索引被查询用上：改角色时找管理员行的 `(tenant_id, role)` 索引在全部后端存在；PostgreSQL 上用户名前缀搜索的执行计划走 `username COLLATE "C"` 表达式索引，直接给出顺序，没有排序节点。

use super::sealer::TestSealer;
use super::{drop_tables, test_tables, PASSWORD, TOTP_KEY};
use crate::fly::account::{NewAccount, UserListSort};
use crate::fly::seaorm::account::{PasswordParams, SeaOrmAccountService};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, TransactionTrait};
use sea_orm_migration::SchemaManager;
use std::sync::{Arc, Mutex};

pub(super) async fn the_prefix_search_reads_the_username_index(db: &DatabaseConnection) {
    drop_tables(db).await;
    let tables = test_tables();
    let members_by_role = tables.members_by_role_index();
    let username_bytes = tables.users_username_bytes_index();
    let manager = SchemaManager::new(db);
    for migration in SeaOrmAccountService::migrations(tables.clone()) {
        migration.up(&manager).await.unwrap();
    }
    assert!(manager
        .has_index(&tables.memberships, &members_by_role)
        .await
        .unwrap());
    if db.get_database_backend() != DbBackend::Postgres {
        return;
    }
    assert!(manager
        .has_index(&tables.users, &username_bytes)
        .await
        .unwrap());

    let statements: Arc<Mutex<Vec<Statement>>> = Arc::default();
    let recorded = statements.clone();
    let mut measured = db.clone();
    measured.set_metric_callback(move |info| {
        recorded.lock().unwrap().push(info.statement.clone());
    });
    let key = TestSealer::from_hex(TOTP_KEY);
    let accounts = SeaOrmAccountService::new(measured, key, "kxed-fly-test", tables)
        .await
        .unwrap()
        .with_password_params(PasswordParams::new(8, 1, 1, None).unwrap());
    for username in ["alice", "alfred", "bob"] {
        let account = NewAccount {
            username,
            display_name: username,
            password: PASSWORD,
        };
        accounts.create_user(account).await.unwrap();
    }
    let found = accounts.list_users_by_prefix("al", Some("alfred"), 2).await;
    assert_eq!(found.unwrap().len(), 1);
    let desc_found = accounts
        .list_users_sorted(UserListSort::username_desc(), Some("bob"), 2)
        .await;
    assert_eq!(desc_found.unwrap().len(), 2);
    let queries: Vec<Statement> = statements
        .lock()
        .unwrap()
        .iter()
        .filter(|statement| statement.sql.contains(r#"COLLATE "C""#))
        .cloned()
        .collect();
    assert!(queries.len() >= 2, "expected prefix and sorted queries");

    for search in queries {
        let txn = db.begin().await.unwrap();
        txn.execute_unprepared("SET LOCAL enable_seqscan = off")
            .await
            .unwrap();
        let mut explain = search;
        explain.sql = format!("EXPLAIN {}", explain.sql);
        let plan: Vec<String> = txn
            .query_all_raw(explain)
            .await
            .unwrap()
            .iter()
            .map(|row| row.try_get_by_index::<String>(0).unwrap())
            .collect();
        txn.rollback().await.unwrap();
        let plan = plan.join("\n");
        assert!(plan.contains(&username_bytes), "{plan}");
        assert!(!plan.contains("Sort"), "{plan}");
    }
}
