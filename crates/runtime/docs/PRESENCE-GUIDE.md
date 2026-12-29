# 查询在线用户和房间成员

[运行时](../README.md)

`kxed` 主包默认装配 Presence。在 [WebSocket](../../../docs/guide/24-websocket.md) 连接上绑定用户并加入房间后，用 `ctx` 查询。单独依赖运行时见[独立组装](#快速上手与独立组装)。

| 想知道什么 | 主包调用 | 统计范围 |
| --- | --- | --- |
| 本机是否有人订阅广播 | `ctx.has_topic_subscribers_local(topic)` | 包括服务端的 `TopicSubscription` |
| 本机有多少订阅连接 | `ctx.topic_connection_count_local(topic)` | 同一个用户开两个连接计 2 |
| 各节点有哪些已绑定的用户在房间里 | `ctx.topic_members(topic, 100).await?` | 逐节点查询当前订阅者，按 uid 去重 |
| 已登记成员显示什么头像或昵称 | `ctx.topic_presence(topic, 100)?` | 从同步到本机的副本读取 uid 和元数据 |

例如，同一用户打开两个窗口，分别调用 `join` 与 `join_with` 加入同一台服务器上的房间。此时有两条订阅连接、一个去重用户和一个已登记成员。关闭第二个窗口后，第一个仍能接收广播，但登记表不再显示该用户。参见[连接计数与成员查询测试](../../kxed/tests/integration/presence_queries.rs)。

## 在线查询

`PresenceRuntime` 与 `PresenceService`（主包经 `AppCtxPresence` 暴露在 `ctx` 上）提供四个纯内存只读查询，不发起跨节点请求：

| 方法 | 作用 | 数据来源与适用场景 |
| --- | --- | --- |
| `is_online(uid)` | 判断该用户在集群内是否在线 | 本机持有活跃连接，或路由表中 canonical owner 为存活远端节点 |
| `is_online_local(uid)` | 判断本进程是否持有该用户的活跃连接 | 直接读取本机连接表分片 |
| `online_count()` | 统计全集群在线用户数 | 累加存活节点名下的 canonical route 数（O(节点数)，适合高频展示） |
| `online_count_local()` | 统计本进程在线用户数 | 遍历本机各分片连接表，高频接口建议改用 `online_count()` |

跨节点在线视图通过 Put / Evict 增量帧与每 5 秒（`FULL_SYNC_INTERVAL`）全量快照最终收敛，适合状态展示。发送时直接检查 [ctx.push 结果](PRESENCE.md#单播-push-与收敛期扇出)。`Ok(true)` 表示发送队列已接纳，客户端可能尚未收到。

## topic 成员查询

`topic_members(topic, limit)` 向存活的远端节点并发发送 `KIND_PRESENCE_SYNC` 请求，合并本机与远端的订阅用户，按 uid 去重并按字节序排列。读取时按当前绑定取 uid，跳过匿名连接。各节点应答时刻可能不同，查询结果不能用来授权。

| 参数 / 配额 | 默认值与上限 | 超限或异常行为 |
| --- | --- | --- |
| `limit` 与 `topic` 长度 | `limit` 取 `1..=1024`（`MAX_TOPIC_MEMBERS`），`topic` 取 `1..=1024` 字节（`MAX_TOPIC_NAME_BYTES`） | 越界返回 400 `presence_invalid_limit` 或 `presence_invalid_topic` |
| 跨节点查询期限与并发配额 | 默认期限 2 秒（`TOPIC_MEMBERS_DEADLINE`）；全进程共享 64 个远端 ask 名额（`MAX_CONCURRENT_TOPIC_MEMBER_QUERIES`） | 剩余名额不足 `min(对端数, 8)` 时不排队，立即回 503 `presence_topic_members_busy` |
| 结果截断与失联计数 | 超出 `limit` 或单帧 64 KiB 上限时置 `truncated = true`，未答或响应无效的节点计入 `unreachable` | `is_complete()` 为假时只展示已知成员。若有节点未答可稍后重查，截断时可在允许范围内提高上限 |

## 成员跟踪

先用 `ws.bind(uid)?` 绑定用户，再用 `ws.join_with(topic, &meta)?` 订阅并登记元数据。未绑定返回 `NoRoute`。`meta` 序列化为 JSON 后最多 512 字节。换绑时会移除原用户登记，要为新用户重新调用 `join_with`。

`join_with` 先加入本机主题，再登记成员。若登记失败，[连接实现](../../kxed/src/connection/mod.rs)会调用 `leave`，先前对同一主题的订阅也会移除。修正元数据或等待容量恢复后再加入。只需广播的连接直接用 `join`。

单独组装的 `PresenceRuntime` 提供以下方法。

| 方法 | 作用 |
| --- | --- |
| `track(topic, conn, uid, meta)` | 登记或更新连接的房间元数据（单条 `meta` 上限 512 字节，`uid` 上限 1024 字节，单实例上限 16384 条） |
| `untrack(topic, conn)`、`untrack_connection(conn)` | 移除单个房间登记，或在连接关闭时移除该连接的全部登记 |
| `topic_presence(topic, limit)` | 零网络开销读取本机副本，同一用户多连接时确定性选取最小 `(node, generation, 连接号)` 的 `meta` |
| `has_topic_presence(topic)` | O(1) 判断本机副本中该 `topic` 是否有已登记成员。不能据此推断普通订阅者是否在线 |
| `topic_presence_count(topic)` | O(1) 零网络开销返回本机副本中该 `topic` 的去重在线成员数，避免克隆成员列表 |
| `set_presence_listener(listener)` | 注册监听器串行接收 `PresenceDiff`（先处理 `leaves` 再处理 `joins`）与积压超 16384 条时的 `presence_resync` |

增量丢失或节点下线时本机副本的修复过程，见[房间成员跟踪](PRESENCE.md#主动断连与房间成员跟踪)。

## 快速上手与独立组装

单独依赖 `kxed-runtime` 时，在 `Cargo.toml` 中启用 `presence`。

```toml
[dependencies]
kxed-runtime = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["presence"] }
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

## Metrics 与本地验证

用 `PresenceRuntime::render_metrics()` 查看快照同步、超前时钟拒收帧和[投递统计](PRESENCE.md#1-presencepush-和-broadcast)。

| 现象 | 指标 |
| --- | --- |
| 漏投 | `kxed_presence_delivery_miss_total` |
| 时钟重编号 | `kxed_presence_clock_rebase_total` |
| 停机时放弃最终快照 | `kxed_presence_final_snapshot_abandon_total` |
| 连接无法承载报文，跳过投递 | `kxed_connection_wire_drop_total`，也可调用 `ConnMap::wire_drop_total()` |

```bash
cargo test --locked -p kxed-runtime --features presence,testing --test presence_integration
cargo doc --locked -p kxed-runtime --features presence --no-deps
```
