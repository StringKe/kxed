//! `SeaOrmMigrations` 的分步执行与回滚在真实 PostgreSQL、MySQL 或 TiDB 上的结局：返回的迁移名、记录表与业务表三者一致，`down` 中途失败后锁已释放。PostgreSQL 的 DDL 随事务整体回滚，MySQL 系的 DDL 隐式提交，失败前回滚掉的迁移保持已回滚。

use super::{scalar, server, unique_table};
use crate::seaorm::migration::MigrationOps;
use crate::seaorm::{MigrationLock, MigrationState, SeaOrmMigrations};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend, DbErr, Statement};
use sea_orm_migration::async_trait::async_trait;
use sea_orm_migration::prelude::{Alias, DynIden, IntoIden};
use sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

const NOTES: &str = "m20261011_000001_create_notes";
const TAGS: &str = "m20261011_000002_create_tags";
const LINKS: &str = "m20261011_000003_create_links";
const ALL: [(&str, &str); 3] = [(NOTES, "notes"), (TAGS, "tags"), (LINKS, "links")];

/// 打开后 `tags` 的 `down` 失败：回滚两步时 `links` 已经回滚，失败落在第二步。
static FAIL_TAGS_DOWN: AtomicBool = AtomicBool::new(false);
static PREFIX: OnceLock<String> = OnceLock::new();

fn prefix() -> &'static str {
    PREFIX.get_or_init(|| unique_table("kxed_steps"))
}

struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        ALL.into_iter()
            .map(|(name, table)| Box::new(Create(name, table)) as Box<dyn MigrationTrait>)
            .collect()
    }

    fn migration_table_name() -> DynIden {
        Alias::new(format!("{}_seaql", prefix())).into_iden()
    }
}

struct Create(&'static str, &'static str);

impl MigrationName for Create {
    fn name(&self) -> &str {
        self.0
    }
}

#[async_trait]
impl MigrationTrait for Create {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = format!("CREATE TABLE {}_{} (id INTEGER NOT NULL)", prefix(), self.1);
        let db = manager.get_connection();
        db.execute_unprepared(&sql).await.map(drop)
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if self.0 == TAGS && FAIL_TAGS_DOWN.load(Ordering::SeqCst) {
            return Err(DbErr::Custom("scripted down failure".to_owned()));
        }
        let sql = format!("DROP TABLE {}_{}", prefix(), self.1);
        let db = manager.get_connection();
        db.execute_unprepared(&sql).await.map(drop)
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

async fn applied(migrations: &SeaOrmMigrations) -> Vec<bool> {
    let states = migrations.status().await.unwrap();
    let listed: Vec<&str> = states.iter().map(|state| state.name.as_str()).collect();
    assert_eq!(listed, [NOTES, TAGS, LINKS]);
    states
        .into_iter()
        .map(|MigrationState { applied, .. }| applied)
        .collect()
}

async fn table_exists(db: &DatabaseConnection, table: &str) -> bool {
    let sql = format!(
        "SELECT COUNT(*) FROM information_schema.tables WHERE table_name = '{}_{table}'",
        prefix()
    );
    scalar(db, sql).await == 1
}

/// 记录表说已执行的迁移，它的业务表必须在；说待执行的必须不在。
async fn records_match_tables(db: &DatabaseConnection, migrations: &SeaOrmMigrations) -> Vec<bool> {
    let applied = applied(migrations).await;
    for ((name, table), applied) in ALL.into_iter().zip(&applied) {
        assert_eq!(table_exists(db, table).await, *applied, "{name}");
    }
    applied
}

async fn lock_is_free(db: &DatabaseConnection) -> bool {
    let free = Statement::from_sql_and_values(
        DbBackend::MySql,
        "SELECT CAST(IS_FREE_LOCK(?) AS SIGNED)",
        [prefix().to_owned().into()],
    );
    let row = db.query_one_raw(free).await.unwrap().unwrap();
    row.try_get_by_index::<i64>(0).unwrap() == 1
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn steps_and_rollbacks_keep_records_and_tables_in_step() {
    let db = Database::connect(server()).await.unwrap();
    let mysql = db.get_database_backend() == DbBackend::MySql;
    let lock = MigrationLock::new(prefix().to_owned());
    let migrations =
        SeaOrmMigrations::new(Arc::new(db.clone()), lock, MigrationOps::of::<Migrator>());

    assert_eq!(applied(&migrations).await, [false, false, false]);
    assert_eq!(migrations.up(Some(1)).await.unwrap(), names(&[NOTES]));
    assert_eq!(
        records_match_tables(&db, &migrations).await,
        [true, false, false]
    );
    assert_eq!(migrations.up(Some(1)).await.unwrap(), names(&[TAGS]));
    assert_eq!(migrations.up(None).await.unwrap(), names(&[LINKS]));
    assert!(migrations.up(None).await.unwrap().is_empty());
    assert_eq!(migrations.down(1).await.unwrap(), names(&[LINKS]));
    assert_eq!(
        records_match_tables(&db, &migrations).await,
        [true, true, false]
    );
    assert_eq!(migrations.up(Some(5)).await.unwrap(), names(&[LINKS]));

    FAIL_TAGS_DOWN.store(true, Ordering::SeqCst);
    let failed = migrations.down(2).await.unwrap_err();
    let cause = failed.error.to_string();
    assert!(cause.contains("scripted down failure"), "{cause}");
    assert_eq!(failed.migration.as_deref(), Some(TAGS));
    assert!(!failed.is_missing_down());
    // PostgreSQL 把已经回滚的 `links` 一起撤回；MySQL 系的 DROP TABLE 已隐式提交，`links` 保持已回滚。
    let expected = if mysql {
        [true, true, false]
    } else {
        [true, true, true]
    };
    assert_eq!(records_match_tables(&db, &migrations).await, expected);
    let left: &[&str] = if mysql { &[LINKS] } else { &[] };
    assert_eq!(failed.rolled_back, names(left));
    if mysql {
        assert!(lock_is_free(&db).await, "the failed down kept the lock");
    }

    // 失败的那次没有留下锁：紧接着的回滚取得同一把锁，并只报告还在的迁移。
    FAIL_TAGS_DOWN.store(false, Ordering::SeqCst);
    let remaining: &[&str] = if mysql {
        &[TAGS, NOTES]
    } else {
        &[LINKS, TAGS, NOTES]
    };
    assert_eq!(migrations.down(3).await.unwrap(), names(remaining));
    assert_eq!(
        records_match_tables(&db, &migrations).await,
        [false, false, false]
    );
    if mysql {
        assert!(lock_is_free(&db).await, "the rollback kept the lock");
    }
    let drop = format!("DROP TABLE {}_seaql", prefix());
    db.execute_unprepared(&drop).await.unwrap();
}

const ONE_WAY: &str = "m20261012_000001_create_one_way";

/// 只实现 `up`：`down` 走 sea-orm-migration 的缺省实现。
struct OneWay;

impl MigrationName for OneWay {
    fn name(&self) -> &str {
        ONE_WAY
    }
}

#[async_trait]
impl MigrationTrait for OneWay {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let sql = format!("CREATE TABLE {}_one_way (id INTEGER NOT NULL)", prefix());
        let db = manager.get_connection();
        db.execute_unprepared(&sql).await.map(drop)
    }
}

struct OneWayMigrator;

#[async_trait]
impl MigratorTrait for OneWayMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(OneWay)]
    }

    fn migration_table_name() -> DynIden {
        Alias::new(format!("{}_one_way_seaql", prefix())).into_iden()
    }
}

/// 没有实现 `down` 的迁移按名字报出，记录与表都留在原处。
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires KXED_TEST_SEAORM_DATABASE_URL pointing to an isolated PostgreSQL, MySQL or TiDB test database"]
async fn a_migration_without_down_is_reported_by_name_and_stays_applied() {
    let db = Database::connect(server()).await.unwrap();
    let lock = MigrationLock::new(format!("{}_nd", prefix()));
    let ops = MigrationOps::of::<OneWayMigrator>();
    let migrations = SeaOrmMigrations::new(Arc::new(db.clone()), lock, ops);
    assert_eq!(migrations.up(None).await.unwrap(), names(&[ONE_WAY]));

    let failed = migrations.down(1).await.unwrap_err();
    assert!(failed.is_missing_down(), "{:?}", failed.error);
    assert_eq!(failed.migration.as_deref(), Some(ONE_WAY));
    assert!(failed.rolled_back.is_empty(), "{:?}", failed.rolled_back);
    assert!(failed.to_string().contains("has no down()"), "{failed}");
    let states = migrations.status().await.unwrap();
    let still_applied = MigrationState {
        name: ONE_WAY.to_owned(),
        applied: true,
    };
    assert_eq!(states, [still_applied]);
    assert!(table_exists(&db, "one_way").await);

    for table in ["one_way", "one_way_seaql"] {
        let drop = format!("DROP TABLE {}_{table}", prefix());
        db.execute_unprepared(&drop).await.unwrap();
    }
}
