//! `#[audit(history)]` 的变更历史。SQLite 内存库默认运行；PostgreSQL、MySQL 与 TiDB 在 `KXED_TEST_SEAORM_DATABASE_URL`
//! 指向的隔离测试库上依次运行同一组场景，会删除并重建 `kxed_history_docs` 与 `kxed_audit_log`。
#![cfg(any(feature = "sqlite", feature = "postgres", feature = "mysql"))]

use crate::audit::{self, within_actor, Actor, ActorIdKind};
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, IntoActiveModel, TransactionTrait,
};
use serde_json::json;

mod doc {
    use sea_orm::entity::prelude::*;

    #[crate::audit(history)]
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
        pub phone: crate::Encrypted<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup_phone: Option<crate::Encrypted<String>>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

/// 同表结构、没有声明 `history` 的实体：写入不产生历史。
mod plain {
    use sea_orm::entity::prelude::*;

    #[crate::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_history_docs")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
        pub body: String,
        pub secret: String,
        #[sea_orm(column_type = "Text")]
        pub phone: crate::Encrypted<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup_phone: Option<crate::Encrypted<String>>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

mod alias;
mod tenant;

use tenant::ledger;

#[test]
fn history_declarations_reach_the_audited_impl() {
    use crate::audit::Audited;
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

const DOCS: &str = "kxed_history_docs";

fn editor(id: &str) -> Actor {
    Actor::new("admin", id).unwrap()
}

async fn create(db: &DatabaseConnection) {
    drop_tables(db).await;
    let dialect = crate::dialect(db).await.unwrap();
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
    crate::audit::history::table::create(db, dialect)
        .await
        .unwrap();
}

async fn drop_tables(db: &DatabaseConnection) {
    for table in [DOCS, tenant::LEDGERS] {
        db.execute(Table::drop().table(table).if_exists())
            .await
            .unwrap();
    }
    crate::audit::history::table::drop_table(db).await.unwrap();
}

async fn seed(db: &DatabaseConnection, id: i64) -> doc::Model {
    let draft = doc::ActiveModel {
        id: Set(id),
        title: Set("draft".to_owned()),
        body: Set("body".to_owned()),
        secret: Set("s1".to_owned()),
        phone: Set(sealed("sealed-c1")),
        backup_phone: Set(None),
        ..Default::default()
    };
    within_actor(editor("41"), draft.insert(db)).await.unwrap()
}

/// 历史只经 `Value` 看到列里的密文，用任意文本代替真实密文即可。
fn sealed(token: &str) -> crate::Encrypted<String> {
    sea_orm::sea_query::ValueType::try_from(sea_orm::Value::from(token)).unwrap()
}

async fn update_records_changed_columns_only(db: &DatabaseConnection) {
    let created = seed(db, 1).await;
    assert!(audit::history::<doc::Entity>(db, 1)
        .await
        .unwrap()
        .is_empty());

    let mut renamed = created.into_active_model();
    renamed.title = Set("final".to_owned());
    renamed.body = Set("body".to_owned());
    let renamed = within_actor(editor("42"), renamed.update(db))
        .await
        .unwrap();
    let mut rotated = renamed.into_active_model();
    rotated.secret = Set("s2".to_owned());
    rotated.phone = Set(sealed("sealed-c2"));
    rotated.backup_phone = Set(Some(sealed("sealed-c3")));
    within_actor(editor("43"), rotated.update(db))
        .await
        .unwrap();

    let entries = audit::history::<doc::Entity>(db, 1).await.unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    let (newest, oldest) = (&entries[0], &entries[1]);
    assert_eq!(
        (newest.action.as_str(), newest.actor_id.as_deref()),
        ("update", Some("43"))
    );
    assert_eq!(
        newest.changes,
        json!({"before": {}, "after": {}, "redacted": ["secret", "phone", "backup_phone"]})
    );
    let written = newest.changes.to_string();
    assert!(!written.contains("s2") && !written.contains("sealed-c"));
    assert_eq!(
        (
            oldest.kind.as_str(),
            oldest.subject.as_str(),
            oldest.subject_id.as_str()
        ),
        ("entity", DOCS, "1")
    );
    assert_eq!(
        (oldest.actor_type.as_str(), oldest.actor_id.as_deref()),
        ("admin", Some("42"))
    );
    assert_eq!(
        oldest.changes,
        json!({"before": {"title": "draft"}, "after": {"title": "final"}, "redacted": []})
    );
    assert!(newest.created_at >= oldest.created_at);
}

async fn rolled_back_updates_leave_no_history(db: &DatabaseConnection) {
    let created = seed(db, 2).await;
    let transaction = db.begin().await.unwrap();
    let mut renamed = created.into_active_model();
    renamed.title = Set("rolled back".to_owned());
    renamed.update(&transaction).await.unwrap();
    transaction.rollback().await.unwrap();

    assert!(audit::history::<doc::Entity>(db, 2)
        .await
        .unwrap()
        .is_empty());
    let stored = doc::Entity::find_by_id(2).one(db).await.unwrap().unwrap();
    assert_eq!(stored.title, "draft");
}

async fn deletes_record_the_row_before_it_goes(db: &DatabaseConnection) {
    seed(db, 3).await;
    seed(db, 4).await;
    let both = doc::Column::Id.is_in([3_i64, 4]);
    let deleted = audit::soft_delete::<doc::Entity>(db, both.clone());
    within_actor(editor("44"), deleted).await.unwrap();
    let restored = audit::restore::<doc::Entity>(db, doc::Column::Id.eq(3_i64));
    within_actor(editor("45"), restored).await.unwrap();
    audit::force_delete::<doc::Entity>(db, doc::Column::Id.eq(3_i64))
        .await
        .unwrap();

    let entries = audit::history::<doc::Entity>(db, 3).await.unwrap();
    let actions: Vec<_> = entries.iter().map(|entry| entry.action.as_str()).collect();
    assert_eq!(actions, ["force_delete", "restore", "delete"]);
    let row = json!({"id": 3, "title": "draft", "body": "body"});
    assert_eq!(entries[2].changes["before"], row);
    assert_eq!(
        entries[2].changes["redacted"],
        json!(["secret", "phone", "backup_phone"])
    );
    assert_eq!(entries[2].actor_id.as_deref(), Some("44"));
    assert_eq!(entries[1].changes["before"], json!({}));
    assert_eq!(entries[0].changes["before"], row);
    assert_eq!(entries[0].actor_type, "system");
    assert_eq!(entries[0].actor_id, None);

    let other = audit::history::<doc::Entity>(db, 4).await.unwrap();
    assert_eq!(other.len(), 1, "soft_delete writes one line per row");
}

async fn entities_without_history_write_no_lines(db: &DatabaseConnection) {
    let created = seed(db, 5).await;
    let mut renamed = plain::Entity::find_by_id(created.id)
        .one(db)
        .await
        .unwrap()
        .unwrap()
        .into_active_model();
    renamed.title = Set("untracked".to_owned());
    renamed.update(db).await.unwrap();
    audit::soft_delete::<plain::Entity>(db, plain::Column::Id.eq(5_i64))
        .await
        .unwrap();
    let lines = crate::audit::history::row::Entity::find()
        .all(db)
        .await
        .unwrap();
    assert!(lines.is_empty(), "{lines:?}");
}

#[cfg(feature = "sqlite")]
mod sqlite {
    use super::*;

    async fn memory() -> DatabaseConnection {
        let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
        create(&db).await;
        db
    }

    #[tokio::test]
    async fn history_update_records_changed_columns_only() {
        update_records_changed_columns_only(&memory().await).await;
    }

    #[tokio::test]
    async fn history_rolled_back_updates_leave_no_history() {
        rolled_back_updates_leave_no_history(&memory().await).await;
    }

    #[tokio::test]
    async fn history_deletes_record_the_row_before_it_goes() {
        deletes_record_the_row_before_it_goes(&memory().await).await;
    }

    #[tokio::test]
    async fn history_entities_without_history_write_no_lines() {
        entities_without_history_write_no_lines(&memory().await).await;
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
        tenant::version_conflict_leaves_no_line(&memory().await).await;
    }

    #[tokio::test]
    async fn history_in_reads_only_the_current_tenant() {
        tenant::history_in_reads_only_the_current_tenant(&memory().await).await;
    }

    #[cfg(feature = "migration")]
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

#[cfg(any(feature = "postgres", feature = "mysql"))]
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn shared_database_history_contract() {
    let url =
        std::env::var("KXED_TEST_SEAORM_DATABASE_URL").expect("set KXED_TEST_SEAORM_DATABASE_URL");
    let db = sea_orm::Database::connect(url).await.unwrap();
    create(&db).await;
    update_records_changed_columns_only(&db).await;
    rolled_back_updates_leave_no_history(&db).await;
    deletes_record_the_row_before_it_goes(&db).await;
    create(&db).await;
    entities_without_history_write_no_lines(&db).await;
    create(&db).await;
    alias::aliased_encrypted_columns_record_only_their_names(&db).await;
    create(&db).await;
    tenant::cross_tenant_update_leaves_no_line(&db).await;
    create(&db).await;
    tenant::version_conflict_leaves_no_line(&db).await;
    create(&db).await;
    tenant::history_in_reads_only_the_current_tenant(&db).await;
    drop_tables(&db).await;
    db.close().await.unwrap();
}
