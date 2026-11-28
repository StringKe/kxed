//! `KXED_TEST_SEAORM_DATABASE_URL` 所在服务器上的真实库：`TestDatabase` 的隔离与删除，以及在这样一个独立库上的 keyset 翻页与 `fresh`。

use super::{factory, Factory, TestDatabase};
use crate::seaorm::migration::MigrationOps;
use crate::seaorm::{MigrationLock, PaginateJson, SeaOrmMigrations};
use kxed_core::CursorQuery;
use sea_orm::sea_query::{ColumnDef, Table};
use sea_orm::{
    ActiveValue::Set, ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, EntityTrait,
    PaginatorTrait, Statement,
};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::Arc;

const URL: &str = "KXED_TEST_SEAORM_DATABASE_URL";
const NOTES: &str = "m20261013_000001_create_notes";

fn admin_url() -> String {
    std::env::var(URL).expect("set KXED_TEST_SEAORM_DATABASE_URL")
}

mod note {
    use crate::seaorm::audit::DateTimeUtc;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub written_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

struct NoteFactory;

impl Factory for NoteFactory {
    type Entity = note::Entity;

    /// 三条一组共用一个时刻：翻页要靠主键分出先后。
    fn definition(n: u64) -> note::ActiveModel {
        let offset = i64::try_from(n % 3).expect("a small sequence");
        let written_at = sea_orm::prelude::DateTimeUtc(
            time::OffsetDateTime::from_unix_timestamp(1_760_428_800 + offset).unwrap(),
        );
        note::ActiveModel {
            id: Set(i64::try_from(n).expect("a small sequence")),
            written_at: Set(written_at),
        }
    }
}

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        NOTES
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let mut table = Table::create();
        table
            .table("notes")
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(
                ColumnDef::new("written_at")
                    .timestamp_with_time_zone()
                    .not_null(),
            );
        manager.create_table(table).await
    }
}

async fn exists(admin: &DatabaseConnection, name: &str) -> bool {
    let (backend, sql) = match admin.get_database_backend() {
        DbBackend::Postgres => (
            DbBackend::Postgres,
            "SELECT 1 FROM pg_database WHERE datname = $1",
        ),
        backend => (
            backend,
            "SELECT 1 FROM information_schema.schemata WHERE schema_name = ?",
        ),
    };
    let statement = Statement::from_sql_and_values(backend, sql, [name.into()]);
    admin.query_one_raw(statement).await.unwrap().is_some()
}

async fn rows(db: &DatabaseConnection, table: &str) -> i64 {
    let sql = format!("SELECT COUNT(*) FROM {table}");
    let statement = Statement::from_string(db.get_database_backend(), sql);
    let row = db.query_one_raw(statement).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap()
}

/// 两个库互相看不到对方的表；丢弃时即使还有连接连着也删掉，显式删除同样生效。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to a PostgreSQL, MySQL or TiDB server where the user may create databases"]
async fn per_test_databases_are_isolated_and_removed() {
    let admin_url = admin_url();
    let first = TestDatabase::create(&admin_url).await.unwrap();
    let second = TestDatabase::create(&admin_url).await.unwrap();
    assert_ne!(first.name(), second.name());
    let one = Database::connect(first.url()).await.unwrap();
    let two = Database::connect(second.url()).await.unwrap();
    one.execute_unprepared("CREATE TABLE notes (id BIGINT NOT NULL PRIMARY KEY)")
        .await
        .unwrap();
    assert_eq!(rows(&one, "notes").await, 0);
    let missing = two.execute_unprepared("SELECT id FROM notes").await;
    assert!(
        missing.is_err(),
        "the second database sees the first's table"
    );
    two.close().await.unwrap();

    let admin = Database::connect(admin_url.as_str()).await.unwrap();
    let (first_name, second_name) = (first.name().to_owned(), second.name().to_owned());
    assert!(exists(&admin, &first_name).await);
    // `one` 还连着：PostgreSQL 靠 `FORCE` 断开它，之后关池的结果不作数。
    drop(first);
    assert!(!exists(&admin, &first_name).await);
    one.close().await.ok();
    second.drop_database().await.unwrap();
    assert!(!exists(&admin, &second_name).await);
    admin.close().await.unwrap();
}

/// 独立库上：按（时刻, 主键）降序逐页读完不重不漏；`fresh` 清空业务表并重跑迁移，`kxed_` 前缀的表与其中的行留下。
#[tokio::test]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to a PostgreSQL, MySQL or TiDB server where the user may create databases"]
async fn keyset_pages_and_fresh_on_a_test_database() {
    let database = TestDatabase::create(&admin_url()).await.unwrap();
    let db = Database::connect(database.url()).await.unwrap();
    let migrations = SeaOrmMigrations::new(
        Arc::new(db.clone()),
        MigrationLock::new("kxed.seaorm.dev_data"),
        MigrationOps::of::<Migrator>(),
    );
    assert_eq!(migrations.up(None).await.unwrap(), vec![NOTES.to_owned()]);
    db.execute_unprepared("CREATE TABLE kxed_dev_data_keep (id BIGINT NOT NULL PRIMARY KEY)")
        .await
        .unwrap();
    db.execute_unprepared("INSERT INTO kxed_dev_data_keep (id) VALUES (1)")
        .await
        .unwrap();

    let mut expected = factory::<NoteFactory>().count(7).create(&db).await.unwrap();
    expected.sort_by_key(|note| std::cmp::Reverse((note.written_at, note.id)));
    let mut seen = Vec::new();
    let mut uri = "/notes?limit=3".to_owned();
    loop {
        let query = CursorQuery::from_uri(&uri.parse().unwrap()).unwrap();
        let order = [note::Column::WrittenAt, note::Column::Id];
        let page = note::Entity::find()
            .cursor_json_desc(&db, &query, order)
            .await
            .unwrap();
        assert!(page.data.len() <= 3);
        seen.extend(page.data);
        match page.links.next {
            Some(next) => uri = next,
            None => break,
        }
    }
    assert_eq!(seen, expected);

    assert_eq!(migrations.fresh().await.unwrap(), vec![NOTES.to_owned()]);
    assert_eq!(note::Entity::find().count(&db).await.unwrap(), 0);
    assert_eq!(rows(&db, "kxed_dev_data_keep").await, 1);
    let states = migrations.status().await.unwrap();
    assert!(states.iter().all(|state| state.applied), "{states:?}");
    db.close().await.unwrap();
    database.drop_database().await.unwrap();
}
