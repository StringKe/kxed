# 连接关系数据库

选择 `seaorm-sqlite`、`seaorm-postgres` 或 `seaorm-mysql`，注册 `SeaOrmPlugin`。初次接入见[数据库教程](../../../docs/guide/05-database.md)和[迁移教程](../../../docs/guide/06-migrations.md)。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

在应用配置文件中指定数据库地址和连接数。

```toml
[database]
url = "sqlite://data/app.db?mode=rwc"
max_connections = 20
```

在应用构建链上调用 `.plugin(SeaOrmPlugin::new())`。处理请求时用 `let db = ctx.db()?;` 取得连接。

| 需求 | 入口 |
| --- | --- |
| 读取记录 | [连接句柄](#连接句柄) · [路由模型绑定](#路由模型绑定) · [分页](#分页) |
| 安全写入 | [事务与重试](#事务与冲突重试) · [多租户](#多租户作用域) · [乐观锁](#乐观锁) |
| 定义表与字段 | [迁移](#业务表迁移) · [审计](#审计实体) · [加密列](#加密列) · [附件列](#附件列) |
| 建立测试库 | [Seeder](#seeder) · [测试数据](#测试数据) |
| 配置和排障 | [参数](#config) · [具名连接](#具名连接) · [读写分离](#读写分离) · [慢语句和指标](#慢语句与数据库指标) |

## 连接句柄

请求、Task、Cron 与事件订阅统一通过 `ctx.db()?` 获取主库连接池（`Arc<DatabaseConnection>`），具名库用 `ctx.db_of("name")?`，只读副本用 `ctx.read_db()?`：

- **框架封装方法传 `&db` 或 `&txn`**：`PaginateJson`、`#[tenant]`、`#[lock_version]`、`audit::*` 与 `Factory` 的连接参数统一接收 `&impl AsConnection`，无论是 `ctx.db()?` 返回的池还是 `ctx.transaction` 闭包里的事务句柄，直接传 `&db` 或 `&txn` 即可。
- **SeaORM 原生方法传 `&*db`**：调用 `.all(&*db)`、`.one(&*db)`、`ActiveModelTrait::insert(model, &*db)` 等原生 SeaORM 方法时，对 `Arc` 解引用一层传入 `&*db`。SeaORM 的 `DbErr` 在 handler 与 Procedure 中可直接用 `?` 转为 `AppErr`。

## 路由模型绑定

`Found<Entity>` 自动按主键查询单行记录，在 Procedure 契约与原生 HTTP 路由中均可直接使用（普通实体写 `impl RouteBinding for Entity {}` 启用；标注了 `#[tenant]` 或 `#[audit]` 的实体由宏自动生成实现，自动过滤当前租户并排除软删除行）：

<!-- 不编译：示意 Procedure Found 绑定与强制对象策略校验 -->
```rust,ignore
use kxed::plugins::seaorm::Found;
use kxed::prelude::*;

#[query(name = "notes.get", can = "view", get = "/api/notes/{id}")]
pub async fn get_note(_ctx: &AppCtx, Found(note): Found<note::Entity>, _id: Id<i64>) -> Result<note::Model, AppErr> {
    Ok(note)
}
```

使用 `Found<E>` 的 `#[query]` 和 `#[mutation]` 必须声明 `can`。取行后由 [`Authorizer`](../../runtime/src/procedure/bind.rs) 判定。每组动作至少允许一个，所有组都要通过。

| 判断结果 | 响应 |
| --- | --- |
| 目标动作被拒绝，但可 `view` | 403 |
| 同时缺少 `view`，或记录不存在 | 404 `not_found` |

列表批量绑定用 `ProcedureBind::bind_many`。原生 HTTP 路由可以从 URL 提取路径参数。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppErr, Json};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugins::seaorm::{Found, RouteBinding};

pub mod team {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "teams")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}

    impl kxed_plugins::seaorm::RouteBinding for Entity {
        const PARAM: Option<&'static str> = Some("team");
    }
}

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "team_notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub team_id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

impl RouteBinding for Entity {
    const PARAM: Option<&'static str> = Some("note");
}

async fn show(Found(team): Found<team::Entity>, Found(note): Found<Entity>) -> Result<Json<Model>, AppErr> {
    if note.team_id != team.id {
        return Err(AppErr::not_found());
    }
    Ok(Json(note))
}
```

绑定结局与多参数规则：

| 请求情形 | 返回结局 |
|---|---|
| 主键命中（租户实体属于当前租户且未被软删除） | handler 拿到 `Model` |
| 主键不存在、属于其他租户或已软删除 | 404 `not_found` |
| 路径参数无法解析为主键类型（支持 `i64`、`i32`、`Uuid`、`String` 单列主键） | 400 `invalid_path` |
| 多参数路由未通过 `PARAM`、`#[tenant(param = "..")]` 或 `#[audit(param = "..")]` 指明参数名 | 500 `invalid_path` |
| 租户实体但请求身份无租户 | 403 `tenant_required` |

需在回收站路由中加载已软删除的记录时，改用提取器 `FoundWithTrashed<Entity>`（仅适用于 `#[audit]` 实体，租户隔离照常生效）。

## 分页

提供声明式列表白名单与自定义查询收尾两套分页接口，统一返回 `Collection<Model>`（结构见 [分页响应说明](../../core/src/handler/pagination/README.md)）：

- **`ListSpec` + `ctx.list`（日常列表首选）**：在 `#[query]` 中接收 `ListInput`，用 `const SPEC: ListSpec = ListSpec::new().sort(..).search(..).filter(..)` 声明允许客户端传入的排序、搜索、筛选与游标列（未列入白名单的字段返 422 `validation_failed`），自动套用实体的租户与软删除过滤；开启回收站 `with_trashed(slot)` 或父级展开 `parent(col, slot)` 时还会自动校验对应槽位的角色权限。
  - **结构化高级筛选与大表索引限制**：`ListInput` 新增可选字段 `filter_rules: Vec<FilterRule>`（结构化 `{field, op, value, value_to}`）与 `filter_match: Option<FilterMatch>`（`all`/`any`），并支持扁平 `_from`/`_to`/`_min`/`_max`/`_prefix`/`_contains`/`_ne`/`_null` 后缀筛选。在大表场景中：
    - 用 `ListSpec::search_prefix(&[..])` 替代通用 `.search(..)` 生成右侧通配 `LIKE 'prefix%'` 以命中 B-Tree 索引；
    - 用 `ListSpec::filter_specs(&[FilterColumnSpec::exact("status").indexed(), FilterColumnSpec::date_range("created_at").indexed(), FilterColumnSpec::prefix("code").indexed()])` 为每列细粒度声明允许的语义种类（`exact` / `range` / `date_range` / `prefix` / `contains` / `custom`）及 `.allow_ne()` / `.allow_null()` / `.without_in()` / `.without_or()`；
    - 调用 `ListSpec::strict_index()` 与编译期检查 `.assert_indexed()` 会在编译期/初始化期拦截未标记 `.indexed()` 的列、前导通配 `Contains`（`FilterSpecKind::Contains`）及普通 `search(...)`；默认关闭或用 `.allow_filter_or()` / `.with_max_filter_rules(n)` 控制 `OR` 组合与单次规则条数上限（默认不超过 `MAX_FILTER_RULES = 16`）。
- **`PaginateJson`（复杂联表或手写条件查询）**：在自定义 `Select<Entity>` 链末尾调用：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, Collection, CursorQuery, PageQuery};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, QueryOrder};
use kxed_plugins::seaorm::{AppCtxDatabase, PaginateJson};

#[derive(Clone, Debug, PartialEq, DeriveEntityModel, serde::Serialize)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

async fn index(page: PageQuery, ctx: AppCtx) -> Result<Collection<Model>, AppErr> {
    let db = ctx.db()?;
    Entity::find().order_by_asc(Column::Id).paginate_json(&db, &page).await
}

async fn feed(query: CursorQuery, ctx: AppCtx) -> Result<Collection<Model>, AppErr> {
    let db = ctx.db()?;
    Entity::find().cursor_json_desc(&db, &query, [Column::Id]).await
}
```

| 方法 | 行为与注意事项 |
|---|---|
| `paginate_json(db, &page)` | 页码分页（先 `COUNT` 再取页，查询需自带确定的 `order_by`）；结果可接 `.map(View::from)` 转换 DTO |
| `cursor_json(db, &query, by)` / `cursor_json_desc` | 升序/降序游标分页（多读 1 条判断是否有下一页，不跑 `COUNT`）；`by` 为 1..=8 个非空唯一组合列（如 `[Column::CreatedAt, Column::Id]`，时间列统一用 `DateTimeUtc`），非法 `after` 游标返 400 `invalid_page` |

## 事务与冲突重试

`ctx.transaction(attempts, work)` 在主库上开启事务执行闭包（具名连接用 `ctx.transaction_of(name, attempts, work)`，仅持连接池用 `kxed_plugins::seaorm::transaction(&db, attempts, work)`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::AppCtxDatabase;

async fn transfer(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.transaction(3, |txn| async move {
        txn.execute_unprepared("UPDATE accounts SET balance = balance - 10 WHERE id = 1").await?;
        txn.execute_unprepared("UPDATE accounts SET balance = balance + 10 WHERE id = 2").await?;
        Ok(())
    })
    .await?;
    Ok("transferred")
}
```

- **遇锁冲突与死锁自动重放**：遇到 503 `database_busy`（死锁、序列化冲突、锁等待超时或 SQLite `BUSY`/`LOCKED`）时自动回滚并以 `10ms × 2^(n-1)`（上限 160ms）随机抖动退避重放，最多尝试 `attempts` 次（越过 `ctx.deadline()` 不再重放；SQLite 自动以 `BEGIN IMMEDIATE` 开启写事务）。
- **外部副作用后置**：重放会从头再次运行闭包，调用第三方 HTTP 或发送通知应放在 `transaction` 成功返回之后；需与数据库事务原子同提交的后台任务请调用 `.within(&txn)`。闭包结束时不得在外部残留持有 `txn` 引用。

### 带超时的事务取消与回滚确认

外层直接对 SeaORM `DatabaseTransaction` 套 `tokio::time::timeout` 后 `drop(tx)` 只会把 `ROLLBACK` 写入本地协议缓冲，并不会向数据库发送在途语句取消；若在途语句正阻塞在另一行锁上，该事务先前持有的行锁会一直保留到阻塞解除或归还检查超时。

需要单次事务级预算（且不改动连接池全局 `statement_timeout`）时，使用 `kxed_plugins::seaorm::transaction_for(&db, options, work)`（或 `ctx.transaction_for(options, work)`、`ctx.timed_transaction_of(name, options, work)`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, IsolationLevel};
use kxed_plugins::seaorm::{
    transaction_for, RollbackConfirmation, TimedTransactionError, TransactionTimeoutOptions,
};
use std::time::Duration;

async fn update_within_budget(db: &kxed_plugins::seaorm::DatabaseConnection) -> Result<(), AppErr> {
    let options = TransactionTimeoutOptions::new(Duration::from_millis(20))
        .with_cleanup(Duration::from_secs(2))
        .with_isolation_level(IsolationLevel::ReadCommitted);

    match transaction_for(db, options, |txn| async move {
        txn.execute_unprepared("UPDATE accounts SET balance = balance - 10 WHERE id = 1").await?;
        txn.execute_unprepared("UPDATE accounts SET balance = balance + 10 WHERE id = 2").await?;
        Ok(())
    })
    .await
    {
        Ok(()) => Ok(()),
        Err(err) => {
            let (app_err, rollback) = err.split();
            if let Some(rollback) = rollback {
                match rollback.await {
                    RollbackConfirmation::Confirmed => {}
                    RollbackConfirmation::TimedOut { .. }
                    | RollbackConfirmation::Isolated { .. } => {
                        tracing::warn!("transaction connection isolated after timeout");
                    }
                }
            }
            Err(app_err)
        }
    }
}
```

- **执行与清理流程**：`transaction_for` 超过 `options.budget()` 后立即返回 `TimedTransactionError::TimedOut { phase, rollback }` 以守住调用方延迟预算，并在后台任务中完成清理（即使丢弃 `RollbackHandle` 后台任务仍继续执行）：
  1. 优先非阻塞借用池内空闲连接，池满或 `max_connections = 1` 时按连接池配置直连建立独立控制连接，向 MySQL 发送 `KILL QUERY <session_id>`、向 TiDB 发送 `KILL TIDB QUERY <session_id>`（语法受限时回退 `KILL QUERY`）、向 PostgreSQL 发送 `pg_cancel_backend(pid)`。
  2. 排空被取消语句的回包并在 MySQL/TiDB 上用单调序号校验协议流同步，恢复本事务临时修改的会话变量并执行显式 `ROLLBACK` 等待服务端确认。
  3. **严格的 `Confirmed` 语义**：只有能证明服务端已回滚且本事务不会再持有或获得任何锁时，才返回 `RollbackConfirmation::Confirmed` 并将干净连接放回池里（非 TiDB 的 MySQL 与 PostgreSQL 在 `KILL QUERY` / `pg_cancel_backend` + 排空校验 + `ROLLBACK` 全部成功时返回 `Confirmed`；TiDB 仅在**未触发在途取消**的普通错误回滚路径，如业务报错、`3572 NOWAIT` 或 `1205 innodb_lock_wait_timeout` 下返回 `Confirmed`）。
  4. **TiDB 在途语句取消一律隔离并确认会话退出**：
     - TiDB 7.0+ 默认开启 `tidb_pessimistic_txn_fair_locking = ON`（TiKV `WakeUpModeForceLock`），`transaction_for` 与 `CancellableTransaction` 仍在 TiDB 上尽力对本会话临时设为 `OFF` 并在正常结束前恢复（未恢复由 RAII 守卫隔离连接不回池），以防止被阻塞键在阻塞者回滚后被强行加锁；在已识别为 TiDB 的连接池上，登记时会将 `CONNECTION_ID()`、`@@version` 与 `@@SESSION.tidb_pessimistic_txn_fair_locking` 合并为单次 `SELECT` 往返，仍按本次连接实际返回的 `@@version` 判定取消语义，遇 `1193` 未知系统变量时自动回退基础查询并降级缓存（MySQL、PostgreSQL、SQLite 行为不变）。
     - 但即便 `fair_locking = OFF`，当 TiDB 执行跨 Region 多键悲观写（如含多个唯一索引的 `INSERT`/`UPDATE`）并被 `KILL TIDB QUERY` 取消时，TiDB 客户端 `KVTxn.lockKeys` 会把已取消的 `ctx` 传给异步 `asyncPessimisticRollback`，导致同语句在其他 Region 已先拿到锁的兄弟键回滚失败（`[kv] pessimisticRollback failed: context canceled`）且未进入 `memBuf`，后续 `ROLLBACK` 与 `KILL TIDB <session_id>` 均无法立刻释放该孤儿悲观锁（须等 TiKV `ManagedLockTTL` 约 20s 过期后由锁解析器清理）。
     - 因此 TiDB 只要发生**在途语句取消**，`can_confirm_after_cancel()` 恒为 `false`：先在连接上显式 `ROLLBACK` 立即释放前置已持锁，再登记隔离票据硬关闭客户端连接不回池，发送 `KILL TIDB <session_id>` 并轮询 `CLUSTER_PROCESSLIST`（受限时回退 `PROCESSLIST`）**确认服务端会话已退出**后，返回 `RollbackConfirmation::Isolated { session_terminated: true, .. }`（绝不回报 `Confirmed`）。
  5. 取消失败、协议错位、会话恢复失败、回滚报错、超时或闭包泄露事务句柄时，登记隔离票据使归还钩子立即硬关闭该连接（计入 `kxed_database_release_close_total{reason="quarantined"}`，绝不回池），并发送终止会话指令（`KILL [TIDB] <session_id>` / `pg_terminate_backend`）确认会话退出。
- **事务局部锁等待上限**：不改动全局配置，可通过 `TransactionTimeoutOptions::with_lock_wait_timeout(Duration)` 或 `CancellableTransaction::set_lock_wait_timeout(Duration)` 为单笔事务单独设锁等待上限：MySQL/TiDB 向上取整为 `1..=3600` 秒的 `SET SESSION innodb_lock_wait_timeout` 并在事务结束前自动恢复原值（最小粒度 1s；20ms 级短路请结合客户端 `timeout_at` + `cancel_and_rollback()` 或语句级 `FOR UPDATE NOWAIT`）；PostgreSQL 使用事务级 `SET LOCAL lock_timeout`（毫秒级）；SQLite 返回 `database_backend_unsupported`。生产使用托管库（如 TiDB Cloud Essential）前，须先在只读连接上用 `SHOW VARIABLES` 与一次 `SET SESSION` 核对 `tidb_pessimistic_txn_fair_locking` 与 `innodb_lock_wait_timeout` 是否放行。
- **`AppErr` 映射**：`Begin`/`Body` 阶段超时转 `AppErr` 为 503 `database_transaction_timeout`（`FailureClass::NotExecuted`，`may_have_executed() == false`）；`Commit` 阶段超时为 504 `database_transaction_timeout`（`FailureClass::Indeterminate`，`may_have_executed() == true`）。
- **自管事务的单条语句超时取消（`CancellableTransaction`）**：若整笔事务由业务自行持有（含排队、多阶段读写与提交，不能用同一短预算框死整笔事务），仅需为其中某一步设独立语句预算（如 20ms `tokio::time::timeout_at`），可用 `CancellableTransaction::register(&db, txn).await?` 在已开启的事务上提前登记会话（或用 `CancellableTransaction::begin_on(&db)` / `begin_with_options(&db, options)` 一步开启并登记）；不要在 `transaction_for` 闭包内自行 `timeout_at` 后直接 `return Err`，否则外层按普通业务错误走无取消回滚路径：
  - **防错配**：`CancellableTransaction` 独占持有 `DatabaseTransaction` 与私有服务端会话标识，不暴露 `session_id`、不支持克隆或拆出裸事务；`register` 校验后端一致（须传入开启 `txn` 的同一连接池），取消只作用于登记时的同一条未归还连接。
  - **兼容正常读写与提交**：实现 `Deref<Target = DatabaseTransaction>`、`AsRef<DatabaseTransaction>`、`ConnectionTrait` 与 `AsConnection`（开启 `seaorm-stream` 时含 `StreamTrait`），正常执行 `commit().await` / `rollback().await` 与 `DatabaseTransaction` 完全一致，并在结束前自动恢复临时修改的会话变量。
  - **单条语句超时取消**：语句 `timeout_at` 超时后调用 `tx.cancel_and_rollback()`（或 `cancel_and_rollback_within(cleanup)`）消耗事务，同步立即返回 `RollbackHandle`，后台按与 `transaction_for` 相同的流程执行 `KILL [TIDB] QUERY` / `pg_cancel_backend`、排空校验、会话变量恢复、回滚确认与失败连接隔离。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, IsolationLevel, Statement, TransactionOptions, TransactionTrait};
use kxed_plugins::seaorm::CancellableTransaction;
use std::time::Duration;

async fn self_managed_step_timeout(
    db: &kxed_plugins::seaorm::DatabaseConnection,
    step_stmt: Statement,
) -> Result<(), AppErr> {
    let raw = db
        .begin_with_options(TransactionOptions {
            isolation_level: Some(IsolationLevel::ReadCommitted),
            ..TransactionOptions::default()
        })
        .await?;
    let tx = CancellableTransaction::register(db, raw).await?;

    tx.execute_unprepared("UPDATE accounts SET balance = balance - 10 WHERE id = 1").await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(20);
    match tokio::time::timeout_at(deadline, tx.execute_raw(step_stmt)).await {
        Ok(res) => {
            res?;
            tx.commit().await?;
            Ok(())
        }
        Err(_) => {
            let rollback = tx.cancel_and_rollback();
            let _confirmation = rollback.await;
            Err(AppErr::service_unavailable("admission step timed out"))
        }
    }
}
```
- **不支持的边界**：
  - **SQLite**：`sqlx-sqlite` 不暴露跨连接 `sqlite3_interrupt`，无法取消已在 worker 线程上执行的阻塞语句；超时后仅做有界回滚与连接隔离，业务侧应避免在 SQLite 事务内执行长耗时操作。
  - **`COMMIT` 阶段超时**：`COMMIT` 已发往网络后超时无法确认服务端是否已提交，返回 `TimeoutPhase::Commit` 与 `RollbackConfirmation::Isolated` 且永不回报 `Confirmed`；应用侧须用幂等键查结果后再决定重试。
  - **TiDB 跨 Region 多键悲观写被 `KILL TIDB QUERY` 中断的 ~20s 锁 TTL 边界**：当单条语句锁定多个跨 Region 唯一键/行并在阻塞时被外部 `KILL` 取消，TiDB 内部 `asyncPessimisticRollback` 会因已取消的 `ctx` 失败，导致已先加锁的兄弟键在 TiKV 中残留约 20s（`ManagedLockTTL`），即使随后 `ROLLBACK` 或 `KILL TIDB <session_id>` 确认会话退出也无法提前消除。kxed 对 TiDB 在途取消一律返回 `Isolated` 而绝不谎报 `Confirmed`；应用侧若需彻底避免 20s 兄弟键残锁，应在 SQL 层对冲突热点改用 `SELECT ... FOR UPDATE NOWAIT` 预检短路，或改用事务局部 `with_lock_wait_timeout` / `set_lock_wait_timeout`（≥1s）由 TiKV 自身返回 `1205`（不取消 `ctx`，`asyncPessimisticRollback` 正常完成且零残锁）。
  - **无取消权限或关闭全局 Kill 的多节点 TiDB**：账号缺少 `KILL` 权限，或多节点 TiDB 经代理访问且关闭 `enable-global-kill` 导致控制连接命中其他节点返回 `1094 Unknown thread id` 时，语句取消会失败并转入 `Isolated`（客户端仍硬关闭连接，不回池），但服务端原行锁仍须等到服务端锁等待超时或阻塞方提交/回滚才释放；应用侧应确保 TiDB 开启 `enable-global-kill` 并保持短事务与一致加锁顺序。
  - **绕过 `DatabaseConfig`/`bound_release` 的裸连接池**：未安装归还检查钩子的裸 `sea_orm::Database::connect` 连接池无法在客户端侧消费隔离票据，失败时仅依赖服务端 `KILL` 会话断连触发丢弃；生产环境应通过 `DatabaseConfig` 或 `bound_release` 建池。

## 多租户作用域

多租户共享同一张业务表时，在实体上标注 `#[kxed::tenant]`（默认列名 `tenant_id`，自定义列名写 `#[kxed::tenant(column = "team_id")]`，类型支持非空 `i64`、`Uuid` 或 `String`；MySQL/TiDB 字符串列须用 `utf8mb4_bin` 排序规则）。

标注后，`Entity::find`、`find_by_id` 与 `ActiveModel::insert`/`update`/`delete` 首参全部强制要求传入租户来源，漏传租户的代码在编译期直接报错：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};
use kxed_plugins::seaorm::AppCtxDatabase;

#[kxed_plugins::seaorm::tenant]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

async fn list_orders(ctx: AppCtx) -> Result<Vec<Model>, AppErr> {
    let db = ctx.db()?;
    Ok(Entity::find(&ctx)?.all(&*db).await?)
}

async fn create_order(ctx: AppCtx, title: String) -> Result<Model, AppErr> {
    let db = ctx.db()?;
    let draft = ActiveModel { title: Set(title), ..Default::default() };
    draft.insert(&ctx, &db).await
}
```

确需在运维命令或全局统计中跨租户查询时，显式书写完整 trait 路径 `<Entity as EntityTrait>::find()`。

### 租户从哪里来

首参接收 `&impl TenantSource`，只认服务端已认证的可信身份，严禁从客户端请求参数直接构造：

| 传入值 | 适用上下文 | 说明 |
|---|---|---|
| `&ctx`（`AppCtx`）或 `&tenant`（`CurrentTenant`） | Procedure 与 HTTP handler | 取 primary guard 身份的 `Identity::tenant()`（未登录 401，无租户或格式不规范返 403 `tenant_required`） |
| `&ws`（`Ws`）或 `&request`（`RequestContext`） | WebSocket handler 与中间件 | 取连接升级或准入时认证的身份租户 |
| `&self.who`（`TaskIdentity`） | 后台 Task 与 Resident | 取 `identity.for_task()` 封入载荷的发起人租户 |
| `&TenantId::trusted(value)?` | Cron 定时任务与 CLI 运维命令 | 无请求身份时由服务端显式构造（命令入参 `?` 返 400，库内脏数据 `.map_err(AppErr::invariant)?` 返 500） |

### 读写规则

| 生成方法（泛型版位于 `kxed::tenant::*_in`） | 隔离语义 |
|---|---|
| `Entity::find(&ctx)?` / `Entity::find_by_id(&ctx, id)?` | 自动附加当前租户 `WHERE` 条件，跨租户主键返回 `None` |
| `model.insert(&ctx, db)` / `save(&ctx, db)` | 强制将租户列覆写为当前租户后落库，并回读校验未被数据库触发器篡改 |
| `model.update(&ctx, db)` / `delete(&ctx, db)` | `WHERE` 同时匹配主键与当前租户，目标行属于其他租户时返回 404 `not_found` |
| `Entity::update_many(&ctx, \|u\| ..)?` / `delete_many(&ctx)?` | 返回封闭包装 `TenantUpdateMany`，闭包外再改租户列会编译失败 |
| `Entity::insert(&ctx, model)?.on_conflict_update(keys, cols)?` | 租户安全 Upsert：主键冲突行属于其他租户时绝不覆盖他人数据 |
| `Entity::tenant_condition(&ctx)?` | 生成带表名前缀的租户 `Condition`，供联表查询或 `audit::soft_delete` 组合使用 |

### 冲突结局

`TenantInsert::on_conflict_update` 与 `on_conflict_do_nothing` 在遇到其他租户占用冲突键时的各数据库返回值对照（409 为 `database_unique_violation`，500 为 `database_backend_unsupported`）：

| 执行方法 | PostgreSQL 与 SQLite | MySQL 与 TiDB |
|---|---|---|
| `exec` / `TenantInsertMany::exec` | 跳过跨租户冲突行时返回 409 | 因连接开启 `CLIENT_FOUND_ROWS`，跳过冲突行仍返回成功（影响行数非 0） |
| `exec_without_returning` | 返回实际写入行数（跳过为 0） | 跳过返回 1，更新同租户已有行返回 2（值未变返回 1） |
| `exec_with_returning` | 写入成功返回行，全跳过返 409 | 固定返回 500（无原生 `RETURNING` 区分新写与跳过） |

需要跨数据库完全一致地识别冲突时，建议直接执行普通 `insert` 捕获 409，或在 `ctx.transaction` 内先查后写。

## 乐观锁

防止多人并发编辑静默互相覆盖：在实体上标注 `#[kxed::lock_version]` 并声明 `pub lock_version: i64` 列（建表设 `NOT NULL DEFAULT 0`，自定义列名写 `#[kxed::lock_version(column = "ver")]`），更新时调用 `model.update_checked(&db)`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, ActiveValue::Set};
use kxed_plugins::seaorm::AppCtxDatabase;

#[kxed_plugins::seaorm::lock_version]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "articles")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
    pub lock_version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

async fn rename(ctx: AppCtx, id: i64, version: i64, title: String) -> Result<Model, AppErr> {
    let db = ctx.db()?;
    let change = ActiveModel {
        id: Set(id),
        title: Set(title),
        lock_version: Set(version),
    };
    change.update_checked(&db).await
}
```

- **版本核验与 409 冲突**：`update_checked` 在 `WHERE` 中核对传入的当前版本号并在 `SET` 中自动 `+ 1`；若记录已被他人抢先修改或已删除，返回 409 `database_version_conflict`（未设置 `lock_version` 字段值调它会返 500）。
- **与 `#[tenant]` 叠加**：同时标注两个宏时签名自动变为 `change.update_checked(&ctx, &db)`，同时核对租户与版本号（泛型入口为 `lock_version::update_checked` 与 `tenant::update_checked_in`）。

## 审计实体

1. 在 `#[derive(DeriveEntityModel)]` 前加 `#[kxed::audit]`，注入创建、更新和软删除共[九个审计字段](../../../docs/reference/AUDIT.md)。
2. 操作者 ID 默认 `i64`，也可选 `id = Uuid` 或 `id = String`。启动时检查与 `audit.actor_id_type` 是否一致。
3. 新表用 `audit::columns(dialect, <Entity as Audited>::ID.actor_id_kind())`，存量表用 `audit::add_columns(db, table, kind).await?`。
4. 自定义 `ActiveModelBehavior` 时加 `behavior = false`，在钩子内调用 `audit::before_save` 和 `audit::before_delete`。

### 写入规则

- **自动盖章与禁直接物理删**：`ActiveModel::insert` 与 `update` 自动从 `audit::current_actor()` 和微秒级 `audit::now()` 填充创建/更新信息；直接调 `ActiveModel::delete` 会报错拒绝，请改用下方软删除函数（批量写入用 `audit::insert_many_stamped` 与 `audit::update_many_stamped`，切勿调裸 `Entity::insert`/`update`/`delete` 绕开钩子）。
- **软删除、恢复与定期清理**：
  - `audit::soft_delete::<E>(&db, cond)`：标记软删除时间与操作者（幂等保留首次删除者）。
  - `audit::restore::<E>(&db, cond)`：恢复已软删除记录。
  - `audit::force_delete::<E>(&db, cond)` 与 `audit::prune_deleted::<E>(&db, older_than, batch_size)`：物理删除或按批清理超期回收站数据（见 [审计字段文档](../../../docs/reference/AUDIT.md#定期清理软删除行)）。
  - 查询未删除数据使用 `ctx.list` 或 `audit::find_visible::<E>()`（回收站用 `audit::find_deleted::<E>()`）。

### 变更历史

`#[kxed::audit(history)]` 在同一事务内把字段差异写入 `kxed_audit_log`。它覆盖单行更新、软删除、恢复、物理删除和批量 `audit::update_many_recorded`。

敏感字段标 `#[audit(redact)]` 或使用 `Encrypted<T>`。日志只记录这些字段的列名。

启用变更历史时，把 `audit::history_migrations()` 放在应用 `Migrator::migrations()` 最前面，通过 `audit::history::<Entity>(&db, id)`（多租户用 `audit::history_in`）按时间倒序读取修改记录。

### 业务记录

不对应单行实体修改的业务动作（如导出报表、手工调账），可调用 `audit::record(&db, "orders", "export", payload)` 写入同一张 `kxed_audit_log`（`kind = "record"`），并用 `audit::records(&db, "orders")` 查询。

### 只追加的审计表

在 `Migrator::migrations()` 中紧跟 `audit::history_migrations()` 追加 `audit::append_only_migrations()`，即可在 PostgreSQL、MySQL 与 SQLite 上安装防篡改触发器，禁止任何 `UPDATE` / `DELETE` 修改历史审计日志（TiDB 无触发器，请在数据库账号权限层收回修改权限）。

## 业务表迁移

开启 `seaorm-migration` 特性后，调用 `SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("app.migrations"))` 登记迁移：

- **服务进程自动串行迁移**：服务启动时在建池后、对外暴露连接前获取跨进程迁移锁（PostgreSQL 用事务级 advisory lock，MySQL/TiDB 用 `GET_LOCK`，SQLite 用 `IMMEDIATE` 写事务，默认最多等待 60s）自动执行待跑迁移，失败立即关池退出。
- **CLI 运维命令手动控制**：运行 `./app <command>` 时不触发自动迁移，而是提供以下六条子命令（支持 `--connection <name>` 指定具名库，后四条破坏性命令在非交互终端需加 `--force`）：

| CLI 命令 | 作用 |
|---|---|
| `migrate status` | 查看所有迁移的 `applied` / `pending` 状态（只读） |
| `migrate up [--steps <n>]` | 执行前 `n` 个（默认全部）待执行迁移 |
| `migrate down [--steps <n>]` | 按逆序回滚最近 `n` 个（默认 1 个）迁移（无 `down` 实现报 `migration_no_down`） |
| `migrate reset` | 回滚全部已执行迁移 |
| `migrate refresh [--seed]` | 先 `reset` 再 `up`，加 `--seed` 时随后运行 Seeder |
| `migrate fresh [--seed]` | 开发环境直接删掉所有非 `kxed_` 前缀业务表后重跑全部迁移（保留 `kxed_*` 框架表，业务表命名请勿以 `kxed_` 开头） |

多副本滚动发布兼容建议：数据库表结构变更遵循「先加可空/默认列 -> 下一版停用旧列 -> 再下一版删旧列」的分步演进，大表数据回填放入后台 Task 分批执行，避免长耗时迁移阻塞新副本启动。不注册插件的独立脚本可直接调用 `migrate_serialized`、`down_serialized` 或 `SerializedMigration::begin`。

## Seeder

演示与初始化开发数据实现 `Seeder` 并通过 `.seed::<DemoSeeder>()` 登记，仅在运行 `db seed [--class <NAME>] [--connection <NAME>]` 或 `migrate fresh --seed` 时在共享写事务内执行，服务启动绝不自动运行：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::{SeaOrmPlugin, Seed, Seeder};

struct DemoSeeder;

impl Seeder for DemoSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        db.execute_unprepared("INSERT INTO notes (title) VALUES ('hello')").await?;
        Ok(())
    }
}

fn plugin() -> SeaOrmPlugin {
    SeaOrmPlugin::new().seed::<DemoSeeder>()
}
```

## 具名连接

除主库外，报表仓库或遗留系统数据库可配在 `database.connections.<name>` 下，代码中通过 `ctx.db_of("analytics")?` 访问（连接名未配置返 500 `database_connection_missing`）：

```toml
[database]
url = "postgres://app@db/app"

[database.connections.analytics]
url = "postgres://report@warehouse/analytics"
max_connections = 5
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::AppCtxDatabase;

async fn refresh_report(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let analytics = ctx.db_of("analytics")?;
    analytics.execute_unprepared("REFRESH MATERIALIZED VIEW daily_orders").await?;
    Ok("refreshed")
}
```

运行期具名从属库发生故障时只记告警并让访问它的请求返回 503 `database_unavailable`，不会摘除整个实例的 `/readyz`，避免报表库抖动拖垮核心主业务。

### 读写分离

将只读副本配置为一个具名连接并设置 `database.read_connection = "replica"`，只读查询调用 `ctx.read_db()?`（未配置 `read_connection` 时自动回退主库，代码零改动）：

```toml
[database]
url = "postgres://app@primary/app"
read_connection = "replica"

[database.connections.replica]
url = "postgres://app@replica/app"
```

**同请求写后读防延迟（Sticky Read）**：同一个 HTTP 请求内只要调用过 `ctx.db()`、`ctx.transaction` 或提取过 `Found<E>`，后续的 `ctx.read_db()?` 自动切回主库，确保刚写入的数据立即可见；下一个请求恢复读副本（后台 Task 与 WebSocket 不在单次 HTTP 请求作用域内，写后需立即读最新值时直接调 `ctx.db()?`）。

### 具名连接的迁移与 Seeder

通过 `.migrate_of::<AnalyticsMigrator>("analytics", lock)` 与 `.seed_of::<VisitSeeder>("analytics")` 即可为具名连接独立维护迁移表与演示数据，CLI 命令加上 `--connection analytics` 即可定向操作该库。

## 加密列

手机号、证件号等敏感字段使用 `Encrypted<T>`（数据库列类型设为 `TEXT`），基于 `app.key` 进行带列用途绑定的 AEAD 加密（一列的密文复制到另一列无法解密）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::crypto::AppCtxCrypto;
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugins::seaorm::Encrypted;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(column_type = "Text")]
    pub phone: Encrypted<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

fn phone_of(ctx: &AppCtx, customer: &Model) -> Result<String, AppErr> {
    Ok(customer.phone.open(&ctx.crypto()?, "customers.phone")?)
}

fn sealed_phone(ctx: &AppCtx, phone: &str) -> Result<Encrypted<String>, AppErr> {
    Ok(Encrypted::seal(&ctx.crypto()?, "customers.phone", &phone.to_owned())?)
}
```

`purpose` 按 `<表名>.<列名>` 命名时，轮换主密钥后直接运行 `./app db rekey customers phone` 即可在线分批将旧密钥（`app.previous_keys`）密文重加密为新密钥，直至 `unreadable 0`。

## 附件列

开启主包 `seaorm-object-store` 特性后，实体可使用 JSON 列类型 `Attachment` 保存对象存储文件的元数据（`key`、`mime`、`bytes`、`filename`），配合 `Multipart` 一步完成流式上传与元数据构造：

<!-- 不编译：doctest 默认未开启 object-store 与 multipart 特性 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_plugins::object_store::{AppCtxObjectStore, ObjectPath};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed_plugins::seaorm::Attachment;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "documents")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    #[sea_orm(column_type = "Json")]
    pub file: Attachment,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}
impl ActiveModelBehavior for ActiveModel {}

async fn receive(ctx: AppCtx, mut form: Multipart, id: i64) -> Result<Attachment, AppErr> {
    let rule = FileRule::new().max_bytes(5 << 20).max_fields(1);
    let stores = ctx.object_store()?;
    while let Some(part) = form.next_part(&rule).await? {
        if let FormPart::File(file) = part {
            return Attachment::store(&stores, &ObjectPath::from(format!("documents/{id}")), *file).await;
        }
    }
    Err(AppErr::bad_request("file is required"))
}
```

对象 `path` 须由服务端生成（勿拼接客户端文件名，详见 [保存上传的文件](OBJECT-STORE.md#保存上传的文件)）；删除数据库行后可在后台 Task 中调用幂等的 `attachment.delete(&stores)` 回收底层存储对象。

## 测试数据

在 `[dev-dependencies]` 开启主包 `testing` 特性后，`kxed::plugins::seaorm::testing` 提供实体数据工厂 `Factory` 与真实数据库单测隔离容器 `TestDatabase`：

<!-- 不编译：测试辅助模块，需开启 testing 特性 -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::ActiveValue::Set;
use kxed::plugins::seaorm::testing::{factory, Factory, TestDatabase};
use kxed::prelude::*;

struct UserFactory;

impl Factory for UserFactory {
    type Entity = user::Entity;

    fn definition(n: u64) -> user::ActiveModel {
        user::ActiveModel {
            name: Set(format!("user-{n}")),
            suspended: Set(false),
            ..Default::default()
        }
    }
}

// 批量造测试数据（审计列自动盖章）
let users = factory::<UserFactory>().count(10).create(&db).await?;

// PostgreSQL / MySQL 单测创建独立临时库，作用域结束自动 DROP DATABASE
let temp_db = TestDatabase::create(&admin_url).await?;
let config = ConfigLoader::testing().with_override("database.url", temp_db.url())?;
```

设置环境变量 `KXED_TEST_SEAORM_KEEP_DATABASE=1` 可在测试失败后保留临时库排查现场（SQLite 单测直接使用 `sqlite::memory:` 即可天然隔离）。

## Config

| key | default | contract |
|---|---:|---|
| `database.url` | `""` | 主库连接串（`SecretString`，日志与 `config show` 自动脱敏，<= 8192 字节） |
| `database.max_connections` | `20` | 业务连接池上限，范围 `1..=256` |
| `database.min_connections` | `1` | 最小保活连接数，范围 `0..=max_connections` |
| `database.startup_timeout` | `10s` | 启动建连与方言探测总预算，范围 `1ms..=5m` |
| `database.acquire_timeout` | `5s` | 借出连接及 SQLite 写锁 `busy_timeout` 等待上限，范围 `1ms..=5m` |
| `database.idle_timeout` | `10m` | 空闲连接回收时长，`null` 或 `1s..=1year` |
| `database.max_lifetime` | `30m` | 连接最大存活期，`null` 或 `1s..=1year` |
| `database.statement_timeout` | `30s` | 单语句超时（PG `statement_timeout`，MySQL/TiDB `max_execution_time`），`null` 或 `1ms..=24h` |
| `database.health_check_interval` | `30s` | 后台健康探测与连接池指标采样周期，范围 `1s..=24h` |
| `database.health_check_timeout` | `2s` | 单次健康探测超时，范围 `1ms..=5m` |
| `database.health_check_failure_threshold` | `3` | 连续探测失败多少次后摘除 `/readyz`，范围 `1..=100` |
| `database.release_ping_timeout` | `null` | 连接归还回池检查上限，`null` 取 `max(health_check_timeout, acquire_timeout)` |
| `database.require_writable` | `false` | 开启后探测与归还检查拦截 PG 备库或 MySQL/TiDB `read_only` 节点 |
| `database.sqlx_logging` | `false` | 是否开启 SQLx 全量语句日志 |
| `database.slow_statement_threshold` | `0s` | 慢查询日志阈值，`0s` 关闭，或 `1ms..=1m` |
| `database.slow_statement_level` | `warn` | 慢查询日志级别（`trace`/`debug`/`info`/`warn`/`error`） |
| `database.sqlite_journal_mode` | `null` | SQLite 日志模式（同机多实例共享文件须设为 `wal`） |
| `database.read_connection` | 无 | 只读副本对应的具名连接名，见 [读写分离](#读写分离) |
| `database.connections.<name>.url` | 无 | 具名数据库连接串（必填，`<name>` 由小写字母、数字与下划线组成） |
| `database.connections.<name>.max_connections` | 沿用 `database.max_connections` | 该具名连接的最大连接数 |
| `database.connections.<name>.min_connections` | 沿用 `database.min_connections` | 该具名连接的最小连接数 |
| `database.connections.<name>.require_writable` | `false` | 该具名连接是否要求可写主节点 |
| `database.connections.<name>.sqlite_journal_mode` | `null` | 该具名连接的 SQLite 日志模式 |

### 数据库错误

- **每实例连接数预算**：每个实例占用 `database.max_connections + 1`（含 1 条独立健康探测连接，同库启用 SQL Task 存储另加 `tasks.storage.max_connections` 默认 4，另加各具名连接的 `max_connections`）。多主代理（如 Galera/ProxySQL 轮询多主）会导致库身份核对不一致，请固定连接同一主节点。
- **`DbErr` 转 `AppErr` 状态码对照**（基于 `ErrorCause::of(&DbErr)` 自动分类，日志脱敏不泄露参数）：

| 数据库错误类别 | 映射状态码与错误码 | 重试分类 |
|---|---|---|
| 借池超时、建连失败、服务端关停或切换只读节点（`connection == true`） | 503 `database_unavailable` | `NotExecuted`（语句未发出，可安全重试） |
| 死锁、序列化冲突、锁等待超时、语句超时、SQLite `BUSY`/`LOCKED`（`transient == true`） | 503 `database_busy` | `NotExecuted`（`ctx.transaction` 自动重放） |
| 语句发出后网络中断（可能已在服务端落盘） | 504 `database_connection_lost` | `Indeterminate`（仅幂等操作可直接重发） |
| 唯一约束冲突 / 外键约束冲突 | 409 `database_unique_violation` / `database_foreign_key_violation` | `Settled` |
| 记录未找到 | 404 `not_found` | `Settled` |
| 方言不支持的操作 / 其他数据库报错 | 500 `database_backend_unsupported` / `database_failed` | `Settled` / `Indeterminate` |

## 后端

生产一级支持 PostgreSQL、MySQL 8.0+ 与 TiDB，单机与测试支持打包内置的 SQLite：

- **TiDB 自动识别与连接串**：TiDB 复用 `seaorm-mysql` 特性与 `mysql://` 协议，启动时自动识别为 `SqlDialect::TiDb`（可通过 `ctx.db_dialect()?` 读取）。连接 TiDB Cloud 须保持默认悲观事务并开启证书校验：`mysql://<prefix>.root:<password>@<host>:4000/<db>?ssl-mode=VERIFY_IDENTITY`（Dedicated 集群追加 `ssl-ca=<path>`）。
- **TiDB 需避开的三类写法**：

| 写法 | TiDB 行为 | 推荐替代写法 |
|---|---|---|
| 共享锁 `LockType::Share` / `lock_shared()` | 报错 1235 | 改用排他锁 `LockType::Update` / `lock_exclusive()` |
| `FOR UPDATE SKIP LOCKED` | 语法通过但不跳过已锁行，导致重复领取 | 改用普通 `FOR UPDATE`、`NOWAIT` 或条件更新租约 |
| 只读事务 `AccessMode::ReadOnly` | 报错 1235 | 使用普通事务 |

### 表与索引注释

`kxed::plugins::seaorm` 按连接方言生成 SQL。建表时用 `render_create_table` 和 `TiDbTableOptions`，给列写注释用 `ColumnCommentExt::comment_for_dialect`。

独立建索引时调用 `render_create_index(&stmt, dialect, Some("订单查询"))`，返回 SQL 字符串。MySQL 和 TiDB 会转义注释中的单引号，遇到 NUL 则返回 `DbErr`。SQLite 和 PostgreSQL 会忽略注释。传 `None` 可在所有方言下省略注释。

## State 与 lifecycle

插件启动时建立连接池、探测方言并发布 `DatabaseCapability` 与 `DatabaseConnection`（启动前需自建连接池时调用 `DatabaseConfig::connect` 再传给 `SeaOrmPlugin::from_connection`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::AppCtxDatabase;

async fn archive_expired(ctx: AppCtx) -> Result<&'static str, AppErr> {
    let db = ctx.db()?;
    db.execute_unprepared("UPDATE tickets SET archived = 1 WHERE expires_at < CURRENT_TIMESTAMP")
        .await?;
    Ok("archived")
}
```

- **双通道健康探测防误摘流**：后台探测优先走业务池；若业务池被慢查询占满超时，自动切换单条独立探测连接复查，复查正常则保持实例 `/readyz` 可用，仅递增 `kxed_database_pool_exhaustion_total` 告警。
- **归还回池防脏事务**：连接归还连接池前在 `release_ping_timeout` 内自动清理未提交残留事务并校验读写角色，异常或超时连接直接硬关闭（计入 `kxed_database_release_close_total{reason}`）。停机时按 `close_budget` 等待在途连接优雅归还后关池。

## 慢语句与数据库指标

### 慢语句日志

将 `database.slow_statement_threshold` 设为非零时长（如 `"500ms"`）后，超出阈值的 SQL 由 `sqlx::query` 按 `database.slow_statement_level` 输出慢查询日志（记录带占位符的 SQL 模板、耗时与行数，绝不打印绑定参数明文）。

### 指标

开启任一 `seaorm-*` 主包特性后，自动向 `/metrics` 导出以下数据库运行指标（并配套 `deploy/observability/prometheus-overload.yaml` 预置告警规则）：

| 指标 | 类型 | 标签 | 含义 |
|---|---|---|---|
| `kxed_database_query_duration_seconds` | histogram | `operation`（`select`/`insert`/`update`/`delete`/`other`）、`outcome`（`ok`/`error`） | 经 SeaORM 执行语句的耗时分布 |
| `kxed_database_pool_connections` | gauge | `state`（`in_use`/`idle`） | 主库业务连接池当前借出与空闲连接数 |
| `kxed_database_pool_connection_limit` | gauge | 无 | 主库业务连接池配置上限 `database.max_connections` |
