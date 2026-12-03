# 事件

下单、审核这类业务完成后往往要顺带推送实时通知、更新统计或触发发信，用事件可以把主流程和下游副作用解耦。本篇在下单后发布 `OrderPlaced` 事件，交给两个订阅者分别广播实时消息与累加每实例计数。

## 写代码

第 1 步，新建 `Cargo.toml`：

```toml
[package]
name = "guide-events"
version = "0.0.10-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.10-alpha"
```

第 2 步，新建 `src/orders.rs`，用进程内原子计数生成演示订单号，通过 `orders.place` 发布 `OrderPlaced` 事件，再挂载默认订阅者与 `every_process` 订阅者：

```rust
use kxed::net::Ws;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct OrderSeq(AtomicU64);

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct PlaceOrder {
    #[garde(length(chars, min = 1, max = 64))]
    pub(crate) item: String,
    #[garde(range(min = 1, max = 99))]
    pub(crate) qty: u32,
}

#[event]
pub(crate) struct OrderPlaced {
    pub(crate) order_id: u64,
    pub(crate) buyer: String,
    pub(crate) item: String,
    pub(crate) qty: u32,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Placed {
    pub(crate) order_id: u64,
}

/// 生成订单号后发布领域事件；主接口不必等待订阅函数跑完。
#[mutation(name = "orders.place", public)]
pub(crate) async fn place_order(ctx: &AppCtx, input: PlaceOrder) -> Result<Placed, AppErr> {
    let order_id = ctx.require_state::<OrderSeq>()?.0.fetch_add(1, Ordering::Relaxed) + 1;
    let buyer = ctx
        .identity()
        .map_or_else(|| "guest".to_owned(), |who| who.subject().to_owned());
    ctx.emit(OrderPlaced { order_id, buyer, item: input.item, qty: input.qty }).await?;
    Ok(Placed { order_id })
}

/// 实时看板连接加入 `orders.feed` 频道接收订单广播。
pub(crate) async fn feed(mut socket: Ws) -> Result<(), AppErr> {
    socket.join("orders.feed")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

/// 默认订阅：只在发布事件的那个实例跑一次（广播本身会自动跨实例扇出）。
#[on(OrderPlaced)]
async fn fan_out(ctx: &AppCtx, event: OrderPlaced) {
    kxed::metrics::counter!("order_events_fanned_out_total").increment(1);
    if let Err(error) = ctx.broadcast("orders.feed", event).await {
        kxed::tracing::warn!(%error, "order feed broadcast had no active targets");
    }
}

/// 每实例订阅：集群内每个在线实例都会跑一次，适合更新本机指标或清理本地缓存。
#[on(OrderPlaced, every_process)]
async fn count_seen(_event: OrderPlaced) {
    kxed::metrics::counter!("order_events_seen_total").increment(1);
}
```

第 3 步，注入计数器并挂载 `/ws` 实时看板入口（`#[event]`、`#[on]` 与 `#[mutation]` 在编译期自动注册），写 `src/main.rs`：

```rust
mod orders;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(orders::OrderSeq::default())
        .ws("/ws", orders::feed)
        .run()
        .await
}
```

- **权限提示**：本篇为方便直接验证加上了 `public`（未登录时记为 `guest`）；正式业务去掉 `public` 即可要求登录后下单（见 [认证](07-auth.md)）。

## 验证

启动 `cargo run`，另开终端发送一笔下单请求并等待异步订阅函数更新 `/metrics` 指标（约定见 [怎么读](README.md#怎么读)）：

```bash exec
curl --fail --silent -H 'content-type: application/json' \
  -d '{"item":"tea","qty":2}' \
  http://127.0.0.1:8080/_rpc/orders.place; echo
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^order_events_' | sort
```

预期输出：

```text output
{"order_id":1}
order_events_fanned_out_total 1
order_events_seen_total 1
```

如果提前在另一终端用 `websocat ws://127.0.0.1:8080/ws` 连上看板（用法见 [WebSocket](24-websocket.md#用-websocat-发帧)），下单同时还会收到推送帧：

```text
{"kind":"OrderPlaced","body":{"order_id":1,"buyer":"guest","item":"tea","qty":2},"topic":"orders.feed"}
```

## 三种订阅

同一个事件可以挂多个订阅函数，按执行范围与可靠性选择对应模式：

| 订阅写法 | 在哪里执行 | 适用场景 |
| --- | --- | --- |
| `#[on(OrderPlaced)]` | 只在调用 `emit` 的那个实例跑一次 | 调 `broadcast` 推消息（广播自带跨实例分发，调一次就够） |
| `#[on(OrderPlaced, every_process)]` | 集群里每个在线实例各跑一次 | 清理各实例本地内存缓存、更新本机指标 |
| `#[on(OrderPlaced, durable)]` | 先写入持久化任务队列，由工作实例至少执行一次 | 发邮件、调外部 Webhook 等不能丢的副作用 |

一次 `ctx.emit(event).await` 的分发路径如下（集群机制见 [多个进程怎样组成一个集群](../MODEL.md#多个进程怎样组成一个集群)，完整规则见 [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递)）：

```mermaid
flowchart LR
    e["实例 A 调用 ctx.emit"] --> d["默认订阅<br/>仅实例 A 跑一次"]
    e --> ev["every_process<br/>每个在线实例各跑一次"]
    e --> du["durable<br/>写入持久化任务队列"]
    du --> w["任意空闲实例领取<br/>失败自动重试"]
```

- **记得 `.await`**：`ctx.emit(event)` 必须 `.await` 才会发出，交出去后立即返回（写库后再发事件请用 `.await.after_side_effect()?`，见 [返回错误](../HTTP.md#返回错误)）。
- **参数与身份**：订阅函数参数写 `(event)` 或 `(ctx: &AppCtx, event)`（`durable` 可写 `ctx: &TaskCtx`）；订阅脱离原 HTTP 请求，`ctx.identity()` 恒为 `None`，需将用户 ID 放进事件字段。
- **跨版本兼容**：事件名同时是跨实例标识与 WebSocket 的 `kind`（可用 `#[event(name = "orders.placed")]` 固定）；后续新增字段标 `#[serde(default)]`（见 [载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)）。

## 在线运行

官网实时示例点击按钮发布一次 `DocRead` 事件，页面下方会依次刷出三个异步订阅函数留下的执行记录：

<!-- 不编译：由官网 examples/site 编译并在页面上方实时运行 -->
```rust,ignore demo=event/fan-out
#[event]
struct DocRead {
    id: u64,
    path: String,
}

/// 默认订阅：只在发布它的进程执行一次。
#[on(DocRead)]
async fn tally(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    let journal = &ctx.require_state::<Live>()?.journal;
    let total = journal.count_view();
    journal.record(event.id, "tally", format!("全站累计第 {total} 次阅读"));
    Ok(())
}

#[on(DocRead)]
async fn recent(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    sleep(Duration::from_millis(400)).await;
    let journal = &ctx.require_state::<Live>()?.journal;
    journal.record(
        event.id,
        "recent",
        format!("把 {} 记进最近阅读", event.path),
    );
    Ok(())
}

/// `every_process`：集群里每个进程各执行一次，适合进程内缓存失效这类事。
#[on(DocRead, every_process)]
async fn audit(ctx: &AppCtx, event: DocRead) -> Result<(), AppErr> {
    sleep(Duration::from_millis(800)).await;
    let journal = &ctx.require_state::<Live>()?.journal;
    journal.record(event.id, "audit", "本进程写了一条审计日志".to_owned());
    Ok(())
}
```

## 订阅里能做什么

- **默认订阅与 `durable` 订阅**：可正常提交后台任务、注册 Cron、调有状态房间或继续 `emit` 下游事件。
- **`every_process` 订阅**：只用于刷新本实例状态；在内部调 `ctx.submit` 或 `ctx.emit` 会直接返回 500 `task_origin_forbidden`，防止集群里有 N 个实例就把同一条下游任务放大 N 倍。

## emit、push 与 broadcast

三个方法均接收 `#[event]` 结构体，按接收对象选用：

| 方法 | 发给谁 | 返回值 |
| --- | --- | --- |
| `ctx.emit(event)` | 服务端的 `#[on]` 订阅函数，不直接发给客户端连接 | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | 该用户 `uid` 绑定的全部在线 WebSocket 连接 | `Result<bool, PushError>`，对方离线时返回 `Ok(false)` |
| `ctx.broadcast(topic, event)` | 加入了该 `topic` 的全部在线 WebSocket 连接 | `Result<(), BroadcastError>` |

## durable 订阅与业务事务同提交

发回执邮件、同步外部系统这类不可丢操作加上 `durable`，底层走持久化任务队列并在 5xx 时自动退避重试（发布端传 `.key(..)` 去重，订阅端用 `ctx.delivery_key()` 防外发重复，多实例连同一个共享任务存储即可协同消费）。

### 与业务写入同提交

平时调 `ctx.emit(event).await?` 会立即派发；若后续数据库事务回滚，已发事件收不回来。加上 `.within(&txn)` 后，事件与业务行写入同一个 SQL 事务，提交成功后才真正派发（要求任务存储与业务表在同一个 SQL 库并用 `begin_write().await?` 开启写事务，详见 [下单与业务事务](../../examples/task-queues/README.md#下单与业务事务)）：

<!-- 不编译：本篇未开启 seaorm-sqlite；完整可运行代码见 examples/task-queues/src/orders.rs -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set};

pub(crate) async fn place_order_in_tx(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let txn = ctx.db()?.begin_write().await?;
    order::ActiveModel { id: Set(id) }.insert(&txn).await?;
    ctx.emit(OrderPlaced { order_id: id as u64, buyer: "alice".into(), item: "tea".into(), qty: 1 })
        .within(&txn)
        .await?;
    txn.commit().await?;
    Ok(StatusCode::CREATED)
}
```

重命名 `durable` 订阅函数时，用 `name` 固定原名或用 `aliases = ["旧函数名"]` 兼容旧记录（见 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)）。

## 测试

开启 `testing` 特性后，`TestApp` 会记录成功发布的事件与广播，无需连接 WebSocket 即可断言。

第 1 步，在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.10-alpha", features = ["testing"] }
```

第 2 步，新建 `src/tests.rs`：

```rust
use crate::orders::{OrderPlaced, OrderSeq};
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn placing_an_order_emits_order_placed() {
    let app = App::new().provide(OrderSeq::default());
    let app = TestApp::start(app).await.unwrap();
    let placed = app
        .call("orders.place", kxed::serde_json::json!({ "item": "tea", "qty": 2 }))
        .await
        .unwrap();
    assert_eq!(placed["order_id"], 1);
    app.wait_until("OrderPlaced is emitted", |app| !app.emitted::<OrderPlaced>().is_empty()).await;
    assert_eq!(app.emitted::<OrderPlaced>().len(), 1);
    app.shutdown().await.unwrap();
}
```

第 3 步，挂载测试模块并运行 `cargo test`，到这一步 `src/main.rs` 的完整内容是：

```rust
mod orders;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(orders::OrderSeq::default())
        .ws("/ws", orders::feed)
        .run()
        .await
}
```

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 调了 `ctx.emit(event)` 但订阅者没触发 | 忘了加 `.await?`，或写在了回滚逻辑之前 | 补上 `.await?`；需随写库同成同败时改用 `ctx.emit(e).within(&txn).await?` |
| 订阅函数内返回 `500` `task_origin_forbidden` | 在 `#[on(E, every_process)]` 里调用了 `ctx.submit` 或 `ctx.emit` | 去掉 `every_process`（只在发布实例跑一次）或改用 `durable` 订阅 |
| `#[on(..)]` 编译提示首参类型错误 | 把事件放到了 `ctx` 前面，或 `ctx` 漏写 `&` | 统一写成 `async fn handle(ctx: &AppCtx, event: E)`（`durable` 可用 `&TaskCtx`） |
| `emit(..).within(&txn)` 报 `event_transaction_unsupported` | 任务存储是内存 / Redis，或与业务事务不在同一个 SQL 库 | 让 `tasks.storage.url` 共用主 SQL `database.url` |

## 参考

- [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递)：事件发布与订阅合同
- [mailer 示例](../../examples/mailer/README.md)：用 `durable` 订阅发送事务邮件
- [多实例集群](16-cluster.md)：集群环境下三种订阅的执行表现
