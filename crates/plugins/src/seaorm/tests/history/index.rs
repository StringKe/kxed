use crate::seaorm::audit::history::{
    AuditLogQuery, AuditTables, history_migrations, history_migrations_with, query_on, record_with,
};
use crate::seaorm::audit::{Actor, within_actor};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement};
use sea_orm_migration::SchemaManager;
use serde_json::json;

async fn index_names(db: &DatabaseConnection, table: &str) -> Vec<String> {
    let stmt = Statement::from_string(DbBackend::Sqlite, format!("PRAGMA index_list({table})"));
    db.query_all_raw(stmt)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get::<String>("", "name").unwrap())
        .collect()
}

async fn index_columns(db: &DatabaseConnection, index: &str) -> Vec<String> {
    let stmt = Statement::from_string(DbBackend::Sqlite, format!("PRAGMA index_info({index})"));
    db.query_all_raw(stmt)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get::<String>("", "name").unwrap())
        .collect()
}

async fn explain_plan(db: &DatabaseConnection, sql: &str) -> Vec<String> {
    let stmt = Statement::from_string(DbBackend::Sqlite, format!("EXPLAIN QUERY PLAN {sql}"));
    db.query_all_raw(stmt)
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get::<String>("", "detail").unwrap())
        .collect()
}

#[tokio::test]
async fn created_at_id_index_exists_is_idempotent_and_avoids_temp_btree() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let migrations = history_migrations();
    assert_eq!(migrations.len(), 4);
    assert_eq!(migrations[0].name(), "m20261022_000001_kxed_audit_log");
    assert_eq!(
        migrations[1].name(),
        "m20261211_000001_kxed_audit_log_created_at_id"
    );
    assert_eq!(
        migrations[2].name(),
        "m20261211_000002_kxed_audit_log_actor_created_at_id"
    );
    assert_eq!(
        migrations[3].name(),
        "m20261220_000001_kxed_audit_log_comments"
    );

    let manager = SchemaManager::new(&db);
    for migration in &migrations {
        migration.up(&manager).await.unwrap();
    }
    // 幂等重跑
    for migration in &migrations {
        migration.up(&manager).await.unwrap();
    }

    let tables = AuditTables::default();
    let expected_idx = tables.created_at_id_index();
    let expected_actor_idx = tables.actor_created_at_id_index();
    assert_eq!(expected_idx, "kxed_audit_log_created_at_id");
    assert_eq!(expected_actor_idx, "kxed_audit_log_actor_created_at_id");
    let indexes = index_names(&db, &tables.audit_log).await;
    assert!(
        indexes.contains(&expected_idx),
        "expected index {expected_idx} in {indexes:?}"
    );
    assert!(
        indexes.contains(&expected_actor_idx),
        "expected index {expected_actor_idx} in {indexes:?}"
    );
    assert_eq!(
        index_columns(&db, &expected_idx).await,
        vec!["created_at".to_owned(), "id".to_owned()]
    );
    assert_eq!(
        index_columns(&db, &expected_actor_idx).await,
        vec![
            "actor_id".to_owned(),
            "created_at".to_owned(),
            "id".to_owned()
        ]
    );

    let actor = Actor::new("web", "ops").unwrap();
    within_actor(actor, async {
        for idx in 0..30 {
            record_with(&db, &tables, "orders", "update", json!({"seq": idx}))
                .await
                .unwrap();
        }
    })
    .await;

    let default_page_sql = "SELECT id, kind, subject, subject_id, tenant_id, action, changes, \
                            actor_type, actor_id, created_at FROM kxed_audit_log \
                            ORDER BY created_at DESC, id DESC LIMIT 26";
    let plan = explain_plan(&db, default_page_sql).await;
    let joined = plan.join(" | ");
    assert!(
        joined.contains(&expected_idx),
        "expected EXPLAIN QUERY PLAN to use {expected_idx}, got: {joined}"
    );
    assert!(
        !joined.contains("TEMP B-TREE"),
        "expected EXPLAIN QUERY PLAN without TEMP B-TREE, got: {joined}"
    );

    let rows = query_on(
        &db,
        &tables,
        &AuditLogQuery {
            limit: Some(26),
            order_by_created_at_desc: true,
            ..AuditLogQuery::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 26);
    assert!(
        rows.windows(2)
            .all(|pair| (pair[0].created_at, pair[0].id) >= (pair[1].created_at, pair[1].id))
    );

    // 模拟存量库（无 created_at_id 索引）：先 down 掉增量索引，验证退回 TEMP B-TREE，再 up 补齐
    migrations[1].down(&manager).await.unwrap();
    assert!(manager.has_table(&tables.audit_log).await.unwrap());
    assert!(
        !index_names(&db, &tables.audit_log)
            .await
            .contains(&expected_idx)
    );
    let plan_without_idx = explain_plan(
        &db,
        &format!("/* without_created_at_id_index */ {default_page_sql}"),
    )
    .await
    .join(" | ");
    assert!(
        plan_without_idx.contains("TEMP B-TREE"),
        "expected TEMP B-TREE without created_at_id index, got: {plan_without_idx}"
    );

    // 存量库执行增量迁移并幂等重跑
    migrations[1].up(&manager).await.unwrap();
    migrations[1].up(&manager).await.unwrap();
    let plan_restored = explain_plan(
        &db,
        &format!("/* restored_created_at_id_index */ {default_page_sql}"),
    )
    .await
    .join(" | ");
    assert!(
        plan_restored.contains(&expected_idx) && !plan_restored.contains("TEMP B-TREE"),
        "expected restored index plan without TEMP B-TREE, got: {plan_restored}"
    );

    // 验证按 actor_id 筛选倒序分页命中 (actor_id, created_at, id) 索引且无 TEMP B-TREE
    let actor_page_sql = "SELECT id, kind, subject, subject_id, tenant_id, action, changes, \
                          actor_type, actor_id, created_at FROM kxed_audit_log \
                          WHERE actor_id = 'ops' ORDER BY created_at DESC, id DESC LIMIT 26";
    let actor_plan = explain_plan(&db, actor_page_sql).await.join(" | ");
    assert!(
        actor_plan.contains(&expected_actor_idx) && !actor_plan.contains("TEMP B-TREE"),
        "expected actor_id plan to use {expected_actor_idx} without TEMP B-TREE, got: {actor_plan}"
    );

    // 模拟存量库（无 actor_created_at_id 索引）：先 down 掉，再幂等 up 恢复
    migrations[2].down(&manager).await.unwrap();
    assert!(manager.has_table(&tables.audit_log).await.unwrap());
    assert!(
        !index_names(&db, &tables.audit_log)
            .await
            .contains(&expected_actor_idx)
    );
    migrations[2].up(&manager).await.unwrap();
    migrations[2].up(&manager).await.unwrap();
    let actor_plan_restored = explain_plan(
        &db,
        &format!("/* restored_actor_created_at_id_index */ {actor_page_sql}"),
    )
    .await
    .join(" | ");
    assert!(
        actor_plan_restored.contains(&expected_actor_idx)
            && !actor_plan_restored.contains("TEMP B-TREE"),
        "expected restored actor_id plan without TEMP B-TREE, got: {actor_plan_restored}"
    );
}

#[tokio::test]
async fn custom_table_prefix_derives_created_at_id_index_and_uses_it() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let tables = AuditTables::with_prefix("corp").unwrap();
    let migrations = history_migrations_with(tables.clone());
    assert_eq!(migrations.len(), 4);
    assert_eq!(
        migrations[1].name(),
        "m20261211_000001_corp_audit_log_created_at_id"
    );
    assert_eq!(
        migrations[2].name(),
        "m20261211_000002_corp_audit_log_actor_created_at_id"
    );
    assert_eq!(
        migrations[3].name(),
        "m20261220_000001_corp_audit_log_comments"
    );

    let manager = SchemaManager::new(&db);
    for migration in &migrations {
        migration.up(&manager).await.unwrap();
    }

    let expected_idx = tables.created_at_id_index();
    let expected_actor_idx = tables.actor_created_at_id_index();
    assert_eq!(expected_idx, "corp_audit_log_created_at_id");
    assert_eq!(expected_actor_idx, "corp_audit_log_actor_created_at_id");
    assert_eq!(
        index_columns(&db, &expected_idx).await,
        vec!["created_at".to_owned(), "id".to_owned()]
    );
    assert_eq!(
        index_columns(&db, &expected_actor_idx).await,
        vec![
            "actor_id".to_owned(),
            "created_at".to_owned(),
            "id".to_owned()
        ]
    );

    let plan = explain_plan(
        &db,
        "SELECT id, created_at FROM corp_audit_log ORDER BY created_at DESC, id DESC LIMIT 26",
    )
    .await
    .join(" | ");
    assert!(
        plan.contains(&expected_idx) && !plan.contains("TEMP B-TREE"),
        "expected custom table plan to use {expected_idx} without TEMP B-TREE, got: {plan}"
    );

    let actor_plan = explain_plan(
        &db,
        "SELECT id, created_at FROM corp_audit_log WHERE actor_id = 'ops' ORDER BY created_at DESC, id DESC LIMIT 26",
    )
    .await
    .join(" | ");
    assert!(
        actor_plan.contains(&expected_actor_idx) && !actor_plan.contains("TEMP B-TREE"),
        "expected custom table actor plan to use {expected_actor_idx} without TEMP B-TREE, got: {actor_plan}"
    );
}
