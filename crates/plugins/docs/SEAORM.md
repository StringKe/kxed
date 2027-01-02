# 连接关系数据库

[官方插件](README.md) · [笔记服务示例](../../../examples/plugin-stack/README.md)

按数据库选驱动。SQLite 用 `seaorm-sqlite`，PostgreSQL 用 `seaorm-postgres`，MySQL 和 TiDB 用 `seaorm-mysql`。运行迁移时再加 `seaorm-migration`。在应用中注册 `SeaOrmPlugin`。

初次接入见[数据库教程](../../../docs/guide/05-database.md)和[迁移教程](../../../docs/guide/06-migrations.md)。下文的 `kxed_plugins::seaorm` 也可从 `kxed::plugins::seaorm` 访问。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = [
    "seaorm-sqlite",
    "seaorm-migration",
] }
```

在 `config` 目录的 `database.toml` 中指定数据库地址和连接数。SQLite 的 `mode=rwc` 可创建数据库文件，父目录 `data` 需事先建好并允许写入。

```toml
# config/database.toml
url = "sqlite://data/app.db?mode=rwc"
max_connections = 20
```

在应用构建链上调用 `.plugin(SeaOrmPlugin::new())`。处理请求时用 `let db = ctx.db()?;` 取得连接。

| 需求 | 入口 |
| --- | --- |
| 读取记录 | [连接句柄](#连接句柄) · [路由模型绑定](#路由模型绑定) · [分页](#分页) |
| 安全写入 | [事务与重试](#事务与冲突重试) · [超时与回滚](#带超时的事务取消与回滚确认) · [多租户](#多租户作用域) · [乐观锁](#乐观锁) |
| 批量维护 | [分批读写与清理](#分批读写与清理) · [TiDB 建表与索引](#tidb-建表与索引) |
| 定义表与字段 | [迁移](#业务表迁移) · [审计](#审计实体) · [加密列](#加密列) · [附件列](#附件列) |
| 建立测试库 | [Seeder](#seeder) · [测试数据](#测试数据) |
| 配置和排障 | [参数](#config) · [具名连接](#具名连接) · [读写分离](#读写分离) · [慢语句和指标](#慢语句与数据库指标) |

## 连接句柄

请求、Task、Cron 与事件订阅都用 `ctx.db()?` 取主库连接池（`Arc<DatabaseConnection>`）。具名库用 `ctx.db_of("name")?`，只读副本用 `ctx.read_db()?`。

- 框架封装的方法传 `&db` 或 `&txn`。`PaginateJson`、`#[tenant]`、`#[lock_version]`、`audit::*` 与 `Factory` 的连接参数类型是 `&impl AsConnection`，`ctx.db()?` 返回的池和 `ctx.transaction` 闭包里的事务句柄都能传。
- SeaORM 原生方法传 `&*db`，例如 `.all(&*db)`、`.one(&*db)`、`ActiveModelTrait::insert(model, &*db)`。
- SeaORM 的 `DbErr` 在 handler 与 Procedure 中可直接用 `?` 转为 `AppErr`。

## 路由模型绑定

`Found<Entity>` 按主键获取一条记录，支持 Procedure 和原生 HTTP 路由。普通实体实现 `RouteBinding` 即可启用。`#[tenant]` 和 `#[audit]` 分别为实体生成租户过滤和软删除过滤，不要重复实现 `RouteBinding`。

下例假设数据库已有 `notes(id, title)`，仅向客户端返回标题。实际请求还需要登录身份和允许 `view` 的对象策略，见 [Authorizer 示例](../../../examples/fly-tenant/src/roles.rs)。

<!-- 不编译：示意 Procedure Found 绑定与强制对象策略校验 -->
```rust,ignore
use kxed::plugins::seaorm::{Found, SeaOrmPlugin};
use kxed::prelude::*;

mod note {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
    impl ActiveModelBehavior for ActiveModel {}
    impl kxed::plugins::seaorm::RouteBinding for Entity {}
}

#[query(name = "notes.get", can = "view", get = "/api/notes/{id}")]
pub async fn get_note(_ctx: &AppCtx, found: Found<note::Entity>) -> Result<String, AppErr> {
    Ok(found.0.title)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new())
        .run()
        .await
}
```

只有 `Found<E>` 一个业务参数时，框架自动生成含 `id` 的输入。函数签名中直接接收 `found`，在函数体里用 `found.0` 取出模型。还需其他字段时，额外声明一个输入结构体，框架将其与 `id` 组合成 `WithId`。见[输入类型](../../runtime/src/procedure/input.rs)。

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

两种入口都返回 [`Collection<Model>`](../../../docs/reference/PAGINATION.md)。常规列表在 `#[query]` 中接收 `ListInput`，用 `ctx.list::<Entity>(&input, &SPEC)` 查询。复杂联表或手写条件可在 `Select<Entity>` 末尾调用 `PaginateJson` 的分页方法。

用 `ListSpec` 声明允许排序、搜索、筛选和翻页的列。未允许的字段返回 422 `validation_failed`。查询自动应用实体的租户和软删除条件。通过 `with_trashed(slot)` 或 `parent(col, slot)` 开放回收站或父级展开时，框架还会检查相应权限。

结构化筛选把 `{field, op, value, value_to}` 放入 `filter_rules`，`filter_match` 选择 `all` 或 `any`。也可使用扁平后缀 `_from`、`_to`、`_min`、`_max`、`_prefix`、`_contains`、`_ne` 和 `_null`。单次最多 16 条规则，`with_max_filter_rules(n)` 可收紧上限。

| 目标 | 声明方式 |
| --- | --- |
| 状态精确匹配、日期区间、编码前缀 | 在 `filter_specs` 中分别使用 `FilterColumnSpec::exact`、`date_range` 和 `prefix` |
| 为单列调整操作 | `allow_ne()`、`allow_null()`、`without_in()` 或 `without_or()` |
| 按任一条件匹配 | 默认不接受 OR。非严格模式需开启 `allow_filter_or()` 并允许相关列参加 OR |
| 大表限制扫描 | `search_prefix` 生成右侧通配。为已建索引的列声明 `.indexed()` 并开启 `strict_index()` |
| 在编译常量时检查声明 | `assert_indexed()` 开启严格模式并拒绝普通 `search`、`filter`、OR、未标索引的列及 `Contains` |

`strict_index()` 在处理查询时限制操作。`indexed()` 只记录声明，表上是否存在可用索引仍需核对迁移和执行计划。手写查询的分页示例如下。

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
| `cursor_json(db, &query, by)` / `cursor_json_desc` | 升序/降序游标分页。多读 1 条判断是否有下一页，不跑 `COUNT`。非法 `after` 游标返回 400 `invalid_page` |

游标分页的 `by` 传 1..=8 个非空列，组合起来必须唯一，如 `[Column::CreatedAt, Column::Id]`。时间列统一用 `DateTimeUtc`。

## 事务与冲突重试

要把业务写入和[通知入队](NOTIFY.md#快速接入)、[汇总打标](ROLLUPS.md#同事务打标与写入护栏)放进同一笔手动事务，先取 `let db = ctx.db()?;`，再用 `kxed::plugins::seaorm::begin_transaction(&db).await?`。成功后调用 `commit`，失败时回滚。该入口不接收隔离级别或读写模式，不额外发送 `SET TRANSACTION`，适合限制这类语句的 TiDB Cloud 连接。`begin_transaction` 和下面的 `ctx.transaction` 在 SQLite 上都用 `BEGIN IMMEDIATE`。见[开启事务的实现](../src/seaorm/connection/transaction/mod.rs)。

`ctx.transaction(attempts, work)` 在主库上开启事务并执行闭包。具名连接用 `ctx.transaction_of(name, attempts, work)`。手里只有连接池时用 `kxed_plugins::seaorm::transaction(&db, attempts, work)`。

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

- 遇到 503 `database_busy` 时，框架回滚并重放闭包，最多尝试 `attempts` 次。死锁、序列化冲突、锁等待超时和 SQLite `BUSY`/`LOCKED` 都归为这个错误。
- 重放前按 `10ms × 2^(n-1)` 退避，上限 160ms，并加随机抖动。等待会越过 `ctx.deadline()` 时不再重放。
- 重放会从头运行闭包，所以调用第三方 HTTP 或发送通知要放在 `transaction` 成功返回之后。后台任务要和事务一起提交时，调用 `.within(&txn)`。
- 闭包结束后，外部不能还持有 `txn` 引用。
- 开启或提交失败时，日志消息是 `database transaction begin failed` 或 `database transaction commit failed`。日志带 `kind`、`code`（SQLSTATE 或 SQLite 扩展码）和 `number`（MySQL/TiDB 错误号），不带 SQL、参数和服务端报文原文。
- 马上重放的冲突与唯一键、外键冲突记 `debug`，其余记 `warn`。`begin_transaction*` 与 `transaction_for` 的失败用同样的消息。

### 两个重试入口怎么选

业务代码默认用 `ctx.transaction`。只有两种情况用 `with_tx_retry`：底层存储层拿不到 `AppCtx`、整段代码只产生 `DbErr`；或必须重放 TiDB 8002。两者都不要再套手写的重试循环，也不要互相嵌套。

| 对比项 | `ctx.transaction`、`seaorm::transaction` | `seaorm::with_tx_retry` |
| --- | --- | --- |
| 闭包返回的错误 | `AppErr`，数据库错误用 `?` 转入 | `DbErr` |
| 重放条件 | 503 `database_busy` | `is_retryable_tx_conflict` 返回真（`is_unique_violation` 判定的唯一约束冲突永不归类为可重试冲突） |
| TiDB 8002（`SELECT FOR UPDATE` 写冲突） | 不重放 | 重放 |
| 尝试次数 | 调用方传 `attempts` | 默认 5 次，改用 `with_tx_retry_with_config` 配 `TxRetryConfig`（默认 `initial_backoff = 10ms`、`max_backoff = 200ms`） |
| 退避上限 | 160ms | 默认 200ms，可配置 |
| 请求期限 | `ctx.transaction` 遵守 `ctx.deadline()` | 不读取 |

乐观锁版本不符这类业务冲突，两者都不重放，要由调用方重新读取后决定。

### 带超时的事务取消与回滚确认

请求超时后，数据库可能还在等锁。直接丢弃 `DatabaseTransaction` 无法取消在途语句。按需要限制的时间选择入口。

| 目标 | 入口 | 预算范围 |
| --- | --- | --- |
| 整笔事务限时 | `ctx.transaction_for(options, work)` 或 `transaction_for(&db, options, work)` | 开启事务、准备会话、执行闭包及提交共用同一预算，闭包只执行一次 |
| 具名库整笔限时 | `ctx.timed_transaction_of(name, options, work)` | 与默认库相同 |
| 只限制等锁时间 | `options.with_lock_wait_timeout(duration)` | 由数据库终止超出等待上限的语句 |
| 自管事务只限制某一步 | [`CancellableTransaction`](#自管事务的单步超时) | 为指定 SQL 设置独立计时器，超时后取消并回滚整笔事务 |

`TransactionTimeoutOptions::new(budget)` 接受业务预算。清理另计，默认 2 秒，使用 `with_cleanup` 调整。下面的示例为支持 `ReadCommitted` 的数据库设置 20 毫秒的业务预算，并在返回错误前等待清理结果。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::AppErr;
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, IsolationLevel};
use kxed_plugins::seaorm::{
    transaction_for, RollbackConfirmation, TransactionTimeoutOptions,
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
                        tracing::warn!("transaction rollback was not confirmed");
                    }
                }
            }
            Err(app_err)
        }
    }
}
```

#### 如何判断能否重试

`TimedTransactionError::split()` 取出 `AppErr` 和可选的 `RollbackHandle`。后台清理不依赖调用方继续等待。需要确认回滚时可以等待该句柄，也可以直接调用 `err.wait_rollback().await`。普通错误也可能附带清理句柄。

| 超时阶段 | 错误码均为 `database_transaction_timeout` | 处理方式 |
| --- | --- | --- |
| `Begin` 或 `Body` | 503，`FailureClass::NotExecuted` | 没有发起提交。检查清理结果、剩余预算和闭包的外部副作用 |
| `Commit` | 504，`FailureClass::Indeterminate` | 可能已提交。先按业务幂等键查结果，避免重复扣款、发货等操作 |

| 清理结果 | 你能确认的事情 |
| --- | --- |
| `Confirmed` | 数据库已确认回滚，事务不会再持有或获得锁，连接可复用 |
| `TimedOut { session_terminated }` | 清理未及时获得确认。开启事务时就超时也可能得到此结果 |
| `Isolated { reason, session_terminated }` | 无法保证锁已释放或连接可复用。记录原因并排查服务端会话 |

后两种结果都不能当作已回滚。即使 `session_terminated` 为真，也只表示确认会话退出。安装了归还检查的连接池会丢弃被隔离的连接。监控 `kxed_database_release_close_total{reason="quarantined"}` 可发现频繁隔离。

#### 自管事务的单步超时

用 `CancellableTransaction::begin_on(&db)` 或 `begin_with_options(&db, options)` 开始事务。已有事务可在执行限时语句前调用 `register(&db, txn)`。必须传入开启该事务的连接池，登记会检查后端类型。

守卫实现 `ConnectionTrait` 和 `AsConnection`，可直接读写。语句正常返回时调用 `commit` 或 `rollback`。若计时器先到期，调用 `cancel_and_rollback()` 或 `cancel_and_rollback_within(cleanup)` 消耗守卫，取得清理句柄。

在 `transaction_for` 闭包里自行设置更短的计时器并返回业务错误，只会触发普通回滚。需要取消仍在执行的语句时，使用下面的模式。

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
        Ok(Ok(_)) => {
            tx.commit().await?;
            Ok(())
        }
        Ok(Err(err)) => {
            tx.rollback().await?;
            Err(err.into())
        }
        Err(_) => {
            let confirmation = tx.cancel_and_rollback().await;
            if !confirmation.is_confirmed() {
                tracing::warn!(?confirmation, "rollback was not confirmed");
            }
            Err(AppErr::new(
                kxed_core::StatusCode::SERVICE_UNAVAILABLE,
                "admission step timed out",
            ))
        }
    }
}
```

#### 各数据库的取消与锁等待

锁等待上限必须大于零。自管事务用 `tx.set_lock_wait_timeout(duration).await?`，需要可变守卫。用 `supports_cancel()` 查询是否支持跨连接取消，用 `can_confirm_after_cancel()` 查询取消后是否有可能确认无残锁。

| 数据库 | 取消在途语句 | 事务局部锁等待上限 |
| --- | --- | --- |
| MySQL | `KILL QUERY` | `innodb_lock_wait_timeout` 向上取整，限制在 1 至 3600 秒 |
| TiDB | 优先 `KILL TIDB QUERY`，语法受限时回退到 `KILL QUERY` | 同 MySQL，结束前恢复会话原值 |
| PostgreSQL | `pg_cancel_backend` | `SET LOCAL lock_timeout`，单位毫秒 |
| SQLite | 无法跨连接中断工作线程，只能限时回滚或隔离 | 返回 `database_backend_unsupported` |

取消优先借用空闲连接。池已满或只有一个连接时，框架尝试按原连接配置另建控制连接。清理会排空响应，校验 MySQL 协议流，恢复会话变量并回滚。取消、恢复或回滚失败，以及闭包泄漏事务句柄时，框架尝试隔离连接并终止服务端会话。

用 `DatabaseConfig` 或 `bound_release` 安装归还检查。直接用 `sea_orm::Database::connect` 创建的裸池无法消费隔离票据。部署时还要核对控制连接的配额、取消权限，以及多节点 TiDB 的 `enable-global-kill`。控制连接找不到目标会话时，原锁可能要等到服务端超时或阻塞方结束事务才释放。

#### TiDB 如何读取事务会话信息

`CancellableTransaction` 和 `transaction_for` 登记事务时需要取得当前会话信息。`DatabaseConfig::connect` 建连、`SeaOrmPlugin` 启动或首次登记都可以识别池的方言。缓存只决定采用哪条查询，取消与隔离仍以本次连接返回的 `@@version` 为准。

| 连接池状态 | 登记时的读取方式 |
| --- | --- |
| 已识别为 TiDB 且未发现变量不受支持 | 一条 `SELECT` 同时读取 `CONNECTION_ID()`、`@@version` 和 `@@SESSION.tidb_pessimistic_txn_fair_locking`，省去一次查询往返 |
| 尚未识别方言 | 先读连接 ID 和版本。确认为 TiDB 后再尝试读取公平锁设置，后续登记复用探测结果 |
| 合并查询返回未知系统变量 `1193` 或受限变量 `1227` | 在同一事务内改查连接 ID 和版本，记录该池不支持此变量，后续登记跳过该变量。合并查询的其他错误直接返回 |
| 本次版本表明是 MySQL | 按 MySQL 处理并修正池缓存。PostgreSQL 和 SQLite 不走这条查询路径 |

这里合并的是读取会话信息的查询。临时关闭和恢复公平锁仍可能需要额外语句。若无法恢复原值，框架会隔离该连接。各分支的验证见[会话登记用例](../src/seaorm/connection/transaction/tests/mod.rs)。

#### TiDB 取消后仍有锁怎么办

TiDB 的多键悲观写可能在等待一个唯一键时已经锁住另一个键。取消语句后，其他键的异步回滚可能失败。即使显式回滚并确认会话已退出，也可能要等底层锁过期。框架尽量临时关闭 `tidb_pessimistic_txn_fair_locking` 并在正常结束前恢复，无法消除这种风险。

TiDB 取消在途语句后不会报告 `Confirmed`。通常返回 `Isolated`，清理超时可返回 `TimedOut`。高争用写入可先通过 `FOR UPDATE NOWAIT` 判断能否立即加锁，或让数据库在局部锁等待上限内返回错误。未取消在途语句的普通回滚仍可得到 `Confirmed`。

复查时可对照[跨键取消测试](../src/seaorm/tests/backend/tx_cancel_multikey.rs)、[局部锁等待测试](../src/seaorm/tests/backend/tx_cancel_local_wait.rs)和[自管语句测试](../src/seaorm/tests/backend/tx_cancel_stmt.rs)。

## 分布式任务租约

多个实例里同一时刻只让一个持有某项长时间工作（同步游标、结算批次、外部订阅连接）时，用 `WorkerLease`，不要自建锁表或用本机时间判断过期。过期时间按数据库时钟计算。只要定时触发一次短任务时，先看[定时调度](../../runtime/docs/TASK.md#5-trigger-和-cron-occurrence)。名额在 Redis 里时用 [`SlotLeasePool`](REDIS.md#在多个实例间分配固定槽位)。

路径是 `kxed::plugins::seaorm::WorkerLease`。默认表名 `kxed_worker_leases`，启动时调用一次 `WorkerLease::ensure_table`。换表名用 `WorkerLeaseStore::new`，方法相同。

| 方法 | 结果 |
| --- | --- |
| `WorkerLease::acquire(db, key, owner, ttl)` | 抢到返回 `Some`，别人仍持有返回 `None` |
| `WorkerLease::renew` | 返回 `None` 表示已经失去租约，立即停止工作 |
| `WorkerLease::verify_owned` | 核验当前租约是否仍归属本持有者且未按 DB 时钟过期 |
| `WorkerLease::verify_owned_for_update` | 传业务写事务，MySQL/TiDB 与 PostgreSQL 加 `FOR UPDATE` 行锁后核验归属防提交前脑裂（SQLite 写事务已串行化，等价于 `verify_owned`） |
| `WorkerLease::spawn_renewer` | 启动后台 `LeaseRenewer` 守卫，按 `ttl / 3`（下限 `20ms`）自动续租，续租返回 `None` 或连续 3 次数据库报错置 `is_owned() == false`（`is_lost() == true`）；`cancel()` 非阻塞发取消信号，`stop()` 等待退出，`Drop` 中止后台任务 |
| `WorkerLease::release` | 主动释放，下一个持有者的 `fencing_token` 加一 |

执行时间可能超过 `ttl` 时，可用 `spawn_renewer` 托管后台续租并轮询 `is_owned()` / `is_lost()`，也可按小于 `ttl` 的间隔手动调用 `renew`。写外部系统时带上 `fencing_token`，让对端拒绝旧持有者。

<!-- 不编译：摘自 crates/plugins/src/seaorm/lease/tests.rs，测试片段 -->
```rust,ignore
let lease_a = WorkerLease::acquire(&db, "sync:orders", "worker-a", ttl)
    .await
    .unwrap()
    .expect("worker-a acquires initial lease");

let txn = db.begin().await.unwrap();
assert!(lease_a.verify_owned(&txn).await.unwrap());
txn.commit().await.unwrap();

let renewed_a = lease_a
    .renew(&db, Duration::from_millis(400))
    .await
    .unwrap()
    .expect("worker-a renews active lease");
assert!(renewed_a.release(&db).await.unwrap());
```

## 多租户作用域

多租户共享同一张业务表时，在实体上标注 `#[kxed::tenant]`。默认列名是 `tenant_id`，自定义列名写 `#[kxed::tenant(column = "team_id")]`。列类型支持非空 `i64`、`Uuid` 或 `String`，MySQL/TiDB 的字符串列须用 `utf8mb4_bin` 排序规则。

标注后，`Entity::find`、`find_by_id` 与 `ActiveModel::insert`/`update`/`delete` 的第一个参数都是租户来源，漏传时编译报错。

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

第一个参数的类型是 `&impl TenantSource`。租户要来自服务端认证过的身份或服务端自己保存的数据，不要用客户端请求参数构造。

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
| `model.insert(&ctx, db)` / `save(&ctx, db)` | 把租户列写成当前租户再落库，然后回读，检查数据库触发器有没有改掉它 |
| `model.update(&ctx, db)` / `delete(&ctx, db)` | `WHERE` 同时匹配主键与当前租户，目标行属于其他租户时返回 404 `not_found` |
| `Entity::update_many(&ctx, \|u\| ..)?` / `delete_many(&ctx)?` | 两者都自动附加当前租户条件。`update_many` 返回只能执行的 `TenantUpdateMany`，闭包外再改租户列会编译失败 |
| `Entity::insert(&ctx, model)?.on_conflict_update(keys, cols)?` | 冲突时更新已有行。冲突行属于其他租户时不改写它 |
| `Entity::tenant_condition(&ctx)?` | 生成带表名前缀的租户 `Condition`，供联表查询或 `audit::soft_delete` 组合使用 |

### 冲突结局

冲突键被其他租户占用时，`TenantInsert::on_conflict_update` 与 `on_conflict_do_nothing` 会跳过这一行，返回值因数据库而异。表中 409 的错误码是 `database_unique_violation`，500 的错误码是 `database_backend_unsupported`。

| 执行方法 | PostgreSQL 与 SQLite | MySQL 与 TiDB |
|---|---|---|
| `exec` / `TenantInsertMany::exec` | 跳过冲突行时返回 409。批量插入只在全部行都被跳过时返回 409，写入了一部分则返回成功 | 因连接开启 `CLIENT_FOUND_ROWS`，跳过冲突行仍返回成功（影响行数非 0） |
| `exec_without_returning` | 返回实际写入行数（跳过为 0） | 跳过返回 1，更新同租户已有行返回 2（值未变返回 1） |
| `exec_with_returning` | 写入成功返回行，全跳过返 409 | 固定返回 500（无原生 `RETURNING` 区分新写与跳过） |

需要跨数据库完全一致地识别冲突时，建议直接执行普通 `insert` 捕获 409，或在 `ctx.transaction` 内先查后写。

## 乐观锁

乐观锁防止多人同时编辑一条记录时互相覆盖。在实体上标注 `#[kxed::lock_version]` 并声明 `pub lock_version: i64` 列，更新时调用 `model.update_checked(&db)`。建表时该列设 `NOT NULL DEFAULT 0`，自定义列名写 `#[kxed::lock_version(column = "ver")]`。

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

- `update_checked` 在 `WHERE` 中核对传入的版本号，在 `SET` 中把它 `+ 1`。记录已被他人修改或删除时返回 409 `database_version_conflict`。没有给 `lock_version` 字段赋值时返回 500。
- 同时标注 `#[tenant]` 时，签名变为 `change.update_checked(&ctx, &db)`，租户与版本号都要匹配。
- 泛型代码用 `lock_version::update_checked`，租户实体用 `tenant::update_checked_in`。

### 接管后的条件写入

多实例接管同一业务对象时，用 `seaorm::fence::FencedTable` 防止旧持有者迟到写入。表需有主键和 `BIGINT` 类型的 fence 列，调用方提供单调递增的持有者编号。

`claim` 只在行不存在时写入默认值。同一编号可以重复领取，已有更大编号时返回 `None`。`commit` 仅在编号仍匹配时更新。若返回 `false`，停止旧持有者的后续写入。可对照[条件写入测试](../src/seaorm/fence/tests.rs)。

## 审计实体

1. 在 `#[derive(DeriveEntityModel)]` 前加 `#[kxed::audit]`，注入创建、更新和软删除共[九个审计字段](../../../docs/reference/AUDIT.md)。
2. 操作者 ID 默认 `i64`，也可选 `id = Uuid` 或 `id = String`。启动时检查与 `audit.actor_id_type` 是否一致。
3. 新表用 `audit::columns(dialect, <Entity as Audited>::ID.actor_id_kind())`，存量表用 `audit::add_columns(db, table, kind).await?`。需要可空操作者、自定义 `*_by_type` 宽度或去掉时间默认值时，改用 `AuditSchemaOptions` 与 `columns_with_options` 系列，见[标准审计列](../../../docs/reference/AUDIT.md#标准-9-列与方言映射)。
4. 自定义 `ActiveModelBehavior` 时加 `behavior = false`，在钩子内调用 `audit::before_save` 和 `audit::before_delete`。

### 写入规则

- `ActiveModel::insert` 与 `update` 用 `audit::current_actor()` 和微秒级 `audit::now()` 填写创建和更新信息。
- 批量写入用 `audit::insert_many_stamped` 与 `audit::update_many_stamped`。不要直接调用 `Entity::insert`/`update`/`delete`，它们绕开钩子：前两个不填审计字段，`delete` 直接物理删除。
- `ActiveModel::delete` 会报错。删除、恢复和清理用下面的函数：
  - `audit::soft_delete::<E>(&db, cond)`：标记软删除时间与操作者。重复删除时保留第一次的删除者。
  - `audit::restore::<E>(&db, cond)`：恢复已软删除记录。
  - `audit::force_delete::<E>(&db, cond)`：物理删除。
  - `audit::prune_deleted::<E>(&db, older_than, batch_size)`：按批清理超期的软删除记录，见[审计字段文档](../../../docs/reference/AUDIT.md#定期清理软删除行)。
- 查询未删除数据用 `ctx.list` 或 `audit::find_visible::<E>()`，查询回收站用 `audit::find_deleted::<E>()`。

### 时间精度

从外部接收带时区的时间，用 `audit::parse_rfc3339`。导入日期或无时区的空格分隔时间时，`parse_rfc3339_lenient` 会按 UTC 解释，单独的日期取 UTC 零点。`format_rfc3339_utc` 统一输出带 `Z` 的文本。

`audit::truncate_micros` 向下截断到微秒，与 `DATETIME(6)` 对齐。Unix 秒或微秒可分别用 `from_unix_secs`、`from_unix_micros` 及对应的 `to_*` 函数转换。与 `SystemTime` 互转用 `from_system_time` 和 `to_system_time`。范围错误返回 `TimeError`。

### 变更历史

`#[kxed::audit(history)]` 在同一事务内把字段差异写入 `kxed_audit_log`。它覆盖单行更新、软删除、恢复、物理删除和批量 `audit::update_many_recorded`。

敏感字段标 `#[audit(redact)]` 或使用 `Encrypted<T>`。日志只记录这些字段的列名。

启用变更历史时，把 `audit::history_migrations()` 放在应用 `Migrator::migrations()` 最前面。读取修改记录用 `audit::history::<Entity>(&db, id)`，多租户用 `audit::history_in`，结果按时间倒序排列。

### 业务记录

不对应单行实体修改的业务动作（如导出报表、手工调账），可调用 `audit::record(&db, "orders", "export", payload)` 写入同一张 `kxed_audit_log`（`kind = "record"`），并用 `audit::records(&db, "orders")` 查询。

### 只追加的审计表

在 `Migrator::migrations()` 中紧跟 `audit::history_migrations()` 追加 `audit::append_only_migrations()`。它在 PostgreSQL、MySQL 与 SQLite 上安装触发器，对审计日志表执行 `UPDATE` 或 `DELETE` 会报错。PostgreSQL 还会拦截 `TRUNCATE`。

TiDB 没有触发器，执行这个迁移会返回错误。在 TiDB 上不要追加它，改为收回应用账号对该表的 `UPDATE` 和 `DELETE` 权限。

## 业务表迁移

SQLite 使用相对路径时，服务首次启动可按 `mode=rwc` 创建文件。单独执行 `migrate` 或 `db seed` 时，命令进程会拒绝在缺少目标文件的相对路径上创建新数据库。先核对工作目录和文件路径，见[回滚与重建示例](../../../docs/guide/06-migrations.md#验证)。

启用数据库驱动和 `seaorm-migration` 后，用 `let lock = MigrationLock::new("app.migrations");` 创建迁移锁，按需要选择一种注册方式。

| 场景 | 注册方式 | 执行内容 |
| --- | --- | --- |
| 只建插件表 | `SeaOrmPlugin::new().with_auto_migrate(lock)` | 已注册插件声明的迁移，无需手写空的 `Migrator` |
| 插件表和业务表一起建 | `SeaOrmPlugin::new().migrate::<Migrator>(lock)` | 先跑插件迁移，再跑应用的迁移列表 |
| 所有表由应用管理 | `SeaOrmPlugin::new().migrate::<Migrator>(lock).without_plugin_migrations()` | 只执行应用显式提供的迁移 |

插件迁移先按优先级、再按插件名排序。同名迁移只保留第一次出现的实现，业务迁移取名时避开插件已有名称。仅注册 `SeaOrmPlugin::new()` 不会启用这套自动迁移。见[迁移计划](../src/seaorm/migration/plan.rs)与[注册入口](../src/seaorm/plugin/mod.rs)。

认证、会话、状态机、缓存、通知、领域事件、可靠推送、Webhook 和搜索同步在迁移时核对索引所属的表。MySQL 和 TiDB 允许不同表使用同名索引，目标表缺失时仍会补建。SQLite 和 PostgreSQL 在同一 schema 内遇到其他表的同名索引时会报告冲突。请先查清索引用途，保留其他表的约束。

状态机幂等键还要有覆盖全部记录的唯一索引。同名的普通索引、部分索引或只包含列前缀的索引都不满足要求。通知和缓存升级或回退时，迁移只替换自己能识别的旧索引。缓存和通知遇到过长的派生名称时，优先沿用 PostgreSQL 已截断且没有冲突的名称。

补建索引需要建索引权限。已完成的迁移版本不会自动重放。可调用相应存储的 `migrate`、`migrate_with_tables` 或 `migrate_tables` 重新检查。参见[插件索引恢复测试](../src/seaorm/sql/indexes/tests.rs)和[领域事件迁移](../src/domain_events/store/history_migration.rs)。

服务启动时按 `database.auto_migrate`（`AutoMigrateMode`）决定是否迁移：

- `all`（默认）：所有角色都执行。
- `worker_only`：`web` 角色跳过主库与具名库的启动 DDL，其他角色执行。
- `off`：服务进程都跳过，由发布流水线运行 `migrate up`。

跳过时记一条 `info` 日志，仍发布 `SeaOrmMigrations` 与 `NamedMigrations`。

多个进程同时启动时，框架用数据库自带的锁让迁移逐个执行。迁移失败时关闭连接池并退出。

- PostgreSQL 用事务级 advisory lock，默认最多等待 60s。
- MySQL 与 TiDB 先只读检查，没有待执行迁移就不加锁。有待执行迁移时用会话级 `GET_LOCK`/`RELEASE_LOCK`，默认最多等待 60s，进程断连后锁自动释放。
- SQLite 用 `IMMEDIATE` 写事务，等待上限取连接的 `busy_timeout`。

运行 `./app <command>` 时不触发自动迁移。手动迁移用以下六条子命令，都支持 `--connection <name>` 指定具名库。后四条会破坏数据，在非交互终端需加 `--force`。

| CLI 命令 | 作用 |
|---|---|
| `migrate status` | 查看所有迁移的 `applied` / `pending` 状态（只读） |
| `migrate up [--steps <n>]` | 执行前 `n` 个（默认全部）待执行迁移 |
| `migrate down [--steps <n>]` | 按逆序回滚最近 `n` 个（默认 1 个）迁移（无 `down` 实现报 `migration_no_down`） |
| `migrate reset` | 回滚全部已执行迁移 |
| `migrate refresh [--seed]` | 先 `reset` 再 `up`，加 `--seed` 时随后运行 Seeder |
| `migrate fresh [--seed]` | 用于开发环境。不经 `down`，直接删掉名字不以 `kxed_` 开头的表和视图，再重跑全部迁移。业务表不要以 `kxed_` 开头，否则不会被删 |

多副本滚动发布时，新旧版本会同时读写同一张表。表结构分三版改：先加可空或带默认值的列，下一版停用旧列，再下一版删旧列。大表回填放进后台 Task 分批执行，避免迁移太久、新副本迟迟不能启动。

不注册插件的独立脚本可直接调用 `migrate_serialized`、`down_serialized` 或 `SerializedMigration::begin`。

## 分批读写与清理

批量操作在 `kxed::plugins::seaorm::batch` 下。写入和查询都要传入非零批量大小，空输入不会发 SQL。以下数值是框架提供的起点，可根据每行参数数量、索引和锁等待时间调小。

| 任务 | 调用 | 结果 |
| --- | --- | --- |
| 批量插入 | `insert_many_chunked(&*db, models, DEFAULT_INSERT_CHUNK_SIZE)` | 每批 200 个 ActiveModel，按数据库实际写入行数累计返回 |
| 拆分大 `IN` 查询 | `query_in_chunks(&keys, DEFAULT_QUERY_IN_CHUNK_SIZE, fetch)` | 每批 500 个键，按批次拼接回调结果，不自动重排或去重 |
| 定期清理 | `prune_in_batches(PruneOptions::default(), delete_batch)` | 每批向回调传入 500 行的上限，默认间隔 50 毫秒 |

分批写入不会自动把所有批次放进一个事务。直接传连接池时，后续批次失败可能已有部分数据提交。可用业务唯一键或已处理游标恢复。必须原子提交时传同一事务，并确认总量适合单笔事务。

清理回调要在 SQL 中执行行数限制并返回实际删除数。删除数不足整批时，循环自然结束。用 `with_max_batches(n)` 限制每轮工作量，查看 `PruneReport.stopped_by_limit` 和 `tripped_reason` 区分到达上限与因慢批停止。

默认守护在每批完成后判断耗时。超过 800 毫秒退避 250 毫秒，单批超过 3 秒或 60 秒内累计 3 个慢批就停止。它无法中断仍在运行的 SQL。自定义回填可用 `BackfillGuard::record_batch`，多工作分片需要共用统计窗口时用 `SharedBackfillGuard`。参见[批处理测试](../src/seaorm/batch/tests.rs)。

## Seeder

写入演示或初始数据时，实现 `Seeder` 并用 `.seed::<DemoSeeder>()` 登记。只有 `db seed [--class <NAME>] [--connection <NAME>]`、`migrate refresh --seed` 和 `migrate fresh --seed` 会运行它，服务启动时不运行。同一次运行的 Seeder 共用一个写事务。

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

在 `database.toml` 中为报表仓库或遗留系统添加具名连接。在代码里用 `ctx.db_of("analytics")?` 访问。未配置该连接名时，返回 500 `database_connection_missing`。

```toml
# config/database.toml
url = "postgres://app@db/app"

[connections.analytics]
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

运行期间具名库发生故障时，框架记告警，访问该库的请求返回 503 `database_unavailable`。实例的 `/readyz` 不受影响，只用主库的请求照常处理。

### 读写分离

只读副本也用具名连接。在 `database.toml` 中将 `read_connection` 设置为副本名，只读查询调用 `ctx.read_db()?`。未配置时回退到主库。

```toml
# config/database.toml
url = "postgres://app@primary/app"
read_connection = "replica"

[connections.replica]
url = "postgres://app@replica/app"
```

同一个 HTTP 请求内调用过 `ctx.db()`、`ctx.transaction` 或从主库提取过 `Found<E>` 后，后续的 `ctx.read_db()?` 改读主库，能读到刚写入的数据。下一个请求恢复读副本。

后台 Task 与 WebSocket 没有这个切换，写后要立即读最新值时直接调用 `ctx.db()?`。

### 具名连接的迁移与 Seeder

用 `.migrate_of::<AnalyticsMigrator>("analytics", lock)` 登记具名连接的迁移，用 `.seed_of::<VisitSeeder>("analytics")` 登记它的 Seeder。迁移记录存在该库自己的迁移表里。CLI 命令加上 `--connection analytics` 就只操作该库。

### TiDB 专用连接池会话预设

TiDB 具名连接用来跑高频短事务时，可以开启会话预设，省去每笔事务设置会话的往返。预设默认关闭，只作用于显式配置的具名连接，不修改任何 `GLOBAL` 变量，也不影响主库和其他连接池。

每次建连与重连时，框架执行 `SET SESSION transaction_isolation = 'READ-COMMITTED'` 与 `SET SESSION tidb_pessimistic_txn_fair_locking = OFF`。随后读回 `@@version`、`@@SESSION.transaction_isolation` 与 `@@SESSION.tidb_pessimistic_txn_fair_locking` 做校验。

公平锁变量不存在（`1193`）或账号没有 `RESTRICTED_VARIABLES_ADMIN`（`1227`，如 TiDB Cloud 普通账号）时，预设只设置并校验隔离级别。框架记下该池不支持公平锁变量。

```toml
# config/database.toml
url = "mysql://root@127.0.0.1:4000/app"

[connections.admission]
url = "mysql://root@127.0.0.1:4000/app"
max_connections = 16

[connections.admission.tidb_session_preset]
enabled = true
on_failure = "reject"
```

校验不符或服务端拒绝该 `SET SESSION` 时，按 `on_failure` 处置：

| `on_failure` | 行为 |
|---|---|
| `reject`（默认） | 记录告警并拒绝该连接入池，调用方直接收到建连错误，不放行未校验连接 |
| `fallback` | 记录告警并将该池降级退回逐笔设置，随后事务照常发送隔离级别与公平锁切换 |

预设对 `begin_transaction_with_options(&db, options)`、`CancellableTransaction::begin_with_options(&db, options)` 和 `transaction_for(&db, options, work)` 生效。预设校验通过，且本次只请求 `IsolationLevel::ReadCommitted`、没有设置 `access_mode` 时，每笔事务省去 3 次往返：一次 `SET TRANSACTION ISOLATION LEVEL READ COMMITTED`，以及 `fair_locking` 的 `ON -> OFF -> ON` 两次切换。

事务登记、超时取消和异常连接隔离照常工作。实现见 [TiDB 会话预设](../src/seaorm/pool/tidb_preset.rs)。

## 加密列

手机号、证件号等敏感字段使用 `Encrypted<T>`，数据库列类型设为 `TEXT`。框架用 `app.key` 做 AEAD 加密，并把列用途 `purpose` 绑进密文，一列的密文复制到另一列无法解密。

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

轮换主密钥后，运行 `./app db rekey customers phone`，把旧密钥（`app.previous_keys`）加密的内容分批改用新密钥加密，服务不用停。输出 `unreadable 0` 后，这一列不再依赖旧密钥。命令默认 `purpose` 是 `<表名>.<列名>`，用了别的名字时加 `--purpose`。

## 附件列

开启主包 `seaorm-object-store` 特性后，实体可用 JSON 列类型 `Attachment` 保存对象存储文件的元数据（`key`、`mime`、`bytes`、`filename`）。`Attachment::store` 流式上传 `Multipart` 收到的文件，并返回要写入该列的值。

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

对象 `path` 须由服务端生成，不要拼接客户端文件名，见[保存上传的文件](OBJECT-STORE.md#保存上传的文件)。删除数据库行不会删除对象，在后台 Task 中调用 `attachment.delete(&stores)` 清理，重复调用也会成功。

## 测试数据

在 `[dev-dependencies]` 开启主包 `testing` 特性后，可使用 `kxed::plugins::seaorm::testing`。`Factory` 批量生成实体数据，`TestDatabase` 在真实数据库服务器上给每个测试建一个独立的库。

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

排查失败的测试时，设置环境变量 `KXED_TEST_SEAORM_KEEP_DATABASE=1`。测试结束后不再自动删除临时库，用完要自己删。SQLite 单测直接用 `sqlite::memory:`，每个测试应用都是一个新库。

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
| `database.auto_migrate` | `all` | 启动期自动迁移角色策略：`all`（全角色）、`worker_only`（`web` 跳过主库与具名库启动 DDL）或 `off`（服务进程均跳过，由 `migrate up` 独占）；不影响 CLI 迁移命令 |
| `database.read_connection` | 无 | 只读副本对应的具名连接名，见 [读写分离](#读写分离) |
| `database.connections.<name>.url` | 无 | 具名数据库连接串（必填，`<name>` 由小写字母、数字与下划线组成） |
| `database.connections.<name>.max_connections` | 沿用 `database.max_connections` | 该具名连接的最大连接数 |
| `database.connections.<name>.min_connections` | 沿用 `database.min_connections` | 该具名连接的最小连接数 |
| `database.connections.<name>.require_writable` | `false` | 该具名连接是否要求可写主节点 |
| `database.connections.<name>.sqlite_journal_mode` | `null` | 该具名连接的 SQLite 日志模式 |
| `database.connections.<name>.tidb_session_preset.enabled` | `false` | 是否为该具名 `mysql://` 连接开启 TiDB 会话预设（建连与重连设置并读回校验 `READ COMMITTED`；公平锁变量无权限或不存在时只预设隔离级别） |
| `database.connections.<name>.tidb_session_preset.on_failure` | `reject` | TiDB 会话预设设置或读回校验失败时的策略：`reject` 拒绝连接入池，`fallback` 告警并退回逐笔设置 |

### 数据库错误

规划数据库连接数时，每个实例按以下几项相加：

- 主库占 `database.max_connections + 1`，多出的 1 条用于健康探测。
- 同库启用 SQL Task 存储时，另加 `tasks.storage.max_connections`，默认 4。
- 每个具名连接另加它自己的 `max_connections`。

经多主代理（如 Galera/ProxySQL 轮询多主）连接时，要固定连接同一主节点。连接落在不同主节点上，库身份核对会不一致：`.within(&txn)` 提交 Task 返回 500 `task_transaction_database_mismatch`，用 `SeaOrmPlugin::from_connection` 时启动失败。

框架用 `ErrorCause::of(&DbErr)` 给 `DbErr` 分类，再按下表转成 `AppErr`。日志不含参数值。

| 数据库错误类别 | 映射状态码与错误码 | 重试分类 |
|---|---|---|
| 借池超时、建连失败、服务端关停或切换只读节点（`connection == true`） | 503 `database_unavailable` | `NotExecuted`（语句未发出，可安全重试） |
| 死锁、序列化冲突、锁等待超时、语句超时、SQLite `BUSY`/`LOCKED`（`transient == true`） | 503 `database_busy` | `NotExecuted`（`ctx.transaction` 自动重放） |
| 语句发出后网络中断（可能已在服务端落盘） | 504 `database_connection_lost` | `Indeterminate`（仅幂等操作可直接重发） |
| 唯一约束冲突 / 外键约束冲突 | 409 `database_unique_violation` / `database_foreign_key_violation` | `Settled` |
| 记录未找到 | 404 `not_found` | `Settled` |
| 方言不支持的操作 / 其他数据库报错 | 500 `database_backend_unsupported` / `database_failed` | `Settled` / `Indeterminate` |

已知限制：MySQL 协议的错误报文不是合法 UTF-8 时，`sqlx-mysql` 解不出错误号，只返回协议错误。语句与提交阶段按上表归为 504 `database_connection_lost`，本应重放的写冲突也不会重放。TiDB 的写冲突报文 `9007` 带索引键值，唯一索引用二进制列或 `utf8mb4_unicode_ci` 这类排序规则的字符串列时会出现；`utf8mb4_bin` 列不受影响。日志特征是 `kind="protocol"` 且 `error` 为 `invalid utf-8 sequence ...`。

## 后端

生产环境用 PostgreSQL、MySQL 8.0+ 或 TiDB。单机与测试可用 SQLite，它已打包在驱动里。

TiDB 使用 `seaorm-mysql` 特性与 `mysql://` 协议，启动时自动识别为 `SqlDialect::TiDb`，可用 `ctx.db_dialect()?` 读取。

连接 TiDB Cloud 须保持默认悲观事务并开启证书校验，连接串写成 `mysql://<prefix>.root:<password>@<host>:4000/<db>?ssl-mode=VERIFY_IDENTITY`。Dedicated 集群追加 `ssl-ca=<path>`。

在 TiDB 上避开以下三类写法：

| 写法 | TiDB 行为 | 推荐替代写法 |
|---|---|---|
| 共享锁 `LockType::Share` / `lock_shared()` | 报错 1235 | 改用排他锁 `LockType::Update` / `lock_exclusive()` |
| `FOR UPDATE SKIP LOCKED` | 语法通过但不跳过已锁行，导致重复领取 | 改用普通 `FOR UPDATE`、`NOWAIT` 或条件更新租约 |
| 只读事务 `AccessMode::ReadOnly` | 报错 1235 | 使用普通事务 |

### TiDB 建表与索引

`create_table_with_options` 按连接方言执行建表。`TiDbMigrationTarget` 支持数据库连接、事务，以及启用 `seaorm-migration` 后的 `SchemaManager`。`TiDbTableOptions` 可配置字符集、排序规则、非聚簇主键、行号分片、预分裂、TTL、范围分区与表注释。MySQL 仅保留支持的选项，SQLite 与 PostgreSQL 忽略专有后缀。

设置列存副本用 `ensure_tiflash_replica(target, "orders", 1)`，传 0 关闭。检查 `TiFlashOutcome::Applied { replicas }` 中的实际副本数。非 TiDB 返回 `SkippedUnsupportedDialect`，识别到节点不足时返回 `SkippedNoTiFlashNodes`。其他执行或回读错误会向上传递。

索引辅助函数要求表名、索引名、列名非空且只含英文字母、数字和下划线。下面按租户和订单号建立唯一索引。

<!-- 不编译：需要现有的 orders 表和迁移管理器。 -->
```rust,ignore
use kxed::plugins::seaorm::ensure_index_with_comment;

ensure_index_with_comment(
    manager,
    "orders",
    "uq_orders_tenant_external",
    &["tenant_id", "external_id"],
    true,
    Some("租户内订单号唯一"),
).await?;
```

- `index_exists` 查询指定名称。`drop_index_if_exists` 返回是否实际删除。`build_mysql_add_index_ddl` 只生成 SQL。
- `ensure_index` 与 `ensure_index_with_comment` 在创建唯一索引前调用 `reject_duplicates`。只检查所有键列均非空的记录。发现重复时返回冲突组数和样例，默认最多 5 组。先处理重复记录，再重跑迁移。
- MySQL 和 TiDB 会核对列顺序与唯一性。满足要求时保留原索引，包括用已有唯一索引满足普通索引要求。只改注释不会重建。列顺序不符或需要升级为唯一索引时会先删后建，失败后应核对实际索引再恢复。
- SQLite 在 `main` 下、PostgreSQL 在 `current_schema()` 下核对表名和索引名。`ensure_index` 创建后会复查归属。临时表和临时索引同名时，查重、创建和删除仍以持久表为准。变更同表同名索引的定义要在迁移中显式处理。见[索引实现](../src/seaorm/tidb/ddl_guard/mod.rs)。

### 表与索引注释

`kxed::plugins::seaorm` 按连接方言生成 SQL。建表时用 `render_create_table` 和 `TiDbTableOptions`，给列写注释用 `ColumnCommentExt::comment_for_dialect`。

独立建索引时调用 `render_create_index(&stmt, dialect, Some("订单查询"))`，返回 SQL 字符串。MySQL 和 TiDB 会转义注释中的单引号，遇到 NUL 则返回 `DbErr`。SQLite 和 PostgreSQL 会忽略注释。传 `None` 可在所有方言下省略注释。

框架内部表在 MySQL 与 TiDB 上新建时，表、列与索引都带中文注释。对存量表，注释迁移与启动探测用一条只改元数据的 `ALTER TABLE` 补齐缺失的表与列注释。

MySQL 与 TiDB 不能原地修改索引注释，所以已有索引保持原样，不会删掉重建。缺少框架声明的索引时，框架补建并带上注释。

## State 与 lifecycle

插件启动时建立连接池、探测方言，并发布 `DatabaseCapability` 与 `DatabaseConnection`。需要在启动前自建连接池时，调用 `DatabaseConfig::connect`，再把结果传给 `SeaOrmPlugin::from_connection`。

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

- 后台健康探测先走业务池。业务池被慢查询占满而超时时，改用一条独立的探测连接复查。复查正常则 `/readyz` 保持可用，框架记告警日志并递增 `kxed_database_pool_exhaustion_total`。
- 连接归还时要在 `release_ping_timeout` 内通过检查，出错或超时就关闭。MySQL 和 TiDB 会先回滚残留事务，PostgreSQL 发现残留事务就关闭连接。
- 开启 `require_writable` 后，归还检查还会关闭连到 PostgreSQL 备库或 MySQL/TiDB 只读节点的连接。
- MySQL 和 TiDB 的 `DatabaseConnection::ping` 取得连接后，如果任务取消或探测失败，连接池丢弃这条连接，避免下一笔事务读到剩余回包。安装了归还检查的池将这类丢弃计入 `kxed_database_release_close_total{reason="error"}`。
- 停机时按 `close_budget` 等待在途连接归还。

## 慢语句与数据库指标

### 慢语句日志

将 `database.slow_statement_threshold` 设为非零时长（如 `"500ms"`）后，耗时达到阈值的 SQL 会写一条慢查询日志。日志 target 是 `sqlx::query`，级别取 `database.slow_statement_level`。内容是带占位符的 SQL、耗时与行数，不含绑定参数的值。

### 指标

启用 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`，注册 `SeaOrmPlugin` 并建立连接池后，`/metrics` 会导出以下指标。现成的告警规则在 `deploy/observability/prometheus-overload.yaml`。

| 指标 | 类型 | 标签 | 含义 |
|---|---|---|---|
| `kxed_database_query_duration_seconds` | histogram | `operation`（`select`/`insert`/`update`/`delete`/`other`）、`outcome`（`ok`/`error`） | 经 SeaORM 执行语句的耗时分布 |
| `kxed_database_pool_connections` | gauge | `state`（`in_use`/`idle`） | 主库业务连接池当前借出与空闲连接数 |
| `kxed_database_pool_connection_limit` | gauge | 无 | 主库业务连接池配置上限 `database.max_connections` |
| `kxed_database_pool_exhaustion_total` | counter | 无 | 健康探测在业务池取不到连接、独立探测连接复查正常的次数 |
| `kxed_database_release_close_total` | counter | `reason`（`dirty_session`/`error`/`quarantined`/`read_only`/`timeout`/`transaction`） | 连接归还时被关闭的次数 |
