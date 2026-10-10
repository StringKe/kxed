# Event 订阅

本篇把 WebSocket 消息先写进房间 Resident 取得序号，再作为 Event 发布，由两个订阅者分别广播和计数。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-events"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/rooms.rs`，房间只在内存里计数，落盘与重建的写法见 [Resident 的落盘与重建](06-resident.md#落盘与重建)：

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

新建 `src/ws.rs`：

```rust
use crate::rooms::{ChatRoom, Say};
use kxed::prelude::*;

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
    seq: u64,
}

/// 第一帧是 join，之后每一帧是一条消息。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    socket.bind(join.user.clone())?;
    socket.join(&format!("room:{}", join.room))?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let seq = socket.resident::<ChatRoom>(join.room.clone()).call(Say).await?;
        socket.emit(ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
            seq,
        })
        .await?;
    }
    Ok(())
}

#[on(ChatPosted)]
async fn fan_out(ctx: &AppCtx, event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_fanned_out_total").increment(1);
    let topic = format!("room:{}", event.room);
    if let Err(error) = ctx.broadcast(&topic, event) {
        kxed::tracing::warn!(%error, %topic, "room broadcast was rejected by every target");
    }
}

#[on(ChatPosted, every_process)]
async fn count(_event: ChatPosted) {
    kxed::metrics::counter!("chat_posts_seen_total").increment(1);
}
```

`src/main.rs`：

```rust
mod rooms;
mod ws;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

`#[event]` 与 `#[on]` 声明即登记，`App` 上不需要注册。`kxed::metrics::counter!` 记下的计数自动出现在 `/metrics`，不用自己拼 Prometheus 文本。

## 验证

```bash exec
websocat ws://127.0.0.1:8080/ws
```

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行，`seq` 是房间写入后的消息数：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello","seq":1}}
```

```bash exec
sleep 1
curl --silent http://127.0.0.1:8080/metrics | grep '^chat_posts' | sort
```

预期输出，单进程时两个订阅者各执行一次：

```text output
chat_posts_fanned_out_total 1
chat_posts_seen_total 1
```

## 三种订阅

| 订阅 | 执行位置 | 本例用途 |
|---|---|---|
| `#[on(ChatPosted)]` | 只在 emit 所在进程执行一次 | 广播到 topic；广播自己会扇出到其他进程上的连接，所以只做一次 |
| `#[on(ChatPosted, every_process)]` | 每个进程各执行一次 | 各进程自己的计数或缓存失效 |
| `#[on(ChatPosted, durable)]` | 经持久 Task 至少执行一次 | 本例不用，见下文 |

发布只有 `ctx.emit(event).await` 一种写法，它按订阅声明投递三种订阅，发布方不用知道订阅者是哪一种：以后在别的模块给这个事件加 durable 订阅者，发布处不用改。

订阅函数是 `async fn`，参数是事件本身，或者 `(ctx: &AppCtx, event)`；durable 订阅的首参也可以写 `ctx: &TaskCtx`。返回 `()` 或 `Result<(), E>`，`Err` 记为一次失败的投递。订阅里的 `ctx` 不带发布方的请求，`ctx.identity()` 总是 `None`，`require_role` 与 `require_permission` 总是返回 401；需要发布方身份时把用户 id 写进 Event 字段。

`emit` 不等订阅者执行完。所有可接纳的一方都满载时返回 `EmitError::Emit(Reject::Busy)`（`error.reject()` 取出 `Reject`），经 `?` 成为带 `Retry-After` 的 503；事件有 `durable` 订阅者且持久记录已接纳时，普通订阅者被拒不报错；没有任何订阅者时同样返回 `Ok`。HTTP handler 在业务写入之后才 emit 时写 `.await.after_side_effect()?`，免得客户端按 503 重发，见 [返回错误](02-http.md#返回错误)。必须执行的订阅声明为 `durable`。合同见 [SPEC 第 7.9 节](../SPEC.md#79-event)。

Event 的名字同时是跨进程身份和 WebSocket 信封里的 `kind`，本例没写，所以 `kind` 是 `ChatPosted`；要固定时写 `#[event(name = "chat.posted")]`。给已上线的 Event 加字段时写 `#[serde(default)]`，规则见 [SPEC 的载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)。Event、Task、Resident 消息里的二进制字段写 `Bytes`（prelude 已导出），不写 `Vec<u8>`：普通 `Vec<u8>` 按整数数组编码，体积约翻倍。

## 订阅里能做什么

缺省订阅和 durable 订阅里可以提交 Task、登记 Cron、调用 Resident 和发布有 durable 订阅者的事件。

`every_process` 订阅在每个进程各执行一次，在里面提交 Task 会让一次 emit 变成 N 个 Task，所以运行时返回 500 `task_forbidden_origin`；由它 emit 触发的订阅同样受限，在里面 emit 有 durable 订阅者的事件也返回这个错误。改法是去掉 `every_process`，或改用 `durable`。

`resident`、`push`、`broadcast` 与 emit 没有 durable 订阅者的事件在 `every_process` 订阅里不受限，但同样每个进程各执行一次。只该执行一次的副作用写在缺省订阅或 durable 订阅里。

## durable 订阅

durable 订阅至少执行一次，下例在订单付款后发回执：

<!-- 不编译：只示意写法，send_receipt 与 Mailer 的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable)]
async fn mail_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> {
    let mailer = ctx.require_state::<Mailer>()?;
    let message_id = format!("<receipt-{}@example.com>", ctx.delivery_key().as_str());
    send_receipt(&mailer, &message_id, event.order_id, &event.email).await
}

ctx.emit(OrderPaid { order_id, .. }).key(format!("order:{order_id}")).await?;
```

`ctx.delivery_key()` 对同一事件、同一订阅者的每次重试都相同，用作下游服务的幂等键或去重表主键。

发布写法与其他事件相同。`emit` 先为每个 durable 订阅者接纳一条持久 Task，再把同一事件投给缺省订阅和 `every_process` 订阅；接纳 durable 投递需要 Task 存储，经 `kxed::App` 启动时有 durable 订阅者就按 `tasks.storage.url` 打开。没有 durable 订阅者的事件不需要 Task 存储，`.key` 与 `.within` 也不起作用。带 `.within(&txn)` 时只有持久记录随事务提交，其余订阅者在 `.await` 时就派发。

发布方遇到 `CommitUnknown` 或 `PartiallyAdmitted` 时原样重发即可：带 `.key(..)` 时同一 key、同一内容不会重复投递 durable 订阅者，缺省与 `every_process` 订阅者每次都会执行。键来自可选的 `Idempotency-Key` 请求头时写 `.maybe_key(option)`，`None` 等于不设键，与 Task 的 `maybe_key` 相同。要与业务写入同提交时加 `.within(&txn)`，它只收 `&sea_orm::DatabaseTransaction`，传连接池或普通连接编译失败：在事务外接纳的记录不随业务写入回滚，就谈不上同提交。

失败时按错误的 `class()` 处理：确定没执行和结果未知的失败按退避重试，结局已定的失败（如 4xx）直接进死信。`AppErr::internal` 属于结果未知，会重试。错误文本多长都按分类处理，进了死信后 `dead_letters` 的 `failure` 写明订阅者、Event 与原因。分类见 [失败分类](../GLOSSARY.md#失败分类)。

每条投递记录是一条 Task 输入，载荷上限比 Event 帧小，有 durable 订阅者的事件装不下时 `emit` 在提交前返回 413；大附件写进对象存储，事件只带引用。

## 改名

已上线的 durable 订阅者改函数名时，先写 `name = ".."` 固定原来的名字，或把旧名字写进 `aliases`，上线后用 `requeue_dead` 重放改名期间进了死信的投递：

<!-- 不编译：只示意属性写法，OrderPaid 与 durable 订阅者的完整写法见 examples/mailer 的 src/paid.rs -->
```rust,ignore
#[on(OrderPaid, durable, name = "billing.on_paid", aliases = ["on_paid"])]
async fn send_receipt(ctx: &TaskCtx, event: OrderPaid) -> Result<(), AppErr> { .. }
```

名字的缺省值与匹配顺序见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

## 参考

- [SPEC 第 7.9 节](../SPEC.md#79-event)：Event 与订阅合同
- [mailer 示例](../../examples/mailer/README.md)：durable 订阅发事务邮件
- [跑多进程](10-cluster.md)：多进程下几种订阅的执行次数
