mod account;
mod audit;
mod cases;
mod cursor;
mod many_to_many;
mod models;
mod relation_models;
mod relations;
mod resource;
mod time;

use super::{record_key, ColumnRule, DataScope, RecordKey, SeaOrmStore};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use models::{entry, event, note};
use sea_orm::{sea_query::Table, ConnectionTrait, Database, DatabaseConnection, Schema};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn notes(db: DatabaseConnection, admitted: Arc<AtomicBool>) -> SeaOrmStore<note::Entity> {
    SeaOrmStore::new(
        db,
        [
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .searchable()
                .sortable()
                .filterable()
                .groupable(),
            ColumnRule::new(note::Column::Score)
                .writable()
                .filterable()
                .sortable(),
            ColumnRule::new(note::Column::OptionalTag)
                .writable()
                .filterable()
                .sortable(),
        ],
        move |viewer| {
            let admitted = admitted.clone();
            async move {
                if !admitted.load(Ordering::SeqCst) {
                    return Err(ResourceError::denied("Membership revoked"));
                }
                let tenant = viewer
                    .tenant()
                    .ok_or_else(|| ResourceError::denied("Tenant required"))?;
                Ok(DataScope::tenant(note::Column::TenantId, tenant))
            }
        },
        |record: &note::Model| json!({"displayName":record.display_name, "score":record.score}),
    )
    .unwrap()
}

async fn schema(db: &DatabaseConnection) {
    let schema = Schema::new(db.get_database_backend());
    db.execute(&schema.create_table_from_entity(note::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(entry::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(event::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(relation_models::item::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(relation_models::part::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(relation_models::required_item::Entity))
        .await
        .unwrap();
    many_to_many::schema(db).await;
    audit::create_tables(db).await;
}

async fn cleanup(db: &DatabaseConnection) {
    audit::drop_tables(db).await;
    many_to_many::cleanup(db).await;
    db.execute(
        &Table::drop()
            .table(relation_models::item::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(
        &Table::drop()
            .table(relation_models::part::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(
        &Table::drop()
            .table(relation_models::required_item::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(&Table::drop().table(entry::Entity).if_exists().to_owned())
        .await
        .unwrap();
    db.execute(&Table::drop().table(event::Entity).if_exists().to_owned())
        .await
        .unwrap();
    db.execute(&Table::drop().table(note::Entity).if_exists().to_owned())
        .await
        .unwrap();
}

async fn backend(url: &str) {
    let db = Database::connect(url).await.unwrap();
    cleanup(&db).await;
    let working = db.clone();
    let url = url.to_owned();
    let result = tokio::spawn(async move {
        schema(&working).await;
        cases::crud_and_query(&working).await;
        cases::composite_keys(&working).await;
        cases::scope_revocation(&working).await;
        cases::write_scope_rollback(&working).await;
        resource::contract_crud(&working).await;
        cursor::pagination(&working).await;
        cursor::composite_keys(&working).await;
        cursor::pages_past_the_total(&working).await;
        time::non_audited_columns(&working).await;
        relations::crud_and_association(&working).await;
        relations::composite_owner(&working).await;
        relations::revoke_and_race(&working).await;
        relations::parent_lock(&working).await;
        relations::cursor_pagination(&working).await;
        many_to_many::crud_and_pivot(&working).await;
        many_to_many::composite_keys(&working).await;
        many_to_many::scope_and_concurrency(&working).await;
        many_to_many::target_lock(&working).await;
        many_to_many::concurrent_writers(&working).await;
        many_to_many::single_connection_writes(&url).await;
        many_to_many::cursor_pagination(&working).await;
        audit::stamps_and_soft_delete(&working).await;
        audit::visibility_and_scope(&working).await;
        audit::fail_closed(&working).await;
        audit::has_many_association(&working).await;
        audit::many_to_many_restore(&working).await;
        audit::unaudited_target_delete(&working).await;
        audit::time_cursor(&working).await;
        audit::pivot_time_cursor(&working).await;
    })
    .await;
    cleanup(&db).await;
    db.close().await.unwrap();
    result.unwrap();
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_standard_crud_queries_and_scopes() {
    backend("sqlite::memory:").await;
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_account_service() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    account::run(&db).await;
}

/// 共享库用例的 URL 必须指向本机专用测试库，用例会删表重建。
fn shared_url() -> String {
    let url = std::env::var("KXED_FLY_TEST_DATABASE_URL").expect("test database URL");
    assert!(url.starts_with("postgres://") || url.starts_with("mysql://"));
    assert!(url.contains("@127.0.0.1:"));
    assert!(url.ends_with("/kxed_task_test"));
    url
}

#[tokio::test]
#[ignore = "需要 KXED_FLY_TEST_DATABASE_URL 指向专用本地测试数据库"]
async fn shared_database_standard_crud_queries_and_scopes() {
    backend(&shared_url()).await;
}

#[tokio::test]
#[ignore = "需要 KXED_FLY_TEST_DATABASE_URL 指向专用本地测试数据库"]
async fn shared_database_account_service() {
    let db = Database::connect(&shared_url()).await.unwrap();
    account::run(&db).await;
    db.close().await.unwrap();
}

#[test]
fn typed_keys_round_trip_without_losing_string_or_tuple_boundaries() {
    for value in ["123", "\"quoted\"", "a/b?c", "中文"] {
        let key = RecordKey(value.to_string());
        assert_eq!(key.to_string().parse::<RecordKey<String>>().unwrap(), key);
    }
    let key = RecordKey(("alpha/one".to_string(), 42_i32));
    assert_eq!(
        key.to_string().parse::<RecordKey<(String, i32)>>().unwrap(),
        key
    );
    assert!("[\"alpha\", 42]"
        .parse::<RecordKey<(String, i32)>>()
        .is_err());
    assert!("1 trailing".parse::<RecordKey<i64>>().is_err());
}

#[test]
fn a_lost_commit_reply_is_unconfirmed_rather_than_retryable() {
    let lost = sea_orm::DbErr::Conn(sea_orm::RuntimeErr::Internal("connection reset".into()));
    let error = ResourceError::from(super::error::commit_failure(lost));
    assert_eq!(error.kind(), crate::ResourceErrorKind::Unconfirmed);
    assert!(!error.is_retryable());
    assert!(!error.message().contains("connection reset"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_commit_stalled_past_its_deadline_is_unconfirmed() {
    let started = tokio::time::Instant::now();
    let stalled = std::future::pending::<Result<(), sea_orm::DbErr>>();
    let outcome = super::error::settle(stalled, super::error::COMMIT_TIMEOUT).await;
    let error = ResourceError::from(outcome.unwrap_err());
    assert_eq!(error.kind(), crate::ResourceErrorKind::Unconfirmed);
    assert!(!error.is_retryable());
    assert!(started.elapsed() >= super::error::COMMIT_TIMEOUT);
}

fn viewer(tenant: &str) -> Viewer {
    Viewer::authenticated("member").with_tenant(tenant)
}
