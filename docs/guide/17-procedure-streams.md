# 流式 Procedure

导入一条有效订单和一条无效记录，核对进度和实际入库数。随后导出订单并打开看板，观察同一笔订单从未发货变为已发货。

| 接口名 | 宏 | 返回类型 | 业务用途 |
| --- | --- | --- | --- |
| `orders.import` | `#[mutation]` | `Streamed<ImportEvent>` | 逐条入库并推送导入进度，末帧返回汇总 |
| `orders.export` | `#[query]` | `Streamed<OrderView>` | 按主键游标分页读取并流式导出，开流前限流 |
| `orders.ship` | `#[mutation]` | `()` | 更新发货状态并向订单频道广播变更 |
| `orders.board` | `#[subscription]` | `Streamed<BoardFrame>` | 先返回当前订单，再转发频道内的发货事件 |

## 搭建订单流工程

新建 `Cargo.toml`。

```toml
[package]
name = "guide-procedure-streams"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
async-stream = "0.3"
futures-util = "0.3"
kxed = { version = "0.0.19-alpha", features = ["auth", "security", "seaorm-sqlite", "seaorm-migration"] }
```

新建 `config/database.toml`。

```toml
url = "sqlite://orders.sqlite?mode=rwc"
```

新建 `src/auth.rs`。这个文件只供本机测试。`/login` 按传入的角色直接签发令牌，对外开放后任何人都能拿到管理员身份。两个演示账号都能读取全部订单，只有 `admin` 能导入和发货。

```rust
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

const ACCOUNTS: [(&str, &str); 2] = [("1", "admin"), ("2", "member")];

pub(crate) struct Accounts;
impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|(id, _)| *id == session.principal.subject))
    }
}

pub(crate) async fn check_order_writer(ctx: &AppCtx) -> Result<(), AppErr> {
    if ctx.require_identity().await?.subject() != "1" {
        return Err(AppErr::forbidden());
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct DemoLogin {
    #[garde(length(chars, min = 1, max = 16))]
    pub role: String,
}

#[mutation(name = "demo.login", public, post = "/login")]
pub async fn demo_login(ctx: &AppCtx, input: DemoLogin) -> Result<String, AppErr> {
    let Some((id, _)) = ACCOUNTS.iter().find(|(_, r)| *r == input.role) else {
        return Err(AppErr::unauthorized());
    };
    let issued = ctx.auth_sessions()?.issue_token(AuthPrincipal::new(*id), LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}
```

新建 `src/orders.rs`，定义订单表和建表迁移。

```rust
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

pub(crate) struct Migrator;
#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> { vec![Box::new(CreateOrders)] }
}

struct CreateOrders;
impl MigrationName for CreateOrders {
    fn name(&self) -> &str { "m20261120_000001_create_orders" }
}
#[async_trait]
impl MigrationTrait for CreateOrders {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.create_table(Schema::new(manager.get_database_backend()).create_table_from_entity(Entity)).await
    }
    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Entity).to_owned()).await
    }
}
```

新建 `src/streams.rs`。导入和导出有明确的完成时刻，看板则要一直等下一次发货。看板先订阅频道，再查询并返回快照，这样查询期间到达的变更就能先在频道中排队。

```rust
use crate::orders::{ActiveModel, Column, Entity, OrderView};
use futures_util::{stream, StreamExt, TryStreamExt};
use kxed::plugins::seaorm::sea_orm::sea_query::Expr;
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, QuerySelect};
use kxed::plugins::security::RateQuota;
use kxed::prelude::*;

const PAGE: u64 = 100;
const EXPORT_QUOTA: RateQuota = RateQuota::per_hour("orders.export", 10, 3);

#[derive(Serialize, Deserialize, ToSchema)]
pub struct ImportReport {
    pub created: u32,
    pub skipped: u32,
}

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

async fn insert_order(db: &DatabaseConnection, reference: String) -> Result<(), AppErr> {
    ActiveModel { reference: Set(reference), shipped: Set(false), ..Default::default() }
        .insert(db)
        .await?;
    Ok(())
}

/// 逐条把合法单号写入数据库并推送进度帧，末帧返回导入汇总。
#[mutation(name = "orders.import")]
pub async fn import_orders(ctx: &AppCtx, input: ImportRows) -> Result<Streamed<ImportEvent>, AppErr> {
    crate::auth::check_order_writer(ctx).await?;
    let ctx = ctx.clone();
    Ok(Streamed::new(async_stream::try_stream! {
        let db = ctx.db()?;
        let total = input.references.len() as u32;
        let (mut created, mut skipped) = (0, 0);
        for (index, reference) in input.references.iter().enumerate() {
            if reference.starts_with("ORD-") {
                insert_order(db.as_ref(), reference.clone()).await?;
                created += 1;
            } else {
                skipped += 1;
            }
            yield ImportEvent::Progress { done: index as u32 + 1, total };
        }
        yield ImportEvent::Finished(ImportReport { created, skipped });
    }))
}

#[query(name = "orders.export", rate_limit = EXPORT_QUOTA)]
pub async fn export_orders(ctx: &AppCtx, input: ExportFilter) -> Result<Streamed<OrderView>, AppErr> {
    let ctx = ctx.clone();
    Ok(Streamed::new(async_stream::try_stream! {
        let db = ctx.db()?;
        let mut after = input.after;
        loop {
            let page = Entity::find().filter(Column::Id.gt(after)).order_by_asc(Column::Id).limit(PAGE).all(db.as_ref()).await?;
            let Some(last) = page.last().map(|row| row.id) else { break };
            after = last;
            for row in page {
                yield OrderView::from(row);
            }
        }
    }))
}

fn topic(order: i64) -> String { format!("orders.{order}") }

#[mutation(name = "orders.ship")]
pub async fn ship_order(ctx: &AppCtx, input: Id<i64>) -> Result<(), AppErr> {
    crate::auth::check_order_writer(ctx).await?;
    let id = input.into_inner();
    let update = Entity::update_many()
        .col_expr(Column::Shipped, Expr::value(true))
        .filter(Column::Id.eq(id))
        .exec(ctx.db()?.as_ref()).await?;
    if update.rows_affected == 0 {
        return Err(AppErr::not_found());
    }
    if let Err(error) = ctx.broadcast(&topic(id), OrderMoved { order: id, shipped: true }).await {
        kxed::tracing::warn!(%error, "the order change was not announced");
    }
    Ok(())
}

#[subscription(name = "orders.board")]
pub async fn order_board(ctx: &AppCtx, input: Id<i64>) -> Result<Streamed<BoardFrame>, AppErr> {
    let id = input.into_inner();
    let moves = ctx.subscribe_topic(&topic(id))?.into_events::<OrderMoved>();
    let current = Entity::find_by_id(id).one(ctx.db()?.as_ref()).await?.ok_or_else(AppErr::not_found)?;
    let first = stream::once(std::future::ready(Ok::<_, AppErr>(BoardFrame::Snapshot(OrderView::from(current)))));
    Ok(Streamed::new(first.chain(moves.map_ok(BoardFrame::Moved))))
}
```

新建 `src/main.rs`，注册限流、数据库和认证插件。

```rust
mod auth;
mod orders;
mod streams;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::seaorm::{MigrationLock, SeaOrmPlugin};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(SeaOrmPlugin::new().migrate::<orders::Migrator>(MigrationLock::new("orders.migrations")))
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(1024)?, auth::Accounts))
        .run()
        .await
}
```

## 验证

用空的 `orders.sqlite` 运行 `cargo run`。另开终端先匿名请求导入，再以 `admin` 登录并导入、导出。命令将看板的响应保存在当前目录的 `board.txt`，订阅保持打开时发出发货请求。已有同名文件时请另选一个目录执行。

```bash exec
curl --silent -o /dev/null -w '%{http_code}\n' -X POST http://127.0.0.1:8080/_rpc/orders.import -H 'content-type: application/json' -d '{"references":["ORD-101"]}'
TOKEN=$(curl --fail --silent -X POST http://127.0.0.1:8080/login -H 'content-type: application/json' -d '{"role":"admin"}' | tr -d '"')
curl --fail --silent -X POST http://127.0.0.1:8080/_rpc/orders.import -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"references":["ORD-101","BAD-1"]}' | grep '^data:'
curl --fail --silent -X POST http://127.0.0.1:8080/_rpc/orders.export -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"after":0}' | grep '^data:'
curl --silent --no-buffer --max-time 3 -X POST http://127.0.0.1:8080/_rpc/orders.board -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"id":1}' > board.txt &
sleep 1
curl --fail --silent -o /dev/null -X POST http://127.0.0.1:8080/_rpc/orders.ship -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"id":1}'
wait
grep '^data:' board.txt
```

首个请求应被拒绝。后面的 `data:` 行分别来自导入、导出和看板三条流。

```text output
401
data: {"kind":"item","payload":{"type":"progress","done":1,"total":2}}
data: {"kind":"item","payload":{"type":"progress","done":2,"total":2}}
data: {"kind":"item","payload":{"type":"finished","created":1,"skipped":1}}
data: {"kind":"done"}
data: {"kind":"item","payload":{"id":1,"reference":"ORD-101","shipped":false}}
data: {"kind":"done"}
data: {"kind":"item","payload":{"type":"snapshot","id":1,"reference":"ORD-101","shipped":false}}
data: {"kind":"item","payload":{"type":"moved","order":1,"shipped":true}}
```

按顺序核对四个结果。

1. 匿名导入返回 401。把登录命令中的角色改为 `member` 重取令牌再单独尝试导入，应返回 403。该角色仍可导出和订阅。需要继续写入时重新以 `admin` 登录。
2. 两个 `progress` 表示检查了两条输入。`finished` 中只有 `created: 1`，因为 `BAD-1` 缺少 `ORD-` 前缀。用导出结果再查一次，库里应只有 `ORD-101`。
3. 看板第一帧是 `snapshot`，其中 `shipped` 为 `false`。发货后应收到同一订单的 `moved`，且 `shipped` 为 `true`。重新打开看板，新的快照也应显示已发货。
4. 导入和导出各有一个 `kind: "done"`。看板持续等待新事件，命令用 `--max-time 3` 主动结束观察，所以最后没有 `done`。如果只看到了快照，先检查发货请求是否成功，再核对订阅的 ID。

## 流式读写、实时快照与安全边界

**导入中断。** 流已经打开后，HTTP 状态码无法说明整批是否完成。收到 `kind: "error"` 或在 `done` 前断线时，先核对已写入的记录。示例逐条插入，没有整批事务，`reference` 也没有唯一约束。原样重发可能重复入库。正式导入应按业务单号去重，保存已处理位置。

**导出续读。** 服务端每次从数据库取至多 100 行，再逐行发送。客户端保存最后一条已处理订单的 ID，重连时传给 `after`。查询使用严格大于条件。导出期间新写入的订单也可能出现在后续页，需要固定范围时应另外确定导出上界。

导出额度按每小时 10 次的速率补充，最多允许连续 3 次。限流发生在开流前，收到 429 时按 `Retry-After` 等待，每页读取不会另扣一次额度。

**看板恢复。** 发货先写库，再尝试广播，广播失败只记录警告。快照和事件可能描述同一次变化，客户端应按订单 ID 更新状态。断线后重新订阅，用新快照校准当前状态，不能只等下一次广播。

`subscribe_topic` 只订阅消息。若订单按用户隔离，先核对[对象权限](07-auth.md#对象级授权)，再根据已授权的订单生成频道。导出查询也要在数据库层限制可见订单。

## 用 TypeScript 订阅看板

`wsTransport` 有三个不同的等待点。`connectTimeoutMs` 限制握手，`streamFirstFrameTimeoutMs` 限制单条流的第一帧。若首条业务数据必须在指定时间内到达，设置 `streamFirstItemBudgetMs`，计时从握手前开始。

可靠订阅按 `seq` 续传。没有序号的流需要决定重订阅时如何处理重复项和结束帧。用 `onSubscriptionState` 显示恢复状态，页面销毁时释放订阅。见[客户端策略](../../crates/plugins/docs/RPC-TS.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `try_stream!` 报 `ctx` 生命周期不够长 | 流要求 `'static`，不能借用 `&AppCtx` 参数 | 在 `try_stream!` 宏之前写 `let ctx = ctx.clone();` |
| 订阅流中途收到 `topic_lagged` 结束 | 客户端消费慢于广播速率，超出单条订阅 64 帧缓冲 | 捕获错误后重新调用 `orders.board` 拉取最新快照继续监听 |
| 配了 `rate_limit` 后启动失败 | 接口限流依赖 `SecurityPlugin` 提供限流器 | 在 `App::new()` 上补挂 `.plugin(SecurityPlugin::new())` |
| 开启 `delivery = "reliable"` 后启动失败 | 可靠续订流需要序号与保留存储支持 | 开启 `reliable-push` 特性并注册 `ReliablePushPlugin::new()` |

流帧格式见 [Procedure 参考](../reference/PROCEDURE.md)，断线补发见[可靠推送](../../crates/plugins/docs/RELIABLE-PUSH.md)。
