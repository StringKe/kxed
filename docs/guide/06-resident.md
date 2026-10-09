# Resident：有状态房间

本篇写一个聊天房间 Resident：调用串行执行，状态能从存储重建，全集群同一时刻只有一个实例在改它。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-resident"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/rooms.rs`：

```rust
use kxed::prelude::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// 本教程用进程内的表替代真实存储：它不跨进程共享，真实业务这里是数据库或
/// 其他全集群可读的存储，`activate` 才能在新 owner 上真正重建状态。
static STORE: LazyLock<Mutex<HashMap<String, RoomState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Default)]
struct RoomState {
    posts: u64,
    last: String,
}

fn load(room: &str) -> RoomState {
    STORE
        .lock()
        .expect("room store lock")
        .get(room)
        .cloned()
        .unwrap_or_default()
}

fn save(room: &str, state: &RoomState) {
    STORE
        .lock()
        .expect("room store lock")
        .insert(room.to_owned(), state.clone());
}

pub(crate) struct ChatRoom {
    room: String,
    state: RoomState,
    unsaved: u64,
}

/// 写入一条消息，reply 是写入后的消息数。
#[derive(Deserialize, Serialize)]
pub(crate) struct Say(String);

#[derive(Deserialize, Serialize)]
pub(crate) struct Snapshot;

#[derive(Deserialize, Serialize)]
pub(crate) struct RoomSnapshot {
    posts: u64,
    last: String,
    unsaved: u64,
}

#[resident(
    namespace = "chat.room",
    max_call = 1024,
    max_reply = 1024,
    idle = "10m",
    tick = "5s",
)]
impl Resident for ChatRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let room = ctx.id().as_str().to_owned();
        let state = load(&room);
        Ok(ChatRoom {
            room,
            state,
            unsaved: 0,
        })
    }

    async fn tick(&mut self, _ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.unsaved > 0 {
            save(&self.room, &self.state);
            self.unsaved = 0;
        }
        Ok(())
    }

    async fn deactivate(&mut self, _reason: kxed::DeactivateReason) {
        save(&self.room, &self.state);
        self.unsaved = 0;
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.state.posts += 1;
        self.state.last = text;
        self.unsaved += 1;
        Ok(self.state.posts)
    }
}

#[handles]
impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        Ok(RoomSnapshot {
            posts: self.state.posts,
            last: self.state.last.clone(),
            unsaved: self.unsaved,
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct SayRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct SayResponse {
    posts: u64,
}

pub(crate) async fn say(
    ctx: AppCtx,
    Path(room): Path<String>,
    Json(request): Json<SayRequest>,
) -> Result<Json<SayResponse>, AppErr> {
    let posts = append(&ctx, &room, request.text).await?;
    Ok(Json(SayResponse { posts }))
}

/// HTTP 与 WebSocket 共用的写入口，返回写入后的消息数。
pub(crate) async fn append(ctx: &AppCtx, room: &str, text: String) -> Result<u64, AppErr> {
    Ok(room_ref(ctx, room)?.call(Say(text)).await?)
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(room_ref(&ctx, &room)?.call(Snapshot).await?))
}

fn room_ref(ctx: &AppCtx, room: &str) -> Result<ResidentRef<ChatRoom>, AppErr> {
    Ok(ctx.resident::<ChatRoom>(ResidentId::new(room)?)?)
}
```

`src/main.rs`：

```rust
mod rooms;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/rooms/{room}", get(rooms::snapshot))
                .route("/rooms/{room}/say", post(rooms::say));
        })
        .run()
        .await
}
```

`#[resident(...)]` 落在业务手写的 `impl Resident for Type { .. }` 块上，块里只写 `activate`、`tick` 与 `deactivate`，宏补齐关联类型、常量与消息分派。每种消息是一个独立类型，写一个标了 `#[handles]` 的 `impl Handles<Message> for Type`，在里面声明这种消息的 `Reply` 并实现 `handle`。`#[handles]` 把消息登记到这个 Resident 上，没有它的 impl 编译失败。

## 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed'
```

预期输出（`<n>` 是 `tick` 计数，随运行时长增长，至少为 `1`）：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_resident_tick_total <n>
kxed_placement_primed 1
```

`unsaved` 在 `tick` 落盘前大于 `0`，落盘后归零，所以上面先 `sleep 6` 越过一个 tick 间隔再读快照。

## 声明参数

| 参数 | 必填 | 说明 |
|---|---|---|
| `max_call`、`max_reply` | 否 | 编码后字节上限，省略时各为 16 KiB（与 `#[task]` 的缺省一致），上限是 `65024`（64 KiB 减去 512 字节帧头预留） |
| `error` | 否 | 全部消息共用的业务错误类型，需 `Serialize + DeserializeOwned + Clone`；省略时是 `AppErr` |
| `namespace` | 否 | 默认取类型名。它是实体类别的唯一身份，也是 wire 键的派生来源，改它等于换一类实体 |
| `tick` | 否 | humantime 字符串，例如 `tick = "5s"`；省略即不安排周期回调 |
| `idle` | 否 | humantime 字符串，`"0s"` 表示常驻直到迁移或退出；省略时改用进程级 `residents.idle_timeout`（默认 `5m`） |
| `version` | 否 | 默认 `1`；owner 侧版本对不上时调用方收到 `NotRegistered`。改 `error` 类型要抬升 |

每种消息在 wire 上按消息类型名的最后一段识别，`#[handles(message = "Say")]` 可以显式固定。改消息类型名等于换一种消息，滚动升级期旧 owner 对新名字返回 `NotRegistered`。消息与 reply 的形状各自计入指纹，改字段同样要换消息名或抬升 `version`。

## 重建与 tick

`activate` 是唯一的重建入口。框架不跨进程搬运内存：归属迁到别的进程时，旧 owner 以 `Relocated` 停用，新 owner 重跑一次 `activate`，业务在那里从自己的存储读回状态。

`deactivate` 决定是否落盘，`ctx.fence()` 是一个单调递增的 64 位 token，供存储层做 `UPDATE ... SET fence = $fence ... WHERE fence <= $fence` 的乐观锁防脑裂；同一次激活内 fence 不变，相等必须放行，存储里的 fence 更大才说明已被接管。

真实存储上 `activate` 要先做一次只写 fence 的条件更新再读回状态（例如带 `RETURNING` 的单条 `UPDATE`），否则前任的迟到写入仍会成功，或落在读与抬 fence 之间，都会在新 owner 下一次保存时被覆盖。完整的 SQL 写法见 [`examples/resident-sql`](../../examples/resident-sql/README.md)。

`tick` 与各个 `handle` 走同一条 actor loop，天然独占 `&mut self`，不会与调用并发，也只在当前 owner 上触发。第一次 tick 要等满一个间隔，进程被卡住后不补跑积压的 tick，tick 也不重置空闲计时。

## 调用与错误

`ctx.resident::<R>(id)` 来自 prelude 匿名引入的扩展 trait `AppCtxResidents`（具名路径 `kxed::AppCtxResidents`），进程没有 Resident service、或 service 已 drain 或关闭时返回 `ResidentError::Closed`。`ResidentRef` 不带生命周期，可以 clone、可以跨 await 持有。

`call(message)` 按消息类型返回该消息声明的 reply，`call(Say(..))` 直接得到 `u64`，没有需要匹配的其他 reply 分支；`call` 用 `residents.call_timeout`（默认 `5s`）作为截止时间，`call_until(message, deadline)` 显式指定，`notify(message)` 只投递不等 reply。

调用方不写重试循环。成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（默认 3 次）在同一个调用 deadline 内吸收：重试次数没用完也不会为了重试而超时。

`N=1` 时候选集恒为本机：房间在第一次调用时本地激活，tick 在本进程触发。`N>1` 时同一份代码不变，每个 `(namespace, id)` 由放置视图上的 HRW 决定归属，只有 owner 进程激活它、只有 owner 触发它的 tick。

放置只在参与进程看到同一份成员视图时有效：同意本机视图指纹的成员数低于 quorum（由 `fabric.placement.expected_nodes` 推出，见[跑多进程](10-cluster.md)）时，激活与调用一律返回 `ResidentCallError::Unavailable`，框架不会为了可用性制造第二个 owner。

`ResidentCallError` 与 `ResidentError` 都实现了到 `AppErr` 的转换，handler 里直接写 `?`。业务错误按它自己到 `AppErr` 的转换透传：本例的错误类型是缺省的 `AppErr`，`handle` 里返回的状态码与 code 原样到达 HTTP 客户端，`AppErr::internal` 仍只给客户端 `internal error`。框架错误按下表转换，响应带 code：

| `ResidentCallError` | 状态码 | code | 含义 |
|---|---|---|---|
| `Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` | 503，带 `Retry-After: 1` | `resident_unavailable`、`resident_busy`、`resident_superseded`、`resident_closed`、`resident_not_registered` | handler 确定没执行，可以退避重试；`NotRegistered` 出现在滚动升级期，owner 还不认识这个类型、版本或消息名 |
| `Timeout` | 504 | `resident_timeout` | owner 可能已经执行，结果未知 |
| `Interrupted`、`ReplyUndeliverable` | 502 | `resident_interrupted`、`resident_reply_undeliverable` | owner 可能已经执行，结果未知 |
| `TooLarge` | 413 | `resident_too_large` | 调用或应答超过声明的字节上限 |
| `Codec`、`Panic` | 500 | `resident_codec`、`resident_panic` | 编解码失败、handler panic |

`ctx.resident` 返回的 `ResidentError` 按同样的 code 转换：`Closed`、`Unavailable`、`Busy` 为 503，`NotRegistered`（本机未声明该类型，装配错误）为 500。

框架不重发可能已执行的调用，是否重试由业务按幂等性决定。不经 HTTP 时用 `class()` 判断：`Unavailable`、`Busy`、`Superseded`、`Closed`、`NotRegistered` 是 `FailureClass::NotExecuted`，与 503 一致；`Timeout`、`Interrupted`、`ReplyUndeliverable`、`Panic` 是 `Indeterminate`；`Business` 是已执行的 `Settled`，`may_have_executed` 仍为真。

`Activate` 时 `handle` 没有运行，`class()` 取业务错误自己的 `CallFailure`，业务 503 时 `CallRetry` 会重发。`is_retryable()` 与 `may_have_executed()` 只有 `CallFailure` 一份实现，对 `Activate` 同样取业务错误的结论，与 `?` 转成的 `AppErr` 一致。框架自己的自动重试只覆盖 `Unavailable` 与 `Busy`。

## 参考

- [`RESIDENT.md`](../RESIDENT.md)：放置、接管门控与容错边界
- [`examples/resident-sql`](../../examples/resident-sql/README.md)：状态放进 SQL，用 fence 挡住前任的迟到写入
- [Event 订阅](07-events.md)：WebSocket 消息先写房间再发布 Event
