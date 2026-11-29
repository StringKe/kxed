mod spec;

pub use spec::{event_rollup, raw_event, EventRollupSlice, EventRollupSpec};

use kxed_plugins::rollups::{RollupClock, RollupStore, UtcDay, DEFAULT_TABLE_PREFIX};
use kxed_plugins::seaorm::sea_orm::prelude::DateTimeUtc;
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, Database, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, Set,
};
use kxed_plugins::seaorm::sea_orm_migration::{
    async_trait as migration_async_trait, MigrationName, MigrationTrait, MigratorTrait,
    SchemaManager,
};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;

/// 可控测试时钟，精确驱动刻度、延迟成熟、重扫与熔断恢复。
#[derive(Clone)]
pub struct ManualClock {
    now: Arc<Mutex<DateTimeUtc>>,
}

impl ManualClock {
    pub fn new(at: DateTimeUtc) -> Self {
        Self {
            now: Arc::new(Mutex::new(at)),
        }
    }

    pub fn set(&self, at: DateTimeUtc) {
        *self.now.lock() = at;
    }

    pub fn advance(&self, duration: Duration) {
        let mut guard = self.now.lock();
        *guard = kxed_plugins::rollups::add_duration(*guard, duration);
    }
}

impl RollupClock for ManualClock {
    fn now(&self) -> DateTimeUtc {
        *self.now.lock()
    }
}

pub struct TestDb {
    pub _dir: TempDir,
    pub url: String,
    pub conn: Arc<DatabaseConnection>,
}

pub struct Migrator;

#[migration_async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut all = RollupStore::migrations(DEFAULT_TABLE_PREFIX);
        all.push(Box::new(TestBusinessTables));
        all
    }
}

struct TestBusinessTables;

impl MigrationName for TestBusinessTables {
    fn name(&self) -> &str {
        "m20261129_000002_test_rollups_business_tables"
    }
}

#[migration_async_trait::async_trait]
impl MigrationTrait for TestBusinessTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS raw_events (\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             project_id BIGINT NOT NULL, \
             group_name TEXT NOT NULL, \
             day TEXT NOT NULL, \
             occurred_at TEXT NOT NULL, \
             updated_at TEXT NOT NULL, \
             amount BIGINT NOT NULL DEFAULT 1)",
        )
        .await?;
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS event_rollups (\
             project_id BIGINT NOT NULL, \
             day TEXT NOT NULL, \
             group_name TEXT NOT NULL, \
             events BIGINT NOT NULL DEFAULT 0, \
             amount_sum BIGINT NOT NULL DEFAULT 0, \
             PRIMARY KEY (project_id, day, group_name))",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS event_rollups")
            .await?;
        db.execute_unprepared("DROP TABLE IF EXISTS raw_events")
            .await?;
        Ok(())
    }
}

pub async fn open_sqlite_db() -> TestDb {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("rollups.db");
    let url = format!("sqlite://{}?mode=rwc", path.display());
    let conn = Database::connect(&url).await.unwrap();
    Migrator::up(&conn, None).await.unwrap();
    TestDb {
        _dir: dir,
        url,
        conn: Arc::new(conn),
    }
}

pub async fn insert_event(
    db: &DatabaseConnection,
    project_id: i64,
    group_name: &str,
    day: UtcDay,
    at: DateTimeUtc,
    amount: i64,
) -> i64 {
    let model = raw_event::ActiveModel {
        project_id: Set(project_id),
        group_name: Set(group_name.to_owned()),
        day: Set(day.to_string()),
        occurred_at: Set(at),
        updated_at: Set(at),
        amount: Set(amount),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();
    model.id
}

pub async fn read_cells(
    db: &DatabaseConnection,
    project_id: i64,
    day: UtcDay,
) -> BTreeMap<String, i64> {
    let rows = event_rollup::Entity::find()
        .filter(event_rollup::Column::ProjectId.eq(project_id))
        .filter(event_rollup::Column::Day.eq(day.to_string()))
        .all(db)
        .await
        .unwrap();
    rows.into_iter()
        .map(|row| (row.group_name, row.events))
        .collect()
}

pub async fn corrupt_cell(
    db: &DatabaseConnection,
    project_id: i64,
    day: UtcDay,
    group: &str,
    value: i64,
) {
    let sql = format!(
        "UPDATE event_rollups SET events = {value} \
         WHERE project_id = {project_id} AND day = '{day}' AND group_name = '{group}'"
    );
    db.execute_unprepared(&sql).await.unwrap();
}
