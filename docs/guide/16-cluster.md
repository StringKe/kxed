# 多实例集群

同一个 kxed 二进制只需先选定一种组网方式，无需改动业务代码即可横向扩成多实例集群。本篇用极简房间服务启动双实例，实测跨实例调用路由到唯一 owner 并在失联时防脑裂。

```mermaid
%%{init: {"sequence": {"width": 104, "actorMargin": 24, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant C as 客户端
    participant A as 实例 A
    participant B as 实例 B
    C->>A: POST /rooms/lobby/hit
    Note over A: 按一致性哈希算出<br/>lobby 归属实例 B
    A->>B: 内部转发调用
    Note over B: 唯一的 Room<br/>串行处理计数
    B-->>A: 返回 hits 与 owner_pid
    A-->>C: 200
```

**第一步：选择组网方式**（单实例无需配置，缺省 `fabric.discovery.mode = "none"`）：

| 组网方式 | 核心配置 | 适用环境与特点 |
| --- | --- | --- |
| 组播自动发现 | `fabric.discovery.mode = "multicast"` | 本机双实例开发 / 同局域网；免手写 `seeds`，默认回环免配集群端口 |
| 共享存储发现 | `fabric.discovery.mode = "storage"` | 云 VPC / EC2 / Docker Compose；复用共享 PostgreSQL / MySQL / Redis 控制表，免维护种子 IP |
| 固定种子 / DNS | `fabric.discovery.mode = "seeds"` + `fabric.seeds = [...]` | Kubernetes Headless Service / 固定种子节点列表 |

## 极简工程

业务代码与单实例版本完全一致，不写任何选主或跨实例转发逻辑（原理见 [多个进程怎样组成一个集群](../MODEL.md#多个进程怎样组成一个集群)）。

第 1 步，新建 `Cargo.toml`（本篇演示纯房间路由只需默认依赖；生产多实例启用 Session、Cache、限流、状态机或可靠推送时，改开 `features = ["cluster-backends"]` 并连接共享 Redis）：

```toml
[package]
name = "guide-cluster"
version = "0.0.11-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.11-alpha"
```

第 2 步，新建 `src/main.rs`，定义一个返回累计次数与自身进程 PID 的 `Room` 有状态房间，并用 HTTP 路由同时返回接收入口实例 PID（`handled_by`）和实际执行房间的 `owner_pid`：

```rust
use kxed::prelude::*;

#[derive(Default)]
struct Room {
    hits: u64,
}

#[derive(Deserialize, Serialize)]
struct Hit;

#[derive(Deserialize, Serialize)]
struct RoomHit {
    hits: u64,
    owner_pid: u32,
}

#[resident(name = "cluster.room")]
impl Resident for Room {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Self::default())
    }
}

#[handles]
impl Handles<Hit> for Room {
    type Reply = RoomHit;

    async fn handle(&mut self, _: Hit, _ctx: &ResidentCtx) -> Result<RoomHit, AppErr> {
        self.hits += 1;
        Ok(RoomHit { hits: self.hits, owner_pid: std::process::id() })
    }
}

#[derive(Serialize)]
struct HitResponse {
    handled_by: u32,
    owner_pid: u32,
    hits: u64,
}

async fn hit_room(ctx: AppCtx, Path(room): Path<String>) -> Result<Json<HitResponse>, AppErr> {
    let reply = ctx.resident::<Room>(room).call(Hit).await?;
    Ok(Json(HitResponse {
        handled_by: std::process::id(),
        owner_pid: reply.owner_pid,
        hits: reply.hits,
    }))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/rooms/{room}/hit", post(hit_room));
        })
        .run()
        .await
}
```

第 3 步，新建 `config/fabric.toml`，选用方式一（本机 `multicast` 组播自动发现）并声明集群预期 2 个实例：

```toml
[discovery]
mode = "multicast"

[placement]
expected_nodes = 2
```

## 验证

第 1 步，在两个终端启动同一个二进制组成双实例集群（实例 B 只改 HTTP 端口，Fabric 自动分配空闲集群端口并经组播互连）：

启动实例 A（默认 HTTP `127.0.0.1:8080`）：

```bash run
cargo run
```

启动实例 B（HTTP `127.0.0.1:8081`）：

```bash run
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 cargo run
```

第 2 步，等待两个实例过完默认 7.5 秒接管保护期（`/readyz` 均返回 `200 ready`），随后分别请求 `8080` 与 `8081` 的同一个 `lobby` 房间，断言入口实例 PID 不同、房间 `owner_pid` 完全一致且计数连续递增：

```bash exec
curl --fail --silent http://127.0.0.1:8080/readyz; echo
curl --fail --silent http://127.0.0.1:8081/readyz; echo
A=$(curl --fail --silent -X POST http://127.0.0.1:8080/rooms/lobby/hit)
B=$(curl --fail --silent -X POST http://127.0.0.1:8081/rooms/lobby/hit)
HA=$(printf '%s' "$A" | sed -n 's/.*"handled_by":\([0-9]*\).*/\1/p')
HB=$(printf '%s' "$B" | sed -n 's/.*"handled_by":\([0-9]*\).*/\1/p')
OA=$(printf '%s' "$A" | sed -n 's/.*"owner_pid":\([0-9]*\).*/\1/p')
OB=$(printf '%s' "$B" | sed -n 's/.*"owner_pid":\([0-9]*\).*/\1/p')
HITS_A=$(printf '%s' "$A" | sed -n 's/.*"hits":\([0-9]*\).*/\1/p')
HITS_B=$(printf '%s' "$B" | sed -n 's/.*"hits":\([0-9]*\).*/\1/p')
test "$HA" != "$HB" && echo "different_entry=true"
test "$OA" = "$OB" && echo "same_owner=true"
echo "hits=$HITS_A,$HITS_B"
```

预期输出：

```text output
ready
ready
different_entry=true
same_owner=true
hits=1,2
```

第 3 步，在实例 B 的终端按 `Ctrl-C` 停掉它，等 10 秒成员视图更新后再请求实例 A：

<!-- guide-check: stop 127.0.0.1:8081 -->

```bash exec
sleep 10
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/rooms/lobby/hit
```

预期输出：

```text output
503
```

## 方式一：本机双实例（multicast 自动发现）

本机联调或二层局域网直接设 `fabric.discovery.mode = "multicast"` 与 `fabric.placement.expected_nodes = 2` 即可：

- **免端口互指**：启动实例 A 和实例 B 只需各自指定不同的 `KXED__SERVER__HTTP__BIND`，集群内部 TCP/UDP 端口自动向系统申请空闲端口并经加密组播信标自动汇合。
- **跨实例透明转发与停服保护**：无论客户端请求打到 `8080` 还是 `8081`，房间调用都路由到同一个 `owner_pid`；停掉实例 B 后，2 实例集群的多数派（quorum）为 2，存活的 1 个实例无法区分「对端已关机」还是「网络分区」，因此主动返回 `503` `resident_unavailable` 绝不双开第二个房间实例。

## 方式二：云 VPC 共享存储发现（storage）

公有云 VPC 默认禁用 UDP 组播，且离开回环网卡监听 `0.0.0.0` 时必须开启跨机通信加密（`fabric.psk` 至少 32 字节）、独立管理端口（`server.management.bind`）与 `SecurityPlugin`。所有机器复用同一份静态配置，无需逐台注入 `POD_IP` 或 `SEEDS`：

云 VPC 全部实例共用的 Fabric 配置示例如下：

```toml
# config/fabric.toml
advertise_cidr = "private"
psk = "replace-with-at-least-32-bytes-shared-secret"

[cluster]
bind = "0.0.0.0:7900"

[discovery]
mode = "storage"

[placement]
expected_nodes = 3
```

- **依赖共享存储与网卡推导**：`storage` 模式复用已配置的共享 PostgreSQL / MySQL（`database.url`）或任务存储（`tasks.storage.url`）控制表登记心跳；`fabric.advertise_cidr = "private"`（或具体子网如 `"10.0.1.0/24"`）自动读取每台云主机的唯一私网 IP；安全组仅在 VPC 内网放通 `7900`（TCP）与 `7901`（UDP），线上建议通过加密凭据文件或环境变量 `KXED__FABRIC__PSK` 注入密钥（密钥轮换见 [Fabric 传输](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换)）。

## 方式三：固定种子与 Kubernetes（seeds）

在 Kubernetes Headless Service 或拥有固定内网种子 IP 列表的环境里，选用 `seeds` 模式直接通过域名或地址列表建网：

Kubernetes / 固定种子环境的 Fabric 配置示例如下（Pod 列表变化时框架会自动周期重解析 Headless DNS）：

```toml
# config/fabric.toml
advertise_cidr = "private"
psk = "replace-with-at-least-32-bytes-shared-secret"
seeds = ["app-headless.default.svc.cluster.local:7901"]

[cluster]
bind = "0.0.0.0:7900"

[discovery]
mode = "seeds"

[placement]
expected_nodes = 3
```

- **对照关系**：集群内所有实例的 `fabric.discovery.mode` 与 `fabric.placement.expected_nodes` 必须一致（完整约束见 [推导默认值与键间约束](../CONFIGURATION.md#推导默认值与键间约束)）；静态列表包含本机地址时框架自动跳过本机。

## 多实例生产护栏与选型边界

启用任一组网模式后，框架自动打开两道安全护栏：

- **多数派防脑裂（`fabric.placement.quorum`）**：默认按 `expected_nodes / 2 + 1` 自动计算（2 实例需 2，3 实例需 2，5 实例需 3）。生产需要容忍单机下线或滚动发布时，至少部署 **3 个实例**（`expected_nodes = 3`）。
- **单机内存后端启动拦截**：Session、Cache、限流、Task、状态机、账本、对象存储若仍停留在单机内存或本地相对路径，启动预检会直接报错拒绝。多实例集群须开启 `cluster-backends` 并配置共享 `redis.url` / 共享 SQL（确需各实例独立计数时才显式写入 `fabric.allow_process_local`，完整判定见 [扩容指南](../SCALING.md#进程内数据的判定)）；有状态房间持久化须配合共享数据库与 `ctx.fence()`（见 [resident-sql 示例](../../examples/resident-sql/README.md)）。

不同分布式一致性诉求的选型边界如下：

| 方案 | 解决什么问题 | 一致性与容错机制 | 推荐阅读 |
| --- | --- | --- | --- |
| Fabric 多实例集群（本篇） | 应用层 HTTP/WS/Task/Resident 水平扩缩容与跨实例路由 | Gossip 视图 + 一致性哈希 + Quorum 护栏（依赖外部 SQL / Redis 持久化） | [扩容指南](../SCALING.md) |
| `StateMachinePlugin` | 订单、工单、审批流等单实体的声明式状态流转与幂等重放 | 基于共享 SQL 乐观锁 CAS 或 Redis 原子脚本，支持与业务表同事务 | [持久化状态机](26-state-machine.md) |
| `ConsensusPlugin` | 零外部数据库依赖的自建强一致复制状态机（如自托管账本/元数据） | 进程内 Raft 日志复制 + 本地 WAL + ReadIndex 线性一致读 | [共识与复制状态机](28-consensus.md) |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 刚启动前几秒 `/readyz` 返回 `503` `resident takeover pending` | 多实例冷启动或视图变更后的默认 7.5 秒接管保护期 | 等待保护期结束，`/readyz` 会自动变为 `200` |
| 监听 `0.0.0.0` 启动被安全门禁拒绝 | 跨机监听漏配了 `fabric.psk`、`advertise_cidr`、`server.management.bind` 或 `SecurityPlugin` | 按方式二示例补齐 32 字节以上密钥、网卡推导与独立管理端口 |
| 启动拦截提示某组件仍用本地内存后端 | 启用组网后 Session、Cache、限流、Task 或状态机未切到共享后端 | 开启 `cluster-backends` 切至共享 Redis / SQL，或将确需单机独立的项加入 `fabric.allow_process_local` |
| 2 实例停掉 1 个后房间调用返回 `503` | 2 实例的多数派为 2，单机存活无法排除网络分区脑裂 | 生产环境至少部署 3 实例（`expected_nodes = 3`）以容忍单实例下线 |

## 参考

- [扩容指南](../SCALING.md)：从单实例升级到多实例集群的完整核对表与扩容步骤
- [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)：房间放置、接管门控与容错边界
- [部署指南](../../deploy/README.md)：Docker Compose、EC2 与 Kubernetes 生产清单
