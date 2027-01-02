//! `#[audit(history)]` 变更记录与审计日志。SQLite 内存库默认运行；PostgreSQL、MySQL 与 TiDB 在 `KXED_TEST_SEAORM_DATABASE_URL` 指向的隔离测试库上依次运行同一组场景，删除并重建 `kxed_history_docs` 与 `kxed_audit_log`。
#![cfg(any(
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]

use crate::seaorm::audit::{self, Actor, ActorIdKind, within_actor};
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection};
use write::sealed;

pub(super) mod doc {
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::audit(history)]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_history_docs")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub body: String,
        #[audit(redact)]
        pub secret: String,
        #[sea_orm(column_type = "Text")]
        pub phone: crate::seaorm::Encrypted<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup_phone: Option<crate::seaorm::Encrypted<String>>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

/// 同表结构但未声明 `history` 的实体：写入不产生审计日志。
pub(super) mod plain {
    use sea_orm::entity::prelude::*;

    #[crate::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_history_docs")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub body: String,
        pub secret: String,
        #[sea_orm(column_type = "Text")]
        pub phone: crate::seaorm::Encrypted<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup_phone: Option<crate::seaorm::Encrypted<String>>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

mod alias;
mod business;
#[cfg(all(feature = "seaorm-sqlite", feature = "seaorm-migration"))]
mod index;
mod tenant;
mod write;

use tenant::ledger;

#[test]
fn history_declarations_reach_the_audited_impl() {
    use crate::seaorm::audit::Audited;
    let declared = [
        doc::Entity::HISTORY,
        ledger::Entity::HISTORY,
        plain::Entity::HISTORY,
    ];
    assert_eq!(declared, [true, true, false]);
    assert!(matches!(
        <doc::Entity as Audited>::REDACTED,
        [doc::Column::Secret]
    ));
    assert!(<plain::Entity as Audited>::REDACTED.is_empty());
    assert!(matches!(
        <ledger::Entity as Audited>::REDACTED,
        [ledger::Column::AccountNumber]
    ));
}

pub(super) const DOCS: &str = "kxed_history_docs";

pub(super) fn editor(id: &str) -> Actor {
    Actor::new("admin", id).unwrap()
}

pub(super) async fn create(db: &DatabaseConnection) {
    drop_tables(db).await;
    let dialect = crate::seaorm::dialect(db).await.unwrap();
    let mut docs = Table::create();
    docs.table(DOCS)
        .col(ColumnDef::new("id").big_integer().not_null().primary_key());
    for name in ["title", "body", "secret", "phone"] {
        docs.col(ColumnDef::new(name).string_len(64).not_null());
    }
    docs.col(ColumnDef::new("backup_phone").string_len(64).null());
    for column in audit::columns(dialect, ActorIdKind::BigInt) {
        docs.col(column);
    }
    db.execute(&docs).await.unwrap();
    tenant::create(db, dialect).await;
    crate::seaorm::audit::history::table::create(db, dialect)
        .await
        .unwrap();
}

async fn drop_tables(db: &DatabaseConnection) {
    for table in [DOCS, tenant::LEDGERS] {
        db.execute(Table::drop().table(table).if_exists())
            .await
            .unwrap();
    }
    crate::seaorm::audit::history::table::drop_table(db)
        .await
        .unwrap();
}

pub(super) async fn seed(db: &DatabaseConnection, id: i64) -> doc::Model {
    let sealed =
        sea_orm::sea_query::ValueType::try_from(sea_orm::Value::from("sealed-c1")).unwrap();
    let draft = doc::ActiveModel {
        id: Set(id),
        title: Set("draft".to_owned()),
        body: Set("body".to_owned()),
        secret: Set("s1".to_owned()),
        phone: Set(sealed),
        backup_phone: Set(None),
        ..Default::default()
    };
    within_actor(editor("41"), draft.insert(db)).await.unwrap()
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite {
    use super::*;

    async fn memory() -> DatabaseConnection {
        let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        create(&db).await;
        db
    }

    #[tokio::test]
    async fn history_update_records_changed_columns_only() {
        write::update_records_changed_columns_only(&memory().await).await;
    }

    #[tokio::test]
    async fn history_rolled_back_updates_leave_no_history() {
        write::rolled_back_updates_leave_no_history(&memory().await).await;
    }

    #[tokio::test]
    async fn history_deletes_record_the_row_before_it_goes() {
        write::deletes_record_the_row_before_it_goes(&memory().await).await;
    }

    #[tokio::test]
    async fn history_entities_without_history_write_no_lines() {
        write::entities_without_history_write_no_lines(&memory().await).await;
    }

    #[tokio::test]
    async fn history_aliased_encrypted_columns_record_only_their_names() {
        alias::aliased_encrypted_columns_record_only_their_names(&memory().await).await;
    }

    #[tokio::test]
    async fn history_cross_tenant_update_leaves_no_line() {
        tenant::cross_tenant_update_leaves_no_line(&memory().await).await;
    }

    #[tokio::test]
    async fn history_version_conflict_leaves_no_line() {
        Box::pin(tenant::version_conflict_leaves_no_line(&memory().await)).await;
    }

    #[tokio::test]
    async fn history_in_reads_only_the_current_tenant() {
        Box::pin(tenant::history_in_reads_only_the_current_tenant(
            &memory().await,
        ))
        .await;
    }

    #[cfg(feature = "seaorm-migration")]
    #[tokio::test]
    async fn history_migrations_create_and_drop_the_log_table() {
        use sea_orm_migration::SchemaManager;
        let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        let migrations = audit::history_migrations();
        assert_eq!(migrations[0].name(), "m20261022_000001_kxed_audit_log");
        let manager = SchemaManager::new(&db);
        migrations[0].up(&manager).await.unwrap();
        assert!(manager.has_table("kxed_audit_log").await.unwrap());
        migrations[0].up(&manager).await.unwrap();
        migrations[0].down(&manager).await.unwrap();
        assert!(!manager.has_table("kxed_audit_log").await.unwrap());
    }
}

#[cfg(any(feature = "seaorm-postgres", feature = "seaorm-mysql"))]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_history_contract() {
    let url =
        std::env::var("KXED_TEST_SEAORM_DATABASE_URL").expect("set KXED_TEST_SEAORM_DATABASE_URL");
    let db = sea_orm::Database::connect(url).await.unwrap();
    create(&db).await;
    write::update_records_changed_columns_only(&db).await;
    write::rolled_back_updates_leave_no_history(&db).await;
    write::deletes_record_the_row_before_it_goes(&db).await;
    create(&db).await;
    write::entities_without_history_write_no_lines(&db).await;
    create(&db).await;
    alias::aliased_encrypted_columns_record_only_their_names(&db).await;
    create(&db).await;
    tenant::cross_tenant_update_leaves_no_line(&db).await;
    create(&db).await;
    Box::pin(tenant::version_conflict_leaves_no_line(&db)).await;
    create(&db).await;
    Box::pin(tenant::history_in_reads_only_the_current_tenant(&db)).await;
    business::shared_database_contract(&db).await;
    drop_tables(&db).await;
    db.close().await.unwrap();
}
