# 有状态房间

聊天室、游戏牌桌、实时库存这类状态频繁读写的数据，用 Resident 可以保证全集群同一时刻只有一个实例排队处理请求，省去手动加分布式锁。本篇实现一个聊天房间，先在内存里串行计数，再补上周期落盘与重启恢复。

跨实例调用同一个房间时的流转如下（选路规则见 [一个 HTTP 请求怎样流转](../MODEL.md#一个-http-请求怎样流转)）：

```mermaid
flowchart TB
    a["实例 A 收到请求<br/>调用 lobby 房间"] --> o["lobby 的归属节点（实例 B）<br/>全集群唯一实例"]
    c["实例 C 收到请求<br/>调用 lobby 房间"] --> o
    o --> q["按到达顺序排队<br/>逐条串行执行 handle"]
    q --> s["外部数据库<br/>节点切换时 activate 从这里恢复"]
```

## 写代码

第 1 步：新建 `Cargo.toml`：

```toml
[package]
name = "guide-resident"
version = "0.0.12-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.12-alpha"
```

第 2 步：新建 `src/rooms.rs`，第一版先在内存里记录消息条数和最后一条发言：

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

第 3 步：挂载读写接口，写 `src/main.rs`：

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

- 按需激活与闲置回收：第一次请求某个房间名时调用 `activate` 创建实例；连续闲置满 `idle = "10m"` 自动释放内存。
- 单线程串行免锁：每种消息实现一个带 `#[handles]` 的 `Handles<M>`（漏标 `#[handles]` 编译期会直接提醒）；同一个房间的所有 `handle` 排队独占 `&mut self`，内部不用套 `Mutex`。

## 落盘与重建

纯内存实例在闲置回收、进程重启或节点切换后会丢状态。下面给 `ChatRoom` 加上三道持久化钩子（`src/main.rs` 不用改）：

- `activate`：激活时把存储里的 `fence`（单调递增的任期号）抬到当前 `ctx.fence()` 并读回状态，让旧节点的延迟写入失效。
- `tick`：每隔 5 秒把未落盘的改动存盘；如果发现存储里的 `fence` 已经比自己大，说明新节点已接管，立刻调 `ctx.supersede()` 退出。
- `deactivate`：闲置回收或停机前做最后一次落盘。

到这一步 `src/rooms.rs` 的完整内容是：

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

真实数据库里把 `save` 写成带 `WHERE fence <= $fence` 的条件更新即可彻底防脑裂（完整 SQL 落地见 [examples/resident-sql](../../examples/resident-sql/README.md)，合同见 [生命周期](../../crates/runtime/docs/RESIDENT.md#3-生命周期)）。

## 验证

运行 `cargo run`，另开终端发一条消息，等 6 秒跨过一次 5 秒 `tick` 后读取房间状态和指标（约定见 [怎么读](README.md#怎么读)）：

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

第一次发消息激活 `lobby` 房间并返回 `posts: 1`；6 秒后 `tick` 已执行落盘，未保存条数 `unsaved` 变为 `0`。

## 在线运行

官网实时示例把每个特性名当作一个 `Likes` 实体的 key，多个浏览器标签页同时点击都会路由到同一个实例串行累加：

<!-- 不编译：由官网 examples/site 编译并在页面上方实时运行 -->
```rust,ignore demo=resident/likes
/// 每个 Resident 实例是一个特性：key 就是特性名，全集群同一时刻只有一个实例。
struct Likes {
    count: u64,
}

#[derive(Serialize, Deserialize)]
struct Like;

#[derive(Serialize, Deserialize)]
struct Total;

#[resident(name = "site.likes")]
impl Resident for Likes {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Likes { count: 0 })
    }
}

#[handles]
impl Handles<Like> for Likes {
    type Reply = u64;

    async fn handle(&mut self, _: Like, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        self.count += 1;
        Ok(self.count)
    }
}

#[handles]
impl Handles<Total> for Likes {
    type Reply = u64;

    async fn handle(&mut self, _: Total, _ctx: &ResidentCtx) -> Result<u64, AppErr> {
        Ok(self.count)
    }
}
```

## 声明参数

`#[resident(..)]` 常用属性参数速查如下（完整定义见 [RESIDENT 声明](../../crates/runtime/docs/RESIDENT.md#2-声明)）：

| 属性参数 | 示例 | 作用 |
| --- | --- | --- |
| `name` | `#[resident(name = "chat.room")]` | 固定跨实例类型标识；重命名 Rust 结构体时保留原名以兼容滚动发版 |
| `idle` | `idle = "10m"` | 连续无消息达到该时长后自动触发 `deactivate` 并回收内存 |
| `tick` | `tick = "5s"` | 定期串行调用 `tick(&mut self, ctx)`，适合批量落盘或房间定时结算 |
| `max_call` / `max_reply` | `max_call = 16384` | 收紧单次入站消息或返回值的最大字节数（默认采用协议上限） |

- 错误与改名兼容：`error` 默认取 `activate` 返回值 `Result<Self, E>` 中的 `E`（同一实体的所有 `Handles` 共用该错误类型）；重命名消息结构体时加 `#[handles(name = "旧类型名")]` 固定原名（见 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)），新增字段标 `#[serde(default)]`。
- 启动自动预热：不等客户端访问就要在启动或换节点后立刻跑 `tick` 的活跃房间，可在 `App` 上登记 ID 列表（见 [周期回调 tick](../../crates/runtime/docs/RESIDENT.md#31-周期回调-tick)）：

<!-- 不编译：load_room_ids 为业务自定义查库函数示意 -->
```rust,ignore
App::new()
    .resident_roster::<ChatRoom, _, _>(|ctx| {
        let ctx = ctx.clone();
        async move {
            async { load_room_ids(&ctx.db()?).await }
                .await
                .unwrap_or_default()
        }
    })
```

## 调用与错误

在 HTTP、WebSocket、Task 或另一个 Resident 里，都用 `ctx.resident::<ChatRoom>(room)` 获取句柄：

| 方法 | 作用 |
|---|---|
| `.call(msg).await` | 发送消息并等待 `Reply`，超时受 `residents.call_timeout` 控制 |
| `.call_until(msg, duration).await` | 按单次指定的超时时长等待 `Reply` |
| `.notify(msg).await` | 只把消息投进房间队列，不等处理结果 |

- 错误自动转状态码：HTTP 接口里直接用 `?` 抛出即可（非法房间 ID 转 400 `resident_invalid_id`，节点切换期间框架自动重试，未执行转带 `Retry-After: 1` 的 503，结果未知转 502/504，业务错误按原样返回，见 [调用语义](../../crates/runtime/docs/RESIDENT.md#4-调用语义)）。
- 宁停勿乱保护：多实例集群在线节点不足多数派（quorum）时，调用直接返回 503，绝不同时激活两个同名房间实例（见 [多实例集群](16-cluster.md)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 编译提示 `is missing #[kxed::handles]` | 在 `impl Handles<Msg>` 上漏标了登记宏 | 在每个 `impl Handles<Msg> for Room` 上补写 `#[handles]` |
| 编译提示 `handle returns .., the Resident requires ..` | 某个 `handle` 返回的错误类型与 `activate` 声明的错误类型不一致 | 统一使用同一个错误类型（如 `Result<Reply, AppErr>`） |
| 调用返回 `400` `resident_invalid_id` | 传入的房间 ID 为空串、超长或含非法控制字符 | 校验客户端入参，使用非空规范业务主键作为房间 ID |
| 多实例停掉一台后调用返回 `503` `resident_unavailable` | 在线实例数低于 `expected_nodes` 的多数派（如 2 台剩 1 台），防脑裂主动停服 | 恢复失联实例；生产需要容忍单机故障请部署至少 3 个实例（多数派为 2） |

## 参考

- [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)：声明、哈希放置、接管保护与容错边界
- [`examples/resident-sql`](../../examples/resident-sql/README.md)：将状态存入 SQL 数据库并用 `fence` 防旧节点覆盖
- [full-backend 的游戏房间](../../examples/full-backend/README.md#游戏房间resident-tick-与放置亲和)：定时封盘与结算任务配合
- [事件](12-events.md)：业务操作完成后向订阅者广播事件
