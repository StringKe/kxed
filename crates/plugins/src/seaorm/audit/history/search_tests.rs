use super::AuditTables;
use super::read::{AuditLogQuery, query_on};
use crate::seaorm::audit::record_with_subject;
use crate::seaorm::sea_orm::{Database, DatabaseConnection};
use serde_json::json;

async fn seeded() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    #[cfg(feature = "seaorm-migration")]
    {
        let manager = crate::seaorm::sea_orm_migration::SchemaManager::new(&db);
        for migration in crate::seaorm::audit::history_migrations() {
            migration.up(&manager).await.unwrap();
        }
    }
    #[cfg(not(feature = "seaorm-migration"))]
    super::table::create(&db, kxed_core::audit::SqlDialect::Sqlite)
        .await
        .unwrap();
    for (entity, subject_id, action) in [
        ("kxed_users", "u-1", "create"),
        ("kxed_users", "u-2", "update"),
        ("gw_orders", "100", "delete"),
        ("gw_orders", "10%", "update"),
        ("gw_orders", "a_b", "update"),
        ("gwXorders", "a-b", "update"),
    ] {
        record_with_subject(&db, entity, subject_id, action, json!({}))
            .await
            .unwrap();
    }
    db
}

async fn found(db: &DatabaseConnection, query: AuditLogQuery) -> Vec<(String, String)> {
    let mut rows: Vec<_> = query_on(db, &AuditTables::default(), &query)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.subject, row.subject_id))
        .collect();
    rows.sort();
    rows
}

fn search(text: &str) -> AuditLogQuery {
    AuditLogQuery {
        search: Some(text.to_owned()),
        ..AuditLogQuery::default()
    }
}

fn row(entity: &str, subject_id: &str) -> Vec<(String, String)> {
    vec![(entity.to_owned(), subject_id.to_owned())]
}

#[tokio::test]
async fn search_matches_table_name_by_substring_and_record_id_exactly() {
    let db = seeded().await;
    let users = found(&db, search("users")).await;
    assert_eq!(users.len(), 2, "{users:?}");
    assert!(users.iter().all(|(entity, _)| entity == "kxed_users"));

    // 记录标识只认完整相等：`u-` 不是任何一条的标识，也不是表名子串。
    assert!(found(&db, search("u-")).await.is_empty());
    assert_eq!(found(&db, search("u-1")).await, row("kxed_users", "u-1"));
    // 精确匹配不扩成前缀：`10` 不命中 `100` 与 `10%`。
    assert!(found(&db, search("10")).await.is_empty());
}

#[tokio::test]
async fn search_treats_like_wildcards_as_literals() {
    let db = seeded().await;
    // `_` 按字面：`w_orders` 只命中带下划线的表名，不命中 `gwXorders`。
    let underscore = found(&db, search("w_orders")).await;
    assert_eq!(underscore.len(), 3, "{underscore:?}");
    assert!(underscore.iter().all(|(entity, _)| entity == "gw_orders"));
    assert_eq!(found(&db, search("10%")).await, row("gw_orders", "10%"));
    assert!(found(&db, search("%")).await.is_empty());
    // `a_b` 作为记录标识精确命中，`a-b` 不会被未转义的 `_` 通配到。
    assert_eq!(found(&db, search("a_b")).await, row("gw_orders", "a_b"));
}

#[tokio::test]
async fn search_and_action_filters_combine() {
    let db = seeded().await;
    let query = AuditLogQuery {
        search: Some("orders".to_owned()),
        actions: vec!["delete".to_owned(), "create".to_owned()],
        ..AuditLogQuery::default()
    };
    assert_eq!(found(&db, query).await, row("gw_orders", "100"));
}

#[tokio::test]
async fn rebuilding_indexes_preserves_literal_matches() {
    use super::table;
    use kxed_core::audit::SqlDialect;
    use sea_orm::{ConnectionTrait, DbBackend, Statement};

    let db = seeded().await;
    let tables = AuditTables::default();
    let dialect = SqlDialect::Sqlite;
    for present in [false, false, true, true] {
        if present {
            table::create_created_at_id_index_with(&db, dialect, &tables)
                .await
                .unwrap();
            table::create_actor_created_at_id_index_with(&db, dialect, &tables)
                .await
                .unwrap();
        } else {
            table::drop_created_at_id_index_with(&db, dialect, &tables)
                .await
                .unwrap();
            table::drop_actor_created_at_id_index_with(&db, dialect, &tables)
                .await
                .unwrap();
        }
        let sql = format!("PRAGMA index_list({})", tables.audit_log);
        let indexes: Vec<String> = db
            .query_all_raw(Statement::from_string(DbBackend::Sqlite, sql))
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.try_get("", "name").unwrap())
            .collect();
        assert!(indexes.contains(&tables.subject_index()));
        for name in [
            tables.created_at_id_index(),
            tables.actor_created_at_id_index(),
        ] {
            assert_eq!(indexes.contains(&name), present, "{indexes:?}");
        }
        for id in ["10%", "a_b"] {
            assert_eq!(found(&db, search(id)).await, row("gw_orders", id));
        }
    }
}
