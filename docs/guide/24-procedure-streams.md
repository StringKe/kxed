# 流式 Procedure：实时订阅与流式导入导出

本篇实现批量导入进度推送、大表分页导出与订单状态实时订阅。普通一次往返的读写使用常规 Procedure，需要持续反馈进度、分批返回大量数据或实时监听事件时返回 `Streamed<T>`。

本篇在一个订单服务里完成五项接口，覆盖流式开发的常见场景：

| 接口名 | 宏 | 返回类型 | 业务用途 |
| --- | --- | --- | --- |
| `orders.import` | `#[mutation]` | `Streamed<ImportEvent>` | 逐行返回导入进度，最后一帧返回成功与跳过汇总 |
| `orders.export` | `#[query]` | `Streamed<OrderView>` | 按主键游标分页读取订单并流式写出，开流前按小时限流 |
| `orders.ship` | `#[mutation]` | `()` | 更新发货状态，并在落库后向订单频道广播变更事件 |
| `orders.watch` | `#[subscription]` | `Streamed<OrderMoved>` | 持续接收指定订单的后续发货事件 |
| `orders.board` | `#[subscription]` | `Streamed<BoardFrame>` | 先推送当前订单快照，再无缝衔接后续增量变更 |

## 搭建订单流工程

工程前置要求见 [第一个应用](01-start.md) 与 [Procedure](23-procedures.md)。

第 1 步，新建 `Cargo.toml`，开启限流所需的 `security` 与 SQLite 数据库特性：

```toml
[package]
name = "guide-procedure-streams"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
async-stream = "0.3"
futures-util = "0.3"
kxed = { version = "0.0.2-alpha", features = ["security", "seaorm-sqlite", "seaorm-migration"] }
```

第 2 步，新建 `config/database.toml`，指向本地 SQLite 文件：

```toml
url = "sqlite://orders.sqlite?mode=rwc"
```

第 3 步，新建 `src/orders.rs`，定义 `orders` 表结构、建表迁移与权限策略（所有成员可查看，仅 `admin` 可发货）：

```rust
use kxed::identity::Identity;
use kxed::plugins::seaorm::sea_orm::entity::prelude::*;
use kxed::plugins::seaorm::sea_orm::sea_query::Table;
use kxed::plugins::seaorm::sea_orm::{self, DbErr, Schema};
use kxed::plugins::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, MigratorTrait, SchemaManager};
use kxed::plugins::seaorm::{async_trait, RouteBinding};
use kxed::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub reference: String,
    pub shipped: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl RouteBinding for Entity {}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: i64,
    pub reference: String,
    pub shipped: bool,
}

impl From<Model> for OrderView {
    fn from(row: Model) -> Self {
        Self { id: row.id, reference: row.reference, shipped: row.shipped }
    }
}

/// 成员都能看，发货只给 admin。
pub struct OrderPolicy;

impl Policy<Model> for OrderPolicy {
    async fn check(&self, _who: &Identity, grants: &Grants, action: &str, _order: &Model) -> Decision {
        match action {
            "view" => Decision::Allow,
            "ship" => grants.has_role("admin").into(),
            _ => Decision::Deny,
        }
    }
}

pub(crate) struct Migrator;

#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(CreateOrders)]
    }
}

struct CreateOrders;

impl MigrationName for CreateOrders {
    fn name(&self) -> &str {
        "m20261120_000001_create_orders"
    }
}

#[async_trait]
impl MigrationTrait for CreateOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let schema = Schema::new(manager.get_database_backend());
        manager.create_table(schema.create_table_from_entity(Entity)).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

第 4 步，新建 `src/streams.rs`，用 `Streamed::new` 与 `async_stream::try_stream!` 实现流式导入、分页导出、发货广播与两种实时订阅：

```rust
use crate::orders::{Column, Entity, OrderView};
use futures_util::{stream, StreamExt, TryStreamExt};
use kxed::plugins::security::RateQuota;
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use kxed::plugins::seaorm::{AppCtxDatabase, Found};
use kxed::prelude::*;

const PAGE: u64 = 100;
const EXPORT_QUOTA: RateQuota = RateQuota::per_hour("orders.export", 10, 3);

#[derive(Serialize, Deserialize, ToSchema)]
pub struct ImportReport {
    pub created: u32,
    pub skipped: u32,
}

/// 流没有单独的返回值，进度帧与最终汇总共用一个带标签的枚举。
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImportEvent {
    Progress { done: u32, total: u32 },
    Finished(ImportReport),
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ImportRows {
    #[garde(length(min = 1, max = 1000))]
    pub references: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ExportFilter {
    #[garde(range(min = 0))]
    pub after: i64,
}

#[event]
#[derive(ToSchema)]
pub struct OrderMoved {
    pub order: i64,
    pub shipped: bool,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BoardFrame {
    Snapshot(OrderView),
    Moved(OrderMoved),
}

/// 鉴权与参数校验在开流前执行；流内逐条推送进度，最后一帧产出汇总。
#[mutation(name = "orders.import", role = "admin")]
pub async fn import_orders(_ctx: &AppCtx, input: ImportRows) -> Result<Streamed<ImportEvent>, AppErr> {
    Ok(Streamed::new(async_stream::try_stream! {
        let total = input.references.len() as u32;
        let (mut created, mut skipped) = (0, 0);
        for (index, reference) in input.references.iter().enumerate() {
            if reference.starts_with("ORD-") {
                created += 1;
            } else {
                skipped += 1;
            }
            yield ImportEvent::Progress { done: index as u32 + 1, total };
        }
        yield ImportEvent::Finished(ImportReport { created, skipped });
    }))
}

/// 每次调用扣减一次配额，与导出行数无关；超限在开流前直接返回 429。
#[query(name = "orders.export", role = ["admin", "member"], rate_limit = EXPORT_QUOTA)]
pub async fn export_orders(ctx: &AppCtx, input: ExportFilter) -> Result<Streamed<OrderView>, AppErr> {
    let ctx = ctx.clone();
    Ok(Streamed::new(async_stream::try_stream! {
        let db = ctx.db()?;
        let mut after = input.after;
        loop {
            let page = Entity::find()
                .filter(Column::Id.gt(after))
                .order_by_asc(Column::Id)
                .limit(PAGE)
                .all(db.as_ref())
                .await?;
            let Some(last) = page.last().map(|row| row.id) else {
                break;
            };
            after = last;
            for row in page {
                yield OrderView::from(row);
            }
        }
    }))
}

fn topic(order: i64) -> String {
    format!("orders.{order}")
}

/// 先完成数据库写入再发广播；即使广播未送达，客户端重连读取的快照也是最新值。
#[mutation(name = "orders.ship", role = ["admin", "member"], can = "ship")]
pub async fn ship_order(ctx: &AppCtx, found: Found<Entity>) -> Result<(), AppErr> {
    Entity::update_many()
        .col_expr(Column::Shipped, Expr::value(true))
        .filter(Column::Id.eq(found.id))
        .exec(ctx.db()?.as_ref())
        .await?;
    if let Err(error) = ctx.broadcast(&topic(found.id), OrderMoved { order: found.id, shipped: true }).await {
        kxed::tracing::warn!(%error, "the order change was not announced");
    }
    Ok(())
}

/// 订阅频道由已鉴权的数据库记录派生，不直接拼接客户端原始输入。
#[subscription(name = "orders.watch", role = ["admin", "member"], can = "view")]
pub async fn watch_order(ctx: &AppCtx, found: Found<Entity>) -> Result<Streamed<OrderMoved>, AppErr> {
    let moves = ctx.subscribe_topic(&topic(found.id))?.into_events::<OrderMoved>();
    Ok(Streamed::new(moves))
}

/// 先建立订阅缓冲、再查库取当前行、最后拼接流，确保两步之间的变更不会遗漏。
#[subscription(name = "orders.board", role = ["admin", "member"], can = "view")]
pub async fn order_board(ctx: &AppCtx, found: Found<Entity>) -> Result<Streamed<BoardFrame>, AppErr> {
    let moves = ctx.subscribe_topic(&topic(found.id))?.into_events::<OrderMoved>();
    let current = Entity::find_by_id(found.id)
        .one(ctx.db()?.as_ref())
        .await?
        .ok_or_else(AppErr::not_found)?;
    let first = stream::once(std::future::ready(Ok::<_, AppErr>(BoardFrame::Snapshot(OrderView::from(current)))));
    Ok(Streamed::new(first.chain(moves.map_ok(BoardFrame::Moved))))
}
```

第 5 步，注册权限策略、安全插件与数据库迁移，写 `src/main.rs`：

```rust
mod orders;
mod streams;

use kxed::plugins::security::SecurityPlugin;
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .policy::<orders::Model>(orders::OrderPolicy)
        .plugin(SecurityPlugin::new())
        .plugin(SeaOrmPlugin::new().migrate::<orders::Migrator>(MigrationLock::new("orders.migrations")))
        .run()
        .await
}
```

## 验证

在工程目录启动 `cargo run`（见 [阅读约定](README.md#怎么读)），另开终端发送三条未携带登录凭据的流式请求：

```bash exec
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/_rpc/orders.import -H 'content-type: application/json' -d '{"references":["ORD-1"]}'
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/_rpc/orders.export -H 'content-type: application/json' -d '{"after":0}'
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/_rpc/orders.watch -H 'content-type: application/json' -d '{"id":1}'
```

预期输出：

```text output
401
401
401
```

三条请求分别对应流式写入、流式查询与实时订阅，均在建立流式长响应之前完成了身份拦截，直接返回标准 401 JSON 响应，不会先建立流连接再中途报错断开。

## 流式读写与限流规则

手写 `Streamed<T>` 时需要留意生命周期、背压与限流时机：

- **先克隆上下文再进流**：返回的流要求 `'static` 生命周期，不能直接借用函数参数 `&AppCtx`。在流内查库时，像 `export_orders` 一样在流外先写 `let ctx = ctx.clone();`。
- **元素边界安全取消**：客户端中途断开连接时，框架只在下一个 `yield` 边界停止拉取，两次 `yield` 之间的数据库写入不会在任意 `await` 处被截断。
- **内置背压与断线重连**：出站流自带容量 16 的缓冲，客户端读取变慢时服务端自动在 `yield` 处暂停生产；断线后框架不会自动重跑函数体，客户端重连视为一次全新调用。
- **开流前扣减限流配额**：`rate_limit = EXPORT_QUOTA` 在身份角色检查通过之后、参数校验与开流之前执行，未登录请求不会消耗配额。超出额度时直接返回常规 429 `rate_limited` 与 `Retry-After` 头（使用 `rate_limit` 必须注册 `SecurityPlugin`，否则启动失败）。

## 实时订阅与初始快照

实时看板既需要展示当前状态，又不能漏掉加载期间刚发生的变更。`orders.board` 按以下三步顺序组装：

```mermaid
flowchart LR
    A["1. subscribe_topic 建立缓冲"] --> B["2. 查库读取最新快照"]
    B --> C["3. 先发 Snapshot 再接 Moved 流"]
```

- **先订阅再查库**：先调用 `ctx.subscribe_topic(..)` 建立内存缓冲，再去数据库查最新行（不要直接拿订阅前提取的 `found` 参数当快照）。查库期间若有并发发货，事件已留在订阅缓冲中，随后通过 `chain` 紧跟在 `Snapshot` 后发出，客户端按订单 ID 覆盖即可。
- **慢消费滞后恢复**：`into_events::<OrderMoved>()` 只解码类型名匹配的事件。单条订阅缓冲上限为 64 条，客户端消费过慢导致缓冲溢出时，框架发完已缓冲的消息后以 `topic_lagged` 错误结束流；客户端收到后重新调用 `orders.board`，即可拿到最新快照继续监听。

## 订阅权限与安全边界

`ctx.subscribe_topic(..)` 是内部基础设施调用，本身不做业务鉴权，订阅权限必须在 `#[subscription]` 入口把关：

> [!IMPORTANT]
> 切勿用客户端传来的裸参数直接拼接频道名（如 `format!("orders.{}", input.order)`），否则任何登录用户都能遍历订阅他人的订单。

- **从已授权实体派生频道**：`orders.watch` 与 `orders.board` 声明 `Found<Entity>` 参数并配合 `can = "view"`，框架先查库并通过 `OrderPolicy` 校验当前用户有权查看该订单，函数体内再用 `found.id` 拼接 `orders.{id}`。
- **长连接期间周期复查**：流保持打开期间，框架每 15 秒自动复查一次用户的角色、权限与 `can` 策略；一旦后台撤销了该用户的访问权限，已建立的流会自动关闭，详见 [SPEC 第 4.2 节](../SPEC.md#42-对外传输-_rpc)。

`#[subscription]` 支持三种投递等级与声明式初始快照（详见 [Procedure 参考](../PROCEDURE.md)）：

| 宏参数 | 写法示例 | 适用场景 |
| --- | --- | --- |
| `topic` | `#[subscription(topic = "orders.{id}")]` | 按入参同名字段自动订阅频道，配合 `ctx.publish::<E>(key, event)` 类型化推送 |
| `snapshot` | `#[subscription(snapshot = read_board)]` | 建流后自动先调一次 `read_board(ctx)` 作为首帧，客户端重连也会自动重拉首帧 |
| `delivery` | `delivery = "ordered" \| "lossy" \| "reliable"` | 默认 `ordered` 保序；高频行情用 `lossy`；断线按序号补发用 `reliable`（配合 [reliable-push](../../crates/plugins/docs/RELIABLE-PUSH.md)） |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `try_stream!` 编译提示 `ctx` 生命周期不够长 | `Streamed<T>` 要求 `'static` 流，不能直接借用函数参数 `&AppCtx` | 进入 `try_stream!` 宏之前先写 `let ctx = ctx.clone();` |
| 订阅流中途收到 `topic_lagged` 错误结束 | 客户端消费慢于服务端广播速率，超出了单条订阅 64 帧缓冲上限 | 客户端捕获该错误码后重调 `orders.board`，重新获取最新快照与增量流 |
| 配了 `rate_limit` 后启动直接失败 | 使用接口级限流配额必须挂载安全插件提供限流器后端 | 在 `App::new()` 上补挂 `.plugin(SecurityPlugin::new())` |
| 开启 `delivery = "reliable"` 后启动失败 | 可靠续订流需要序号与保留日志存储支持 | 开启 `reliable-push` 特性并注册 `ReliablePushPlugin::new()` |

## 参考

- [Procedure](23-procedures.md)：常规 `#[query]` / `#[mutation]` 读写契约与客户端 SDK 生成
- [Procedure 参考](../PROCEDURE.md)：流式帧格式、`/_rpc/ws` 多路复用与 `snapshot` 属性细则
- [reliable-push 插件](../../crates/plugins/docs/RELIABLE-PUSH.md)：带单调序号与断线 `resume_from` 补发的可靠订阅
