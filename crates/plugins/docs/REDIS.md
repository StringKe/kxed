# 连接 Redis 和 Valkey

`RedisPlugin` 为缓存、会话、限流和业务命令提供共享连接池，统一支持单机、主备、Sentinel 和 Cluster 四类拓扑。使用加密协议时再开 `redis-tls` 或 `redis-tls-ring`。见[多实例教程](../../../docs/guide/16-cluster.md)。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["redis"] }
```

在 `config` 目录的 `redis.toml` 中填写连接地址。单机、主备、Sentinel、Cluster 与 Unix Socket 通过 URL 协议区分。

```toml
# config/redis.toml
url = "redis://127.0.0.1:6379"
pool_size = 8
```

在应用中注册 `RedisPlugin::new()`，并在业务 Procedure 或 handler 中通过 `ctx.redis()?` 执行命令：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::redis::fred::interfaces::KeysInterface;
use kxed::plugins::redis::{redis_error_of, RedisPlugin};
use kxed::prelude::*;

#[mutation(name = "stats.bump", post = "/api/stats/bump")]
pub async fn bump_visits(ctx: &AppCtx) -> Result<i64, AppErr> {
    ctx.redis()?.incr("site:visits").await.map_err(redis_error_of)
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(RedisPlugin::new())
        .run()
        .await
}
```

## 执行命令与互斥操作

### 在 handler 里执行命令

Redis 命令方法由 `fred::interfaces::*` 下的各个 trait 提供；调用返回的 `fred::error::Error` 使用 `.map_err(redis_error_of)?` 一键转换为标准 `AppErr`（响应体自动脱敏，不暴露内部节点地址或原始报错）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::redis::fred::interfaces::KeysInterface;
use kxed_plugins::redis::{redis_error_of, AppCtxRedis};

async fn visits(ctx: AppCtx) -> Result<String, AppErr> {
    let redis = ctx.redis()?;
    let count: i64 = redis.incr("visits").await.map_err(redis_error_of)?;
    let last: Option<String> = redis.get("last_visitor").await.map_err(redis_error_of)?;
    Ok(format!("{count} {}", last.unwrap_or_default()))
}
```

`redis_error_of` 与 `RedisError`（实现了 `CallFailure`，可直接放入 Task / Resident 错误类型）的分类映射：

| `RedisError` 变体 | 对应的 Fred 错误类型 | 重试分类 | HTTP 状态码与错误码 |
|---|---|---|---|
| `Unavailable` | `Config`、`Auth`、`Routing`、`Url`、`Sentinel`、`Cluster`、`Backpressure`、`Replica`，以及 `TRYAGAIN`、`READONLY`、`CLUSTERDOWN`、`LOADING`、`MASTERDOWN`、`NOREPLICAS`、`NOPERM` | `NotExecuted`（未发出，可安全重发） | 503 `redis_unavailable` |
| `Indeterminate` | `IO`、`Timeout`、`Canceled`、`Protocol`、`Unknown`（命令可能已执行） | `Indeterminate`（仅幂等操作可重发） | 504 `redis_indeterminate` |
| `Rejected` | `InvalidCommand`、`InvalidArgument`（含 `WRONGTYPE`）、`Parse` 与 `CROSSSLOT` | `Settled` | 500 `redis_rejected` |
| `NotFound` | 将 `nil` 空回包解码为非 `Option` 目标类型 | `Settled` | 404 `not_found` |

### 分布式锁与冷却去重

`kxed::plugins::redis` 专注提供有界 Fred 连接池与健康探测；跨 Local / Redis / SQL 三后端统一的分布式互斥锁（`Cache::try_lock`、`Cache::run_exclusive`、`CacheLock`）与冷却去重（`CooldownDeduper`、`Cache::try_cooldown`）已统一收口至 `kxed::plugins::cache`，请参见 [CACHE.md](./CACHE.md)。

### 在多个实例间分配固定槽位

需要让多个实例分担固定数量的连接或分片时，使用 `SlotLeasePool`。这里的槽位是应用定义的资源编号，范围为 0 到 `slot_count - 1`，与 Redis Cluster 的哈希槽无关。

<!-- 不编译：应用提供跨实例唯一的节点标识和共享 RedisPool。 -->
```rust,ignore
use kxed::plugins::redis::{SlotLeaseOptions, SlotLeasePool};

let slots = SlotLeasePool::redis(
    "consumers", node_id, 16, redis_pool, SlotLeaseOptions::default(),
)?;
let heartbeat = slots.heartbeat_and_discover().await?;
let lease = slots.try_acquire_any().await?;
```

1. 各节点共用池名、槽位总数和键前缀，每个运行实例使用独立的 `node_id`。定期调用 `heartbeat_and_discover`，读取在线节点数和失联列表。
2. `fair_share()` 把槽位数除以在线节点数后向上取整，至少为 1。用 `try_acquire(slot)` 指定槽位，或用 `try_acquire_any()` 逐个查找。达到公平上限或无可用槽位时返回 `None`。
3. 取得租约后，同时运行实际任务和 `maintain_until_lost(&lease, &mut cancel)`。收到 `LeaseLost`、`Rebalance` 或 `Closed` 时停止旧任务，再用 `release(&lease)` 归还。释放会核对持有者，避免删掉接管者的租约。
4. 对失联节点调用 `hold_takeover(dead_node)`。只有成功取得接管权的实例执行收尾，完成后调用 `complete_takeover(dead_node)`。

`SlotLeaseOptions` 默认租期 5 秒，续租间隔 1 秒，本地截止时间 3.5 秒。节点存活期 5 秒，接管租期 10 秒，重新分配后的建议暂停时间 5 秒。键前缀为 `kxed:slot_lease`。本地截止时间必须为正且短于租期，为续租失败时停止工作留出时间。

释放租约不会撤回已经发出的写请求。持久化结果时同时校验 `SlotLease.epoch`，拒绝过期持有者写回。`RedisSlotLeaseStore` 用 `tagged_key` 将同一池的租约、节点与接管键绑定到同一 Cluster 哈希槽，并通过原子 Lua 脚本执行心跳、节点清理与接管，兼容单机、主备、Sentinel 和 Cluster。可用 `SlotLeasePool::memory` 验证本地流程，跨实例行为参见[槽位租约测试](../src/redis/slot_lease/tests.rs)。

### Cluster 哈希槽与批量多键辅助

业务代码要在单机、主备、Sentinel 和 Cluster 间共用同一套多键逻辑，可直接从 `kxed::plugins::redis`（或子模块 `kxed::plugins::redis::cluster`）导入以下辅助函数。

| 公开符号 | 用途与拓扑行为 |
| --- | --- |
| `escape_hash_tag`、`strip_or_escape_prefix` | 转义 `%`、`{`、`}`，防止键前缀或动态段抢占、破坏首个 `{...}` 标签 |
| `hash_tag`、`tagged_key` | 构造带 `{tag}` 的键（空标签映射为无碰撞占位 `{%00}`），保证前缀无未转义 `{}` |
| `HASH_SLOT_COUNT`、`key_slot`、`key_slot_bytes`、`is_same_slot`、`group_keys_by_slot` | 按标准 CRC16-XMODEM（`0..16384`）与首个非空 `{...}` 规则计算和分组槽位 |
| `mget_values`、`del_keys` | 同时支持 `&RedisPool` 与 `&fred::clients::Client`。非 Cluster 或同槽时发单次批量 `MGET` / `DEL`；Cluster 跨槽时按槽位分组并发执行，并按输入顺序还原结果或累计删除数 |

框架内基于 `LuaScript` 的多键脚本在 Cluster 下会在发包前拦截跨槽键并返回 `CROSSSLOT` 错误，非 Cluster 的调试构建也会通过断言提前暴露跨槽问题。

### 拓扑、TLS 与细分 Feature

| 主包 Feature | 解锁能力 | 使用约束 |
|---|---|---|
| `redis` | 单机、主备、Cluster（`redis-cluster://`、`valkey-cluster://`）与基础 Sentinel 主从发现 | 内置各存储后端均兼容四类拓扑（含 [Redis Task 存储](../../runtime/docs/REDIS.md)）；业务多键命令可用 `tagged_key` 同槽或 `mget_values` / `del_keys` 跨槽并发；`-cluster` 地址拒绝非零 DB 路径 |
| `redis-tls` / `redis-tls-ring` | `rediss://`、`valkeys://` 及 `-cluster`、`-sentinel` 对应的 TLS 加密连接 | 分别使用 `aws-lc-rs` 或 `ring`（显式绑定不抢占全局默认 `CryptoProvider`，未开启时写加密 URL 直接报错拒启，绝不退化明文） |
| `redis-sentinel` | Sentinel 节点独立账号认证 | URL 含 `sentinelUsername` / `sentinelPassword` 参数时必须开启 |
| `redis-replicas` | 副本只读路由 `Pool::replicas()` 与 `redis.replica.*` 配置 | 支持无可用副本时自动回落主节点 |
| `redis-unix-sockets` | 本机 Unix Domain Socket 连接（`redis+unix://` / `valkey+unix://`） | 未开启时配置预检直接提示所需特性名 |

注意：仅注册 `RedisPlugin` 不会隐式改变其他插件的存储位置，Session、Cache、限流与可靠推送仍需在各自配置中显式设 `backend = "redis"`（或开启 `cluster-backends` 配合配置）。`redis.url` 为空字符串时插件静默跳过建连。

## 配置

| key | default | contract |
|---|---:|---|
| `redis.url` | `""` | 连接 URL（`SecretString` 自动脱敏；为空时不建连，<= 8192 字节） |
| `redis.pool_size` | `8` | 连接池客户端数量，范围 `1..=256`（`pool_size * max_command_buffer_len <= 1048576`） |
| `redis.startup_timeout` | `10s` | 启动期加载系统根证书、建连与握手总预算，范围 `1ms..=5m` |
| `redis.connect_timeout` | `5s` | 单次 TCP / TLS 建连超时，范围 `1ms..=5m` |
| `redis.command_timeout` | `5s` | 单条命令等待回复超时，范围 `1ms..=5m`（执行超长 Lua 脚本时相应调大） |
| `redis.health_check_interval` | `30s` | 后台健康探测周期，范围 `1s..=24h` |
| `redis.health_check_timeout` | `2s` | 单次健康探测超时，范围 `1ms..=5m` |
| `redis.health_check_failure_threshold` | `3` | 连续探测失败多少次将 `/readyz` 标为未就绪，范围 `1..=100` |
| `redis.max_command_buffer_len` | `10000` | 单个客户端内存命令排队上限，范围 `1..=65536` |
| `redis.reconnect_max_attempts` | `0` | 断线重连次数上限（`0` 表示无限持续重连；非 `0` 耗尽后触发插件 `fail` 停机） |
| `redis.reconnect_initial_backoff` | `100ms` | 重连初始退避间隔，范围 `1ms..=5m` |
| `redis.reconnect_max_backoff` | `30s` | 重连最大退避间隔，范围 `reconnect_initial_backoff..=5m` |
| `redis.reconnect_backoff_base` | `2` | 指数退避底数，范围 `2..=16` |
| `redis.replica.lazy_connections` | `true` | 仅 `redis-replicas`：是否按需延迟连接只读副本 |
| `redis.replica.primary_fallback` | `true` | 仅 `redis-replicas`：副本全部不可用时是否回落读主节点 |
| `redis.replica.ignore_reconnection_errors` | `true` | 仅 `redis-replicas`：忽略副本重连报错（要求 `primary_fallback = true`） |

## State 与 lifecycle

本插件底层依赖仓库内置补丁版 `kxed-fred`（已修复超时放弃命令重连后误重发、满队列计数泄漏与 Cluster `ASK` 重定向回退问题），运行期保障机制如下：

- **独立探测连接与拓扑校验**：`ready` 阶段在业务池外建立一条独立单连接探测客户端，避免业务高峰排满队列导致误摘 `/readyz`。非 Cluster 模式在 `PING` 后检查 `INFO replication`，发现原主节点降级为 `slave` / `replica` 时立即判定失败并触发重连解析新主；Cluster 模式在 `PING` 后检查 `CLUSTER INFO` 的 `cluster_state:ok`。仅在托管服务 ACL 禁用命令时回退到 `PING`，不吞掉网络、认证或集群故障。
- **网络黑洞快速摘除**：除单命令 `command_timeout` 外，连接启用 Fred 无响应检测（1/3 超时周期检查）、TCP Keepalive 以及 Linux `TCP_USER_TIMEOUT`，遇到网络静默丢包黑洞时在一个命令超时量级内主动断开重连；连续探测失败达阈值只软摘 `/readyz`，任一探测成功立即恢复。
- **有界优雅关闭**：停机阶段在生命周期总窗口的 10%（至少 250ms）预算内向活跃连接发送 `QUIT` 收尾，超时或重连中连接直接中止回收，绝不卡死停机流程。
