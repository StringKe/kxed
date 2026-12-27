//! K-064、K-065、K-066 回归测试共用实体、规范与 SQLite 辅助。

use crate::rollups::{
    DEFAULT_TABLE_PREFIX, RollupClock, RollupError, RollupKey, RollupMeasures, RollupSlice,
    RollupSource, RollupSourceSpec, RollupSpec, RollupStore, SnapshotCtx, UtcDay,
};
use async_trait::async_trait;
use kxed_core::command::{Output, ParsedArgs, command_registrations};
use kxed_core::{AppCtx, AppErr};
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, Database, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryResult, Schema, Value,
};
use sea_orm_migration::SchemaManager;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub(super) mod raw_item {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "audit_raw_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub day: String,
        pub group_name: String,
        pub qty: i64,
        pub updated_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub(super) mod daily_stat {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "audit_daily_stats")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub day: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub group_name: String,
        pub total: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct StatKey {
    pub(super) day: String,
    pub(super) group_name: String,
}

impl RollupKey for StatKey {
    type Entity = daily_stat::Entity;

    const COLUMNS: &'static [daily_stat::Column] =
        &[daily_stat::Column::Day, daily_stat::Column::GroupName];

    fn to_column_values(&self) -> Vec<(daily_stat::Column, Value)> {
        vec![
            (daily_stat::Column::Day, Value::from(self.day.clone())),
            (
                daily_stat::Column::GroupName,
                Value::from(self.group_name.clone()),
            ),
        ]
    }

    fn from_query_result(row: &QueryResult) -> Result<Self, DbErr> {
        Ok(Self {
            day: row.try_get("", "day")?,
            group_name: row.try_get("", "group_name")?,
        })
    }

    fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.day.len() + self.group_name.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct StatSlice {
    pub(super) day: String,
    pub(super) group_name: Option<String>,
}

impl RollupSlice for StatSlice {
    type Entity = daily_stat::Entity;

    const COLUMNS: &'static [daily_stat::Column] =
        &[daily_stat::Column::Day, daily_stat::Column::GroupName];
    const DAY_COLUMN: Option<daily_stat::Column> = Some(daily_stat::Column::Day);

    fn to_condition(&self) -> Condition {
        let mut cond = Condition::all().add(daily_stat::Column::Day.eq(self.day.clone()));
        if let Some(group) = &self.group_name {
            cond = cond.add(daily_stat::Column::GroupName.eq(group.clone()));
        }
        cond
    }

    fn day(&self) -> Option<UtcDay> {
        self.day.parse().ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StatMeasures {
    pub(super) total: i64,
}

impl RollupMeasures for StatMeasures {
    type Entity = daily_stat::Entity;

    const COLUMNS: &'static [daily_stat::Column] = &[daily_stat::Column::Total];

    fn zero() -> Self {
        Self { total: 0 }
    }

    fn to_column_values(&self) -> Vec<(daily_stat::Column, Value)> {
        vec![(daily_stat::Column::Total, Value::from(self.total))]
    }

    fn from_query_result(row: &QueryResult) -> Result<Self, DbErr> {
        Ok(Self {
            total: row.try_get("", "total")?,
        })
    }
}

#[derive(Clone)]
pub(super) struct FixedClock(Arc<Mutex<DateTimeUtc>>);

impl FixedClock {
    pub(super) fn new(now: DateTimeUtc) -> Self {
        Self(Arc::new(Mutex::new(now)))
    }

    pub(super) fn set(&self, now: DateTimeUtc) {
        *self.0.lock().unwrap() = now;
    }
}

impl RollupClock for FixedClock {
    fn now(&self) -> DateTimeUtc {
        *self.0.lock().unwrap()
    }
}

/// 版本 1 按记录条数计数，版本 2 按 `qty` 求和。
#[derive(Clone)]
pub(super) struct StatRollupSpec<const V: i32 = 1> {
    pub(super) rebuildable_from: UtcDay,
    pub(super) per_group_day_slices: bool,
    pub(super) recompute_calls: Arc<AtomicUsize>,
}

impl<const V: i32> StatRollupSpec<V> {
    pub(super) fn new(rebuildable_from: UtcDay) -> Self {
        Self {
            rebuildable_from,
            per_group_day_slices: false,
            recompute_calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(super) fn with_per_group_day_slices(mut self) -> Self {
        self.per_group_day_slices = true;
        self
    }
}

#[async_trait]
impl<const V: i32> RollupSpec for StatRollupSpec<V> {
    type Key = StatKey;
    type Slice = StatSlice;
    type Measures = StatMeasures;

    const NAME: &'static str = "audit_daily_stats";
    const VERSION: i32 = V;

    fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>> {
        let source = RollupSourceSpec::<raw_item::Entity, StatSlice>::one(
            raw_item::Column::UpdatedAt,
            |row| {
                Some(StatSlice {
                    day: row.day.clone(),
                    group_name: Some(row.group_name.clone()),
                })
            },
        );
        vec![Box::new(source)]
    }

    async fn recompute(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slices: &[Self::Slice],
    ) -> Result<BTreeMap<Self::Key, Self::Measures>, RollupError> {
        self.recompute_calls.fetch_add(1, Ordering::SeqCst);
        let mut results: BTreeMap<StatKey, StatMeasures> = BTreeMap::new();
        for slice in slices {
            let mut query = raw_item::Entity::find()
                .filter(raw_item::Column::Day.eq(slice.day.clone()))
                .filter(raw_item::Column::UpdatedAt.lt(snapshot.moment()));
            if let Some(group) = &slice.group_name {
                query = query.filter(raw_item::Column::GroupName.eq(group.clone()));
            }
            let rows = query
                .all(snapshot.txn())
                .await
                .map_err(|err| RollupError::Storage(err.to_string()))?;
            for row in rows {
                let key = StatKey {
                    day: row.day,
                    group_name: row.group_name,
                };
                let cell = results.entry(key).or_insert_with(StatMeasures::zero);
                if V == 1 {
                    cell.total += 1;
                } else {
                    cell.total += row.qty;
                }
            }
        }
        Ok(results)
    }

    async fn day_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
    ) -> Result<Vec<Self::Slice>, RollupError> {
        if !self.per_group_day_slices {
            return Ok(vec![StatSlice {
                day: day.to_string(),
                group_name: None,
            }]);
        }
        let rows = raw_item::Entity::find()
            .filter(raw_item::Column::Day.eq(day.to_string()))
            .filter(raw_item::Column::UpdatedAt.lt(snapshot.moment()))
            .all(snapshot.txn())
            .await
            .map_err(|err| RollupError::Storage(err.to_string()))?;
        let groups: BTreeSet<String> = rows.into_iter().map(|r| r.group_name).collect();
        if groups.is_empty() {
            return Ok(vec![StatSlice {
                day: day.to_string(),
                group_name: None,
            }]);
        }
        Ok(groups
            .into_iter()
            .map(|group| StatSlice {
                day: day.to_string(),
                group_name: Some(group),
            })
            .collect())
    }

    fn rebuildable_from(&self) -> UtcDay {
        self.rebuildable_from
    }
}

pub(super) async fn setup_db() -> Arc<DatabaseConnection> {
    let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let manager = SchemaManager::new(db.as_ref());
    for migration in RollupStore::migrations(DEFAULT_TABLE_PREFIX) {
        migration.up(&manager).await.unwrap();
    }
    let schema = Schema::new(db.get_database_backend());
    manager
        .create_table(schema.create_table_from_entity(raw_item::Entity))
        .await
        .unwrap();
    manager
        .create_table(schema.create_table_from_entity(daily_stat::Entity))
        .await
        .unwrap();
    db
}

pub(super) async fn insert_raw(
    db: &DatabaseConnection,
    day: UtcDay,
    group: &str,
    qty: i64,
    at: DateTimeUtc,
) {
    let model = raw_item::ActiveModel {
        day: sea_orm::Set(day.to_string()),
        group_name: sea_orm::Set(group.to_owned()),
        qty: sea_orm::Set(qty),
        updated_at: sea_orm::Set(at),
        ..Default::default()
    };
    raw_item::Entity::insert(model).exec(db).await.unwrap();
}

pub(super) async fn read_totals(db: &DatabaseConnection, day: UtcDay) -> BTreeMap<String, i64> {
    daily_stat::Entity::find()
        .filter(daily_stat::Column::Day.eq(day.to_string()))
        .all(db)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.group_name, row.total))
        .collect()
}

pub(super) async fn set_total(db: &DatabaseConnection, day: UtcDay, group: &str, total: i64) {
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "UPDATE audit_daily_stats SET total = ? WHERE day = ? AND group_name = ?",
        [
            Value::from(total),
            Value::from(day.to_string()),
            Value::from(group.to_owned()),
        ],
    ))
    .await
    .unwrap();
}

pub(super) async fn run_cmd(
    ctx: &AppCtx,
    path: &[&str],
    args: &ParsedArgs,
) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == path)
        .unwrap_or_else(|| panic!("command {path:?} is not declared"));
    let parsed = (registration.parse)(args).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

pub(super) fn parsed_args(pairs: &[(&'static str, &str)]) -> ParsedArgs {
    let mut args = ParsedArgs::new();
    for &(name, value) in pairs {
        args.push(name, value);
    }
    args
}
