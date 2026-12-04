# Presence 接入指南

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-runtime` 负责维护全集群在线连接与用户 `Uid` 的定位路由表，提供零网络开销的在线状态查询、房间成员去重汇总以及实时成员元数据同步。在 `kxed` 主包中已默认装配本能力，应用直接通过 `ctx.is_online`、`ctx.online_count`、`ctx.topic_members` 以及 `Socket` 的 `presence` 频道使用（详见 [PRESENCE 合同](PRESENCE.md) 与 [WebSocket 教程](../../../docs/guide/24-websocket.md)）。

## 快速上手与独立组装

业务应用直接使用主包 `kxed = "0.0.18-alpha"` 即可（见[仓库 README 快速开始](../../../README.md#快速开始)）。单独依赖底层 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-runtime = { version = "0.0.18-alpha", features = ["presence"] }
```

使用 `PluginManager` 独立组装时，组合根负责注入并在停机最后关闭 `FabricHandle`（单个 `FabricHandle` 只承载一个 `PresenceRuntime`，重复启动返回 `PresenceStartError::FabricInUse`）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::plugin::PluginManager;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_runtime::fabric::FabricHandle;
use kxed_runtime::presence::{PresencePlugin, PresenceService};
use std::time::{Duration, Instant};

async fn assemble(fabric: FabricHandle) -> Result<(), Box<dyn std::error::Error>> {
    let mut plugins = PluginManager::new();
    plugins.provide_framework_state(ConfigLoader::new().load()?)?;
    plugins.provide_framework_state(ProcessTopology::single_process())?;
    plugins.provide(fabric.clone())?;
    plugins.register(PresencePlugin::new())?;
    plugins.boot().await?;

    let service = plugins.app_state().require::<PresenceService>()?;
    let runtime = service.runtime().clone();
    plugins.shutdown().await?;
    fabric.shutdown_by(Instant::now() + Duration::from_secs(3)).await;
    Ok(())
}
```

## 核心入口与配置

| 入口 | 作用 |
| --- | --- |
| `PresencePlugin`、`PresenceService`、`PresenceConfig` | 启动受管运行时，管控单点登录抢占 `presence.single_connection` 与单实例路由上限 `presence.max_owner_routes`（默认 `8192`，范围 `1..=262144`） |
| `PresenceRuntime`、`ConnMap` | 管理本机连接槽位分配（`alloc`）、用户绑定（`bind_user` / `unbind_user`）与在线查询 |
| `ClientFrame`、`FrameSink`、`FrameValidator` | 有界下行发送队列、帧格式校验与连接断开钩子，支撑上层 `push` 与 `broadcast` |
| `TopicMemberSource`、`TopicMembers` | 汇总并去重全集群各节点的房间订阅成员（`topic_members`） |
| `TopicPresenceListener`、`TopicPresence`、`PresenceDiff` | 跨进程同步房间成员 JSON 元数据与进出增量事件（`track` / `untrack` / `topic_presence`） |

停机路由撤销保障：`PresencePlugin` 在 `drain` 与 `shutdown` 各取 `min(剩余预算, 1s)` 向存活同代节点广播最终 Empty 快照（被对端 `PeerBusy` 拒收时返回错误供重跑；对端断连或超时则记 warn 并累加 `kxed_presence_final_snapshot_abandon_total`）。

## 在线查询

`PresenceRuntime` 与 `PresenceService`（主包经 `AppCtxPresence` 暴露在 `ctx` 上）提供四个纯内存只读查询，不发起跨节点请求：

| 方法 | 作用 | 数据来源与适用场景 |
| --- | --- | --- |
| `is_online(uid)` | 判断该用户在集群内是否在线 | 本机持有活跃连接，或路由表中 canonical owner 为存活远端节点 |
| `is_online_local(uid)` | 判断本进程是否持有该用户的活跃连接 | 直接读取本机连接表分片 |
| `online_count()` | 统计全集群在线用户数 | 累加存活节点名下的 canonical route 数（O(节点数)，适合高频展示） |
| `online_count_local()` | 统计本进程在线用户数 | 遍历本机各分片连接表，高频接口建议改用 `online_count()` |

跨节点在线视图通过 Put / Evict 增量帧与每 5 秒（`FULL_SYNC_INTERVAL`）全量快照最终收敛，仅用于状态展示；实际消息是否送达以 `ctx.push` 返回的布尔值为准。

## topic 成员查询

`topic_members(topic, limit)` 向所有存活节点并发发送 `KIND_PRESENCE_SYNC` 请求，合并本机与远端房间订阅连接后返回按字节序去重的 `TopicMembers`：

| 参数 / 配额 | 默认值与上限 | 超限或异常行为 |
| --- | --- | --- |
| `limit` 与 `topic` 长度 | `limit` 取 `1..=1024`（`MAX_TOPIC_MEMBERS`），`topic` 取 `1..=1024` 字节（`MAX_TOPIC_NAME_BYTES`） | 越界返回 400 `presence_invalid_limit` 或 `presence_invalid_topic` |
| 跨节点查询期限与并发配额 | 默认期限 2 秒（`TOPIC_MEMBERS_DEADLINE`）；全进程共享 64 个远端 ask 名额（`MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`） | 剩余名额不足 `min(对端数, 8)` 时不排队，立即回 503 `presence_topic_members_busy` |
| 结果截断与失联计数 | 超出 `limit` 或单帧 64 KiB 上限时置 `truncated = true`，超时节点计入 `unreachable` | 两者均为零时 `is_complete()` 为 `true`；开销随节点数增长，适合进房初始化拉取 |

## 成员跟踪

成员跟踪在各节点内存中维护全集群 `(topic, conn) -> (uid, meta)` 副本，支持毫秒级本地读取与进出房间增量推送：

| 方法 | 作用 |
| --- | --- |
| `track(topic, conn, uid, meta)` | 登记或更新连接的房间元数据（单条 `meta` 上限 512 字节，`uid` 上限 1024 字节，单实例上限 16384 条） |
| `untrack(topic, conn)`、`untrack_connection(conn)` | 移除单个房间登记，或在连接关闭时移除该连接的全部登记 |
| `topic_presence(topic, limit)` | 零网络开销读取本机副本，同一用户多连接时确定性选取最小 `(node, generation, 连接号)` 的 `meta` |
| `has_topic_presence(topic)` | O(1) 零网络开销判断本机副本中该 `topic` 是否有已登记成员，适合「有人看才查库发广播」短路优化 |
| `topic_presence_count(topic)` | O(1) 零网络开销返回本机副本中该 `topic` 的去重在线成员数，避免克隆成员列表 |
| `set_presence_listener(listener)` | 注册监听器串行接收 `PresenceDiff`（先处理 `leaves` 再处理 `joins`）与积压超 16384 条时的 `presence_resync` |

跨节点增量按发送端序号广播，遇缺号或每秒摘要比对不符时自动单点拉取快照补齐；节点下线后在下一个 250ms 对账周期批量生成 `leaves`。

## Metrics 与本地验证

`PresenceRuntime::render_metrics()` 导出快照同步计数、超前时钟拒收帧、漏投计数 `kxed_presence_delivery_miss_total`、时钟重编号 `kxed_presence_clock_rebase_total` 与停机放弃计数 `kxed_presence_final_snapshot_abandon_total`（见 [PRESENCE 第 1 节](PRESENCE.md#1-presencepush-和-broadcast)）；`ConnMap::wire_drop_total()`（`kxed_connection_wire_drop_total`）统计单连接无法承载报文时的跳过次数。

```bash
cargo test --locked -p kxed-runtime
cargo doc --locked -p kxed-runtime --no-deps
```
