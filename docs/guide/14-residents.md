# 有状态房间

让同一房间的发言与查询按顺序处理，观察消息计数何时保存。房间和模拟存储都在进程内，重启后计数清零。

## 创建房间和计数器

kxed 把按 ID 寻址、在内存里保留状态并逐条处理消息的对象叫 Resident，本章的房间就是一个 Resident。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-resident"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/main.rs`，挂载写入和查询路由。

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

第一次访问房间时，`activate` 读取已有状态。每次处理 `Say` 都更新计数和最后一句话，`Snapshot` 排在同一条队列里，读到排在它前面的消息处理完后的状态。

`tick` 每 5 秒尝试保存累积变化，`deactivate` 在停用时再尝试一次。每次激活都有一个写入令牌 `fence`。保存时若发现存储里已有更大的令牌，就拒绝旧房间迟到的写入。

新建 `src/rooms.rs`。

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

## 验证

运行 `cargo run`，另开终端向 `lobby` 发一条消息。等 6 秒，让房间有机会执行一次 `tick`，再读取房间状态和指标。

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed' | sort
```

首次发言应返回 1，查询时最后一句话是 `hello`。`<n>` 是进程内执行过的 `tick` 次数，应至少为 1。

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_placement_primed 1
kxed_resident_tick_total <n>
```

写入接口在更新房间内存后就返回了。若立刻查询，`unsaved` 可能还是 1。保存后再看应归零。放置是指集群决定每个房间由哪个实例持有。`kxed_placement_primed 1` 表示进程已算出首次放置结果，不能用它判断消息是否已保存。

再向 `lobby` 发一条不同的消息，`posts` 应为 2，`last` 应变成新文本。把查询路径改成 `/rooms/other`，新房间应返回 0 条消息和空的 `last`。若两个房间互相影响，检查读写两处传入 `ctx.resident` 的房间 ID。

## 声明参数

`#[resident(..)]` 常用属性参数速查如下（完整定义见 [RESIDENT 声明](../../crates/runtime/docs/RESIDENT.md#2-声明)）：

| 属性参数 | 示例 | 作用 |
| --- | --- | --- |
| `name` | `#[resident(name = "chat.room")]` | 固定跨实例类型标识；重命名 Rust 结构体时保留原名以兼容滚动发版 |
| `idle` | `idle = "10m"` | 连续无消息达到该时长后自动触发 `deactivate` 并回收内存 |
| `tick` | `tick = "5s"` | 定期串行调用 `tick(&mut self, ctx)`，适合批量落盘或房间定时结算 |
| `max_call` / `max_reply` | `max_call = 16384` | 收紧单次入站消息或返回值的最大字节数（默认采用协议上限） |

## 调用与错误

在 HTTP、WebSocket、Task 或另一个 Resident 中，用 `ctx.resident::<ChatRoom>(room)` 获取句柄。需要把最新计数返回给客户端时，选择能取得回复的 `call`。

| 方法 | 作用 |
|---|---|
| `.call(msg).await` | 发送消息并等待 `Reply`，超时受 `residents.call_timeout` 控制 |
| `.call_until(msg, duration).await` | 按单次指定的超时时长等待 `Reply` |
| `.notify(msg).await` | 只把消息投进房间队列，不等处理结果 |

遇到确认未送达的 `Unavailable` 或 `Busy`，框架会在截止时间内退避重试。`residents.call_retry.max_attempts` 默认是 3，含第一次调用，最多再试两次。

收到 504 `resident_timeout` 时，房间可能已经处理过消息。`Say` 每执行一次就增加计数，直接重发会有重复计数的风险。需要可靠重试时，为每条发言分配稳定的消息 ID，连同处理结果一起保存。只读的 `Snapshot` 可重试。

## 让新实例接手房间

示例中的 `STORE` 只在同一进程内有效。空闲停用后再次访问，可以读回已保存的计数。进程退出则连同这张表一起丢失。需要跨实例接管时，按 [SQL 计数器](../../examples/resident-sql/README.md)改用共享存储。

1. 激活时，在同一事务内校验并更新 `fence`，再读回状态。发现更大的令牌就调用 `ctx.supersede()`，停止用旧状态处理消息。
2. 每次写回都检查数据库里的 `fence` 是否小于或等于本次激活的令牌。若条件不成立，说明新实例已接管，放弃旧写入。
3. 真实业务要区分停用原因。`DeactivateReason::Interrupted` 可能发生在处理函数只更新了一部分字段时，只释放资源，跳过示例中的最后一次保存。必须在响应前持久化的消息也不能等到下一次 `tick` 才写库。

集群失去多数派后会拒绝调用，可用[双实例教程](16-cluster.md)复现。错误分类见[房间参考](../../crates/runtime/docs/RESIDENT.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 编译提示 `is missing #[kxed::handles]` | 在 `impl Handles<Msg>` 上漏标了登记宏 | 在每个 `impl Handles<Msg> for Room` 上补写 `#[handles]` |
| 编译提示 `handle returns .., the Resident requires ..` | 某个 `handle` 返回的错误类型与 `activate` 声明的错误类型不一致 | 统一使用同一个错误类型（如 `Result<Reply, AppErr>`） |
| 调用返回 `400` `resident_invalid_id` | 传入的房间 ID 为空串或超过 256 字节 | 按 UTF-8 字节数校验，改用符合长度限制的业务主键 |
| 多实例停掉一台后调用返回 `503` `resident_unavailable` | 在线实例数低于 `expected_nodes` 的多数派 | 恢复失联实例。部署数量见[多实例集群的排错](16-cluster.md#常见排错) |

继续阅读 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)、[`examples/resident-sql`](../../examples/resident-sql/README.md)、[full-backend 的游戏房间](../../examples/full-backend/README.md#游戏房间resident-tick-与放置亲和)、[事件](12-events.md)。
