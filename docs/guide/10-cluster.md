# 跑多进程

本篇用同一个 binary 起两个进程组成集群，只改配置，不改代码，房间 Resident 在两个进程间只有一个 owner。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-cluster"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/rooms.rs`，内容与 [Resident 篇第二步「落盘与重建」](06-resident.md#落盘与重建) 的完整代码相同：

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

代码与单进程完全相同，多进程只需要配置。本机跑通只需要下面「必须配的项」，其余都有缺省值；seeds、quorum、degraded 等术语见 [术语表的部署与运维](../GLOSSARY.md#部署与运维)。

## 验证

先 `cargo build` 一次，再开两个终端，避免两条 `cargo run` 争同一把 target 锁。两个终端都停在项目目录里，配置文件按工作目录解析。两个进程的 Fabric 端口用 7920/7921 与 7910/7911，避开同机其他 kxed 进程组网时缺省占用的 7900/7901。

进程 A：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7920 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

进程 B：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7921 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__STORAGE__URL="sqlite://$PWD/tasks.sqlite?mode=rwc" \
KXED__TASKS__STORAGE__NAMESPACE=chat \
  cargo run
```

承载 Resident 的进程启动后要等接管门控放行（约 7.5 秒），之前 `/readyz` 返回 503，原因行是 `reason: resident takeover pending`。两个进程的 `/readyz` 都返回 200 之后，直接调用房间：

```bash exec
curl --fail -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/rooms/lobby/say; echo
sleep 6
curl --fail http://127.0.0.1:8080/rooms/lobby; echo
curl --fail http://127.0.0.1:8081/rooms/lobby; echo
```

预期输出，两个端口读到同一个 owner 的同一份状态：

```text output
{"posts":1}
{"posts":1,"last":"hello","unsaved":0}
{"posts":1,"last":"hello","unsaved":0}
```

在进程 B 的终端按 Ctrl-C 停掉它，等放置视图收敛（窗口由 `fabric.detector.*` 决定），再打进程 A：

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/rooms/lobby
```

预期输出，在线进程降到 1，低于 `quorum = 2`，房间调用 fail closed：

```text output
503
```

## 必须配的项

| 配置 | 本篇怎么设 | 不设或设错的结果 |
|---|---|---|
| `fabric.seeds` | 每个进程写对方的 gossip 地址。gossip 地址缺省取 cluster bind 的同一 IP、端口加 1，所以本机只需要给 cluster bind | 不设时两个进程各自按单进程运行；地址写错时进程连不上对方，放置视图 degraded，房间调用返回 503 |
| `fabric.placement.expected_nodes` | 写集群里的进程数 | `seeds` 非空却没给它时启动失败 |
| 共享 Task 存储（应用有 `#[task]`、Cron 或 `#[on(E, durable)]` 时） | 两个进程的 `tasks.storage.url` 指向同一个数据源，`tasks.storage.namespace` 相同；没写 `tasks.storage.url`、开了 `seaorm-*` 且 `database.url` 指向 SQL 库时用业务库，见[配置键的 `tasks.storage.url`](../CONFIGURATION.md#配置键) | 没有这些声明、`tasks.storage.url` 又是缺省文件或内存 SQLite 时框架不打开 Task 存储，这一项不生效；打开时相对路径或内存 SQLite 让 `TaskPlugin` 拒绝启动 |
| 各进程的监听地址 | 每个进程一个 HTTP bind 与一个 Fabric cluster bind；注册了业务 TCP 或 UDP 监听的应用，再给每个进程各配 `server.tcp.listeners.<name>.bind`、`server.udp.listeners.<name>.bind` | 两个进程争同一端口，后启动的绑定失败 |

quorum 由 `expected_nodes` 推出多数派：2 个进程是 2，3 个是 2，5 个是 3。两进程部署没有放置容错，任一进程失联房间调用就返回 503。扩缩容时只改进程数与 `expected_nodes`。持久 Cron 由共享数据库协调，不依赖 quorum。推导规则见 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)。

## 共享 Task 存储

本篇的房间没有 Task 声明，但命令把 `tasks.storage.url` 指到了绝对路径的 SQLite 文件，框架照样打开 Task 存储（`.within` 要用它）；按 [Task](04-tasks.md) 篇加上 `#[task]` 后它开始执行任务。本机让两个进程打开同一个 SQLite 文件：上面的命令用绝对路径 `sqlite://$PWD/tasks.sqlite?mode=rwc`，并给出相同的 namespace `chat`。

配置了 `fabric.seeds` 的进程用相对路径或内存 SQLite 时启动失败。确实要每个进程一份时在 `fabric.allow_process_local` 里列出 `task_storage`，判定规则见 [扩容指南的进程内数据的判定](../SCALING.md#进程内数据的判定)。

跨主机使用双方都能访问的 PostgreSQL、MySQL、TiDB、Redis 或 Valkey，并启用 `task-postgres`、`task-mysql`（TiDB 也用它）或 `task-redis` feature。Redis 与 Valkey 的要求见 [Task Redis 存储](../../capabilities/task/REDIS.md)。SQLite WAL 文件不能放在网络文件系统上。

## 多进程下什么变了

不变的部分：

- handler、业务类型和应用结构完全相同，代码里没有节点身份，也没有选主。
- HTTP、WebSocket、业务 TCP 和业务 UDP 都由收到请求的进程执行，不互相转发。
- WebSocket 连接固定在接入进程，`broadcast` 由框架扇出到其他进程上加入同一 topic 的连接。

变了的部分：

- 每个房间只在一个 owner 进程上激活，tick 也只在 owner 上触发；打到其他进程的房间请求由框架透明转发给 owner。
- 同意本机视图的成员不足 quorum 时，房间调用返回 503 `resident_unavailable`；普通 Task 与 Cron 在共享数据库可用时继续处理。
- Task 由有执行资格的进程按空闲容量领取；Cron 由共享数据库保证同一时刻只创建一次，handler 可能在任一进程执行，副作用要幂等。
- `#[on(E)]` 只在 emit 所在进程执行一次，`#[on(E, every_process)]` 在每个进程各执行一次，见 [Event 订阅](07-events.md)。
- 进程内的数据不共享。本例的 `STORE` 在归属迁移后读到的是新进程自己的空表，真实业务要换成数据库并用 `ctx.fence()` 做条件写，见 [`examples/resident-sql`](../../examples/resident-sql/README.md)。

Session、Cache、限流、认证存储、Search 与对象存储落到进程内实现时，配置了 `fabric.seeds` 的进程同样启动失败，各项的共享做法见 [扩容指南](../SCALING.md#进程内数据的判定)。Livecell 的有状态 page 用 Pinned 归址加透明代理，见 [`LIVECELL.md`](../LIVECELL.md) 第 8 节。

## Redis 后端与跨机部署

Session、Cache 与限流要共享时，在 `Cargo.toml` 的 kxed features 里加 `cluster-backends`，注册 `RedisPlugin` 并设 `redis.url`，再把 `session.backend`、`cache.backend` 与 `security.rate_limit.backend` 写成 `redis`；缺省值 `memory` 是进程内实现，不随注册的 plugin 改变。

跨机部署时每个进程配置同一个至少 32 字节的 `KXED__FABRIC__PSK`，Fabric 端点离开回环而缺 PSK 时启动失败。bind 是 `0.0.0.0` 或经过 NAT 时再设 cluster 与 gossip 的 advertise 地址。集群端口限制在私网里，边界见 [`SECURITY.md`](../../SECURITY.md)。

上线、跨机部署或排查时才需要的概念：

| 概念 | 何时需要 | 见 |
|---|---|---|
| `fabric.allow_process_local` | 确实要让某类数据按进程各存一份 | [扩容指南](../SCALING.md#进程内数据的判定) |
| `fabric.psk` 与 advertise | Fabric 端点离开回环、bind 是 `0.0.0.0` 或经过 NAT | [配置参考](../CONFIGURATION.md#最少配置)、[Fabric 密钥轮换](../FABRIC-TRANSPORT.md#密钥轮换) |
| `ctx.fence()` | Resident 状态落在外部存储，要挡住前任 owner 的迟到写入 | [`examples/resident-sql`](../../examples/resident-sql/README.md) |
| `fabric.detector.*` | 调整进程失联到放置视图收敛的窗口 | [配置参考的配置键](../CONFIGURATION.md#配置键) |
| degraded 原因与活进程上限 | 排查 503 `resident_unavailable`，或集群超过 32 个活进程 | [RESIDENT 第 5.3 节](../RESIDENT.md#53-租约与-degraded)、[扩容指南](../SCALING.md#扩容步骤) |
| HRW、接管跨度、视图指纹 | 排查放置问题 | [框架内部机制](../GLOSSARY.md#框架内部机制) |

## 参考

- [扩容指南](../SCALING.md)：从一个进程扩到多个进程
- [`RESIDENT.md`](../RESIDENT.md)：放置、接管门控与容错边界
- [Fabric 传输](../FABRIC-TRANSPORT.md)：跨机组网与 PSK 轮换
