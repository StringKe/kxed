# 增量预聚合（Rollups）

把两条结账事件写入 SQLite，手动推进一次水位线，按日期和分组汇总。再运行一轮，检查原始事件没有被重复累计。

## 创建工程与强类型汇总表

新建 `Cargo.toml`。

```toml
[package]
name = "guide-rollups"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite", "seaorm-migration", "rollups"] }
```

新建 `config/database.toml`。服务和运维命令是两个进程，请从同一项目目录运行，让它们打开同一个 SQLite 文件。

```toml
url = "sqlite://rollups.sqlite?mode=rwc"
```

新建 `config/rollups.toml`。关闭自动调度，手动运行时仍按 5 分钟计算水位线。

```toml
tick_interval = "5m"
scheduler_enabled = false
```

新建 `src/rollup.rs`。原始表 `raw_events` 每个事件占一行。汇总表 `event_rollups` 的主键是日期和分组，同一天的两笔 `checkout` 只占一行。5 分钟决定何时发布新数据，汇总粒度仍然是天。

```rust
use kxed::plugins::rollups::{
    RollupError, RollupKey, RollupMeasures, RollupSlice, RollupSource, RollupSourceSpec,
    RollupSpec, RollupStore, SnapshotCtx, UtcDay, DEFAULT_TABLE_PREFIX,
};
use kxed::plugins::seaorm::async_trait;
use kxed::plugins::seaorm::sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter,
};
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub mod raw_event {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "raw_events")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub day: String,
        pub group_name: String,
        pub amount: i64,
        pub updated_at: DateTimeUtc,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod event_rollup {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "event_rollups")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub day: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub group_name: String,
        pub events: i64,
        pub amount_sum: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, RollupKey)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventKey {
    #[rollup(column = "Day")]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, RollupSlice)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventSlice {
    #[rollup(column = "Day", day)]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, RollupMeasures)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventMeasures {
    #[rollup(column = "Events", default = 0)]
    pub events: i64,
    #[rollup(column = "AmountSum", default = 0)]
    pub amount_sum: i64,
}

#[derive(Clone)]
pub struct EventRollupSpec;

#[async_trait]
impl RollupSpec for EventRollupSpec {
    type Key = EventKey;
    type Slice = EventSlice;
    type Measures = EventMeasures;

    const NAME: &'static str = "event_rollups";
    const VERSION: i32 = 1;

    fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>> {
        let source = RollupSourceSpec::<raw_event::Entity, EventSlice>::one(
            raw_event::Column::UpdatedAt,
            |row| {
                Some(EventSlice {
                    day: row.day.clone(),
                    group_name: Some(row.group_name.clone()),
                })
            },
        )
        .with_lookback(Duration::from_secs(120))
        .with_watched_columns(&[raw_event::Column::Day, raw_event::Column::GroupName]);
        vec![Box::new(source)]
    }

    async fn recompute(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slices: &[Self::Slice],
    ) -> Result<BTreeMap<Self::Key, Self::Measures>, RollupError> {
        let cutoff = snapshot.moment();
        let mut results: BTreeMap<EventKey, EventMeasures> = BTreeMap::new();
        for slice in slices {
            let mut query = raw_event::Entity::find()
                .filter(raw_event::Column::Day.eq(slice.day.clone()))
                .filter(raw_event::Column::UpdatedAt.lt(cutoff));
            if let Some(group) = &slice.group_name {
                query = query.filter(raw_event::Column::GroupName.eq(group.clone()));
            }
            let rows = query
                .all(snapshot.txn())
                .await
                .map_err(|error| RollupError::Storage(error.to_string()))?;
            for row in rows {
                let key = EventKey { day: row.day, group_name: row.group_name };
                let entry = results.entry(key).or_insert_with(EventMeasures::zero);
                entry.events += 1;
                entry.amount_sum += row.amount;
            }
        }
        Ok(results)
    }

    async fn day_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
    ) -> Result<Vec<Self::Slice>, RollupError> {
        let day_text = day.to_string();
        let rows = raw_event::Entity::find()
            .filter(raw_event::Column::Day.eq(day_text.clone()))
            .all(snapshot.txn())
            .await
            .map_err(|error| RollupError::Storage(error.to_string()))?;
        let groups: BTreeSet<String> = rows.into_iter().map(|row| row.group_name).collect();
        Ok(groups
            .into_iter()
            .map(|group| EventSlice { day: day_text.clone(), group_name: Some(group) })
            .collect())
    }

    fn rebuildable_from(&self) -> UtcDay {
        UtcDay::from_ymd(2026, 1, 1).expect("valid fixed day")
    }
}

pub struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut all = RollupStore::migrations(DEFAULT_TABLE_PREFIX);
        all.push(Box::new(CreateEventTables));
        all
    }
}

struct CreateEventTables;

impl MigrationName for CreateEventTables {
    fn name(&self) -> &str {
        "m20261129_000002_create_guide_rollup_tables"
    }
}

#[async_trait]
impl MigrationTrait for CreateEventTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS raw_events (\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             day TEXT NOT NULL, \
             group_name TEXT NOT NULL, \
             amount BIGINT NOT NULL, \
             updated_at TEXT NOT NULL)",
        )
        .await?;
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS event_rollups (\
             day TEXT NOT NULL, \
             group_name TEXT NOT NULL, \
             events BIGINT NOT NULL DEFAULT 0, \
             amount_sum BIGINT NOT NULL DEFAULT 0, \
             PRIMARY KEY (day, group_name))",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared("DROP TABLE IF EXISTS event_rollups").await?;
        db.execute_unprepared("DROP TABLE IF EXISTS raw_events").await?;
        Ok(())
    }
}
```

## 编写事件写入与水位线报表接口

新建 `src/main.rs`，注册数据库迁移和 `EventRollupSpec`。写入接口将原始事件和待重算标记放在同一事务中，提交成功后才返回 `recorded`。此时还没有更新报表。

```rust
mod rollup;

use kxed::plugins::rollups::{
    sub_duration, RollupClock, RollupsPlugin, SystemRollupClock, UtcDay,
};
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, EntityTrait, QueryOrder, Set, TransactionTrait,
};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use rollup::{event_rollup, raw_event, EventRollupSpec, EventSlice, Migrator};
use std::time::Duration;

async fn record_event(
    ctx: AppCtx,
    Path((group, amount)): Path<(String, i64)>,
) -> Result<String, AppErr> {
    let occurred = sub_duration(SystemRollupClock.now(), Duration::from_secs(600));
    let day = UtcDay::from_datetime(occurred).to_string();
    let db = ctx.db()?;
    let txn = db.begin().await?;
    raw_event::ActiveModel {
        day: Set(day.clone()),
        group_name: Set(group.clone()),
        amount: Set(amount),
        updated_at: Set(occurred),
        ..Default::default()
    }
    .insert(&txn)
    .await?;
    let slice = EventSlice { day, group_name: Some(group.clone()) };
    ctx.rollup_mark::<EventRollupSpec>(&txn, &slice).await?;
    txn.commit().await?;
    Ok(format!("recorded {group} {amount}\n"))
}

async fn read_report(ctx: AppCtx) -> Result<String, AppErr> {
    let cutoff = ctx.report_cutoff().await?;
    let published = cutoff.published_at().is_some();
    let rows = cutoff
        .remember("events_summary", &"all", Duration::from_secs(60), || async {
            let db = ctx.db().map_err(|error| kxed::plugins::rollups::RollupError::Storage(error.to_string()))?;
            let items = event_rollup::Entity::find()
                .order_by_asc(event_rollup::Column::GroupName)
                .all(db.as_ref())
                .await
                .map_err(|error| kxed::plugins::rollups::RollupError::Storage(error.to_string()))?;
            Ok(items
                .into_iter()
                .map(|row| format!("{} events={} amount={}", row.group_name, row.events, row.amount_sum))
                .collect::<Vec<_>>())
        })
        .await?;
    Ok(format!("published={published} {}\n", rows.join(",")))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("guide_rollups")))
        .plugin(RollupsPlugin::new().with_rollup(EventRollupSpec))
        .routes(|router| {
            router
                .route("/events/{group}/{amount}", post(record_event))
                .route("/report", get(read_report));
        })
        .run()
        .await
}
```

示例把事件时间设在 10 分钟前，以便第一轮就能纳入统计。默认情况下，[执行器](../../crates/plugins/src/rollups/engine/round.rs)先从数据库时间减去 15 秒，再向下取整到 5 分钟边界。`recompute` 只统计 `updated_at` 早于该边界的记录，刚好等于边界的记录要等下一轮。

`published` 表示是否已有全局水位线。`remember` 按报表名、参数和水位线缓存结果，未发布时仍会执行查询。示例直接读取汇总表的所有行。需要按日期限制结果时，调用方要把截止时间写入查询条件。

## 验证

以下输出以空库为前提。若目录里已有上次练习的 `rollups.sqlite`，可改用一个新文件并保留原库。启动服务，等迁移完成。

```bash run
cargo run
```

另开终端写入两条 `checkout` 事件，运行一轮预聚合，再查报表。

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/events/checkout/120
curl --fail --silent -X POST http://127.0.0.1:8080/events/checkout/80
cargo run -- rollups run | awk '/^(written_rows|recomputed_slices)/ {print $1, $2}'
cargo run -- rollups status | awk 'NR==2 {print $1, $2}'
curl --fail --silent http://127.0.0.1:8080/report
```

预期输出如下。

```text output
recorded checkout 120
recorded checkout 80
written_rows 1
recomputed_slices 1
event_rollups 1
published=true checkout events=2 amount=200
```

先看最后一行，核对两笔金额 `120 + 80 = 200`。然后对照中间三行判断这次计算做了什么。

| 输出 | 含义 |
| --- | --- |
| `written_rows 1` | 写入了一行汇总数据，原始表仍然有两条事件 |
| `recomputed_slices 1` | 两笔事件落在同一 UTC 日期和分组，去重后只需重算一个切片 |
| `event_rollups 1` | `rollups status` 的前两列是汇总名称和代码版本。这里的 `1` 来自 `EventRollupSpec::VERSION` |

要确认实际发布时间，单独执行 `cargo run -- rollups status`，保留 [`published_at` 列](../../crates/plugins/src/rollups/commands/mod.rs)。如果两个请求按回拨后的时间分属两个 UTC 日期，报表会出现两行同名分组。排查时核对 `day`，示例输出省略了这个字段。

## 核对重复计算

保留数据库，停写后再次运行 `cargo run -- rollups run`，再查 `/report`。同一切片仍应是 `events=2 amount=200`。两次运行可能处在同一刻度，重算行数可以变化。

`recompute` 会重新读取受影响切片的原始事件，从零开始求和。若看到 `events=4 amount=400`，先检查 `raw_events` 是否多了两条记录。示例的写入接口每次都会插入新行，重复发送 HTTP 请求和重跑汇总命令的效果不同。

实际接入时，写入端应按业务事件编号去重，去掉 10 分钟的演示回拨，并按原始数据保留期设置 `rebuildable_from`。如果允许改期、改组或删除事件，还要在同一事务中[标记原切片](../../crates/plugins/docs/ROLLUPS.md)，以便重算旧分组。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 服务启动报错提示账本表缺失 | `Migrator::migrations()` 未加入 `RollupStore::migrations(prefix)`，或未执行迁移 | 把 `RollupStore::migrations(DEFAULT_TABLE_PREFIX)` 合并进 `Migrator`，或先跑 `migrate up` |
| 命令查不到服务写入的数据或表 | 使用了内存 SQLite，或两个进程的工作目录不同 | 比对两个进程读取的 `config/database.toml` 和实际数据库路径，使用同一文件 |
| 新写入事件在本轮没有出现 | `updated_at` 尚未早于本轮水位线 | 对照 `published_at` 检查时间。示例关闭了自动调度，跨过下一刻度后需再次手动运行 |

继续阅读 [增量预聚合插件参考](../../crates/plugins/docs/ROLLUPS.md)、[迁移](06-migrations.md)、[运维命令](04-commands.md)。
