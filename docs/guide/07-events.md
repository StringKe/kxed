# 事件

下单、发言这类操作完成后，往往要顺带推实时消息、记统计或发邮件，用事件可以把主流程和后续动作解耦。本篇在聊天发言后发布 `ChatPosted` 事件，交给两个订阅者分别广播 WebSocket 消息和累加计数。

## 写代码

第 1 步：新建 `Cargo.toml`：

```toml
[package]
name = "guide-events"
version = "0.0.1-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.1-alpha"
```

第 2 步：新建 `src/rooms.rs`，用房间 Resident 给每条发言分配递增序号（落盘写法见 [落盘与重建](06-residents.md#落盘与重建)）：

```rust
use kxed::prelude::*;

pub(crate) struct ChatRoom {
    posts: u64,
}

/// 写入一条消息，reply 是写入后的消息数。
#[derive(Deserialize, Serialize)]
pub(crate) struct Say;

#[resident(name = "chat.room")]
impl Resident for ChatRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(ChatRoom { posts: 0 })
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, _: Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.posts += 1;
        Ok(self.posts)
    }
}
```

第 3 步：新建 `src/chat.rs`，定义发言入口 `chat.send`、事件 `ChatPosted` 和两个订阅函数：

```rust
use crate::rooms::{ChatRoom, Say};
use kxed::net::Ws;
use kxed::prelude::*;

/// 浏览器发来的发言，procedure 的 input 就是这段 JSON。
#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub(crate) struct SendMessage {
    #[garde(length(chars, min = 1, max = 64))]
    pub(crate) room: String,
    #[garde(length(chars, min = 1))]
    pub(crate) text: String,
}

#[event]
pub(crate) struct ChatPosted {
    pub(crate) room: String,
    pub(crate) user: String,
    pub(crate) text: String,
    pub(crate) seq: u64,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Posted {
    pub(crate) seq: u64,
}

/// 发言先经房间 Resident 取得序号，再作为 Event 发布。
#[mutation(name = "chat.send", public)]
pub(crate) async fn send_message(ctx: &AppCtx, input: SendMessage) -> Result<Posted, AppErr> {
    let seq = ctx.resident::<ChatRoom>(input.room.clone()).call(Say).await?;
    let user = ctx
        .identity()
        .map_or_else(|| "guest".to_owned(), |who| who.subject().to_owned());
    ctx.emit(ChatPosted { room: input.room, user, text: input.text, seq }).await?;
    Ok(Posted { seq })
}

/// 浏览器连上就加入房间，接收订阅者广播的类型化帧。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    socket.join("room.lobby")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

#[on(ChatPosted)]
async fn fan_out(ctx: &AppCtx, event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_fanned_out_total").increment(1);
    let topic = format!("room.{}", event.room);
    if let Err(error) = ctx.broadcast(&topic, event).await {
        kxed::tracing::warn!(%error, %topic, "room broadcast was rejected by every target");
    }
}

#[on(ChatPosted, every_process)]
async fn count(_event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_seen_total").increment(1);
}
```

第 4 步：挂载 `/ws` 连接入口（`#[event]`、`#[on]` 与 `#[mutation]` 都在编译期自动注册），写 `src/main.rs`：

```rust
mod chat;
mod rooms;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .ws("/ws", chat::chat)
        .run()
        .await
}
```

- 读写分离：客户端发消息走 `chat.send` 接口取号并发事件，收消息由订阅者 `fan_out` 经 `/ws` 广播给房间在线连接。
- 认证说明：这里加了 `public` 方便直接测试，未登录时记为 `guest`；正式环境去掉 `public` 即可要求登录后发言（见 [认证教程](13-auth.md) 与 [安全边界](../../examples/full-backend/README.md#安全边界)）。

## 验证

第 1 步：运行 `cargo run`，另开一个终端用 `websocat` 连上 `/ws` 等消息（安装方式见 [WebSocket 篇](03-websocket.md#用-websocat-发帧)）：

```bash
websocat ws://127.0.0.1:8080/ws
```

第 2 步：在第三个终端发送一条聊天消息：

```bash exec
curl --silent -H 'content-type: application/json' \
  -d '{"room":"lobby","text":"hello"}' \
  http://127.0.0.1:8080/_rpc/chat.send
```

接口立即返回消息序号：

```text output
{"seq":1}
```

同时 `websocat` 终端会收到广播出来的 JSON 帧：

```text
{"kind":"ChatPosted","body":{"room":"lobby","user":"guest","text":"hello","seq":1},"topic":"room.lobby"}
```

第 3 步：等异步订阅函数跑完后，查看两个订阅者写入的指标：

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts' | sort
```

预期输出：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 三种订阅

同一个事件可以挂任意多个订阅函数，按执行范围选对应模式：

| 订阅写法 | 在哪里执行 | 适用场景 |
|---|---|---|
| `#[on(ChatPosted)]` | 只在调用 `emit` 的那个进程跑一次 | 调 `broadcast` 推消息（广播自带跨进程分发，调一次就够） |
| `#[on(ChatPosted, every_process)]` | 集群里每个在线进程各跑一次 | 清理各进程本地内存缓存、更新本机指标 |
| `#[on(ChatPosted, durable)]` | 先写入持久化任务队列，由工作进程至少执行一次 | 发邮件、调外部 Webhook 等不能丢的操作 |

一次 `ctx.emit(event).await` 的分发路径如下（集群机制见 [多个进程怎样组成一个集群](../MODEL.md#多个进程怎样组成一个集群)，完整规则见 [EVENT 第 1 节](../../capabilities/event/docs/EVENT.md#1-发布与投递)）：

```mermaid
flowchart LR
    e["进程 A 调用 ctx.emit"] --> d["默认订阅<br/>仅进程 A 跑一次"]
    e --> ev["every_process<br/>每个进程各跑一次"]
    e --> du["durable<br/>写入持久化任务队列"]
    du --> w["任意空闲进程领取<br/>失败自动重试"]
```

编写事件与订阅时注意四点：

- 记得 `.await`：`ctx.emit(event)` 是异步操作，必须 `.await` 才会发出；它把事件交出去就返回，不会卡着等订阅函数跑完（写库后再发事件请用 `.await.after_side_effect()?`，见 [返回错误](../HTTP.md#返回错误)）。
- 订阅参数与用户身份：参数可写 `(event)` 或 `(ctx: &AppCtx, event)`（`durable` 可写 `ctx: &TaskCtx`）；订阅脱离了原 HTTP 请求，`ctx.identity()` 恒为 `None`，需要知道是谁触发的就把用户 ID 放进事件结构体。
- 跨版本兼容：事件名默认也是跨进程标识与 WebSocket 的 `kind`（可用 `#[event(name = "chat.posted")]` 固定）；后续加字段请标 `#[serde(default)]`（见 [载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)），二进制内容用 `Bytes`。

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

- 默认订阅与 `durable` 订阅：可以正常提交后台任务、注册 Cron、调 Resident 或继续 `emit` 下游事件。
- `every_process` 订阅：只用来刷新本进程状态；在里面调 `ctx.submit` 或 `ctx.emit` 会直接返回 500 `task_origin_forbidden`，防止 10 个节点把同一条下游任务放大成 10 份。

## emit、push 与 broadcast

三个方法都接收 `#[event]` 结构体，按接收对象选用：

| 方法 | 发给谁 | 返回值 |
|---|---|---|
| `ctx.emit(event)` | 服务端的 `#[on]` 订阅函数，不直接发给客户端连接 | `Result<(), EmitError>` |
| `ctx.push(uid, event)` | 该用户 `uid` 绑定的全部在线 WebSocket 连接 | `Result<bool, PushError>`，对方离线时返回 `Ok(false)` |
| `ctx.broadcast(topic, event)` | 加入了该 `topic` 的全部在线 WebSocket 连接 | `Result<(), BroadcastError>` |

- 推送到 Livecell 页面：用 `ctx.livecell()?.broadcast(topic, effect)` 或 `ctx.livecell()?.notify(uid, notice)`（见 [推送与广播](../WEBSOCKET.md#推送与广播)）。

## durable 订阅

发回执邮件、同步第三方系统这类不能丢的操作加 `durable`，底层走持久化任务队列并在失败时自动退避重试：

<!-- 不编译：只示意写法，send_receipt 与 Mailer 的完整实现见 examples/mailer/src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}

ctx.emit(OrderPaid { order_id, .. }).key(format!("order:{order_id}")).await?;
```

给已有事件加上 `durable` 订阅者后，发布处代码不用改，但运行约束有两点变化：

- 自动开启任务存储：应用会按 `tasks.storage.url` 或业务 SQL 库打开任务表（多进程必须连同一个共享库），事件大小受 Task 输入上限约束（大文件只传存储路径）。
- 幂等与死信：发布端传 `.key(..)` 防重发，订阅端用跨重试不变的 `ctx.delivery_key()` 对外去重；5xx 错误自动退避重试，4xx 错误直接进死信（见 [失败分类](../GLOSSARY.md#失败分类)）。

## 与业务写入同提交

平时调 `ctx.emit(event).await?` 会立刻发出事件；如果后续数据库事务回滚，事件已经收不回来了。加上 `.within(&txn)` 后，事件会跟业务数据写入同一个数据库事务，提交成功后才真正派发：

<!-- 不编译：本篇未开启 seaorm-sqlite；完整可运行代码见 examples/task-queues/src/orders.rs -->
```rust,ignore
use kxed::plugins::seaorm::sea_orm::{ActiveModelTrait, ActiveValue::Set};

#[event]
pub(crate) struct OrderPlaced {
    id: i64,
}

pub(crate) async fn place_order(ctx: AppCtx, Path(id): Path<i64>) -> Result<StatusCode, AppErr> {
    let txn = ctx.db()?.begin_write().await?;
    order::ActiveModel { id: Set(id) }.insert(&txn).await?;
    ctx.emit(OrderPlaced { id }).within(&txn).await?;
    txn.commit().await?;
    Ok(StatusCode::CREATED)
}
```

- 同库与写事务要求：用 `ctx.db()?.begin_write().await?` 开启事务，且任务存储必须与业务表在同一个 SQL 库里（只配了 SQL `database.url` 且有 Task 或 `durable` 订阅时默认同库；若只有普通订阅者，把 `tasks.storage.url` 也设成该 `database.url` 即可，完整示例见 [下单与业务事务](../../examples/task-queues/README.md#下单与业务事务)）。

## 改名

重命名 `durable` 订阅函数时，用 `name` 固定原标识或把旧函数名放进 `aliases`，上线后调 `requeue_dead` 重放过渡期记录即可（见 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)）：

<!-- 不编译：只示意属性参数写法 -->
```rust,ignore
#[on(OrderPaid, durable, name = "billing.on_paid", aliases = ["on_paid"])]
async fn send_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

## 测试

开启 `testing` 特性后，`TestApp` 会记录发布成功的事件、推送和广播，不用真的连 WebSocket 就能断言。

第 1 步：在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.1-alpha", features = ["testing"] }
```

第 2 步：新建 `src/tests.rs`：

```rust
use crate::chat::ChatPosted;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_message_is_emitted_as_chat_posted() {
    let app = App::new();
    let app = TestApp::start(app).await.unwrap();
    let posted = app
        .call("chat.send", kxed::serde_json::json!({"room": "lobby", "text": "hello"}))
        .await
        .unwrap();
    assert_eq!(posted["seq"], 1);
    app.wait_until("ChatPosted is emitted", |app| {
        !app.emitted::<ChatPosted>().is_empty()
    })
    .await;
    assert_eq!(app.emitted::<ChatPosted>().len(), 1);
    app.shutdown().await.unwrap();
}
```

第 3 步：挂载测试模块并运行 `cargo test`（见 [自动化测试](02-http.md#自动化测试)），到这一步 `src/main.rs` 的完整内容是：

```rust
mod chat;
mod rooms;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .ws("/ws", chat::chat)
        .run()
        .await
}
```

- 常用断言方法：读列表用 `emitted::<E>()`、`broadcasts::<E>(topic)`、`pushes::<E>(uid)`；直接断言用 `assert_emitted`、`assert_emitted_times`、`assert_nothing_emitted`（`broadcast` 与 `pushed` 同理）。测 `.within(&txn)` 时记得用 `app.wait_until(..)` 等待事务提交后的异步派发。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 调了 `ctx.emit(event)` 但订阅者完全没触发 | 忘了链式加 `.await?`，或写在了后来回滚的业务逻辑之前 | 补上 `.await?`；需与写库同成同败时改用 `ctx.emit(e).within(&txn).await?` |
| 订阅函数内返回 `500` `task_origin_forbidden` | 在 `#[on(E, every_process)]` 里调用了 `ctx.submit` 或 `ctx.emit` | 去掉 `every_process`（只在发布节点跑一次）或改用 `durable` 持久订阅 |
| `#[on(..)]` 编译提示首参类型错误 | 把事件放在了 `ctx` 前面，或 `ctx` 没写不可变引用 `&` | 统一写成 `async fn handle(ctx: &AppCtx, event: E)`（`durable` 可用 `&TaskCtx`） |
| `emit(..).within(&txn)` 返回 `500` `event_transaction_unsupported` | 当前任务存储是内存/Redis，或与业务事务不在同一个 SQL 库 | 让 `tasks.storage.url` 共用主 SQL `database.url`（无 Task 声明时显式设成相同值） |

## 参考

- [EVENT 第 1 节](../../capabilities/event/docs/EVENT.md#1-发布与投递)：事件发布与订阅合同
- [mailer 示例](../../examples/mailer/README.md)：用 `durable` 订阅发送事务邮件
- [跑多进程](10-cluster.md)：集群环境下三种订阅的执行表现
