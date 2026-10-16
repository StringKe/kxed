# Resident：有状态房间

本篇分两步写一个聊天房间 Resident：先写只在内存里计数的房间，调用串行执行；再加上落盘与重建，状态能从存储恢复，全集群同一时刻只有一个实例在改它。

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

新建 `src/rooms.rs`，房间只在内存里计数：

```rust
use kxed::prelude::*;

#[derive(Default)]
pub(crate) struct ChatRoom {
    posts: u64,
    last: String,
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
}

#[resident(name = "chat.room", idle = "10m")]
impl Resident for ChatRoom {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(ChatRoom::default())
    }
}

#[handles]
impl Handles<Say> for ChatRoom {
    type Reply = u64;

    async fn handle(&mut self, Say(text): Say, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.posts += 1;
        self.last = text;
        Ok(self.posts)
    }
}

#[handles]
impl Handles<Snapshot> for ChatRoom {
    type Reply = RoomSnapshot;

    async fn handle(&mut self, _: Snapshot, _ctx: &ResidentCtx) -> Result<RoomSnapshot, AppErr> {
        Ok(RoomSnapshot {
            posts: self.posts,
            last: self.last.clone(),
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
    let posts = ctx.resident::<ChatRoom>(room).call(Say(request.text)).await?;
    Ok(Json(SayResponse { posts }))
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(ctx.resident::<ChatRoom>(room).call(Snapshot).await?))
}
```

`src/main.rs`：

```rust
mod rooms;

use kxed::prelude::*;

#[kxed::main]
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

`#[resident(..)]` 写在 `impl Resident for ChatRoom` 上，块里写 `activate`，第二步再加 `tick` 与 `deactivate`。每种消息是一个独立类型，各写一个带 `#[handles]` 的 `impl Handles<Message>`，在里面声明 `Reply` 并实现 `handle`；漏写 `#[handles]` 时编译失败。同一个房间的调用在一个 actor 里依次执行，`handle` 独占 `&mut self`，不用加锁。

这一版的房间空闲 10 分钟或进程重启后从零开始计数。

## 落盘与重建

第二步让房间在 `activate` 里从存储读回状态，用 `tick` 每 5 秒落盘一次，停用时在 `deactivate` 里再存一次。`main.rs` 不变。

`src/rooms.rs` 的完整内容是：

```rust
use kxed::prelude::*;
use kxed::resident::DeactivateReason;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// 本教程用进程内的表替代真实存储：它不跨进程共享，真实业务这里是数据库或
/// 其他全集群可读的存储，`activate` 才能在新 owner 上真正重建状态。
static STORE: LazyLock<Mutex<HashMap<String, Stored>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Clone, Default)]
struct RoomState {
    posts: u64,
    last: String,
}

#[derive(Default)]
struct Stored {
    fence: u64,
    state: RoomState,
}

/// 先把 fence 抬到本次激活的值再读状态，前任 owner 之后的写入就不再生效。
fn claim(room: &str, fence: u64) -> RoomState {
    let mut store = STORE.lock().expect("room store lock");
    let stored = store.entry(room.to_owned()).or_default();
    stored.fence = stored.fence.max(fence);
    stored.state.clone()
}

/// 对应 SQL 的 `UPDATE .. SET fence = $fence .. WHERE fence <= $fence`，被更大的 fence 挡住时返回 false。
fn save(room: &str, fence: u64, state: &RoomState) -> bool {
    let mut store = STORE.lock().expect("room store lock");
    let stored = store.entry(room.to_owned()).or_default();
    if stored.fence > fence {
        return false;
    }
    stored.fence = fence;
    stored.state = state.clone();
    true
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

#[resident(name = "chat.room", idle = "10m", tick = "5s")]
impl Resident for ChatRoom {
    async fn activate(ctx: &ResidentCtx) -> Result<Self, AppErr> {
        let room = ctx.id().as_str().to_owned();
        let state = claim(&room, ctx.fence());
        Ok(ChatRoom {
            room,
            state,
            unsaved: 0,
        })
    }

    async fn tick(&mut self, ctx: &ResidentCtx) -> Result<(), AppErr> {
        if self.unsaved > 0 {
            if !save(&self.room, ctx.fence(), &self.state) {
                ctx.supersede();
            }
            self.unsaved = 0;
        }
        Ok(())
    }

    /// 写入被挡住说明新 owner 已经接管，状态以新 owner 为准，这里不再重试。
    async fn deactivate(&mut self, _reason: DeactivateReason, ctx: &ResidentCtx) {
        save(&self.room, ctx.fence(), &self.state);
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
    let posts = ctx.resident::<ChatRoom>(room).call(Say(request.text)).await?;
    Ok(Json(SayResponse { posts }))
}

pub(crate) async fn snapshot(
    ctx: AppCtx,
    Path(room): Path<String>,
) -> Result<Json<RoomSnapshot>, AppErr> {
    Ok(Json(ctx.resident::<ChatRoom>(room).call(Snapshot).await?))
}
```

存储要挡住前任 owner 的迟到写入：`activate` 先用 `claim` 把 fence 抬到本次激活的值再读状态，`tick` 与 `deactivate` 的落盘都带同一个 `ctx.fence()` 做条件写。`tick` 的写入被挡住时调用 `ctx.supersede()` 让本次激活停用；`deactivate` 时归属已经交出，被挡住的保存直接放弃。把 `claim` 与 `save` 换成数据库时保持同样的条件，完整的 SQL 写法见 [`examples/resident-sql`](../../examples/resident-sql/README.md)，fence 的合同见 [`RESIDENT.md` 的生命周期](../RESIDENT.md#3-生命周期)。

## 验证

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed' | sort
```

预期输出（`<n>` 是 `tick` 计数，随运行时长增长，至少为 `1`）：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_placement_primed 1
kxed_resident_tick_total <n>
```

`unsaved` 在 `tick` 落盘前大于 `0`，落盘后归零，所以上面先 `sleep 6` 越过一个 tick 间隔再读快照。

## 声明参数

本例只写了 `name`、`idle` 与 `tick`，其余参数都有缺省值：`max_call` 与 `max_reply` 缺省取协议允许的最大值，只在要收紧时写；`error` 缺省取 `async fn activate` 返回的 `Result<Self, E>` 里的 `E`，与 `#[task]` 从签名取错误类型一样，写应用自己的 `Result<Self>` 单参数别名时取别名里的错误类型，签名写 `Self::Error` 时是 `AppErr`。全部参数与取值范围见 [`RESIDENT.md` 的声明](../RESIDENT.md#2-声明)。

`name` 是这类实体的跨进程名字，消息按消息类型名识别。`#[resident]` 与 `#[handles]` 没有 `aliases`，已上线后改名分两种：

- Resident 类型改名时在 `#[resident(name = "旧名字")]` 里固定原来的名字；改 `name` 本身等于换一类实体。
- 消息类型改名时在对应的 `#[handles(name = "旧类型名")]` 里固定原来的消息名，否则还没升级的对端找不到它，调用返回 `ResidentCallError::NotRegistered`。

规则见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。消息与 reply 加字段时给新字段写 `#[serde(default)]`，新旧进程就能互通，兼容规则见 [SPEC 的载荷编码与兼容](../SPEC.md#710-载荷编码与兼容)。

## 重建与 tick

`activate` 是唯一的重建入口。归属迁到别的进程时框架不搬运内存：旧 owner 以 `Relocated` 停用并调用 `deactivate`，新 owner 重跑一次 `activate`，从业务存储读回状态；前任 owner 的迟到写入由 [落盘与重建](#落盘与重建) 里的 fence 条件写挡住。

`tick` 与各个 `handle` 在同一个 actor 里轮流执行，独占 `&mut self`，不用加锁，也只在当前 owner 上触发。第一次 tick 等满一个间隔，进程卡住后不补跑积压的 tick，详见 [周期回调 tick](../RESIDENT.md#31-周期回调-tick)。

## 调用与错误

`ctx.resident::<ChatRoom>(room)` 取句柄不会失败，`AppCtx`、`TaskCtx`、`ResidentCtx` 与 `Ws` 上写法相同。句柄可以 clone、跨 await 持有。`call` 直接得到这条消息声明的 reply，截止时间是 `residents.call_timeout`；`call_until(message, Duration)` 显式给从现在起的等待时长（相对时长，不是 `SystemTime` 时刻），`notify` 只投递不等 reply。

调用方不写重试循环：成员变化窗口里 owner 暂时不可用或忙，框架在同一个截止时间内自动重试。HTTP handler 里对结果直接写 `?`：

- 房间 id 为空或超长，调用时返回 400 `resident_invalid_id`。
- handler 确定没执行的框架错误是 503，带 `Retry-After: 1`，可以退避重发。
- owner 可能已执行、结果未知时是 502 或 504，是否重发由业务按幂等性决定。
- `handle` 返回的业务错误按它自己的状态码与 code 原样到达客户端。

不经 HTTP 时用 `class()` 判断能否重发。每个错误变体的状态码、code 与分类见 [`RESIDENT.md` 的调用语义](../RESIDENT.md#4-调用语义)，三种分类的含义见 [失败分类](../GLOSSARY.md#失败分类)。

`N=1` 时房间在第一次调用时于本进程激活。`N>1` 时代码不变，每个房间只在一个 owner 进程上激活；集群成员不足 quorum 时调用 fail closed，见 [跑多进程](10-cluster.md)。

## 参考

- [`RESIDENT.md`](../RESIDENT.md)：声明、放置、接管门控与容错边界
- [`examples/resident-sql`](../../examples/resident-sql/README.md)：状态放进 SQL，用 fence 挡住前任的迟到写入
- [full-backend 的游戏房间](../../examples/full-backend/README.md#游戏房间resident-tick-与放置亲和)：`tick` 周期封盘、带放置亲和的结算 Task 与按 `(fence, round)` 去重的回执
- [Event 订阅](07-events.md)：WebSocket 消息先写房间再发布 Event
