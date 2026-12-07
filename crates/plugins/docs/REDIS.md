# Redis 与 Valkey

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

管理基于 Fred 的 Redis / Valkey 连接池、命令超时、断线自动重连、健康检查与优雅关闭，同时为 Session、Cache、安全限流、可靠推送及业务自定义命令提供共享连接池。多实例部署指南见 [多实例集群教程](../../../docs/guide/16-cluster.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `redis` 特性（连接 `rediss://` / `valkeys://` 加密实例时加开 `redis-tls` 或 `redis-tls-ring`；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["redis"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["redis"] }
```

在应用配置文件中填写连接地址（单实例、Sentinel 与 Cluster 均通过 URL 协议区分）：

```toml
[redis]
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

子 crate 独立接入最小示例：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::redis::fred::interfaces::KeysInterface;
use kxed_plugins::redis::{redis_error_of, AppCtxRedis, RedisPlugin};

fn plugin() -> RedisPlugin {
    RedisPlugin::new()
}

async fn incr_visits(ctx: &AppCtx) -> Result<i64, AppErr> {
    ctx.redis()?.incr("visits").await.map_err(redis_error_of)
}
```

## 核心用法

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
| `Unavailable` | `Config`、`Auth`、`Routing`、`Url`、`Sentinel`、`Cluster`、`Backpressure` | `NotExecuted`（未发出，可安全重发） | 503 `redis_unavailable` |
| `Indeterminate` | `IO`、`Timeout`、`Canceled`、`Protocol`、`Unknown`（命令可能已执行） | `Indeterminate`（仅幂等操作可重发） | 504 `redis_indeterminate` |
| `Rejected` | `InvalidCommand`、`InvalidArgument`（含 `WRONGTYPE`）、`Parse` | `Settled` | 500 `redis_rejected` |
| `NotFound` | 将 `nil` 空回包解码为非 `Option` 目标类型 | `Settled` | 404 `not_found` |

### 冷却去重与分布式租约锁

`kxed::plugins::redis` 同时内置两项基于单键 Redis 命令与 Lua 脚本的轻量并发原语（100% 兼容 Redis Cluster，无 `CROSSSLOT` 风险），均支持通过 `for_app(pool, &app)` 复用 `AppConfig::redis_prefix` 命名空间隔离，并提供 `in_memory()` 内存后端便于无 Redis 环境的单元测试：

- **`CooldownDeduper`**（告警/事件冷却去重，支持 6h 级窗口）：基于原子 `SET key 1 NX PX <ttl>`，提供 `try_acquire(key, cooldown)`、`remaining(key)` 与 `clear(key)`。
- **`DistributedLock` 与 `LockLease`**（保护 Outbox / Cron 等多副本不重复投递）：基于 `SET key <random_token> NX PX <ttl>` 写入 128 位安全随机令牌；`LockLease::extend(ttl)` 与 `LockLease::release()` 均经单键 Lua 原子比对令牌后才执行 `PEXPIRE` / `DEL`，防止锁过期后误续或误删新持有者的锁；另提供 `with_lock(key, ttl, future)` 辅助方法在执行完成后自动安全释放。

<!-- 不编译：参考手册片段，需结合应用上下文运行 -->
```rust,ignore
use kxed::plugins::redis::{AppCtxRedis, CooldownDeduper, DistributedLock};
use kxed::prelude::*;
use std::time::Duration;

async fn notify_once(ctx: &AppCtx) -> Result<bool, AppErr> {
    let pool = (*ctx.redis()?).clone();
    let deduper = CooldownDeduper::new(pool).with_namespace("alerts");
    Ok(deduper.try_acquire("disk-full", Duration::from_secs(6 * 3600)).await?)
}

async fn run_outbox_tick(ctx: &AppCtx) -> Result<(), AppErr> {
    let pool = (*ctx.redis()?).clone();
    let lock = DistributedLock::new(pool).with_namespace("outbox");
    let _ = lock.with_lock("relay", Duration::from_secs(30), async {
        // 仅由抢到租约的单个副本执行
    }).await?;
    Ok(())
}
```

### 拓扑、TLS 与细分 Feature

| 主包 Feature | 解锁能力 | 使用约束 |
|---|---|---|
| `redis` | 单机、Redis Cluster（`redis-cluster://`）与基础 Sentinel 主从发现 | Cluster 下 `MGET`/`MSET` 等多键命令须用 `{tag}` 落入同槽位；Task 的 Redis 队列后端仅支持单实例（见 [Redis Task 存储](../../runtime/docs/REDIS.md)） |
| `redis-tls` / `redis-tls-ring` | `rediss://` 与 `valkeys://` TLS 加密连接 | 分别使用 `aws-lc-rs` 或 `ring`（显式绑定不抢占全局默认 `CryptoProvider`，未开启时写加密 URL 直接报错拒启，绝不退化明文） |
| `redis-sentinel` | Sentinel 节点独立账号认证 | URL 含 `sentinelUsername` / `sentinelPassword` 参数时必须开启 |
| `redis-replicas` | 副本只读路由 `Pool::replicas()` 与 `redis.replica.*` 配置 | 支持无可用副本时自动回落主节点 |
| `redis-unix-sockets` | 本机 Unix Domain Socket 连接（`redis+unix://` / `valkey+unix://`） | 未开启时配置预检直接提示所需特性名 |

注意：仅注册 `RedisPlugin` 不会隐式改变其他插件的存储位置，Session、Cache、限流与可靠推送仍需在各自配置中显式设 `backend = "redis"`（或开启 `cluster-backends` 配合配置）。`redis.url` 为空字符串时插件静默跳过建连。

## Config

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

- **独立探测连接与旧主降级识别**：`ready` 阶段在业务池外建立一条独立单连接探测客户端，避免业务高峰排满队列导致误摘 `/readyz`。非 Cluster 模式下每次 `PING` 后还会检查 `INFO replication`：若发现原主节点被降级为 `slave`/`replica`（仍能响应 `PING` 但拒绝写入），立即判定失败并强制重连以重新解析新主节点。
- **网络黑洞快速摘除**：除单命令 `command_timeout` 外，连接启用 Fred 无响应检测（1/3 超时周期检查）、TCP Keepalive 以及 Linux `TCP_USER_TIMEOUT`，遇到网络静默丢包黑洞时在一个命令超时量级内主动断开重连；连续探测失败达阈值只软摘 `/readyz`，任一探测成功立即恢复。
- **有界优雅关闭**：停机阶段在生命周期总窗口的 10%（至少 250ms）预算内向活跃连接发送 `QUIT` 收尾，超时或重连中连接直接中止回收，绝不卡死停机流程。
