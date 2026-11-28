# 跑多进程

kxed 应用从单机扩到多进程集群不需要改业务代码，只需通过配置指定节点地址和预期节点数。本篇把同一个二进制启动两份组成双节点集群，验证两个端口读写同一个聊天室实例，并在节点跌破多数派时自动保护停服。

客户端请求打到任意节点时的内部转发流程如下（原理见 [多个进程怎样组成一个集群](../MODEL.md#多个进程怎样组成一个集群)）：

```mermaid
%%{init: {"sequence": {"width": 104, "actorMargin": 24, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant C as 客户端
    participant A as 进程 A
    participant B as 进程 B
    C->>A: POST /say
    Note over A: 按一致性哈希算出<br/>lobby 归属进程 B
    A->>B: 内部转发调用
    Note over B: 唯一的 ChatRoom<br/>串行处理消息
    B-->>A: 返回计数
    A-->>C: 200
```

## 写代码

业务代码与单进程版本完全一样，不用写任何选主或节点转发逻辑。

第 1 步：新建 `Cargo.toml`：

```toml
[package]
name = "guide-cluster"
version = "0.0.1-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.1-alpha"
```

第 2 步：新建 `src/rooms.rs`（直接复用 [落盘与重建](06-residents.md#落盘与重建) 的代码）：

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

第 3 步：写 `src/main.rs`：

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

第 4 步：新建 `config/fabric.toml`，开启本机 / 局域网组播自动发现并声明 2 个预期节点（无需手工互指端口和 `SEEDS`）：

```toml
[discovery]
mode = "multicast"

[placement]
expected_nodes = 2
```

## 验证

第 1 步：先跑一次 `cargo build` 编译好二进制，再打开两个终端分别启动进程 A 和进程 B（Fabric 自动分配空闲集群端口并经加密组播信标互连，进程 B 只需换一个 HTTP 监听端口）：

启动进程 A（默认 HTTP 端口 `127.0.0.1:8080`）：

```bash run
cargo run
```

启动进程 B（HTTP 端口 `127.0.0.1:8081`）：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 cargo run
```

第 2 步：启动后头 7.5 秒是集群接管保护期（此时 `/readyz` 返回 503 `reason: resident takeover pending`，之后变为 200）。就绪后向 `8080` 发一条消息，再分别从 `8080` 和 `8081` 读取：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

预期输出（两个节点读到同一个房间实例的状态）：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

第 3 步：在进程 B 的终端按 Ctrl-C 停掉它，等 10 秒成员视图更新后再请求进程 A：

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

预期输出：

```text output
503
```

2 节点集群的多数派（quorum）是 2，停掉 B 后只剩 1 个节点在线。因为进程 A 无法区分「进程 B 真的关机了」还是「网络断开了但 B 还在跑」，所以主动返回 503 `resident_unavailable` 拒绝新建第二个实例，避免脑裂：

```mermaid
flowchart TB
    V["进程 A 检查在线节点数"] --> Q{"在线节点 ≥ 多数派(2) ?"}
    Q -->|"2 ≥ 2（B 在线）"| OK["正常路由到唯一 owner"]
    Q -->|"1 < 2（B 失联）"| NO["返回 503 拒绝访问<br/>绝不双开第二个实例"]
```

## 组网必配项

| 配置键 | 填什么 | 漏配或填错会怎样 |
|---|---|---|
| 节点发现（`fabric.discovery.mode` 或 `fabric.seeds`） | 本地与局域网设 `discovery.mode = "multicast"`；云 VPC 设 `discovery.mode = "storage"`（走共享 SQL / Redis 自动发现）或在 `seeds` 填内网域名 / 对端地址 | 两项都不设则各跑各的单机模式；连不上对端会导致房间调用返回 503 |
| `fabric.placement.expected_nodes` | 集群总进程数（据此计算多数派：2 节点需 2，3 节点需 2，5 节点需 3，见 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)） | 启用组网却漏填这一项会直接拒绝启动 |
| 单播地址推导（跨机监听 `0.0.0.0` 时） | 设 `fabric.advertise_cidr = "private"`（或具体 VPC 子网如 `"10.0.1.0/24"`），自动选取本机网卡 IP | 绑 `0.0.0.0` 却未配 `advertise_cidr`、`pod_ip` 或显式 `advertise` 时拒绝启动 |
| 共享存储（用到时） | 有 Task/Cron/`durable` 订阅、Session、Cache、限流或开启 `discovery.mode = "storage"` 时指向共享库 | 组网模式下仍用进程内存或相对路径 SQLite 会被启动护栏拦截 |

## 单机与多进程有哪些区别

- 不用改的部分：HTTP、WebSocket、TCP/UDP 都在接到连接的节点直接处理；`ctx.broadcast` 自动向全集群在线连接扇出；`#[on(E)]` 仍在发布进程跑一次，`every_process` 在每个节点各跑一次（见 [事件](07-events.md)）；Livecell 页面自动做会话归址与跨节点透明转发（见 [LIVECELL 第 8 节](../../plugins/livecell/engine/docs/LIVECELL.md#8-多进程与部署)）。
- 必须共享的数据：
  - 任务与定时计划：单机多进程可用绝对路径 SQLite（配相同 `tasks.storage.url` 与 `tasks.storage.namespace`），跨机器必须用 PostgreSQL、MySQL/TiDB 或 Redis/Valkey（启用 `task-postgres`、`task-mysql` 或 `task-redis`，见 [Task Redis 存储](../../capabilities/task/docs/REDIS.md)，不要把 SQLite 放到网络共享盘上）。
  - 会话、缓存与限流：开启 `cluster-backends` 特性，注册 `RedisPlugin` 并设好 `redis.url`，再把 `session.backend`、`cache.backend`、`security.rate_limit.backend` 显式改成 `redis`（确需各进程独立计数时才写进 `fabric.allow_process_local`，见 [扩容指南](../SCALING.md#进程内数据的判定)）。
  - Resident 外部状态：像上面代码里的静态 `STORE` 只在单进程内存有效，线上要把状态存进共享数据库并配合 `ctx.fence()` 条件写入（见 [examples/resident-sql](../../examples/resident-sql/README.md)）。

## 跨服务器与云 VPC 部署清单

把进程放到云 VPC 不同机器（如 `10.0.1.11` 和 `10.0.1.12`）上时，公有云网络默认禁止 UDP 组播，且离开回环网卡必须满足三项安全要求（详见 [SECURITY.md](../../SECURITY.md) 与 [配置参考](../CONFIGURATION.md#最少配置)）：

- 免环境变量统一配置：全部服务器共用同一份 `config/fabric.toml`，设 `advertise_cidr = "private"`（自动读取每台机器自身的 VPC 私有网卡 IP）与 `discovery.mode = "storage"`（自动通过业务已连接的共享 PostgreSQL / MySQL 或 Redis 控制表登记心跳并发现所有对端，已有 Private DNS / Headless Service 时也可填 `seeds = ["app.internal:7901"]`）。
- 集群通信密钥：必须设置至少 32 字节且全集群一致的 `fabric.psk`（可放入加密凭据文件 `config/credentials/production.toml.enc`，轮换方式见 [密钥轮换](../../crates/fabric/docs/FABRIC-TRANSPORT.md#密钥轮换)），安全组仅在 VPC 内网放通 `7900`（TCP）与 `7901`（UDP）。
- 独立管理端口与安全插件：HTTP 绑定非回环地址时必须配 `server.management.bind`（`/healthz`、`/readyz`、`/metrics` 只挂在管理端口），并注册 `SecurityPlugin`（纯内网测试可临时设 `server.http.allow_without_security = true`）。

所有 VPC 机器共用的静态配置文件示例（无需按机器注入不同的 `POD_IP` 或 `SEEDS` 环境变量）：

<!-- 不编译：跨机器生产环境配置文件示例，教程工程只验证本机双进程 -->
```toml
# config/fabric.toml
advertise_cidr = "private"
psk = "replace-with-at-least-32-bytes-shared-secret"

[cluster]
bind = "0.0.0.0:7900"

[discovery]
mode = "storage"

[placement]
expected_nodes = 2
```

- 常见集群参数速查：失联检测灵敏度调 `fabric.detector.*`（见 [配置键](../CONFIGURATION.md#配置键)）；排查 503 `resident_unavailable` 或超过 32 节点扩容见 [租约与 degraded](../../capabilities/resident/docs/RESIDENT.md#53-租约与-degraded) 与 [扩容步骤](../SCALING.md#扩容步骤)；底层一致性哈希与视图指纹见 [框架内部机制](../GLOSSARY.md#框架内部机制)。

三种节点自动发现模式选型对照如下：

| 发现模式 | 配置写法 | 适用环境与特点 |
| --- | --- | --- |
| 加密组播信标 | `fabric.discovery.mode = "multicast"` | 本机多进程联调与二层局域网，零外部依赖、免端口互指自动组网 |
| 共享存储心跳 | `fabric.discovery.mode = "storage"` | 云 VPC 跨可用区部署，直接复用已连接的 PostgreSQL / MySQL / Redis 发现对端，免 `SEEDS` 与 `POD_IP` |
| 静态种子或 DNS | `fabric.seeds = ["app-headless:7901"]` | 已有 Kubernetes Headless Service 或内部固定节点地址列表 |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 刚启动头几秒 `/readyz` 返回 `503` `resident takeover pending` | 多进程冷启动或节点变更后的默认 7.5 秒旧主让位保护期 | 正常保护机制，等待 7.5 秒后 `/readyz` 自动恢复 `200` |
| 启动提示监听离开回环地址被拒绝 | 绑定 `0.0.0.0` 时漏配了 `fabric.psk`、`advertise_cidr`、`server.management.bind` 或 `SecurityPlugin` | 按上方云 VPC 配置示例补齐 32 字节以上 `psk`、`advertise_cidr = "private"` 与独立管理端口 |
| 启动拦截提示某插件仍使用进程内存储 | 集群模式下 Session、Cache、限流或 Task 未切到共享 Redis / SQL | 开启 `cluster-backends` 切至共享后端，或将确需单机独立计数的项填入 `fabric.allow_process_local` |
| 2 节点停掉 1 台后房间接口返回 `503` | 2 节点的多数派为 2，单台存活无法排除网络分区脑裂 | 生产环境需要容忍单机下线或滚动重启时，将集群部署为至少 3 个节点（`expected_nodes = 3`） |

## 参考

- [扩容指南](../SCALING.md)：从单实例升级到多节点集群的完整步骤
- [`RESIDENT.md`](../../capabilities/resident/docs/RESIDENT.md)：节点放置、接管保护期与容错边界
- [Fabric 传输](../../crates/fabric/docs/FABRIC-TRANSPORT.md)：跨主机加密组网与密钥轮换
