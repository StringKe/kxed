//! 多个连接池在真实 PostgreSQL、MySQL 或 TiDB 上同时迁移，每个迁移只执行一次，MySQL 系的锁随后释放。

use super::{scalar, server, unique_table};
use crate::seaorm::{migrate_serialized, MigrationLock};
use sea_orm::{ConnectionTrait, Database, DbBackend, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::{Alias, DynIden, IntoIden};
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

static APPLIED: AtomicU32 = AtomicU32::new(0);
/// 迁移记录表与业务表都取本进程唯一的名字，共享测试库里的其他用例不受影响。
static PREFIX: OnceLock<String> = OnceLock::new();

fn prefix() -> &'static str {
    PREFIX.get_or_init(|| unique_table("kxed_migrate"))
}

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateNotes)]
    }

    fn migration_table_name() -> DynIden {
        Alias::new(format!("{}_seaql", prefix())).into_iden()
    }
}

struct CreateNotes;

impl MigrationName for CreateNotes {
    fn name(&self) -> &str {
        "m20261009_000001_create_notes"
    }
}

#[async_trait]
impl MigrationTrait for CreateNotes {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        APPLIED.fetch_add(1, Ordering::SeqCst);
        let create = format!("CREATE TABLE {}_notes (id INTEGER NOT NULL)", prefix());
        manager
            .get_connection()
            .execute_unprepared(&create)
            .await
            .map(drop)
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn pools_migrating_together_apply_each_migration_once() {
    let url = server();
    let lock = MigrationLock::new(prefix().to_owned());
    let starts: Vec<_> = (0..4)
        .map(|_| {
            let url = url.clone();
            let lock = lock.clone();
            tokio::spawn(async move {
                let db = Database::connect(url).await.unwrap();
                migrate_serialized::<Migrator>(&db, lock).await
            })
        })
        .collect();
    for start in starts {
        start.await.unwrap().unwrap();
    }
    let db = Database::connect(url).await.unwrap();
    assert_eq!(APPLIED.load(Ordering::SeqCst), 1);
    let recorded = format!("SELECT COUNT(*) FROM {}_seaql", prefix());
    assert_eq!(scalar(&db, recorded).await, 1);
    if db.get_database_backend() == DbBackend::MySql {
        let free = Statement::from_sql_and_values(
            DbBackend::MySql,
            "SELECT CAST(IS_FREE_LOCK(?) AS SIGNED)",
            [prefix().to_owned().into()],
        );
        let row = db.query_one_raw(free).await.unwrap().unwrap();
        assert_eq!(
            row.try_get_by_index::<i64>(0).unwrap(),
            1,
            "the lock was not released"
        );
    }
    for table in ["notes", "seaql"] {
        let drop = format!("DROP TABLE {}_{table}", prefix());
        db.execute_unprepared(&drop).await.unwrap();
    }
}
