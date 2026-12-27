# 连接关系数据库

按数据库选驱动。SQLite 用 `seaorm-sqlite`，PostgreSQL 用 `seaorm-postgres`，MySQL 和 TiDB 用 `seaorm-mysql`。运行迁移时再加 `seaorm-migration`。在应用中注册 `SeaOrmPlugin`。

初次接入见[数据库教程](../../../docs/guide/05-database.md)和[迁移教程](../../../docs/guide/06-migrations.md)。下文的 `kxed_plugins::seaorm` 也可从 `kxed::plugins::seaorm` 访问。

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = [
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

请求、Task、Cron 与事件订阅统一通过 `ctx.db()?` 获取主库连接池（`Arc<DatabaseConnection>`），具名库用 `ctx.db_of("name")?`，只读副本用 `ctx.read_db()?`：

- **框架封装方法传 `&db` 或 `&txn`**：`PaginateJson`、`#[tenant]`、`#[lock_version]`、`audit::*` 与 `Factory` 的连接参数统一接收 `&impl AsConnection`，无论是 `ctx.db()?` 返回的池还是 `ctx.transaction` 闭包里的事务句柄，直接传 `&db` 或 `&txn` 即可。
- **SeaORM 原生方法传 `&*db`**：调用 `.all(&*db)`、`.one(&*db)`、`ActiveModelTrait::insert(model, &*db)` 等原生 SeaORM 方法时，对 `Arc` 解引用一层传入 `&*db`。SeaORM 的 `DbErr` 在 handler 与 Procedure 中可直接用 `?` 转为 `AppErr`。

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

两种入口都返回 [`Collection<Model>`](../../core/src/handler/pagination/README.md)。常规列表在 `#[query]` 中接收 `ListInput`，用 `ctx.list::<Entity>(&input, &SPEC)` 查询。复杂联表或手写条件可在 `Select<Entity>` 末尾调用 `PaginateJson` 的分页方法。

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
| `cursor_json(db, &query, by)` / `cursor_json_desc` | 升序/降序游标分页（多读 1 条判断是否有下一页，不跑 `COUNT`）；`by` 为 1..=8 个非空唯一组合列（如 `[Column::CreatedAt, Column::Id]`，时间列统一用 `DateTimeUtc`），非法 `after` 游标返 400 `invalid_page` |

## 事务与冲突重试

要把业务写入和[通知入队](NOTIFY.md#快速接入)、[汇总打标](ROLLUPS.md#同事务打标与写入护栏)放进同一笔手动事务，先取 `let db = ctx.db()?;`，再用 `kxed::plugins::seaorm::begin_transaction(&db).await?`。成功后调用 `commit`，失败时回滚。该入口不接收隔离级别或读写模式，不额外发送 `SET TRANSACTION`，适合限制这类语句的 TiDB Cloud 连接。SQLite 用 `BEGIN IMMEDIATE`。见[开启事务的实现](../src/seaorm/connection/transaction/mod.rs)。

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
- **开启与提交失败的日志**：`database transaction begin failed` 与 `database transaction commit failed` 带 `kind`、`code`（SQLSTATE 或 SQLite 扩展码）和 `number`（MySQL/TiDB 错误号），不带 SQL、参数和服务端报文原文。马上重放的冲突与唯一键、外键冲突记 `debug`，其余记 `warn`。`begin_transaction*` 与 `transaction_for` 的失败用同样的消息。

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

这里合并的是读取会话信息的查询。临时关闭和恢复公平锁仍可能需要额外语句。若无法恢复原值，框架会隔离该连接。各分支的验证见[会话登记用例](../src/seaorm/connection/transaction/session_tests.rs)。

#### TiDB 取消后仍有锁怎么办

TiDB 的多键悲观写可能在等待一个唯一键时已经锁住另一个键。取消语句后，其他键的异步回滚可能失败。即使显式回滚并确认会话已退出，也可能要等底层锁过期。框架尽量临时关闭 `tidb_pessimistic_txn_fair_locking` 并在正常结束前恢复，无法消除这种风险。

TiDB 取消在途语句后不会报告 `Confirmed`。通常返回 `Isolated`，清理超时可返回 `TimedOut`。高争用写入可先通过 `FOR UPDATE NOWAIT` 判断能否立即加锁，或让数据库在局部锁等待上限内返回错误。未取消在途语句的普通回滚仍可得到 `Confirmed`。

复查时可对照[跨键取消测试](../src/seaorm/tests/backend/tx_cancel_multikey.rs)、[局部锁等待测试](../src/seaorm/tests/backend/tx_cancel_local_wait.rs)和[自管语句测试](../src/seaorm/tests/backend/tx_cancel_stmt.rs)。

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

### 接管后的条件写入

多实例接管同一业务对象时，用 `seaorm::fence::FencedTable` 防止旧持有者迟到写入。表需有主键和 `BIGINT` 类型的 fence 列，调用方提供单调递增的持有者编号。

`claim` 只在行不存在时写入默认值。同一编号可以重复领取，已有更大编号时返回 `None`。`commit` 仅在编号仍匹配时更新。若返回 `false`，停止旧持有者的后续写入。可对照[条件写入测试](../src/seaorm/fence/tests.rs)。

## 审计实体

1. 在 `#[derive(DeriveEntityModel)]` 前加 `#[kxed::audit]`，注入创建、更新和软删除共[九个审计字段](../../../docs/reference/AUDIT.md)。
2. 操作者 ID 默认 `i64`，也可选 `id = Uuid` 或 `id = String`。启动时检查与 `audit.actor_id_type` 是否一致。
3. 新表用 `audit::columns(dialect, <Entity as Audited>::ID.actor_id_kind())`（需可空操作者、自定义 `*_by_type` 宽度或去掉时间默认值时改用 `AuditSchemaOptions` 与 `columns_with_options` 系列，见[标准审计列](../../../docs/reference/AUDIT.md#标准-9-列与方言映射)），存量表用 `audit::add_columns(db, table, kind).await?`。
4. 自定义 `ActiveModelBehavior` 时加 `behavior = false`，在钩子内调用 `audit::before_save` 和 `audit::before_delete`。

### 写入规则

- **自动盖章与禁直接物理删**：`ActiveModel::insert` 与 `update` 自动从 `audit::current_actor()` 和微秒级 `audit::now()` 填充创建/更新信息；直接调 `ActiveModel::delete` 会报错拒绝，请改用下方软删除函数（批量写入用 `audit::insert_many_stamped` 与 `audit::update_many_stamped`，切勿调裸 `Entity::insert`/`update`/`delete` 绕开钩子）。
- **软删除、恢复与定期清理**：
  - `audit::soft_delete::<E>(&db, cond)`：标记软删除时间与操作者（幂等保留首次删除者）。
  - `audit::restore::<E>(&db, cond)`：恢复已软删除记录。
  - `audit::force_delete::<E>(&db, cond)` 与 `audit::prune_deleted::<E>(&db, older_than, batch_size)`：物理删除或按批清理超期回收站数据（见 [审计字段文档](../../../docs/reference/AUDIT.md#定期清理软删除行)）。
  - 查询未删除数据使用 `ctx.list` 或 `audit::find_visible::<E>()`（回收站用 `audit::find_deleted::<E>()`）。

### 时间精度

从外部接收带时区的时间，用 `audit::parse_rfc3339`。导入日期或无时区的空格分隔时间时，`parse_rfc3339_lenient` 会按 UTC 解释，单独的日期取 UTC 零点。`format_rfc3339_utc` 统一输出带 `Z` 的文本。

`audit::truncate_micros` 向下截断到微秒，与 `DATETIME(6)` 对齐。Unix 秒或微秒可分别用 `from_unix_secs`、`from_unix_micros` 及对应的 `to_*` 函数转换。与 `SystemTime` 互转用 `from_system_time` 和 `to_system_time`。范围错误返回 `TimeError`。

### 变更历史

`#[kxed::audit(history)]` 在同一事务内把字段差异写入 `kxed_audit_log`。它覆盖单行更新、软删除、恢复、物理删除和批量 `audit::update_many_recorded`。

敏感字段标 `#[audit(redact)]` 或使用 `Encrypted<T>`。日志只记录这些字段的列名。

启用变更历史时，把 `audit::history_migrations()` 放在应用 `Migrator::migrations()` 最前面，通过 `audit::history::<Entity>(&db, id)`（多租户用 `audit::history_in`）按时间倒序读取修改记录。

### 业务记录

不对应单行实体修改的业务动作（如导出报表、手工调账），可调用 `audit::record(&db, "orders", "export", payload)` 写入同一张 `kxed_audit_log`（`kind = "record"`），并用 `audit::records(&db, "orders")` 查询。

### 只追加的审计表

在 `Migrator::migrations()` 中紧跟 `audit::history_migrations()` 追加 `audit::append_only_migrations()`，即可在 PostgreSQL、MySQL 与 SQLite 上安装防篡改触发器，禁止任何 `UPDATE` / `DELETE` 修改历史审计日志（TiDB 无触发器，请在数据库账号权限层收回修改权限）。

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

- **服务进程自动串行迁移**：服务启动时先按 `database.auto_migrate`（`AutoMigrateMode`：`all` 默认全角色执行、`worker_only` 让 `web` 跳过主库与具名库启动 DDL、`off` 服务进程全跳过改由发布流水线 `migrate up` 独占）判断是否运行；跳过时记录 `info` 日志且仍发布 `SeaOrmMigrations` 与 `NamedMigrations`。需要执行时获取数据库原生跨进程迁移锁（PostgreSQL 用事务级 advisory lock，MySQL 与 TiDB 先做零写入只读检查、确有待跑迁移时统一使用真互斥会话级 `GET_LOCK`/`RELEASE_LOCK` 且进程异常断连自动释放，SQLite 用 `IMMEDIATE` 写事务，默认最多等待 60s），失败立即关池退出。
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

运行期具名从属库发生故障时只记告警并让访问它的请求返回 503 `database_unavailable`，不会摘除整个实例的 `/readyz`，避免报表库抖动拖垮核心主业务。

### 读写分离

只读副本也用具名连接。在 `database.toml` 中将 `read_connection` 设置为副本名，只读查询调用 `ctx.read_db()?`。未配置时回退到主库。

```toml
# config/database.toml
url = "postgres://app@primary/app"
read_connection = "replica"

[connections.replica]
url = "postgres://app@replica/app"
```

**同请求写后读防延迟（Sticky Read）**：同一个 HTTP 请求内只要调用过 `ctx.db()`、`ctx.transaction` 或提取过 `Found<E>`，后续的 `ctx.read_db()?` 自动切回主库，确保刚写入的数据立即可见；下一个请求恢复读副本（后台 Task 与 WebSocket 不在单次 HTTP 请求作用域内，写后需立即读最新值时直接调 `ctx.db()?`）。

### 具名连接的迁移与 Seeder

通过 `.migrate_of::<AnalyticsMigrator>("analytics", lock)` 与 `.seed_of::<VisitSeeder>("analytics")` 即可为具名连接独立维护迁移表与演示数据，CLI 命令加上 `--connection analytics` 即可定向操作该库。

### TiDB 专用连接池会话预设

面向高频短事务的 TiDB 专用具名连接，可按池开启会话预设，在每次建连与重连时自动执行 `SET SESSION transaction_isolation = 'READ-COMMITTED'` 与 `SET SESSION tidb_pessimistic_txn_fair_locking = OFF` 并读回校验 `@@version`、`@@SESSION.transaction_isolation` 与 `@@SESSION.tidb_pessimistic_txn_fair_locking`。公平锁变量不存在（`1193`）或账号没有 `RESTRICTED_VARIABLES_ADMIN`（`1227`，如 TiDB Cloud 普通账号）时，预设只保留隔离级别并跳过公平锁的设置与读回校验，该池按无公平锁状态登记。该能力默认关闭，只作用于显式配置的具名连接，绝不修改任何 `GLOBAL` 变量，也不改变主库及其他未启用连接池的默认行为。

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

配合 `begin_transaction_with_options(&db, options)`、`CancellableTransaction::begin_with_options(&db, options)` 或 `transaction_for(&db, options, work)` 使用：预设校验通过且本次仅请求 `IsolationLevel::ReadCommitted`（无额外 `access_mode`）时，省去逐笔 `SET TRANSACTION ISOLATION LEVEL READ COMMITTED` 与 `fair_locking` 的 `ON -> OFF -> ON` 共 3 次往返；仍保留逐笔事务登记、取消守卫与异常隔离语义。若池降级到 `fallback`，这些入口自动退回逐笔发送。实现见 [TiDB 会话预设](../src/seaorm/pool/tidb_preset.rs)。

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

已知限制：MySQL 协议的错误报文不是合法 UTF-8 时，`sqlx-mysql` 解不出错误号，只返回协议错误。语句与提交阶段按上表归为 504 `database_connection_lost`，本应重放的写冲突也不会重放。TiDB 的写冲突报文 `9007` 带索引键值，唯一索引用二进制列或 `utf8mb4_unicode_ci` 这类排序规则的字符串列时会出现；`utf8mb4_bin` 列不受影响。日志特征是 `kind="protocol"` 且 `error` 为 `invalid utf-8 sequence ...`。

## 后端

生产一级支持 PostgreSQL、MySQL 8.0+ 与 TiDB，单机与测试支持打包内置的 SQLite：

- **TiDB 自动识别与连接串**：TiDB 复用 `seaorm-mysql` 特性与 `mysql://` 协议，启动时自动识别为 `SqlDialect::TiDb`（可通过 `ctx.db_dialect()?` 读取）。连接 TiDB Cloud 须保持默认悲观事务并开启证书校验：`mysql://<prefix>.root:<password>@<host>:4000/<db>?ssl-mode=VERIFY_IDENTITY`（Dedicated 集群追加 `ssl-ca=<path>`）。
- **TiDB 需避开的三类写法**：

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

框架内部表在 MySQL 与 TiDB 上新建时自带中文表、列与索引注释。由于 MySQL 与 TiDB 均不支持原地修改索引注释，存量表的注释迁移与启动探测仅以单条纯元数据 `ALTER TABLE` 补齐缺失的表与列注释，绝不删建已有索引；仅当声明索引缺失时幂等补建带注释索引。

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
- **归还回池防脏事务**。连接归还前在 `release_ping_timeout` 内清理未提交事务并校验读写角色，异常或超时连接直接关闭。MySQL 和 TiDB 的 `DatabaseConnection::ping` 取得连接后，如果任务取消或探测失败，连接池丢弃这条连接，避免下一笔事务读到剩余回包。安装了归还检查的池将这类丢弃计入 `kxed_database_release_close_total{reason="error"}`。停机时按 `close_budget` 等待在途连接归还。

## 慢语句与数据库指标

### 慢语句日志

将 `database.slow_statement_threshold` 设为非零时长（如 `"500ms"`）后，超出阈值的 SQL 由 `sqlx::query` 按 `database.slow_statement_level` 输出慢查询日志（记录带占位符的 SQL 模板、耗时与行数，绝不打印绑定参数明文）。

### 指标

启用 `seaorm-postgres`、`seaorm-mysql` 或 `seaorm-sqlite`，注册 `SeaOrmPlugin` 并建立连接池后，`/metrics` 会导出以下数据库运行指标（并配套 `deploy/observability/prometheus-overload.yaml` 预置告警规则）：

| 指标 | 类型 | 标签 | 含义 |
|---|---|---|---|
| `kxed_database_query_duration_seconds` | histogram | `operation`（`select`/`insert`/`update`/`delete`/`other`）、`outcome`（`ok`/`error`） | 经 SeaORM 执行语句的耗时分布 |
| `kxed_database_pool_connections` | gauge | `state`（`in_use`/`idle`） | 主库业务连接池当前借出与空闲连接数 |
| `kxed_database_pool_connection_limit` | gauge | 无 | 主库业务连接池配置上限 `database.max_connections` |
