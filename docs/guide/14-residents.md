# 有状态房间

让同一房间的消息排队处理，每 5 秒保存一次计数。示例用进程内存模拟存储，重启会清空数据。

## 写代码

新建 `Cargo.toml`。

```toml
[package]
name = "guide-resident"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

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

新建 `src/rooms.rs`。同一个房间的消息串行处理。`activate` 读取状态，`tick` 定期保存，`deactivate` 退出前再保存一次。发现更高的 `fence` 后让出房间。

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

生产环境要把示例中的进程内表换成共享存储。接管和增量写入都要校验 `fence`，见 [SQL 计数器](../../examples/resident-sql/README.md)。

## 验证

运行 `cargo run`，另开终端发一条消息，等 6 秒跨过一次 5 秒 `tick` 后读取房间状态和指标：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --silent http://127.0.0.1:8080/metrics | grep -E '^kxed_resident_tick_total|^kxed_placement_primed' | sort
```

预期输出（`<n>` 至少为 `1`）：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
kxed_placement_primed 1
kxed_resident_tick_total <n>
```

`posts` 从 1 开始，保存后 `unsaved` 应归零。

## 声明参数

`#[resident(..)]` 常用属性参数速查如下（完整定义见 [RESIDENT 声明](../../crates/runtime/docs/RESIDENT.md#2-声明)）：

| 属性参数 | 示例 | 作用 |
| --- | --- | --- |
| `name` | `#[resident(name = "chat.room")]` | 固定跨实例类型标识；重命名 Rust 结构体时保留原名以兼容滚动发版 |
| `idle` | `idle = "10m"` | 连续无消息达到该时长后自动触发 `deactivate` 并回收内存 |
| `tick` | `tick = "5s"` | 定期串行调用 `tick(&mut self, ctx)`，适合批量落盘或房间定时结算 |
| `max_call` / `max_reply` | `max_call = 16384` | 收紧单次入站消息或返回值的最大字节数（默认采用协议上限） |

## 调用与错误

在 HTTP、WebSocket、Task 或另一个 Resident 里，都用 `ctx.resident::<ChatRoom>(room)` 获取句柄：

| 方法 | 作用 |
|---|---|
| `.call(msg).await` | 发送消息并等待 `Reply`，超时受 `residents.call_timeout` 控制 |
| `.call_until(msg, duration).await` | 按单次指定的超时时长等待 `Reply` |
| `.notify(msg).await` | 只把消息投进房间队列，不等处理结果 |

非法 ID 与不可用的区别见[房间参考](../../crates/runtime/docs/RESIDENT.md)。
集群失去多数派后会拒绝调用，可用[双实例教程](16-cluster.md)复现。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 编译提示 `is missing #[kxed::handles]` | 在 `impl Handles<Msg>` 上漏标了登记宏 | 在每个 `impl Handles<Msg> for Room` 上补写 `#[handles]` |
| 编译提示 `handle returns .., the Resident requires ..` | 某个 `handle` 返回的错误类型与 `activate` 声明的错误类型不一致 | 统一使用同一个错误类型（如 `Result<Reply, AppErr>`） |
| 调用返回 `400` `resident_invalid_id` | 传入的房间 ID 为空串、超长或含非法控制字符 | 校验客户端入参，使用非空规范业务主键作为房间 ID |
| 多实例停掉一台后调用返回 `503` `resident_unavailable` | 在线实例数低于 `expected_nodes` 的多数派（如 2 台剩 1 台），防脑裂主动停服 | 恢复失联实例；生产需要容忍单机故障请部署至少 3 个实例（多数派为 2） |

继续阅读 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)、[`examples/resident-sql`](../../examples/resident-sql/README.md)、[full-backend 的游戏房间](../../examples/full-backend/README.md#游戏房间resident-tick-与放置亲和)、[事件](12-events.md)。
