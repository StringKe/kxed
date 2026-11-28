//! `migrate reset/refresh/fresh`：reset 与 refresh 经 `down` 回滚，fresh 不经 `down` 删表重建，`kxed_` 前缀的框架表不动。

use super::rollback::OldestOneWay;
use super::{boot, call, database_url, migrating, rows, state, status, tables, up, NOTES, TAGS};
use kxed_core::command::Output;
use kxed_core::plugin::PluginManager;
use kxed_core::StatusCode;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmPlugin};

pub(crate) async fn execute(manager: &PluginManager, sql: &str) {
    let db = manager.app_state().get::<DatabaseConnection>().unwrap();
    db.execute_unprepared(sql).await.unwrap();
}

pub(crate) async fn count(manager: &PluginManager, table: &str) -> i64 {
    let db = manager.app_state().get::<DatabaseConnection>().unwrap();
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let row = db
        .query_one_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap()
        .unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

fn step(action: &str, name: &str) -> Vec<String> {
    vec![action.to_owned(), name.to_owned()]
}

#[tokio::test]
async fn reset_rolls_back_every_applied_migration() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    up(&manager, &[]).await;

    let reset = call(&manager, &["migrate", "reset"], &[]).await.unwrap();
    assert_eq!(
        rows(reset),
        vec![vec![TAGS.to_owned()], vec![NOTES.to_owned()]]
    );
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "pending"), state(TAGS, "pending")]
    );
    assert_eq!(tables(&manager, "notes").await, 0);

    let again = call(&manager, &["migrate", "reset"], &[]).await.unwrap();
    match &again {
        Output::Table(table) => assert_eq!(table.empty_message(), "Nothing to roll back."),
        other => panic!("expected a table, got {other:?}"),
    }
    assert!(rows(again).is_empty());
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn refresh_rolls_back_then_applies_and_leaves_empty_tables() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    up(&manager, &[]).await;
    execute(&manager, "INSERT INTO notes (id) VALUES (1)").await;

    let refreshed = call(&manager, &["migrate", "refresh"], &[]).await.unwrap();
    assert_eq!(
        rows(refreshed),
        vec![
            step("rolled back", TAGS),
            step("rolled back", NOTES),
            step("migrated", NOTES),
            step("migrated", TAGS),
        ]
    );
    assert_eq!(count(&manager, "notes").await, 0);
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "applied"), state(TAGS, "applied")]
    );
    manager.shutdown().await.unwrap();
}

/// 第一个迁移没有 `down`：refresh 在回滚阶段失败并保持原状，fresh 不需要 `down`。
/// Migrator 之外的业务表与视图一并删除，`kxed_` 前缀的表连同里面的行留下。
#[tokio::test]
async fn fresh_needs_no_down_and_keeps_framework_tables() {
    let directory = tempfile::tempdir().unwrap();
    let plugin =
        SeaOrmPlugin::new().migrate::<OldestOneWay>(MigrationLock::new("kxed.seaorm.command"));
    let mut manager = boot(&database_url(&directory), plugin, true).await;
    up(&manager, &[]).await;
    for sql in [
        "INSERT INTO notes (id) VALUES (1)",
        "CREATE TABLE kxed_task_probe (id INTEGER NOT NULL PRIMARY KEY)",
        "INSERT INTO kxed_task_probe (id) VALUES (7)",
        "CREATE TABLE scratch (id INTEGER NOT NULL PRIMARY KEY, note_id INTEGER REFERENCES notes (id))",
        "INSERT INTO scratch (id, note_id) VALUES (1, 1)",
        "CREATE VIEW note_ids AS SELECT id FROM notes",
    ] {
        execute(&manager, sql).await;
    }

    let refused = call(&manager, &["migrate", "refresh"], &[])
        .await
        .unwrap_err();
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.code(), Some("migration_no_down"));
    assert_eq!(count(&manager, "notes").await, 1);

    let fresh = call(&manager, &["migrate", "fresh"], &[]).await.unwrap();
    assert_eq!(
        rows(fresh),
        vec![step("migrated", NOTES), step("migrated", TAGS)]
    );
    assert_eq!(count(&manager, "notes").await, 0);
    assert_eq!(count(&manager, "kxed_task_probe").await, 1);
    assert_eq!(tables(&manager, "scratch").await, 0);
    execute(&manager, "CREATE VIEW note_ids AS SELECT id FROM notes").await;
    assert_eq!(
        status(&manager).await,
        vec![state(NOTES, "applied"), state(TAGS, "applied")]
    );
    manager.shutdown().await.unwrap();
}

/// 空库上的 fresh 就是全量迁移；内存库与没有 migrator 的应用和其余 `migrate` 命令同样拒绝。
#[tokio::test]
async fn fresh_on_an_empty_database_migrates_and_the_refusals_match_the_other_commands() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    let fresh = call(&manager, &["migrate", "fresh"], &[]).await.unwrap();
    assert_eq!(
        rows(fresh),
        vec![step("migrated", NOTES), step("migrated", TAGS)]
    );
    manager.shutdown().await.unwrap();

    let mut memory = boot("sqlite::memory:", migrating(), true).await;
    let mut bare = boot(&database_url(&directory), SeaOrmPlugin::new(), true).await;
    for command in ["reset", "refresh", "fresh"] {
        let path = ["migrate", command];
        let local = call(&memory, &path, &[]).await.unwrap_err();
        assert_eq!(local.status(), StatusCode::SERVICE_UNAVAILABLE, "{path:?}");
        let unregistered = call(&bare, &path, &[]).await.unwrap_err();
        assert_eq!(
            unregistered.code(),
            Some("migration_not_registered"),
            "{path:?}"
        );
    }
    assert_eq!(tables(&bare, "notes").await, 1);
    memory.shutdown().await.unwrap();
    bare.shutdown().await.unwrap();
}
