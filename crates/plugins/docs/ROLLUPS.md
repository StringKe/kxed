# 增量预聚合

[官方插件](README.md)

报表按 5 分钟重算发生变化的数据，整批完成后再推进查询截止时间。多实例共享写锁和报表缓存时用 `cache-redis`。见[报表教程](../../../docs/guide/30-rollups.md)。

```mermaid
flowchart LR
    write["业务写库 + ctx.rollup_mark(&txn, &slice)"] --> ledger["账本表 rollup_marks / rollup_windows"]
    ledger --> tick["5 分钟刻度 run_tick（持写锁 + 一致快照 C）"]
    tick --> diff["切片重算 + 逐格 Diff + 分批写入"]
    diff --> cutoff["末批推进全局水位线 C"]
    cutoff --> report["ctx.report_cutoff() 截断查询与按 C 缓存"]
    cutoff --> worker["按天回填 / 版本重建 / 每晚重扫纠偏"]
```

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "rollups",
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

本例按项目、UTC 日期和分组累计事件数与金额。启动服务会在 SQLite 中建好来源表、汇总表和账本表。要手动观察水位线，在应用的 `config` 目录中准备两个文件。

| 文件 | 内容 |
| --- | --- |
| `database.toml` | `url = "sqlite://rollups.sqlite?mode=rwc"` |
| `rollups.toml` | `scheduler_enabled = false` |

把下面的代码放在应用入口。增量扫描只重算受影响的项目和分组，按天回填时用 `None` 选中整天，覆盖已删除来源行的旧汇总格。`rebuildable_from` 要按实际数据保留期设置。

<!-- 不编译：主包应用入口，启动依赖本地 SQLite 配置和应用迁移 -->
```rust,ignore
use kxed::plugins::rollups::{
    RollupError, RollupKey, RollupMeasures, RollupSlice, RollupSource, RollupSourceSpec,
    RollupSpec, RollupStore, RollupsPlugin, SnapshotCtx, UtcDay, DEFAULT_TABLE_PREFIX,
};
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{
    ColumnTrait, Condition, DbErr, EntityTrait, QueryFilter, Schema,
};
use kxed::plugins::seaorm::sea_orm_migration::{
    MigrationName, MigrationTrait, MigratorTrait, SchemaManager,
};
use kxed::plugins::seaorm::{async_trait, MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use std::collections::BTreeMap;

pub mod raw_event {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "raw_events")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub project_id: i64,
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
        pub project_id: i64,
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
pub struct EventRollupKey {
    #[rollup(column = "ProjectId")]
    pub project_id: i64,
    #[rollup(column = "Day")]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, RollupSlice)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventRollupSlice {
    #[rollup(column = "ProjectId")]
    pub project_id: Option<i64>,
    #[rollup(column = "Day", day)]
    pub day: String,
    #[rollup(column = "GroupName")]
    pub group_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, RollupMeasures)]
#[rollup(entity = event_rollup::Entity)]
pub struct EventRollupMeasures {
    #[rollup(column = "Events", default = 0)]
    pub events: i64,
    #[rollup(column = "AmountSum", default = 0)]
    pub amount_sum: i64,
}

struct EventRollupSpec;

#[async_trait]
impl RollupSpec for EventRollupSpec {
    type Key = EventRollupKey;
    type Slice = EventRollupSlice;
    type Measures = EventRollupMeasures;
    const NAME: &'static str = "event_rollups";
    const SLICES_PER_CALL: usize = 150;

    fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>> {
        use raw_event::Column as C;
        let source = RollupSourceSpec::<raw_event::Entity, Self::Slice>::one(C::UpdatedAt, |row| {
            Some(EventRollupSlice {
                project_id: Some(row.project_id),
                day: row.day.clone(),
                group_name: Some(row.group_name.clone()),
            })
        })
        .with_watched_columns(&[C::ProjectId, C::Day, C::GroupName]);
        vec![Box::new(source)]
    }

    async fn recompute(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slices: &[Self::Slice],
    ) -> Result<BTreeMap<Self::Key, Self::Measures>, RollupError> {
        use raw_event::Column as C;
        let mut results = BTreeMap::new();
        if slices.is_empty() {
            return Ok(results);
        }
        let mut scope = Condition::any();
        for slice in slices {
            let mut part = Condition::all().add(C::Day.eq(slice.day.clone()));
            if let Some(project) = slice.project_id {
                part = part.add(C::ProjectId.eq(project));
            }
            if let Some(group) = &slice.group_name {
                part = part.add(C::GroupName.eq(group.clone()));
            }
            scope = scope.add(part);
        }
        let rows = raw_event::Entity::find()
            .filter(scope)
            .filter(C::UpdatedAt.lt(snapshot.moment()))
            .all(snapshot.txn())
            .await
            .map_err(|err| RollupError::Storage(err.to_string()))?;
        for row in rows {
            let key = EventRollupKey {
                project_id: row.project_id,
                day: row.day,
                group_name: row.group_name,
            };
            let cell = results.entry(key).or_insert_with(EventRollupMeasures::zero);
            cell.events += 1;
            cell.amount_sum += row.amount;
        }
        Ok(results)
    }

    async fn day_slices(
        &self,
        _snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
    ) -> Result<Vec<Self::Slice>, RollupError> {
        Ok(vec![EventRollupSlice {
            project_id: None,
            day: day.to_string(),
            group_name: None,
        }])
    }

    fn rebuildable_from(&self) -> UtcDay {
        UtcDay::from_ymd(2026, 1, 1).expect("valid UTC day")
    }
}

struct Migrator;
struct CreateEventTables;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        let mut migrations = RollupStore::migrations(DEFAULT_TABLE_PREFIX);
        migrations.push(Box::new(CreateEventTables));
        migrations
    }
}

impl MigrationName for CreateEventTables {
    fn name(&self) -> &str {
        "m20260101_000001_create_event_tables"
    }
}

#[async_trait]
impl MigrationTrait for CreateEventTables {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(raw_event::Entity)).await?;
        manager.create_table(schema.create_table_from_entity(event_rollup::Entity)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(event_rollup::Entity).to_owned()).await?;
        manager.drop_table(Table::drop().table(raw_event::Entity).to_owned()).await
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(RollupsPlugin::new().with_rollup(EventRollupSpec))
        .run()
        .await
}
```

运行 `cargo run` 完成迁移后，在同一目录另开终端执行 `cargo run -- rollups run` 和 `cargo run -- rollups status`，检查 `event_rollups` 的版本与水位线。要对照写入和查询结果，跟随[报表教程](../../../docs/guide/30-rollups.md)运行带 HTTP 接口的示例。

示例把命中的行读入内存。数据量大时按项目拆分整日切片，并在同一快照中用数据库分组求和。需要共享报表缓存时，启用 `cache-redis` 并在 `RollupsPlugin` 之前注册 `CachePlugin::new()`。

## 声明报表与更新数据

### 强类型契约与派生宏

三个派生宏直接引用 SeaORM 的 `Entity` 与 `Entity::Column` 枚举，写错列名、漏列或类型不匹配都会在编译阶段失败：

| 派生宏 / Trait | 职责与核心属性 |
| --- | --- |
| `#[derive(RollupKey)]` | 绑定汇总表唯一键，需标注 `#[rollup(entity = ...)]` 及每字段 `#[rollup(column = "...")]` |
| `#[derive(RollupSlice)]` | 绑定重算切片范围，自动生成按 200 片分批的 SeaQuery `Condition`；`Option<T>` 字段为 `None` 时匹配整段范围；日期列加 `day` 标记 |
| `#[derive(RollupMeasures)]` | 绑定指标列与零值（`#[rollup(column = "...", default = 0)]`），供引擎做逐格 Diff 与归零清理 |
| `RollupSourceSpec` | 声明来源表的游标列、回看窗口（`.with_lookback(Duration)`，默认 `2m`）、延迟成熟时长（`.with_delayed_by(Duration)`）、MySQL/TiDB 索引提示（`.with_index_hint(...)`）与落桶监视列（`.with_watched_columns(...)`）；来源表没有游标列时用 `RollupSourceSpec::marked_only()`，见[只靠打标的来源](#只靠打标的来源) |
| `RollupSpec` | 声明 `NAME`、`VERSION`（默认 `1`，口径升级时递增触发自动按天回填）、`SLICES_PER_CALL`（默认 `500`）及 `sources`、`recompute`、`day_slices`、`rebuildable_from` |

在 `recompute` 内判断业务截止或延迟成熟时，应统一读取 `snapshot.moment()` 作为快照时刻 `C`，不要直接调用系统当前时钟，确保任意时间重跑结果一致。

### 只靠打标的来源

来源表没有 `updated_at` 这类游标列，又不能给事实行加列时（如财务流水），用 `RollupSourceSpec::marked_only()` 声明。引擎不扫这张表，每个刻度只重算写路径同事务登记的切片，每晚按 `rescan_days` 重扫兜底。
每个刻度读取 `[上次水位线 - rollups.mark_lookback, 本次水位线)` 的标记（默认回看 `2m`，与游标来源默认 `lookback` 一致）。打标早于上次水位线、但事务在该刻度快照之后才提交时，下一刻度仍会读到它；回看窗口内重复读到的切片会再重算一次，汇总结果不变。

<!-- 不编译：沿用快速接入的实体与切片类型 -->
```rust,ignore
fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>> {
    vec![Box::new(RollupSourceSpec::<deposit::Entity, Self::Slice>::marked_only())]
}
```

- 新增、改值、改分组和硬删除都要在同一事务调用 `ctx.rollup_mark::<R>(&txn, &slice)`。改分组时同时登记旧切片和新切片。
- 写入护栏对这张表的 UPDATE 与 DELETE 未打标时报 `MissingRollupMark`，不再要求刷游标列。`.with_watched_columns(...)` 可把 UPDATE 检查收窄到落桶与指标列，`register_untracked_column` 登记的列仍然豁免。
- 护栏不检查 INSERT。新增行漏打标时，要等每晚重扫才会补上。
- 同一张汇总表可以混用游标来源和只靠打标的来源。

### 同事务打标与写入护栏

修改日期或分组后，游标扫描只能看到新切片。硬删除后，游标连来源行也看不到。用 `ctx.rollup_mark::<R>(&txn, &slice).await?` 在业务写入的同一事务内登记旧切片，写入失败时一起回滚。

下例沿用快速接入的实体和 `EventRollupSpec`。调用前由应用检查项目权限，`project_id` 取自授权结果。更新条件包含旧日期和分组，防止并发改组后仍按旧值登记。

<!-- 不编译：复用快速接入的实体、汇总规范和项目授权结果 -->
```rust,ignore
use kxed::plugins::rollups::{untracked, within_marked_tx, RollupClock, SystemRollupClock};
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use kxed::prelude::*;
use raw_event::Column as C;

async fn move_event_group(
    ctx: &AppCtx,
    project_id: i64,
    event_id: i64,
    new_group: String,
) -> Result<(), AppErr> {
    let txn = ctx.begin_transaction().await?;
    within_marked_tx(async {
        let old = raw_event::Entity::find_by_id(event_id)
            .filter(C::ProjectId.eq(project_id))
            .one(&txn)
            .await?
            .ok_or_else(AppErr::not_found)?;
        let old_slice = EventRollupSlice {
            project_id: Some(project_id),
            day: old.day.clone(),
            group_name: Some(old.group_name.clone()),
        };
        ctx.rollup_mark::<EventRollupSpec>(&txn, &old_slice).await?;
        let changed = raw_event::Entity::update_many()
            .col_expr(C::GroupName, Expr::value(new_group))
            .col_expr(C::UpdatedAt, Expr::value(SystemRollupClock.now()))
            .filter(C::Id.eq(event_id))
            .filter(C::ProjectId.eq(project_id))
            .filter(C::Day.eq(old.day))
            .filter(C::GroupName.eq(old.group_name))
            .exec(&txn)
            .await?;
        if changed.rows_affected != 1 {
            return Err(AppErr::conflict("事件已变更，请重新读取"));
        }
        Ok::<_, AppErr>(())
    })
    .await?;
    txn.commit().await?;
    Ok(())
}

async fn update_non_rollup_column(
    write: impl std::future::Future<Output = Result<(), AppErr>>,
) -> Result<(), AppErr> {
    untracked("仅更新与汇总无关的备注列", write).await
}
```

### 确认写入检查是否生效

`within_marked_tx` 让当前异步任务记录已打标的汇总表。上例展示如何保存旧切片。要检查 SQL，还需通过 `WriteGuard` 包装的连接或事务执行写入。直接用原始连接执行的 SQL 不经过这层检查。

1. 用 `ctx.rollups()?.write_guard().guard_connection(db)` 取得 `GuardedConnection`。调用它的 `begin` 得到 `GuardedTransaction`，需要访问原生事务时用 `txn()`。
2. 通过包装对象的 `execute_raw` 或 `execute_unprepared` 写入，检查已登记来源表的更新或删除。开发环境可设 `rollups.write_guard_mode = "enforce"`，不符合规则时返回 409 `database_violation`。默认 `warn` 仅记日志，`off` 关闭检查。`RollupsPlugin::with_guard_mode` 可覆盖配置。
3. 用 `with_untracked_column("users", "remember_token")` 排除与汇总无关的列。单次豁免用 `untracked` 说明原因。迁移使用 `within_migration`。具体检查范围见 [WriteGuard](../src/rollups/guard/mod.rs)。

### 报表水位线与缓存

每个请求只取一次 `ctx.report_cutoff().await?`，让所有卡片使用同一发布水位线 `C`。以下片段用于多租户应用，需由应用提供响应 `OverviewReply` 和读取报表的 `load_overview`。后者用租户 ID 限定可见项目，按 `[start, end)` 查询，返回 `Result<OverviewReply, RollupError>`。响应需派生 `Serialize`、`Deserialize` 和 `ToSchema`。

<!-- 不编译：需应用的 OverviewReply 和按租户取数的 load_overview -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::entity::prelude::DateTimeUtc;
use kxed::prelude::*;
use kxed::tenant::TenantSource;
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ReportRange {
    #[garde(skip)]
    #[schema(value_type = String, format = DateTime)]
    pub start: DateTimeUtc,
    #[garde(skip)]
    #[schema(value_type = String, format = DateTime)]
    pub end: DateTimeUtc,
}

#[query(name = "reports.overview", get = "/api/reports/overview")]
pub async fn overview(ctx: &AppCtx, input: ReportRange) -> Result<OverviewReply, AppErr> {
    let tenant = ctx.tenant_id()?;
    if input.start >= input.end {
        return Err(AppErr::bad_request("开始时间必须早于结束时间"));
    }
    let cutoff = ctx.report_cutoff().await?;
    let Some(end) = cutoff.clamp_end(input.end) else {
        return Err(kxed::plugins::rollups::RollupError::CutoffNotPublished.into());
    };
    if input.start >= end {
        return Err(AppErr::conflict("该时段的报表尚未发布"));
    }
    let reply = cutoff
        .remember(
            "overview",
            &(tenant.as_str(), input.start, end),
            Duration::from_secs(300),
            || load_overview(ctx, tenant.as_str(), input.start, end),
        )
        .await?;
    Ok(reply)
}
```

`ReportCutoff` 提供的核心方法：

| 方法 | 行为说明 |
| --- | --- |
| `published_at()` | 返回全局已发布水位线 `C`（冷启动首次刻度前为 `None`） |
| `clamp_end(requested)` | 将查询终点截断至不超过 `C`，保证读汇总表与细表口径严格一致 |
| `lag()` / `is_lagging()` | 返回当前水位线滞后时长，及是否落后超过 3 个 `tick_interval` |
| `rebuilding::<R>()` | 查询某张汇总表口径升级或按天重算尚未到达的最近 UTC 日期 |
| `remember(report, params, ttl, compute)` | 按报表名、参数和已发布水位线缓存。已注册 `CachePlugin` 时使用其后端，否则使用进程内 512 项 LRU。未发布时直接执行计算 |

[报表缓存](../src/rollups/cutoff.rs)只对传入的参数生成键。租户、访问范围、时区等会改变结果的条件都要放进 `params`，并在查询中应用相同限制。水位线推进后会使用新键。

### 跨服务增量事实流（FactFeed）

需要将本服务的标准化业务事实稳定暴露给下游数仓或其他服务对账时，用 `SourceFacts` 注册多张来源表 `FactSourceSpec`，并配合 `require_published_cutoff` 与 `into_fact_http_response` 挂载增量拉取与按日计数接口：

- **严格水位线门控**：`list_facts` 仅返回 `updated_at < cutoff` 的记录，按 `(updated_at, fact, source_id)` 确定性归并翻页。通过 `FactPageOptions` 传入 `since_cursor`（`SinceCursor`）与 `limit`（默认每页 `200` 条，上限 `1000` 条）；复合游标 `SinceCursor.id`（`<fact>:<source_id>`）最长 `256` 字节，生成与接收共用同一校验规则，超限时在交付当前页前报错。冷启动水位线未发布时 `cutoff_not_published_response()` 自动返回 503 并带 `Retry-After: 60`。
- **列类型要求**：`FactSourceSpec` 配置的 `amount_column` 支持常见整数列（`BIGINT`、`INTEGER`、`SMALLINT`、`TINYINT` 及常见无符号整数，溢出 `i64` 时报错，允许 `NULL`）；`voided_column` 支持布尔列（`BOOLEAN`）与常见整数列（非零视为已作废，允许 `NULL`）；`currency_column` 需为文本列（允许 `NULL`）。已配置列无法按上述类型解码时直接报错并指出列名，不会静默回退为有效或空值。
- **每日对账**：`count_facts` 按 UTC 自然日与 `cutoff` 统计每日事实条数，支持为 MySQL/TiDB 配置 `.with_count_index_hint(...)`。

### 账本表迁移与测试辅助

默认在应用 `Migrator::migrations()` 前面并入 `RollupStore::migrations(DEFAULT_TABLE_PREFIX)`，建立 `kxed_rollup_windows` 和 `kxed_rollup_marks`。启动提示账本表缺失时，检查迁移是否已执行、连接和表名是否一致。

- 改前缀时让 `rollups.table_prefix` 或 `with_table_prefix` 和迁移参数一致。自定两个表名时给 `with_tables` 和 `RollupStore::migrations_for` 同一份 `RollupTables`。也可以用 `with_store` 注入 `RollupLedgerStore`。
- 变更业务表结构后可调用 `ctx.rollups()?.record_schema_changed().await?` 记录 `schema_changed_at`，避免后续快照使用旧结构。

集成测试中无需等待真实定时调度，可经 `RollupsPlugin::with_clock(...)` 注入确定性物理时钟，或直接调用 `refresh_rollup_slices` / `refresh_rollup_day` / `rollups.run_tick_at(cutoff)` 同步完成单轮重算与发布。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | ---: | --- |
| `rollups.table_prefix` | `kxed_` | 账本表名前缀。不能为空，以字母开头，只含 `[a-z0-9_]`，最长 32 字节 |
| `rollups.tick_interval` | `5m` | 实时刻度间隔，范围 `1s..=1h` |
| `rollups.offset_duration` | `15s` | 刻度过后延迟开轮偏移，范围 `0s..=tick_interval` |
| `rollups.rescan_hour` | `3` | 每晚自动重扫纠偏的 UTC 小时，范围 `0..=23` |
| `rollups.rescan_days` | `9` | 每晚自动重扫覆盖的近 N 天，范围 `1..=90` |
| `rollups.max_rows_per_tx` | `20000` | 单写事务净变更行上限，范围 `1..=200000`；超限自动分批并在末批推水位线 |
| `rollups.max_recompute_bytes` | `67108864`（64 MiB） | 单批切片重算估算内存上限，范围 `4 KiB..=2 GiB`；超限自动对半拆批防 OOM |
| `rollups.mark_retention` | `48h` | `rollup_marks` 待重算标记保留期，范围 `1m..=30d` |
| `rollups.mark_lookback` | `2m` | 读取待重算标记时向水位线前多看的时长，范围 `0s..=1h`；覆盖打标后延迟提交的事务 |
| `rollups.gc_lifetime` | `10m` | 数据库快照 GC 保留窗口，范围 `2m..=7d`；落后超过窗口减 2 分钟时自动跳过中间刻度 |
| `rollups.rebuild_delay` | `10m` | 排期按天重算前的延迟保护时长，范围 `0s..=1h` |
| `rollups.crash_pause_duration` | `24h` | 单日连续崩溃触发熔断后的暂停时长，范围 `1m..=7d` |
| `rollups.crash_limit` | `3` | 单日连续崩溃熔断阈值，范围 `1..=100` |
| `rollups.write_guard_mode` | `warn` | 来源表写入护栏模式：`off`、`warn` 或 `enforce` |
| `rollups.tidb_as_of_enabled` | `true` | TiDB 后端是否启用 `AS OF TIMESTAMP` 历史快照读（失败自动回退会话级 `tidb_snapshot`） |
| `rollups.scheduler_enabled` | `true` | 服务进程是否启动后台刻度与按天工作循环（独立 worker 部署可设为 `false`） |

## 多实例、运维命令、错误码与指标

### 多实例防脑裂与版本保护

- 默认 SQL 存储使用本地互斥锁。启用缓存后还通过缓存后端申请 `rollups:<prefix>write_lock` 并续租，用 `DoneDays` 标记已处理日期。持锁进程崩溃后，其他实例需等待租约失效。后台 `rollups-scheduler` 仅在 `worker` / `all` 角色运行并接入 `BackgroundDrain`（响应 `/drain/tasks` 暂停与恢复）。
- 多实例启用自动调度时，注册 [CachePlugin](CACHE.md) 并设 `cache.backend = "redis"`（`rollups.scheduler_enabled = true` 且未配共享缓存时，在多进程预检中按 `cache` 本地数据面拦截，运行期仅在承载后台工作的角色检查锁后端）。将 `cache` 加入 `fabric.allow_process_local` 只会放宽检查，进程内缓存无法协调不同实例。
- **滚动升级护栏**：每张汇总表在账本中记录 `version`。若旧版本实例读取到账本 `version` 大于自身 `R::VERSION`，本轮直接跳过且不覆盖新口径结果；新版本上线后自动排期按天重建并逐日追平。

### 运维命令

先运行 `rollups status` 查看发布进度，再用 `rollups check` 核对具体范围。需要重算时，给 `run`、`worker run`、`refresh` 或 `crash reset` 增加 `--dry-run` 即可[预览参数和账本状态](../src/rollups/commands/dry_run.rs)，不会推进水位线。

| CLI 命令 | 作用 |
| --- | --- |
| `rollups status` | 查看全部汇总表的代码版本、账本版本、已发布水位线、重算/重扫区间与熔断状态 |
| `rollups run` | 立即执行一轮实时刻度增量重算并推进全局发布水位线 |
| `rollups worker run [--max-days <n>]` | 执行待办按天回填、版本重建、每晚漂移重扫与过期标记清理（`n` 范围 `1..=3650`） |
| `rollups check <name> (--from <YYYY-MM-DD> --to <YYYY-MM-DD> \| --slice <JSON>)` | 在已发布水位线处只读重算并逐格比对存量汇总，发现漂移时以非零退出并报 `database_mismatch` |
| `rollups refresh <name> --from <YYYY-MM-DD> --to <YYYY-MM-DD>` | 排期整段 UTC 日期范围的全量按天重算（破坏性命令，非交互终端需加 `--force`） |
| `rollups crash reset <name> [<YYYY-MM-DD>]` | 清除指定汇总表的单日连崩计数与熔断暂停状态（破坏性命令，非交互终端需加 `--force`） |

### 错误码与 Prometheus 指标

| `RollupError` | HTTP | `AppErr` 错误码 |
| --- | --- | --- |
| `InvalidRequest` | 400 | `invalid_rollup_request` |
| `NotFound` | 404 | `not_found` |
| `StaleVersion` | 409 | `database_stale` |
| `UnmarkedSourceWrite` | 409 | `database_violation` |
| `CutoffNotPublished`、`Unavailable` | 503 | `database_unavailable` |
| `Busy` | 503 | `database_busy` |
| `NotRegistered` | 500 | `state_not_registered` |
| `Storage` | 500 | `database_failed` |

| 指标 | 类型与标签 | 含义 |
| --- | --- | --- |
| `kxed_rollup_lag_seconds` | Gauge | 全局发布水位线相对数据库物理时钟的滞后秒数 |
| `kxed_rollup_drift_total` | Counter（`name`） | 每晚重扫纠偏发现并修正的漂移汇总格总数 |
| `kxed_rollup_round_duration_seconds` | Histogram | 单轮刻度增量重算与写入发布总耗时（秒） |
| `kxed_rollup_written_rows_total` | Counter（`name`） | 累计写入汇总表的净变更行数 |
