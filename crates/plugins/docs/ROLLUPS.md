# 增量预聚合（Rollups）

> 归属 [kxed](https://crates.io/crates/kxed) 插件生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包主页](https://crates.io/crates/kxed)

基于 SeaORM 强类型派生宏的增量预聚合引擎，面向报表汇总、运营看板与跨服务对账。系统以 5 分钟刻度在四库一致只读快照（TiDB `AS OF TIMESTAMP`、PostgreSQL / MySQL `REPEATABLE READ READ ONLY`、SQLite 一致读事务）内发现变更并重算切片，按逐格 Diff 写入净变化行，最终在单一全局水位线 `C` 原子发布。完整可运行工程见 [增量预聚合教程](../../../docs/guide/30-rollups.md)。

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

在 `Cargo.toml` 开启主包 `kxed` 的 `rollups` 与数据库驱动特性（多实例防脑裂写锁与跨实例报表缓存一并开启 `cache` 或 `cache-redis`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "rollups",
    "seaorm-sqlite",
    "seaorm-migration",
    "cache",
] }
```

使用三个派生宏在编译期将唯一键、切片与指标列绑定到 SeaORM `Entity`，实现 `RollupSpec` 并在 `Migrator` 最前面并入 `RollupStore::migrations(DEFAULT_TABLE_PREFIX)`：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use async_trait::async_trait;
use kxed::plugins::cache::CachePlugin;
use kxed::plugins::rollups::{
    RollupError, RollupKey, RollupMeasures, RollupSlice, RollupSource, RollupSourceSpec,
    RollupSpec, RollupStore, RollupsPlugin, SnapshotCtx, UtcDay, DEFAULT_TABLE_PREFIX,
};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;
use std::collections::BTreeMap;
use std::time::Duration;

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
    pub project_id: i64,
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

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations")))
        .plugin(CachePlugin::new())
        .plugin(RollupsPlugin::new().with_rollup(EventRollupSpec))
        .run()
        .await
}
```

## 核心用法

### 强类型契约与派生宏

三个派生宏直接引用 SeaORM 的 `Entity` 与 `Entity::Column` 枚举，写错列名、漏列或类型不匹配都会在编译阶段失败：

| 派生宏 / Trait | 职责与核心属性 |
| --- | --- |
| `#[derive(RollupKey)]` | 绑定汇总表唯一键，需标注 `#[rollup(entity = ...)]` 及每字段 `#[rollup(column = "...")]` |
| `#[derive(RollupSlice)]` | 绑定重算切片范围，自动生成按 200 片分批的 SeaQuery `Condition`；`Option<T>` 字段为 `None` 时匹配整段范围；日期列加 `day` 标记 |
| `#[derive(RollupMeasures)]` | 绑定指标列与零值（`#[rollup(column = "...", default = 0)]`），供引擎做逐格 Diff 与归零清理 |
| `RollupSourceSpec` | 声明来源表的游标列、回看窗口（`.with_lookback(Duration)`，默认 `2m`）、延迟成熟时长（`.with_delayed_by(Duration)`）、MySQL/TiDB 索引提示（`.with_index_hint(...)`）与落桶监视列（`.with_watched_columns(...)`） |
| `RollupSpec` | 声明 `NAME`、`VERSION`（默认 `1`，口径升级时递增触发自动按天回填）、`SLICES_PER_CALL`（默认 `500`）及 `sources`、`recompute`、`day_slices`、`rebuildable_from` |

在 `recompute` 内判断业务截止或延迟成熟时，应统一读取 `snapshot.moment()` 作为快照时刻 `C`，不要直接调用系统当前时钟，确保任意时间重跑结果一致。

### 同事务打标与写入护栏

当业务修改了影响分片归属的落桶列（例如调整事件日期、修改分组）或硬删除了来源行，单靠游标扫描无法发现旧切片已失效，须在同一数据库事务内调用 `ctx.rollup_mark::<R>(&txn, &slice).await?`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed::plugins::rollups::{untracked, within_marked_tx};
use kxed::prelude::*;

async fn move_event_group(
    ctx: &AppCtx,
    event_id: i64,
    old_slice: EventRollupSlice,
    new_group: String,
) -> Result<(), AppErr> {
    let txn = ctx.db()?.begin_write().await?;
    within_marked_tx(async {
        ctx.rollup_mark::<EventRollupSpec>(&txn, &old_slice).await?;
        // 在同一事务内更新 raw_events 的 group_name 与 updated_at...
        Ok::<_, AppErr>(())
    })
    .await?;
    txn.commit().await?;
    Ok(())
}

async fn update_non_rollup_column(ctx: &AppCtx) -> Result<(), AppErr> {
    untracked("refresh auxiliary note unrelated to rollups", async {
        // 明确与汇总口径无关且有意不刷游标列的批量写
        Ok(())
    })
    .await
}
```

写入护栏（`WriteGuard`）可监督所有已登记来源表的 `UPDATE` / `DELETE`：

- **三种运行模式**：`rollups.write_guard_mode` 支持 `off`、`warn`（默认，写告警日志不阻断）与 `enforce`（开发测试推荐，直接返回 409 `database_violation`），也可用 `RollupsPlugin::with_guard_mode(...)` 覆写。
- **连接包装与豁免**：调用 `ctx.rollups()?.write_guard().guard_connection(db)` 得到 `GuardedConnection`；与汇总无关的常改列可在插件构造时通过 `.with_untracked_column("users", "remember_token")` 豁免，数据库迁移期间用 `within_migration(...)` 自动跳过打标和护栏检查。

### 报表水位线与缓存

业务报表接口每次请求只调用一次 `ctx.report_cutoff().await?` 获取 `ReportCutoff`，统一对齐到同一发布水位线 `C`，避免多张卡片看到不同时刻的数据：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::prelude::*;
use std::time::Duration;

#[query(name = "reports.overview", get = "/api/reports/overview")]
pub async fn overview(ctx: &AppCtx, input: ReportRange) -> Result<OverviewReply, AppErr> {
    let cutoff = ctx.report_cutoff().await?;
    let Some(end) = cutoff.clamp_end(input.end) else {
        return Err(kxed::plugins::rollups::RollupError::CutoffNotPublished.into());
    };
    let reply = cutoff
        .remember("overview", &(input.start, end), Duration::from_secs(300), || async {
            // 读取 event_rollups 汇总表组装报表...
            Ok(OverviewReply::default())
        })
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
| `remember(report, params, ttl, compute)` | 以 `(report, params, C)` 为键缓存报表结果；启用 `CachePlugin` 走共享缓存，否则自动退回进程内 512 容量 LRU 缓存；水位线推进后新旧版本自动隔离 |

### 跨服务增量事实流（FactFeed）

需要将本服务的标准化业务事实稳定暴露给下游数仓或其他服务对账时，用 `SourceFacts` 注册多张来源表 `FactSourceSpec`，并配合 `require_published_cutoff` 与 `into_fact_http_response` 挂载增量拉取与按日计数接口：

- **严格水位线门控**：`list_facts` 仅返回 `updated_at < cutoff` 的记录，按 `(updated_at, fact, source_id)` 确定性归并翻页（`SinceCursor` 默认每页 `500` 条，上限 `5000` 条）；冷启动水位线未发布时 `cutoff_not_published_response()` 自动返回 503 并带 `Retry-After: 60`。
- **每日对账**：`count_facts` 按 UTC 自然日与 `cutoff` 统计每日事实条数，支持为 MySQL/TiDB 配置 `.with_count_index_hint(...)`。

### 账本表迁移与测试辅助

在应用 `Migrator::migrations()` 最前面并入 `RollupStore::migrations(DEFAULT_TABLE_PREFIX)`，自动建立 `<prefix>rollup_windows` 与 `<prefix>rollup_marks` 两张账本表（默认前缀 `kxed_`，仅允许小写字母、数字与 `_`，最长 32 字节）。表结构变更迁移后可调用 `ctx.rollups()?.record_schema_changed().await?` 写入 `schema_changed_at`，避免后续快照读取旧结构。

集成测试中无需等待真实定时调度，可经 `RollupsPlugin::with_clock(...)` 注入确定性物理时钟，或直接调用 `refresh_rollup_slices` / `refresh_rollup_day` / `rollups.run_tick_at(cutoff)` 同步完成单轮重算与发布。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | ---: | --- |
| `rollups.table_prefix` | `kxed_` | 账本表名前缀，仅允许 `[a-z0-9_]` 且以字母开头或为空，最长 32 字节 |
| `rollups.tick_interval` | `5m` | 实时刻度间隔，范围 `1s..=1h` |
| `rollups.offset_duration` | `15s` | 刻度过后延迟开轮偏移，范围 `0s..=tick_interval` |
| `rollups.rescan_hour` | `3` | 每晚自动重扫纠偏的 UTC 小时，范围 `0..=23` |
| `rollups.rescan_days` | `9` | 每晚自动重扫覆盖的近 N 天，范围 `1..=90` |
| `rollups.max_rows_per_tx` | `20000` | 单写事务净变更行上限，范围 `1..=200000`；超限自动分批并在末批推水位线 |
| `rollups.max_recompute_bytes` | `67108864`（64 MiB） | 单批切片重算估算内存上限，范围 `4 KiB..=2 GiB`；超限自动对半拆批防 OOM |
| `rollups.mark_retention` | `48h` | `rollup_marks` 待重算标记保留期，范围 `1m..=30d` |
| `rollups.gc_lifetime` | `10m` | 数据库快照 GC 保留窗口，范围 `2m..=7d`；落后超过窗口减 2 分钟时自动跳过中间刻度 |
| `rollups.rebuild_delay` | `10m` | 排期按天重算前的延迟保护时长，范围 `0s..=1h` |
| `rollups.crash_pause_duration` | `24h` | 单日连续崩溃触发熔断后的暂停时长，范围 `1m..=7d` |
| `rollups.crash_limit` | `3` | 单日连续崩溃熔断阈值，范围 `1..=100` |
| `rollups.write_guard_mode` | `warn` | 来源表写入护栏模式：`off`、`warn` 或 `enforce` |
| `rollups.tidb_as_of_enabled` | `true` | TiDB 后端是否启用 `AS OF TIMESTAMP` 历史快照读（失败自动回退会话级 `tidb_snapshot`） |
| `rollups.scheduler_enabled` | `true` | 服务进程是否启动后台刻度与按天工作循环（独立 worker 部署可设为 `false`） |

## 多实例、运维命令、错误码与指标

### 多实例防脑裂与版本保护

- **跨实例写锁与并发回填协调**：单实例使用进程内互斥锁；注册 `CachePlugin`（多实例启用后台调度时强制配置 `cache.backend = "redis"`，除非在 `fabric.allow_process_local` 豁免 `cache`）后自动叠加分布式租约锁 `rollups:<prefix>write_lock`（120 秒租约自动续租，节点崩溃后迅速释放）与 `DoneDays` 已完成日标记，防止多实例并发重算同一刻度或重复回填同一天。
- **滚动升级护栏**：每张汇总表在账本中记录 `version`。若旧版本实例读取到账本 `version` 大于自身 `R::VERSION`，本轮直接跳过且不覆盖新口径结果；新版本上线后自动排期按天重建并逐日追平。

### 运维命令

| CLI 命令 | 作用 |
| --- | --- |
| `rollups status` | 查看全部汇总表的代码版本、账本版本、已发布水位线、重算/重扫区间与熔断状态 |
| `rollups run` | 立即执行一轮实时刻度增量重算并推进全局发布水位线 |
| `rollups worker run [--max-days <n>]` | 执行待办按天回填、版本重建、每晚漂移重扫与过期标记清理（`n` 范围 `1..=3650`） |
| `rollups check <name> (--from <YYYY-MM-DD> --to <YYYY-MM-DD> \| --slice <JSON>)` | 在已发布水位线处只读重算并逐格比对存量汇总，发现漂移时以非零退出并报 `database_mismatch` |
| `rollups refresh <name> --from <YYYY-MM-DD> --to <YYYY-MM-DD>` | 排期整段 UTC 日期范围的全量按天重算（破坏性命令，非交互终端需加 `--force`） |
| `rollups crash reset <name> [<YYYY-MM-DD>]` | 清除指定汇总表的单日连崩计数与熔断暂停状态（破坏性命令，非交互终端需加 `--force`） |

### 错误码与 Prometheus 指标

`RollupError` 转换为 `AppErr` 时，按错误原因映射至稳定 HTTP 状态码与错误码：`InvalidRequest` 为 400 `invalid_rollup_request`，`NotFound` 为 404 `not_found`，`StaleVersion` 为 409 `database_stale`，`UnmarkedSourceWrite` 为 409 `database_violation`，`CutoffNotPublished` / `Unavailable` 为 503 `database_unavailable`，`Busy` 为 503 `database_busy`，`NotRegistered` 为 500 `state_not_registered`，`Storage` 为 500 `database_failed`。

| 指标 | 类型与标签 | 含义 |
| --- | --- | --- |
| `kxed_rollup_lag_seconds` | Gauge | 全局发布水位线相对数据库物理时钟的滞后秒数 |
| `kxed_rollup_drift_total` | Counter（`name`） | 每晚重扫纠偏发现并修正的漂移汇总格总数 |
| `kxed_rollup_round_duration_seconds` | Histogram | 单轮刻度增量重算与写入发布总耗时（秒） |
| `kxed_rollup_written_rows_total` | Counter（`name`） | 累计写入汇总表的净变更行数 |
